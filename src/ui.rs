//! Отрисовка кадра: строки с нумерацией, статус-строка, курсор.

use std::io::Write;

use crossterm::{
    cursor::{Hide, MoveTo, Show},
    queue,
    style::{Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor},
    terminal::{Clear, ClearType},
};

use crate::app::{App, Panel, Prompt};
use crate::buffer;
use crate::help;
use crate::highlight::{tokenize, Kind, Lang};

pub fn render(app: &mut App, out: &mut impl Write, w: u16, h: u16) -> std::io::Result<()> {
    if w == 0 || h == 0 {
        return Ok(());
    }
    let (view_rows, view_cols) = app.view_size(w, h);
    let gutter = app.gutter_width();
    let status_y = h - 1;

    queue!(out, SetAttribute(Attribute::Reset), ResetColor, Hide)?;

    // --- Строки текста ---
    let sel_norm = app.selection_norm();
    if app.wrap {
        render_wrapped(out, app, view_rows, view_cols, gutter, sel_norm)?;
    } else {
        for i in 0..view_rows {
            let y = i as u16;
            queue!(out, MoveTo(0, y), Clear(ClearType::CurrentLine))?;
            let row = app.top + i;
            if row < app.buffer.len() {
                // Номер строки
                let num = format!("{:>gutter$}", row + 1, gutter = gutter);
                queue!(
                    out,
                    SetForegroundColor(Color::DarkGrey),
                    Print(num),
                    ResetColor
                )?;
                // Содержимое строки (с учётом горизонтального скролла):
                // подсветка синтаксиса + совпадения поиска + выделение
                let line = app.buffer.line(row);
                let text: String = line.chars().skip(app.left).take(view_cols).collect();
                let sel = selection_slice(sel_norm, row, app.left, view_cols, line);
                print_styled(
                    out,
                    &text,
                    app.last_find.as_deref().unwrap_or(""),
                    app.lang,
                    sel,
                )?;
            }
        }
    }

    // --- Статус-строка / prompt ---
    queue!(
        out,
        MoveTo(0, status_y),
        SetAttribute(Attribute::Reverse),
        Print(" ".repeat(w as usize))
    )?;
    let text = status_text(app, w);
    queue!(
        out,
        MoveTo(0, status_y),
        Print(truncate(&text, w as usize)),
        ResetColor,
        SetAttribute(Attribute::Reset)
    )?;

    // --- Всплывающая панель (git / AI / палитра / справка) ---
    if app.panel.is_some() {
        render_panel(out, w, h, app)?;
    }

    // --- Курсор ---
    let cursor = cursor_pos(app, w, status_y);
    match cursor {
        Some((x, y)) => queue!(out, MoveTo(x, y), Show)?,
        None => queue!(out, Hide)?,
    }

    out.flush()
}

/// Вывести кусок строки с подсветкой синтаксиса, совпадений поиска
/// и выделения. `sel` — байтовый диапазон выделения внутри `part`.
fn print_styled(
    out: &mut impl Write,
    part: &str,
    query: &str,
    lang: Lang,
    sel: Option<(usize, usize)>,
) -> std::io::Result<()> {
    for run in styled_runs(part, query, lang, sel) {
        if run.selected {
            // Выделение — инверсия; важнее совпадения поиска и цвета
            queue!(
                out,
                SetAttribute(Attribute::Reverse),
                Print(&run.text),
                SetAttribute(Attribute::Reset)
            )?;
        } else if run.is_match {
            // Совпадение поиска важнее цвета синтаксиса: чёрный по жёлтому
            queue!(
                out,
                SetForegroundColor(Color::Black),
                SetBackgroundColor(Color::Yellow),
                Print(&run.text),
                ResetColor
            )?;
        } else {
            if run.bold {
                queue!(out, SetAttribute(Attribute::Bold))?;
            }
            if let Some(c) = run.color {
                queue!(out, SetForegroundColor(c))?;
            }
            queue!(out, Print(&run.text), ResetColor)?;
            if run.bold {
                queue!(out, SetAttribute(Attribute::Reset))?;
            }
        }
    }
    Ok(())
}

/// Байтовый диапазон выделения внутри видимого куска строки `line`
/// (срез [left, left+cols)). None — строка не затронута выделением.
fn selection_slice(
    sel: Option<((usize, usize), (usize, usize))>,
    row: usize,
    left: usize,
    cols: usize,
    line: &str,
) -> Option<(usize, usize)> {
    let ((r1, c1), (r2, c2)) = sel?;
    if row < r1 || row > r2 {
        return None;
    }
    let len = line.chars().count();
    let from = if row == r1 { c1.min(len) } else { 0 };
    let to = if row == r2 { c2.min(len) } else { len };
    // Пересечение с видимым срезом
    let a = from.max(left);
    let b = to.min(left + cols);
    if a >= b {
        return None;
    }
    let base = buffer::byte_index(line, left);
    Some((
        buffer::byte_index(line, a) - base,
        buffer::byte_index(line, b) - base,
    ))
}

/// Отрисовать строки с мягким переносом: каждая логическая строка рвётся
/// на display-строки по `width` символов; номер строки — только у первой
/// display-строки логической (у остальных нумерация пустая).
fn render_wrapped(
    out: &mut impl Write,
    app: &App,
    view_rows: usize,
    view_cols: usize,
    gutter: usize,
    sel_norm: Option<((usize, usize), (usize, usize))>,
) -> std::io::Result<()> {
    let width = view_cols.max(1);
    let query = app.last_find.as_deref().unwrap_or("");
    let mut y = 0u16;
    let mut logical = app.top;
    while (y as usize) < view_rows && logical < app.buffer.len() {
        let chars: Vec<char> = app.buffer.line(logical).chars().collect();
        // Выделение на этой логической строке (символьные координаты)
        let sel_chars = sel_norm.and_then(|((r1, c1), (r2, c2))| {
            if logical < r1 || logical > r2 {
                return None;
            }
            let from = if logical == r1 { c1.min(chars.len()) } else { 0 };
            let to = if logical == r2 { c2.min(chars.len()) } else { chars.len() };
            Some((from, to))
        });
        if chars.is_empty() {
            // Пустая логическая строка = одна пустая display-строка
            queue!(out, MoveTo(0, y), Clear(ClearType::CurrentLine))?;
            queue!(
                out,
                SetForegroundColor(Color::DarkGrey),
                Print(" ".repeat(gutter)),
                ResetColor
            )?;
            y += 1;
            logical += 1;
            continue;
        }
        let mut off = 0;
        let mut first = true;
        while off < chars.len() && (y as usize) < view_rows {
            let end = (off + width).min(chars.len());
            let part: String = chars[off..end].iter().collect();
            queue!(out, MoveTo(0, y), Clear(ClearType::CurrentLine))?;
            let num = if first {
                format!("{:>gutter$}", logical + 1, gutter = gutter)
            } else {
                " ".repeat(gutter)
            };
            queue!(
                out,
                SetForegroundColor(Color::DarkGrey),
                Print(num),
                ResetColor
            )?;
            // Выделение внутри этого куска (байтовые индексы в `part`)
            let sel = sel_chars.and_then(|(from, to)| {
                let a = from.max(off);
                let b = to.min(end);
                if a >= b {
                    return None;
                }
                let bo: usize = chars[off..a].iter().map(|c| c.len_utf8()).sum();
                let be: usize = chars[off..b].iter().map(|c| c.len_utf8()).sum();
                Some((bo, be))
            });
            print_styled(out, &part, query, app.lang, sel)?;
            y += 1;
            off = end;
            first = false;
        }
        logical += 1;
    }
    // Очистить остаток экрана, если строк меньше, чем вьюпорт
    while (y as usize) < view_rows {
        queue!(out, MoveTo(0, y), Clear(ClearType::CurrentLine))?;
        y += 1;
    }
    Ok(())
}

fn status_text(app: &App, w: u16) -> String {
    let width = w as usize;

    if let Some(prompt) = &app.prompt {
        return prompt_text(prompt, &app.prompt_input);
    }

    let name = app
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "[без имени]".to_string());
    let dirty = if app.dirty { "*" } else { "" };
    let left = format!(" {name}{dirty} ");
    let right = match &app.message {
        Some(m) => format!("{m} "),
        None if app.selection_norm().is_some() => {
            format!("выделено: {} симв ", app.selected_chars())
        }
        None => format!("стр {}, кол {} ", app.row + 1, app.col + 1),
    };
    // Подсказка про клавишу справки: видна и когда панель скрыта (как ^G в nano)
    let hint = if app.message.is_none() && !matches!(app.panel, Some(Panel::Help)) {
        help::first_key(&app.bindings)
            .map(|k| format!("{k}: справка"))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let ll = left.chars().count();
    let rl = right.chars().count();
    let hl = hint.chars().count();
    if ll + rl + 1 <= width {
        if hl > 0 && width >= ll + rl + hl + 1 {
            // Позиция и подсказка влезли: подсказка — в самом конце строки
            // (пробел между ними — хвостовой у `right` плюс этот литеральный)
            format!("{left}{}{right} {hint}", " ".repeat(width - ll - rl - hl - 1))
        } else {
            format!("{left}{}{right}", " ".repeat(width - ll - rl))
        }
    } else if app.message.is_some() {
        // Длинный путь не дал места сообщению: показываем только его —
        // «открыт: …» / «сохранено: …» и так содержат путь
        truncate(&right, width)
    } else {
        // Позиция не влезает рядом с путём — обрезаем путь, позицию держим
        let keep = width.saturating_sub(rl + 1);
        format!("{} {}", truncate(&left, keep), right.trim_end())
    }
}

fn prompt_text(prompt: &Prompt, input: &str) -> String {
    match prompt {
        Prompt::ConfirmQuit => "Несохранённые изменения!  y/Enter — сохранить и выйти,  n — выйти без сохранения,  Esc — отмена".to_string(),
        Prompt::OpenFile => format!("открыть файл: {input}"),
        Prompt::SaveAs => format!("сохранить как: {input}"),
        Prompt::Find => format!("поиск: {input}"),
        Prompt::AiAsk => format!("вопрос AI: {input}"),
        Prompt::Palette => format!("→ {input}"),
    }
}

/// Позиция курсора (x, y), если он видим.
fn cursor_pos(app: &App, w: u16, status_y: u16) -> Option<(u16, u16)> {
    // Панель открыта и ввод не запрашивается — курсора нет
    if app.panel.is_some() && app.prompt.is_none() {
        return None;
    }
    match &app.prompt {
        None => {
            if app.view_rows == 0 {
                return None;
            }
            if app.wrap {
                // Позиция в display-строках: логическая строка + смещение
                let width = app.view_cols.max(1);
                let off_row = app.col / width;
                let off_col = app.col % width;
                let top_disp = app.disp_of_row(app.top);
                let drow = app.disp_of_row(app.row).saturating_sub(top_disp) + off_row;
                if drow >= app.view_rows {
                    return None;
                }
                let x = app.content_x() + off_col;
                if x >= w as usize {
                    return None;
                }
                Some((x as u16, drow as u16))
            } else {
                if app.row < app.top || app.row >= app.top + app.view_rows {
                    return None;
                }
                let x = app.content_x() + app.col.saturating_sub(app.left);
                if x >= w as usize {
                    return None;
                }
                Some((x as u16, (app.row - app.top) as u16))
            }
        }
        Some(prompt) => {
            // В prompt-строке курсор — после вводимого текста (кроме подтверждения)
            if *prompt == Prompt::ConfirmQuit {
                return None;
            }
            let x = prompt_label_len(prompt) + app.prompt_input.chars().count();
            Some((x.min(w as usize - 1) as u16, status_y))
        }
    }
}

fn prompt_label_len(prompt: &Prompt) -> usize {
    match prompt {
        Prompt::OpenFile => "открыть файл: ".chars().count(),
        Prompt::SaveAs => "сохранить как: ".chars().count(),
        Prompt::Find => "поиск: ".chars().count(),
        Prompt::AiAsk => "вопрос AI: ".chars().count(),
        Prompt::Palette => "→ ".chars().count(),
        Prompt::ConfirmQuit => 0,
    }
}

fn truncate(s: &str, width: usize) -> String {
    s.chars().take(width).collect()
}

/// Кусок строки с единым стилем.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    pub text: String,
    /// Цвет переднего плана (None — цвет терминала по умолчанию)
    pub color: Option<Color>,
    /// Попадает ли кусок в совпадение поиска (жёлтый фон)
    pub is_match: bool,
    /// Полужирный (заголовки markdown)
    pub bold: bool,
    /// Попадает ли кусок в выделение (инверсия)
    pub selected: bool,
}

/// Разбить строку на стилизованные куски: подсветка синтаксиса (по языку),
/// подсветка совпадений поиска (жёлтый фон) и выделение (инверсия).
///
/// `sel` — байтовый диапазон выделения внутри `text` (уже пересечённый
/// с видимым куском строки). Выделение важнее совпадения поиска и цвета.
///
/// Семантика поиска та же, что у `Buffer::find`: точное вхождение,
/// регистрозависимо, без наложений. Границы байтов всегда совпадают с
/// границами символов — токенайзер размечает только ASCII-паттерны.
fn styled_runs(text: &str, query: &str, lang: Lang, sel: Option<(usize, usize)>) -> Vec<Run> {
    if text.is_empty() {
        return Vec::new();
    }
    let toks = tokenize(lang, text);
    let matches = match_ranges(text, query);
    let in_sel = |pos: usize| sel.is_some_and(|(s, e)| s <= pos && pos < e);
    let mut out: Vec<Run> = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let kind = kind_at(&toks, pos);
        let is_match = matches.iter().any(|(s, e)| *s <= pos && pos < *e);
        let is_sel = in_sel(pos);
        // Продлевать кусок, пока стиль не меняется
        let mut end = char_next(text, pos);
        while end < text.len() {
            let same_kind = kind_at(&toks, end) == kind;
            let same_match = matches.iter().any(|(s, e)| *s <= end && end < *e) == is_match;
            let same_sel = in_sel(end) == is_sel;
            if !same_kind || !same_match || !same_sel {
                break;
            }
            end = char_next(text, end);
        }
        out.push(Run {
            text: text[pos..end].to_string(),
            color: if is_match || is_sel { None } else { kind.and_then(kind_color) },
            is_match,
            bold: kind == Some(Kind::Heading),
            selected: is_sel,
        });
        pos = end;
    }
    out
}

/// Тип токена, содержащего байт `pos` (None — токена нет, обычный текст).
fn kind_at(toks: &[(Kind, usize, usize)], pos: usize) -> Option<Kind> {
    toks.iter()
        .find(|(_, s, e)| *s <= pos && pos < *e)
        .map(|(k, _, _)| *k)
}

/// Границы совпадений поиска (байтовые индексы): как `Buffer::find` —
/// точное вхождение, регистрозависимо, без наложений.
fn match_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
    }
    let mut start = 0;
    while let Some(rel) = text[start..].find(query) {
        let b0 = start + rel;
        let b1 = b0 + query.len();
        out.push((b0, b1));
        start = b1;
    }
    out
}

/// Байтовый индекс начала следующего символа после `i`.
fn char_next(s: &str, i: usize) -> usize {
    s[i..]
        .chars()
        .next()
        .map(|c| i + c.len_utf8())
        .unwrap_or(s.len())
}

/// Цвет переднего плана для токена синтаксиса (None — цвет по умолчанию).
fn kind_color(kind: Kind) -> Option<Color> {
    match kind {
        Kind::Plain => None,
        Kind::Comment => Some(Color::AnsiValue(244)), // серый
        Kind::String => Some(Color::AnsiValue(107)),  // зелёный
        Kind::Keyword => Some(Color::AnsiValue(176)), // пурпурный
        Kind::Number => Some(Color::AnsiValue(179)),  // песочный
        Kind::Heading => Some(Color::AnsiValue(213)), // розовый (плюс полужирный)
    }
}

// --- Всплывающие панели ---

/// Строка панели: (цвет, инверсия для выбранной записи, текст).
type PanelLine = (Option<Color>, bool, String);

/// Отрисовать всплывающую панель по центру рабочей области
/// (статус-строка снизу не затрагивается).
fn render_panel(
    out: &mut impl Write,
    w: u16,
    h: u16,
    app: &App,
) -> std::io::Result<()> {
    let (title, lines, footer) = match app.panel.as_ref() {
        Some(Panel::Git(g)) => {
            let mut lines: Vec<PanelLine> = Vec::new();
            if let Some(e) = &g.error {
                lines.push((Some(Color::Red), false, format!("ошибка: {e}")));
            } else {
                let mut head = format!("репозиторий: {}", g.repo.display());
                if let Some(b) = &g.branch {
                    head.push_str(&format!("   ветка: {b}"));
                }
                lines.push((Some(Color::DarkGrey), false, head));
                if let Some(c) = &g.head {
                    lines.push((Some(Color::DarkGrey), false, format!("коммит: {c}")));
                }
                if g.lines.is_empty() {
                    lines.push((Some(Color::Green), false, "чисто, изменений нет".to_string()));
                }
                for l in &g.lines {
                    let color = git_status_color(&l.status);
                    lines.push((color, false, format!(" {:<2} {}", l.status, l.path)));
                }
            }
            let title = match &g.branch {
                Some(b) => format!("git ({b})"),
                None => "git".to_string(),
            };
            (title, lines, "Esc — закрыть   r — обновить".to_string())
        }
        Some(Panel::Ai(a)) => {
            let inner = 68usize; // внутренняя ширина панели AI
            let mut lines: Vec<PanelLine> = Vec::new();
            if a.history.is_empty() {
                lines.push((
                    Some(Color::DarkGrey),
                    false,
                    "спросите что-нибудь — запрос уйдёт локальному llama.cpp".to_string(),
                ));
            }
            for (user, text) in &a.history {
                let prefix = if *user { "вы: " } else { "AI: " };
                let color = if *user { Some(Color::Cyan) } else { None };
                for part in wrap(&format!("{prefix}{text}"), inner) {
                    lines.push((color, false, part));
                }
            }
            if a.busy {
                lines.push((Some(Color::Yellow), false, "AI генерирует ответ…".to_string()));
            }
            (
                "AI (llama.cpp)".to_string(),
                lines,
                "Esc — закрыть".to_string(),
            )
        }
        Some(Panel::Palette(p)) => {
            let mut lines: Vec<PanelLine> = Vec::new();
            lines.push((
                Some(Color::DarkGrey),
                false,
                format!("найдено: {} из {}", p.hits.len(), p.all.len()),
            ));
            if p.hits.is_empty() {
                lines.push((Some(Color::DarkGrey), false, "ничего не найдено".to_string()));
            }
            let (start, shown) = crate::palette::window(p);
            for (i, &hit) in p.hits.iter().enumerate().skip(start).take(shown) {
                let m = &p.all[hit];
                let selected = i == p.selected;
                let prefix = if selected { "→ " } else { "  " };
                lines.push((None, selected, format!("{prefix}{}", m.label)));
            }
            (
                "командная палитра".to_string(),
                lines,
                "↑↓ — выбор   Enter — открыть/выполнить   Esc — закрыть".to_string(),
            )
        }
        Some(Panel::Help) => {
            let entries = help::entries(&app.bindings);
            let avail = (w as usize).saturating_sub(4).max(12);
            let footer = match help::first_key(&app.bindings) {
                Some(k) => format!("{k} / Esc — закрыть"),
                None => "Esc — закрыть".to_string(),
            };
            (
                "справка: сочетания клавиш".to_string(),
                help_rows(&entries, avail),
                footer,
            )
        }
        None => return Ok(()),
    };

    // Геометрия: по ширине — по содержимому, но не шире терминала
    let max_len = lines
        .iter()
        .map(|(_, _, s)| s.chars().count())
        .max()
        .unwrap_or(0)
        .max(title.chars().count() + 2);
    let avail = (w as usize).saturating_sub(4).max(12);
    let pw = (max_len + 4).min(avail).max(12);
    let inner = pw.saturating_sub(4);
    // Панель: рамка + контент + подсказка + рамка; не перекрывает статус-строку
    let ph = (lines.len() + 3).min((h as usize).saturating_sub(1)).max(3);
    let visible = ph.saturating_sub(3); // сколько строк контента влезает

    let x0 = ((w as usize).saturating_sub(pw) / 2) as u16;
    // Центрируем над статус-строкой
    let y0 = ((h as usize).saturating_sub(1).saturating_sub(ph) / 2) as u16;

    // Рамка
    queue!(out, SetForegroundColor(Color::DarkGrey))?;
    let title_part = truncate(&format!("─ {title} "), pw.saturating_sub(3));
    let fill = "─".repeat(pw.saturating_sub(2 + title_part.chars().count()));
    queue!(out, MoveTo(x0, y0), Print(format!("┌{title_part}{fill}┐")))?;

    // Контент
    for (i, (color, reverse, text)) in lines.iter().take(visible).enumerate() {
        let y = y0 + 1 + i as u16;
        let t = truncate(text, inner);
        let pad = " ".repeat(inner.saturating_sub(t.chars().count()));
        queue!(out, MoveTo(x0, y))?;
        match color {
            Some(c) => queue!(out, SetForegroundColor(*c))?,
            None => queue!(out, ResetColor)?,
        }
        if *reverse {
            queue!(out, SetAttribute(Attribute::Reverse))?;
        }
        queue!(out, Print(format!("│ {t}{pad} │")))?;
        queue!(out, ResetColor)?;
        if *reverse {
            queue!(out, SetAttribute(Attribute::Reset))?;
        }
    }

    // Подсказка внизу панели
    let y = y0 + 1 + visible as u16;
    let f = truncate(&footer, inner);
    let pad = " ".repeat(inner.saturating_sub(f.chars().count()));
    queue!(
        out,
        MoveTo(x0, y),
        SetForegroundColor(Color::DarkGrey),
        Print(format!("│ {f}{pad} │"))
    )?;

    // Нижняя рамка
    queue!(
        out,
        MoveTo(x0, y0 + ph as u16 - 1),
        SetForegroundColor(Color::DarkGrey),
        Print(format!("└{}┘", "─".repeat(pw.saturating_sub(2)))),
        ResetColor
    )?;

    Ok(())
}

/// Строки панели справки: записи «клавиши — действие» в две колонки.
/// Если по ширине не влезают — в одну.
fn help_rows(entries: &[(String, String)], avail: usize) -> Vec<PanelLine> {
    let texts: Vec<String> = entries
        .iter()
        .map(|(k, n)| format!("{k}  {n}"))
        .collect();
    let widest = texts.iter().map(|s| s.chars().count()).max().unwrap_or(0);
    if texts.len() > 1 && avail >= widest * 2 + 3 {
        // Две колонки: первая половина слева, вторая — справа
        let half = (texts.len() + 1) / 2;
        let (left, right) = texts.split_at(half);
        let lw = left.iter().map(|s| s.chars().count()).max().unwrap_or(0);
        (0..half)
            .map(|i| {
                let l = &left[i];
                let r = right.get(i).map(String::as_str).unwrap_or("");
                (None, false, format!("{l:<lw$}   {r}", lw = lw))
            })
            .collect()
    } else {
        texts.into_iter().map(|t| (None, false, t)).collect()
    }
}

/// Цвет статуса файла из `git status --porcelain`.
fn git_status_color(status: &str) -> Option<Color> {
    if status.contains('?') {
        Some(Color::Magenta) // untracked
    } else if status.contains('D') || status.contains('U') {
        Some(Color::Red)
    } else if status.contains('A') {
        Some(Color::Green)
    } else if status.contains('M') {
        Some(Color::Yellow)
    } else if status.contains('R') || status.contains('C') {
        Some(Color::Cyan)
    } else {
        None
    }
}

/// Разбить текст на строки не длиннее `width` символов (по словам,
/// слишком длинные слова — разрываются принудительно).
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if cur.is_empty() {
            cur.push_str(word);
        } else if cur.chars().count() + 1 + word.chars().count() <= width {
            cur.push(' ');
            cur.push_str(word);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
        }
        // Слово длиннее строки — режем по границам символов
        while cur.chars().count() > width {
            let cut = cur
                .char_indices()
                .nth(width)
                .map(|(b, _)| b)
                .unwrap_or(cur.len());
            lines.push(cur[..cut].to_string());
            cur = cur[cut..].to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::{styled_runs, Run};
    use crate::highlight::Lang;
    use crossterm::style::Color;

    fn texts(runs: &[Run]) -> Vec<(&str, bool)> {
        runs.iter().map(|r| (r.text.as_str(), r.is_match)).collect()
    }

    #[test]
    fn runs_plain_text() {
        assert_eq!(
            styled_runs("abc", "", Lang::Plain, None),
            vec![Run { text: "abc".into(), color: None, is_match: false, bold: false, selected: false }]
        );
    }

    #[test]
    fn runs_search_matches_like_find() {
        // Как Buffer::find: регистрозависимо, без наложений
        let runs = styled_runs("Foo foo", "foo", Lang::Plain, None);
        assert_eq!(texts(&runs), vec![("Foo ", false), ("foo", true)]);
        let runs = styled_runs("foobarfoo", "foo", Lang::Plain, None);
        assert_eq!(texts(&runs), vec![("foo", true), ("bar", false), ("foo", true)]);
    }

    #[test]
    fn runs_syntax_colors() {
        let runs = styled_runs("let x = 42;", "", Lang::Rust, None);
        let styled: Vec<(&str, Option<Color>)> =
            runs.iter().map(|r| (r.text.as_str(), r.color)).collect();
        assert_eq!(
            styled,
            vec![
                ("let", Some(Color::AnsiValue(176))),
                (" x = ", None),
                ("42", Some(Color::AnsiValue(179))),
                (";", None),
            ]
        );
    }

    #[test]
    fn runs_match_wins_over_color() {
        // Совпадение поиска внутри строкового литерала: жёлтый фон, цвет снят
        let runs = styled_runs(r#"let s = "foo";"#, "foo", Lang::Rust, None);
        let matched: Vec<&Run> = runs.iter().filter(|r| r.is_match).collect();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].text, "foo");
        assert_eq!(matched[0].color, None);
    }

    #[test]
    fn runs_markdown_heading_is_bold() {
        let runs = styled_runs("# Заголовок", "", Lang::Markdown, None);
        assert_eq!(runs.len(), 1);
        assert!(runs[0].bold);
        assert!(!runs[0].is_match);
        // «#хэштег» — не заголовок
        let runs = styled_runs("#hashtag", "", Lang::Markdown, None);
        assert!(runs.iter().all(|r| !r.bold));
    }

    #[test]
    fn runs_empty_text() {
        assert!(styled_runs("", "a", Lang::Rust, None).is_empty());
    }

    #[test]
    fn runs_multibyte_boundaries() {
        // Кириллица: куски режутся только по границам символов
        let runs = styled_runs("привет мир", "", Lang::Plain, None);
        assert_eq!(texts(&runs), vec![("привет мир", false)]);
        let runs = styled_runs("let х = 42;", "", Lang::Rust, None);
        assert!(runs.iter().all(|r| !r.text.is_empty()));
    }

    #[test]
    fn runs_selection_flag() {
        // Выделенный кусок помечен selected и теряет цвет синтаксиса
        let runs = styled_runs("abcdef", "", Lang::Plain, Some((2, 4)));
        let flags: Vec<(&str, bool)> =
            runs.iter().map(|r| (r.text.as_str(), r.selected)).collect();
        assert_eq!(flags, vec![("ab", false), ("cd", true), ("ef", false)]);
        // Выделение важнее совпадения поиска: и selected, и is_match у куска
        let runs = styled_runs("foobar", "foo", Lang::Plain, Some((0, 3)));
        let both: Vec<(&str, bool, bool)> = runs
            .iter()
            .map(|r| (r.text.as_str(), r.selected, r.is_match))
            .collect();
        assert_eq!(both, vec![("foo", true, true), ("bar", false, false)]);
        // Пустой диапазон — ничего не выделено
        let runs = styled_runs("abc", "", Lang::Plain, Some((2, 2)));
        assert!(runs.iter().all(|r| !r.selected));
    }
}