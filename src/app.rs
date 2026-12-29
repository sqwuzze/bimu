//! Состояние приложения: буфер, курсор, вьюпорт, prompts, буфер обмена,
//! привязки клавиш, панели (git, AI).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

use crate::ai::AiConfig;
use crate::buffer::Buffer;
use crate::highlight::{self, Lang};
use crate::keymap::{Action, KeyDef};
use crate::undo::{Snapshot, UndoHistory};

/// Активный prompt (ввод с клавиатуры в статус-строке).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    /// Подтверждение выхода при несохранённых изменениях
    ConfirmQuit,
    /// Открытие файла (ввод пути)
    OpenFile,
    /// Сохранение под новым именем
    SaveAs,
    /// Поиск
    Find,
    /// Вопрос к AI (ввод в статус-строке при открытой AI-панели)
    AiAsk,
    /// Командная палитра (fuzzy-ввод запроса, список — в панели)
    Palette,
}

/// Строка `git status --porcelain`: двухсимвольный статус и путь.
#[derive(Debug, Clone)]
pub struct GitLine {
    pub status: String,
    pub path: String,
}

/// Состояние git-панели.
#[derive(Debug, Clone)]
pub struct GitPanel {
    pub repo: PathBuf,
    pub branch: Option<String>,
    /// Короткий хеш и тема последнего коммита
    pub head: Option<String>,
    pub lines: Vec<GitLine>,
    pub error: Option<String>,
}

/// Роль сообщения в истории AI-диалога: true — пользователь.
pub type AiMessage = (bool, String);

/// Состояние AI-панели (чат с локальным llama.cpp).
#[derive(Debug, Clone, Default)]
pub struct AiPanel {
    pub history: Vec<AiMessage>,
    /// Идёт запрос к серверу (кнопки ввода выключены)
    pub busy: bool,
}

/// Открытая всплывающая панель.
#[derive(Debug, Clone)]
pub enum Panel {
    Git(GitPanel),
    Ai(AiPanel),
    Palette(PalettePanel),
    /// Панель справки: все сочетания клавиш (F1)
    Help,
}

/// Что делает запись палитры: команда или файл.
#[derive(Debug, Clone)]
pub enum PaletteTarget {
    Action(Action),
    File(PathBuf),
}

/// Запись командной палитры.
#[derive(Debug, Clone)]
pub struct PaletteMatch {
    /// Отображаемый текст («сохранить файл — Ctrl+S», «src/main.rs»)
    pub label: String,
    /// Строка, по которой ищем (нижний регистр)
    pub hay: String,
    pub target: PaletteTarget,
}

/// Состояние командной палитры (Ctrl+P).
#[derive(Debug, Clone, Default)]
pub struct PalettePanel {
    /// Все записи (файлы + команды), порядок стабилен
    pub all: Vec<PaletteMatch>,
    /// Индексы в `all`, отфильтрованные и отсортированные по релевантности
    pub hits: Vec<usize>,
    /// Выбранная запись (индекс в `hits`)
    pub selected: usize,
}

pub struct App {
    pub buffer: Buffer,
    pub row: usize,
    pub col: usize,
    /// Первая видимая строка / столбец (вьюпорт)
    pub top: usize,
    pub left: usize,
    /// Размер вьюпорта (обновляется в `adjust_view`)
    pub view_rows: usize,
    pub view_cols: usize,
    pub path: Option<PathBuf>,
    /// Базовый каталог поиска файлов (командная палитра, git-панель):
    /// каталог-аргумент bimu, родитель открытого файла или текущий каталог
    pub base_dir: PathBuf,
    /// Язык подсветки синтаксиса (определяется по расширению файла)
    pub lang: Lang,
    /// Мягкий перенос строк (F2): длинные строки рвутся на display-строки
    pub wrap: bool,
    pub dirty: bool,
    pub message: Option<String>,
    pub prompt: Option<Prompt>,
    pub prompt_input: String,
    /// Вырезанный фрагмент (строки с завершающим \n)
    pub clipboard: Option<String>,
    pub last_find: Option<String>,
    /// Выйти после следующего успешного сохранения (выход из подтверждения)
    pub quit_pending: bool,
    /// Привязки клавиш (по умолчанию + правки Lua-конфига)
    pub bindings: HashMap<KeyDef, Action>,
    /// Открытая панель (если есть — клавиши уходят ей)
    pub panel: Option<Panel>,
    /// Настройки AI (llama.cpp), правятся Lua-конфигом
    pub ai: AiConfig,
    /// Приёмщик ответа AI-потока (опрашивается в цикле событий)
    pub ai_rx: Option<mpsc::Receiver<Result<String, String>>>,
    /// История отмены/повтора изменений
    pub undo: UndoHistory,
    /// Выделение: якорь (row, col); конец выделения — курсор.
    /// None — выделения нет.
    pub selection: Option<(usize, usize)>,
    /// Свободная прокрутка колесом мыши: вьюпорт не подтягивается к курсору,
    /// пока пользователь не сдвинет курсор с клавиатуры
    pub free_scroll: bool,
    /// Текст, ожидающий отправки в буфер обмена (OSC 52; отправляет цикл событий)
    pub copy_pending: Option<String>,
}

impl App {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            buffer: Buffer::new(),
            row: 0,
            col: 0,
            top: 0,
            left: 0,
            view_rows: 0,
            view_cols: 0,
            lang: highlight::detect(path.as_deref()),
            wrap: false,
            path,
            base_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            dirty: false,
            message: None,
            prompt: None,
            prompt_input: String::new(),
            clipboard: None,
            last_find: None,
            quit_pending: false,
            bindings: crate::keymap::default_bindings(),
            panel: None,
            ai: AiConfig::default(),
            ai_rx: None,
            undo: UndoHistory::new(),
            selection: None,
            free_scroll: false,
            copy_pending: None,
        }
    }

    /// Забрать результат AI-потока, если он готов. Вызывается каждый цикл.
    pub fn poll_ai(&mut self) {
        let Some(rx) = self.ai_rx.take() else { return };
        match rx.try_recv() {
            Ok(result) => self.finish_ai(result),
            // Ответ ещё не готов — приёмник остаётся
            Err(mpsc::TryRecvError::Empty) => self.ai_rx = Some(rx),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.finish_ai(Err("потеряна связь с AI-потоком".into()));
            }
        }
    }

    /// Применить ответ AI (или ошибку) к открытой AI-панели.
    fn finish_ai(&mut self, result: Result<String, String>) {
        let Some(Panel::Ai(panel)) = self.panel.as_mut() else {
            return; // панель уже закрыта — ответ не нужен
        };
        panel.busy = false;
        match result {
            Ok(text) => panel.history.push((false, text)),
            Err(e) => {
                panel.history.push((false, format!("ошибка: {e}")));
                self.message = Some(format!("AI: {e}"));
            }
        }
        // После ответа сразу открываем ввод следующего вопроса
        self.prompt = Some(Prompt::AiAsk);
        self.prompt_input.clear();
    }

    /// Ширина колонки с номерами строк.
    pub fn gutter_width(&self) -> usize {
        self.buffer.len().to_string().len().max(2)
    }

    /// X-координата начала текста (после нумерации строк).
    pub fn content_x(&self) -> usize {
        self.gutter_width() + 1
    }

    /// Размер рабочей области: (строк, столбцов).
    pub fn view_size(&self, w: u16, h: u16) -> (usize, usize) {
        let rows = h.saturating_sub(1) as usize; // минус статус-строка
        let cols = (w as usize).saturating_sub(self.content_x());
        (rows, cols.max(1))
    }

    /// Подстроить вьюпорт так, чтобы курсор был виден. Вызывается каждый цикл.
    pub fn adjust_view(&mut self, w: u16, h: u16) {
        let (rows, cols) = self.view_size(w, h);
        self.view_rows = rows;
        self.view_cols = cols;
        if rows == 0 {
            self.top = 0;
            self.left = 0;
            return;
        }
        if self.free_scroll {
            // Пользователь прокрутил колесом: вьюпорт стоит на месте,
            // только удерживаем его в границах буфера
            if self.top >= self.buffer.len() {
                self.top = self.buffer.len() - 1;
            }
            return;
        }
        if self.wrap {
            // С переносом горизонтального скролла нет; вьюпорт считается
            // в display-строках, top — первая логическая строка вьюпорта
            self.left = 0;
            let cur = self.disp_of_cursor();
            let mut top_disp = self.disp_of_row(self.top);
            if cur < top_disp {
                self.top = self.row;
            } else {
                // Двигаем top вниз, пока display-строка курсора ниже вьюпорта
                while self.top < self.row && cur >= top_disp + rows {
                    self.top += 1;
                    top_disp = self.disp_of_row(self.top);
                }
            }
        } else {
            if self.row < self.top {
                self.top = self.row;
            }
            if self.row >= self.top + rows {
                self.top = self.row + 1 - rows;
            }
            if self.col < self.left {
                self.left = self.col;
            }
            if self.col >= self.left + cols {
                self.left = self.col + 1 - cols;
            }
        }
        if self.top >= self.buffer.len() {
            self.top = self.buffer.len() - 1;
        }
    }

    // --- Навигация ---
    //
    // Любое движение курсора снимает свободную прокрутку (вьюпорт снова
    // подтягивается к курсору). Выделение сбрасывает диспетчер клавиш:
    // обычные стрелки его снимают, Shift+стрелки — расширяют.

    pub fn move_left(&mut self) {
        self.free_scroll = false;
        if self.col > 0 {
            self.col -= 1;
        } else if self.row > 0 {
            self.row -= 1;
            self.col = self.buffer.line_len(self.row);
        }
    }

    pub fn move_right(&mut self) {
        self.free_scroll = false;
        if self.col < self.buffer.line_len(self.row) {
            self.col += 1;
        } else if self.row + 1 < self.buffer.len() {
            self.row += 1;
            self.col = 0;
        }
    }

    pub fn move_up(&mut self) {
        self.free_scroll = false;
        if self.wrap {
            // Вверх по display-строкам: сначала внутри логической строки,
            // потом — на последнюю display-строку предыдущей
            let width = self.view_cols.max(1);
            let len = self.buffer.line_len(self.row);
            let off = self.col / width;
            let dc = self.col % width;
            if off > 0 {
                self.col = ((off - 1) * width + dc).min(len);
            } else if self.row > 0 {
                self.row -= 1;
                let len = self.buffer.line_len(self.row);
                if len == 0 {
                    self.col = 0;
                } else {
                    let start = (len - 1) / width * width;
                    self.col = (start + dc).min(len);
                }
            }
            return;
        }
        if self.row > 0 {
            self.row -= 1;
            self.col = self.col.min(self.buffer.line_len(self.row));
        }
    }

    pub fn move_down(&mut self) {
        self.free_scroll = false;
        if self.wrap {
            // Вниз по display-строкам: сначала внутри логической строки,
            // потом — на первую display-строку следующей
            let width = self.view_cols.max(1);
            let off = self.col / width;
            let dc = self.col % width;
            if off + 1 < self.line_display_rows(self.row) {
                self.col = ((off + 1) * width + dc).min(self.buffer.line_len(self.row));
            } else if self.row + 1 < self.buffer.len() {
                self.row += 1;
                self.col = dc.min(self.buffer.line_len(self.row));
            } else {
                self.col = self.buffer.line_len(self.row);
            }
            return;
        }
        if self.row + 1 < self.buffer.len() {
            self.row += 1;
            self.col = self.col.min(self.buffer.line_len(self.row));
        }
    }

    pub fn move_home(&mut self) {
        self.free_scroll = false;
        self.col = 0;
    }

    pub fn move_end(&mut self) {
        self.free_scroll = false;
        self.col = self.buffer.line_len(self.row);
    }

    pub fn goto_top(&mut self) {
        self.free_scroll = false;
        self.row = 0;
        self.col = 0;
    }

    pub fn goto_bottom(&mut self) {
        self.free_scroll = false;
        self.row = self.buffer.len() - 1;
        self.col = self.buffer.line_len(self.row);
    }

    pub fn page_up(&mut self) {
        self.free_scroll = false;
        let step = self.view_rows.saturating_sub(1).max(1);
        if self.wrap {
            let dc = self.col % self.view_cols.max(1);
            let target = self.disp_of_cursor().saturating_sub(step);
            let (r, c) = self.locate_disp(target);
            self.row = r;
            self.col = (c + dc).min(self.buffer.line_len(r));
            return;
        }
        self.row = self.row.saturating_sub(step);
        self.col = self.col.min(self.buffer.line_len(self.row));
    }

    pub fn page_down(&mut self) {
        self.free_scroll = false;
        let step = self.view_rows.saturating_sub(1).max(1);
        if self.wrap {
            let dc = self.col % self.view_cols.max(1);
            let total = self.total_display_rows();
            let target = (self.disp_of_cursor() + step).min(total);
            let (r, c) = self.locate_disp(target);
            self.row = r;
            self.col = (c + dc).min(self.buffer.line_len(r));
            return;
        }
        self.row = (self.row + step).min(self.buffer.len() - 1);
        self.col = self.col.min(self.buffer.line_len(self.row));
    }

    // --- Мягкий перенос (display-строки) ---

    /// Сколько display-строк занимает логическая строка `row` при текущей ширине.
    pub fn line_display_rows(&self, row: usize) -> usize {
        let width = self.view_cols.max(1);
        let len = self.buffer.line_len(row);
        if len == 0 {
            1
        } else {
            len.div_ceil(width)
        }
    }

    /// Абсолютная display-строка первой display-строки логической `row`.
    pub fn disp_of_row(&self, row: usize) -> usize {
        if !self.wrap {
            return row;
        }
        (0..row).map(|r| self.line_display_rows(r)).sum()
    }

    /// Абсолютная display-строка курсора.
    pub fn disp_of_cursor(&self) -> usize {
        if !self.wrap {
            return self.row;
        }
        self.disp_of_row(self.row) + self.col / self.view_cols.max(1)
    }

    /// Сколько display-строк во всём буфере.
    pub fn total_display_rows(&self) -> usize {
        self.disp_of_row(self.buffer.len())
    }

    /// (Логическая строка, столбец начала display-строки) по абсолютной
    /// display-строке.
    pub fn locate_disp(&self, drow: usize) -> (usize, usize) {
        let width = self.view_cols.max(1);
        let mut acc = 0;
        for r in 0..self.buffer.len() {
            let k = self.line_display_rows(r);
            if drow < acc + k {
                return (r, (drow - acc) * width);
            }
            acc += k;
        }
        let last = self.buffer.len() - 1;
        (last, self.buffer.line_len(last))
    }

    /// Переключить мягкий перенос строк (F2).
    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.left = 0;
        self.message = Some(if self.wrap {
            "перенос строк: включён".into()
        } else {
            "перенос строк: выключен".into()
        });
    }

    // --- Выделение и копирование ---
    //
    // Выделение = якорь (`selection`) + курсор; конец всегда курсор.
    // Полуоткрытый интервал: [начало, конец), конец не включается.
    // Shift+стрелки расширяют (якорь хранится), обычные — снимают
    // (диспетчер клавиш), Esc снимает, Ctrl+C копирует (OSC 52).

    /// Нормализованное выделение: (начало, конец) в (row, col), начало <= конец.
    /// None — выделения нет (якорь не задан или курсор на якоре).
    pub fn selection_norm(&self) -> Option<((usize, usize), (usize, usize))> {
        let (ar, ac) = self.selection?;
        let cur = (self.row, self.col);
        if (ar, ac) == cur {
            return None;
        }
        if (ar, ac) < cur {
            Some(((ar, ac), cur))
        } else {
            Some((cur, (ar, ac)))
        }
    }

    /// Снять выделение (Esc, начало новой команды).
    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// Поставить курсор, сбросив выделение и свободную прокрутку.
    pub fn set_cursor(&mut self, row: usize, col: usize) {
        self.row = row;
        self.col = col;
        self.selection = None;
        self.free_scroll = false;
    }

    /// Расширить выделение до (row, col): курсор — конец, якорь остаётся.
    /// Если курсор вернулся на якорь — выделение снято.
    pub fn extend_to(&mut self, row: usize, col: usize) {
        self.row = row;
        self.col = col;
        self.free_scroll = false;
        if self.selection == Some((row, col)) {
            self.selection = None;
        }
    }

    /// Начало расширения: если якоря ещё нет — курсор становится якорем.
    fn start_extend(&mut self) {
        if self.selection.is_none() {
            self.selection = Some((self.row, self.col));
        }
        self.free_scroll = false;
    }

    /// Конец расширения: курсор на якоре — выделение снято.
    fn finish_extend(&mut self) {
        if self.selection == Some((self.row, self.col)) {
            self.selection = None;
        }
    }

    pub fn extend_left(&mut self) {
        self.start_extend();
        self.move_left();
        self.finish_extend();
    }

    pub fn extend_right(&mut self) {
        self.start_extend();
        self.move_right();
        self.finish_extend();
    }

    pub fn extend_up(&mut self) {
        self.start_extend();
        self.move_up();
        self.finish_extend();
    }

    pub fn extend_down(&mut self) {
        self.start_extend();
        self.move_down();
        self.finish_extend();
    }

    pub fn extend_home(&mut self) {
        self.start_extend();
        self.move_home();
        self.finish_extend();
    }

    pub fn extend_end(&mut self) {
        self.start_extend();
        self.move_end();
        self.finish_extend();
    }

    /// Текст выделения: строки через \n, завершающего перевода нет.
    /// Совпадает с тем, что удалит `delete_selection` (и обратно).
    pub fn selected_text(&self) -> String {
        let Some(((r1, c1), (r2, c2))) = self.selection_norm() else {
            return String::new();
        };
        let mut out = String::new();
        for r in r1..=r2 {
            if r > r1 {
                out.push('\n');
            }
            let len = self.buffer.line_len(r);
            let from = if r == r1 { c1.min(len) } else { 0 };
            let to = if r == r2 { c2.min(len) } else { len };
            out.extend(self.buffer.line(r).chars().skip(from).take(to - from));
        }
        out
    }

    /// Число символов в выделении (переводы строк между строками — тоже).
    pub fn selected_chars(&self) -> usize {
        match self.selection_norm() {
            None => 0,
            Some(((r1, c1), (r2, c2))) => {
                let mut n = 0;
                for r in r1..=r2 {
                    let len = self.buffer.line_len(r);
                    let from = if r == r1 { c1.min(len) } else { 0 };
                    let to = if r == r2 { c2.min(len) } else { len };
                    n += to - from;
                }
                n + (r2 - r1)
            }
        }
    }

    /// Удалить выделение, если оно есть; курсор — в начало выделения.
    /// Возвращает true, если что-то удалено.
    pub fn delete_selection(&mut self) -> bool {
        if self.selection_norm().is_none() {
            return false;
        }
        self.checkpoint();
        self.drop_selection();
        self.dirty = true;
        true
    }

    /// Удалить выделенный текст без чекпоинта (для объединения с последующей
    /// правкой в один шаг отмены: вызывается сразу после `checkpoint`).
    fn drop_selection(&mut self) {
        if let Some(((r1, c1), (r2, c2))) = self.selection_norm() {
            self.buffer.delete_range(r1, c1, r2, c2);
            self.row = r1;
            self.col = c1;
        }
        self.selection = None;
    }

    /// Скопировать выделение в буфер обмена терминала: текст уходит в
    /// `copy_pending`, а OSC 52 отправит цикл событий (см. main.rs).
    pub fn copy_selection(&mut self) {
        let text = self.selected_text();
        if text.is_empty() {
            self.message = Some("нечего копировать".into());
            return;
        }
        let n = text.chars().count();
        self.copy_pending = Some(text);
        self.message = Some(format!("скопировано: {n} симв."));
    }

    /// Прокрутка вьюпорта на `delta` строк (колесо мыши). Свободная прокрутка:
    /// вьюпорт не подтягивается к курсору, пока тот не сдвинут с клавиатуры.
    pub fn scroll_view(&mut self, delta: isize) {
        self.free_scroll = true;
        if self.wrap {
            let drow = (self.disp_of_row(self.top) as isize + delta).max(0) as usize;
            self.top = self.locate_disp(drow).0;
        } else {
            let t = (self.top as isize + delta).clamp(0, self.buffer.len() as isize - 1);
            self.top = t as usize;
        }
    }

    /// (row, col) по экранным координатам (0-based) с учётом мягкого переноса
    /// и горизонтального скролла. None — клик вне рабочей области.
    pub fn pos_from_screen(&self, x: u16, y: u16) -> Option<(usize, usize)> {
        if self.view_rows == 0 || (y as usize) >= self.view_rows {
            return None;
        }
        let x = x as usize;
        let cx = self.content_x();
        if x < cx {
            return None; // клик по нумерации строк — игнорируем
        }
        let dx = x - cx;
        let (mut row, mut col) = if self.wrap {
            let (r, c) = self.locate_disp(self.disp_of_row(self.top) + y as usize);
            (r, c + dx)
        } else {
            (self.top + y as usize, self.left + dx)
        };
        row = row.min(self.buffer.len() - 1);
        col = col.min(self.buffer.line_len(row));
        Some((row, col))
    }

    // --- Редактирование ---
    //
    // Каждое изменение проходит через checkpoint(): перед правкой
    // запоминается снимок состояния (для отмены), после — история
    // чистится при open/new. Пустые действия (backspace в начале файла)
    // историю не засоряют.

    pub fn insert(&mut self, c: char) {
        self.checkpoint();
        self.drop_selection(); // ввод заменяет выделение
        self.buffer.insert_char(self.row, self.col, c);
        self.col += 1;
        self.dirty = true;
    }

    pub fn newline(&mut self) {
        self.checkpoint();
        self.drop_selection();
        self.buffer.split_line(self.row, self.col);
        self.row += 1;
        self.col = 0;
        self.dirty = true;
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return; // Backspace при выделении удаляет его
        }
        if self.row == 0 && self.col == 0 {
            return; // в самом начале файла удалять нечего
        }
        self.checkpoint();
        match self.buffer.backspace(self.row, self.col) {
            Some((r, c)) => {
                self.row = r;
                self.col = c;
            }
            None => {
                if self.col > 0 {
                    self.col -= 1;
                }
            }
        }
        self.dirty = true;
    }

    pub fn delete_forward(&mut self) {
        if self.delete_selection() {
            return;
        }
        let at_file_end =
            self.col >= self.buffer.line_len(self.row) && self.row + 1 >= self.buffer.len();
        if at_file_end {
            return; // в самом конце файла удалять нечего
        }
        self.checkpoint();
        self.buffer.delete_forward(self.row, self.col);
        self.dirty = true;
    }

    pub fn cut_word(&mut self) {
        if self.delete_selection() {
            return;
        }
        if !self.buffer.can_cut_word(self.row, self.col) {
            return; // перед курсором нет слова
        }
        self.checkpoint();
        let n = self.buffer.cut_word(self.row, self.col);
        if n > 0 {
            self.col = self.col.saturating_sub(n);
            self.dirty = true;
        }
    }

    /// Вырезать строку целиком (строка с \n уходит в буфер обмена).
    pub fn cut_line(&mut self) {
        self.checkpoint();
        self.selection = None; // выделение снято: вырезаем строку курсора
        let line = self.buffer.remove_line(self.row);
        self.clipboard = Some(format!("{line}\n"));
        if self.row >= self.buffer.len() {
            self.row = self.buffer.len() - 1;
        }
        self.col = self.col.min(self.buffer.line_len(self.row));
        self.dirty = true;
        self.message = Some("строка вырезана".into());
    }

    /// Вставить буфер обмена в позицию курсора (заменяет выделение).
    pub fn paste(&mut self) {
        if let Some(text) = self.clipboard.clone() {
            if text.is_empty() {
                return;
            }
            self.checkpoint();
            self.drop_selection();
            let (r, c) = self.buffer.insert_text(self.row, self.col, &text);
            self.row = r;
            self.col = c;
            self.dirty = true;
        }
    }

    // --- Отмена/повтор ---

    /// Снимок текущего состояния для истории.
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.buffer.text(),
            row: self.row,
            col: self.col,
            dirty: self.dirty,
        }
    }

    /// Запомнить состояние перед редактированием (очищает ветку повтора).
    fn checkpoint(&mut self) {
        let snap = self.snapshot();
        self.undo.checkpoint(snap);
    }

    /// Отменить последнее изменение (Ctrl+Z).
    pub fn undo(&mut self) {
        let Some(snap) = self.undo.pop_undo() else {
            self.message = Some("нечего отменять".into());
            return;
        };
        let current = self.snapshot();
        self.undo.push_redo(current);
        self.apply_snapshot(snap);
        self.message = Some("отменено".into());
    }

    /// Повторить отменённое изменение (Ctrl+Y).
    pub fn redo(&mut self) {
        let Some(snap) = self.undo.pop_redo() else {
            self.message = Some("нечего повторять".into());
            return;
        };
        let current = self.snapshot();
        self.undo.push_undo(current);
        self.apply_snapshot(snap);
        self.message = Some("повторено".into());
    }

    /// Восстановить буфер и курсор из снимка.
    fn apply_snapshot(&mut self, snap: Snapshot) {
        self.buffer.load(&snap.text);
        self.row = snap.row.min(self.buffer.len() - 1);
        self.col = snap.col.min(self.buffer.line_len(self.row));
        self.dirty = snap.dirty;
        // Выделение привязано к позициям старого текста — снимаем
        self.selection = None;
        self.free_scroll = false;
    }

    // --- Файлы ---

    pub fn save(&mut self) {
        match self.path.clone() {
            Some(path) => self.write_to(path),
            None => {
                self.prompt = Some(Prompt::SaveAs);
                self.prompt_input.clear();
            }
        }
    }

    pub fn write_to(&mut self, path: PathBuf) {
        match std::fs::write(&path, self.buffer.text()) {
            Ok(()) => {
                self.path = Some(path.clone());
                // «Сохранить как…» может сменить расширение — обновить язык
                self.lang = highlight::detect(Some(&path));
                self.dirty = false;
                self.message = Some(format!("сохранено: {}", path.display()));
            }
            Err(e) => self.message = Some(format!("ошибка сохранения: {e}")),
        }
    }

    pub fn open_file(&mut self, path: PathBuf) {
        match std::fs::read(&path) {
            Ok(bytes) => {
                let text = match String::from_utf8(bytes) {
                    Ok(t) => t,
                    Err(e) => {
                        let t = String::from_utf8_lossy(&e.into_bytes()).to_string();
                        self.message =
                            Some("внимание: файл не валидный UTF-8, загружен с заменой".into());
                        t
                    }
                };
                self.buffer.load(&text);
                self.path = Some(path.clone());
                self.lang = highlight::detect(Some(&path));
                self.dirty = false;
                self.undo.clear();
                self.reset_cursor();
                self.message = Some(format!("открыт: {}", path.display()));
            }
            Err(e) => self.message = Some(format!("ошибка открытия: {e}")),
        }
    }

    pub fn new_file(&mut self) {
        self.buffer = Buffer::new();
        self.path = None;
        self.lang = Lang::Plain;
        self.dirty = false;
        self.undo.clear();
        self.reset_cursor();
        self.message = Some("новый файл".into());
    }

    pub fn reset_cursor(&mut self) {
        self.row = 0;
        self.col = 0;
        self.top = 0;
        self.left = 0;
        self.selection = None;
        self.free_scroll = false;
    }

    // --- Поиск ---

    pub fn find_next(&mut self) {
        let query = match self.last_find.clone() {
            Some(q) if !q.is_empty() => q,
            _ => return,
        };
        match self.buffer.find(&query, self.row, self.col) {
            Some((row, col)) => {
                // Курсор — в конец совпадения, чтобы повторный поиск искал дальше
                self.row = row;
                self.col = (col + query.chars().count()).min(self.buffer.line_len(row));
                self.selection = None;
                self.message = Some(format!("найдено: {query}"));
            }
            None => self.message = Some(format!("не найдено: {query}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::App;

    fn app_with(text: &str, cols: usize) -> App {
        let mut app = App::new(None);
        app.buffer.load(text);
        app.view_cols = cols;
        app.view_rows = 10;
        app.wrap = true;
        app
    }

    #[test]
    fn display_rows_counts() {
        let app = app_with("abc\n\nhello world", 5);
        assert_eq!(app.line_display_rows(0), 1); // «abc» — 3 символа, ширина 5
        assert_eq!(app.line_display_rows(1), 1); // пустая строка = одна display-строка
        assert_eq!(app.line_display_rows(2), 3); // «hello world» — 11 символов
        assert_eq!(app.total_display_rows(), 5);
        assert_eq!(app.disp_of_row(2), 2); // 1 + 1
    }

    #[test]
    fn down_up_within_and_across_lines() {
        // «aaa» — одна display-строка: вниз сразу на следующую логическую
        let mut app = app_with("aaa\nbb", 3);
        app.move_down();
        assert_eq!((app.row, app.col), (1, 0));
        app.move_up();
        assert_eq!((app.row, app.col), (0, 0));

        // «aaaaaa» — две display-строки: вниз сначала внутри строки
        let mut app = app_with("aaaaaa\nbb", 3);
        app.move_down();
        assert_eq!((app.row, app.col), (0, 3));
        app.move_down();
        assert_eq!((app.row, app.col), (1, 0));
        app.move_down(); // конец файла — курсор в конец строки
        assert_eq!((app.row, app.col), (1, 2));
        // Вверх: display-колонка сохраняется (2 -> столбец 3+2=5)
        app.move_up();
        assert_eq!((app.row, app.col), (0, 5));
        app.move_up();
        assert_eq!((app.row, app.col), (0, 2));
    }

    #[test]
    fn down_preserves_display_column() {
        let mut app = app_with("aaaaaa\nbbbbbb", 3);
        app.col = 4; // display-строка 1, display-колонка 1
        app.move_down(); // строка 1: display-колонка 1 -> столбец 0+1
        assert_eq!((app.row, app.col), (1, 1));
        app.move_up();
        assert_eq!((app.row, app.col), (0, 4));
    }

    #[test]
    fn locate_disp_roundtrip() {
        let app = app_with("aaa\naaaaaa\nb", 3);
        // Display-строки: 0 — «aaa», 1-2 — «aaaaaa», 3 — «b»
        assert_eq!(app.locate_disp(0), (0, 0));
        assert_eq!(app.locate_disp(1), (1, 0));
        assert_eq!(app.locate_disp(2), (1, 3));
        assert_eq!(app.locate_disp(3), (2, 0));
        assert_eq!(app.locate_disp(99), (2, 1)); // за концом — последняя строка
    }

    #[test]
    fn page_down_wrap_reaches_end() {
        let mut app = app_with(&"a".repeat(100), 10); // 10 display-строк
        app.view_rows = 4; // шаг страницы = 3 display-строки
        app.page_down();
        assert_eq!((app.row, app.col), (0, 30));
        app.page_down();
        assert_eq!((app.row, app.col), (0, 60));
        app.page_down();
        assert_eq!((app.row, app.col), (0, 90));
        app.page_down(); // за концом — курсор в конец файла
        assert_eq!((app.row, app.col), (0, 100));
    }

    #[test]
    fn selection_norm_orders_anchor_and_cursor() {
        let mut app = app_with("aaa\nbbb\nccc", 10);
        app.wrap = false;
        app.selection = Some((2, 1)); // якорь
        app.row = 0;
        app.col = 3; // курсор выше якоря — порядок всё равно (начало, конец)
        assert_eq!(app.selection_norm(), Some(((0, 3), (2, 1))));
        app.row = 2;
        app.col = 1; // курсор на якоре — выделения нет
        assert_eq!(app.selection_norm(), None);
    }

    #[test]
    fn extend_to_collapses_at_anchor() {
        let mut app = app_with("aaa\nbbb", 10);
        app.wrap = false;
        app.set_cursor(0, 1);
        app.selection = Some((0, 1));
        app.extend_to(1, 2);
        assert_eq!(app.selection_norm(), Some(((0, 1), (1, 2))));
        app.extend_to(0, 1); // вернулись на якорь
        assert!(app.selection_norm().is_none());
    }

    #[test]
    fn selected_text_and_chars() {
        let mut app = app_with("aaa\nbbb\nccc", 10);
        app.wrap = false;
        app.selection = Some((0, 1));
        app.row = 2;
        app.col = 2;
        assert_eq!(app.selected_text(), "aa\nbbb\ncc");
        assert_eq!(app.selected_chars(), 9); // 2 + 1 + 3 + 1 + 2 символов
        // Одна строка
        app.selection = Some((1, 0));
        app.row = 1;
        app.col = 2;
        assert_eq!(app.selected_text(), "bb");
        assert_eq!(app.selected_chars(), 2);
    }

    #[test]
    fn delete_selection_merges_lines() {
        let mut app = app_with("aaa\nbbb\nccc", 10);
        app.wrap = false;
        app.selection = Some((0, 1));
        app.row = 1;
        app.col = 1;
        assert!(app.delete_selection());
        // Выделено «aa\nb»: остаются края «a» и «bb», склеенные в строку 0
        assert_eq!(app.buffer.text(), "abb\nccc");
        assert_eq!((app.row, app.col), (0, 1)); // курсор — в начало выделения
        assert!(!app.delete_selection()); // выделять больше нечего
    }

    #[test]
    fn insert_replaces_selection_in_one_undo_step() {
        let mut app = app_with("aaa\nbbb", 10);
        app.wrap = false;
        app.selection = Some((0, 0));
        app.row = 1;
        app.col = 3;
        app.insert('X');
        assert_eq!(app.buffer.text(), "X");
        assert_eq!((app.row, app.col), (0, 1));
        app.undo(); // «удаление выделения + ввод» — один шаг отмены
        assert_eq!(app.buffer.text(), "aaa\nbbb");
    }

    #[test]
    fn copy_selection_sets_pending() {
        let mut app = app_with("aaa\nbbb", 10);
        app.wrap = false;
        app.selection = Some((0, 0));
        app.row = 0;
        app.col = 3;
        app.copy_selection();
        assert_eq!(app.copy_pending.as_deref(), Some("aaa"));
        // Пустое выделение — копировать нечего
        app.copy_pending = None;
        app.row = 0;
        app.col = 0; // курсор на якоре
        app.copy_selection();
        assert!(app.copy_pending.is_none());
        assert_eq!(app.message.as_deref(), Some("нечего копировать"));
    }

    #[test]
    fn pos_from_screen_maps_clicks() {
        let mut app = app_with("aaa\nbbbbbb\ncc", 4);
        app.wrap = false;
        app.view_rows = 10;
        // Нумерация: 2 колонки, content_x = 3
        assert_eq!(app.pos_from_screen(3, 0), Some((0, 0)));
        assert_eq!(app.pos_from_screen(5, 0), Some((0, 2)));
        assert_eq!(app.pos_from_screen(4, 1), Some((1, 1)));
        assert_eq!(app.pos_from_screen(99, 1), Some((1, 6))); // за концом — урезали
        assert_eq!(app.pos_from_screen(1, 0), None); // нумерация строк
        assert_eq!(app.pos_from_screen(3, 99), None); // ниже вьюпорта
    }

    #[test]
    fn pos_from_screen_with_wrap() {
        let mut app = app_with("aaaaaaaaaa\nbb", 4); // строка 0 = 3 display-строки
        app.view_rows = 10;
        assert_eq!(app.pos_from_screen(3, 0), Some((0, 0)));
        assert_eq!(app.pos_from_screen(5, 0), Some((0, 2)));
        assert_eq!(app.pos_from_screen(3, 2), Some((0, 8)));
        assert_eq!(app.pos_from_screen(3, 3), Some((1, 0)));
    }

    #[test]
    fn free_scroll_keeps_viewport_until_cursor_moves() {
        let mut app = app_with(&"a\n".repeat(50), 10);
        app.wrap = false;
        app.row = 40;
        app.adjust_view(80, 24);
        assert!(app.top > 0); // вьюпорт подтянулся к курсору
        app.scroll_view(5);
        assert!(app.free_scroll);
        let top = app.top;
        app.adjust_view(80, 24);
        assert_eq!(app.top, top); // вьюпорт остался на месте
        app.scroll_view(-1000);
        assert_eq!(app.top, 0); // за начало не уходим
        app.move_down(); // движение курсора снимает свободную прокрутку
        assert!(!app.free_scroll);
    }
}