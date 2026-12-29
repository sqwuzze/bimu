//! Командная палитра (Ctrl+P): fuzzy-поиск по файлам проекта и командам.
//!
//! Список строится при открытии: файлы (git ls-files или обход каталога)
//! плюс все действия с текущими привязками (включая кастомные из Lua-конфига).
//! Фильтр пересчитывается на каждый ввод; выбор — стрелками или Ctrl+P/Ctrl+N.

use crossterm::event::{KeyCode, KeyModifiers};

use crate::app::{App, PaletteMatch, PalettePanel, PaletteTarget, Panel, Prompt};
use crate::git;
use crate::keymap;

/// Сколько записей палитры показывать одновременно.
const VISIBLE: usize = 12;

/// Открыть/закрыть палитру (Ctrl+P).
pub fn toggle(app: &mut App) {
    if let Some(Panel::Palette(_)) = app.panel {
        app.panel = None;
        app.prompt = None;
        app.prompt_input.clear();
        return;
    }

    // Корень проекта: базовый каталог (каталог-аргумент bimu,
    // родитель открытого файла или текущий каталог)
    let root = app.base_dir.clone();

    // Файлы — первыми (привычно по Ctrl+P), затем команды
    let mut all: Vec<PaletteMatch> = Vec::new();
    for file in git::list_files(&root) {
        let label = file
            .strip_prefix(&root)
            .unwrap_or(&file)
            .to_string_lossy()
            .to_string();
        all.push(PaletteMatch {
            hay: label.to_lowercase(),
            label,
            target: PaletteTarget::File(file),
        });
    }
    for action in keymap::PALETTE_ACTIONS {
        let keys = keymap::keys_for(&app.bindings, *action);
        let name = action.name();
        let label = format!("{name} — {keys}");
        all.push(PaletteMatch {
            hay: format!("{name} {keys}").to_lowercase(),
            label,
            target: PaletteTarget::Action(*action),
        });
    }

    app.panel = Some(Panel::Palette(PalettePanel {
        hits: (0..all.len()).collect(),
        selected: 0,
        all,
    }));
    app.prompt = Some(Prompt::Palette);
    app.prompt_input.clear();
}

/// Пересчитать фильтр по текущему `prompt_input`.
pub fn filter(app: &mut App) {
    let query = app.prompt_input.trim().to_lowercase();
    let Some(Panel::Palette(panel)) = app.panel.as_mut() else {
        return;
    };
    let mut scored: Vec<(i64, usize)> = Vec::new();
    if query.is_empty() {
        // Пустой запрос — исходный порядок (файлы, потом команды)
        scored.extend((0..panel.all.len()).map(|i| (0, i)));
    } else {
        for (i, m) in panel.all.iter().enumerate() {
            if let Some(score) = fuzzy_score(&query, &m.hay) {
                scored.push((score, i));
            }
        }
    }
    // По убыванию очков; при равенстве — исходный порядок
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    panel.hits = scored.into_iter().map(|(_, i)| i).collect();
    panel.selected = 0;
}

/// Сдвинуть выбор на `delta` записей (заворачивает по кругу).
pub fn move_selection(app: &mut App, delta: isize) {
    let Some(Panel::Palette(panel)) = app.panel.as_mut() else {
        return;
    };
    if panel.hits.is_empty() {
        return;
    }
    let n = panel.hits.len() as isize;
    panel.selected = (panel.selected as isize + delta).rem_euclid(n) as usize;
}

/// Выполнить выбранную запись. Вернуть `true`, если приложение должно выйти.
pub fn execute(app: &mut App) -> bool {
    let Some(Panel::Palette(panel)) = app.panel.as_mut() else {
        return false;
    };
    let Some(&hit) = panel.hits.get(panel.selected) else {
        return false;
    };
    let target = panel.all[hit].target.clone();
    // Панель и prompt закрыты — дальше работаем с «чистым» приложением
    app.panel = None;
    app.prompt = None;
    app.prompt_input.clear();

    match target {
        PaletteTarget::File(path) => {
            app.open_file(path);
            false
        }
        PaletteTarget::Action(action) => crate::input::dispatch(app, action),
    }
}

/// Окошко строк для отрисовки: (первый видимый индекс, сколько показать).
pub fn window(panel: &PalettePanel) -> (usize, usize) {
    let shown = VISIBLE.min(panel.hits.len());
    if shown == 0 {
        return (0, 0);
    }
    // Держим выбранную запись ближе к центру окна
    let mut start = panel.selected.saturating_sub(shown / 2);
    if start + shown > panel.hits.len() {
        start = panel.hits.len() - shown;
    }
    (start, shown)
}

/// Fuzzy-оценка: чем ближе подпоследовательность к началу и к границам слов,
/// тем выше. `None`, если все символы запроса не вошли по порядку.
fn fuzzy_score(query: &str, hay: &str) -> Option<i64> {
    let q: Vec<char> = query.chars().collect();
    if q.is_empty() {
        return Some(0);
    }
    let h: Vec<char> = hay.chars().collect();
    let mut qi = 0;
    let mut score: i64 = 0;
    let mut last: Option<usize> = None;
    let mut streak: i64 = 0;

    for (hi, &hc) in h.iter().enumerate() {
        if qi >= q.len() {
            break;
        }
        if hc != q[qi] {
            continue;
        }
        let mut add: i64 = 1;
        // Начало слова (или начало строки) — сильный бонус
        let prev_is_border = hi == 0 || !h[hi - 1].is_alphanumeric();
        if prev_is_border {
            add += 8;
        }
        // Непрерывное совпадение — растущий бонус
        if let Some(l) = last {
            if hi == l + 1 {
                streak += 1;
                add += 4 + streak * 2;
            } else {
                streak = 0;
            }
        }
        if hi == 0 {
            add += 4;
        }
        score += add;
        last = Some(hi);
        qi += 1;
    }
    if qi < q.len() {
        return None;
    }
    // Штраф за «растянутые» совпадения: длинные пути проигрывают коротким
    score -= (h.len() as i64) / 16;
    Some(score)
}

/// Обработка клавиши при открытой палитре (вызывается из input.rs).
/// Возвращает `true`, если приложение должно завершиться.
pub fn handle_key(app: &mut App, key: crossterm::event::KeyEvent) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        // Навигация: стрелки или Ctrl+P / Ctrl+N (как в emacs/VSCode)
        KeyCode::Up | KeyCode::Char('p') if ctrl => move_selection(app, -1),
        KeyCode::Down | KeyCode::Char('n') if ctrl => move_selection(app, 1),
        KeyCode::Up => move_selection(app, -1),
        KeyCode::Down => move_selection(app, 1),
        KeyCode::Enter => return execute(app),
        KeyCode::Backspace => {
            app.prompt_input.pop();
            filter(app);
        }
        KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
            app.prompt_input.push(c);
            filter(app);
        }
        _ => {}
    }
    false
}