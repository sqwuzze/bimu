//! Картировка клавиш: действия и парсер нотации привязок.
//!
//! Нотация: "C-s" (Ctrl+S), "M-x" (Alt+X), "S-f" (Shift+F), "C-S-k",
//! "F1".."F12", "Enter", "Space", "Esc", "PageUp" и т.д.

use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyModifiers};

/// Действие редактора — то, что делает клавиша.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    // Редактирование
    Newline,
    Backspace,
    DeleteForward,
    InsertTab,
    CutWord,
    Undo,
    Redo,
    // Навигация
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    GoTop,
    GoBottom,
    // Выделение (Shift+стрелки и Shift+Home/End)
    ExtendLeft,
    ExtendRight,
    ExtendUp,
    ExtendDown,
    ExtendHome,
    ExtendEnd,
    // Файлы
    Save,
    Open,
    NewFile,
    Quit,
    // Поиск
    Find,
    // Командная палитра
    Palette,
    // Буфер обмена
    CutLine,
    Paste,
    Copy,
    // Панели
    GitPanel,
    AiPanel,
    // Справка
    Help,
    // Вид
    ToggleWrap,
    None,
}

impl Action {
    /// Разобрать имя действия из строки (для `bimu.map`).
    pub fn parse(name: &str) -> Result<Self, String> {
        Ok(match name {
            "newline" => Action::Newline,
            "backspace" => Action::Backspace,
            "delete" => Action::DeleteForward,
            "insert_tab" => Action::InsertTab,
            "cut_word" => Action::CutWord,
            "undo" => Action::Undo,
            "redo" => Action::Redo,
            "left" => Action::Left,
            "right" => Action::Right,
            "up" => Action::Up,
            "down" => Action::Down,
            "home" => Action::Home,
            "end" => Action::End,
            "page_up" => Action::PageUp,
            "page_down" => Action::PageDown,
            "go_top" => Action::GoTop,
            "go_bottom" => Action::GoBottom,
            "extend_left" => Action::ExtendLeft,
            "extend_right" => Action::ExtendRight,
            "extend_up" => Action::ExtendUp,
            "extend_down" => Action::ExtendDown,
            "extend_home" => Action::ExtendHome,
            "extend_end" => Action::ExtendEnd,
            "save" => Action::Save,
            "open" => Action::Open,
            "new" => Action::NewFile,
            "quit" => Action::Quit,
            "find" => Action::Find,
            "palette" => Action::Palette,
            "cut_line" => Action::CutLine,
            "paste" => Action::Paste,
            "copy" => Action::Copy,
            "git_panel" => Action::GitPanel,
            "ai_panel" => Action::AiPanel,
            "help" => Action::Help,
            "toggle_wrap" => Action::ToggleWrap,
            "none" => Action::None,
            other => return Err(format!("неизвестное действие: {other}")),
        })
    }

    /// Человекочитаемое имя действия (для командной палитры и справки).
    pub fn name(&self) -> &'static str {
        match self {
            Action::Newline => "разрыв строки",
            Action::Backspace => "стереть символ слева",
            Action::DeleteForward => "стереть символ справа",
            Action::InsertTab => "вставить таб",
            Action::CutWord => "вырезать слово",
            Action::Undo => "отменить изменение",
            Action::Redo => "повторить изменение",
            Action::Left => "влево",
            Action::Right => "вправо",
            Action::Up => "вверх",
            Action::Down => "вниз",
            Action::Home => "начало строки",
            Action::End => "конец строки",
            Action::PageUp => "страница вверх",
            Action::PageDown => "страница вниз",
            Action::GoTop => "начало файла",
            Action::GoBottom => "конец файла",
            Action::ExtendLeft => "выделение влево",
            Action::ExtendRight => "выделение вправо",
            Action::ExtendUp => "выделение вверх",
            Action::ExtendDown => "выделение вниз",
            Action::ExtendHome => "выделение до начала строки",
            Action::ExtendEnd => "выделение до конца строки",
            Action::Save => "сохранить файл",
            Action::Open => "открыть файл",
            Action::NewFile => "новый файл",
            Action::Quit => "выйти",
            Action::Find => "поиск",
            Action::Palette => "командная палитра",
            Action::CutLine => "вырезать строку",
            Action::Paste => "вставить",
            Action::Copy => "копировать выделение",
            Action::GitPanel => "панель git",
            Action::AiPanel => "панель AI",
            Action::Help => "справка по клавишам",
            Action::ToggleWrap => "перенос строк (вкл/выкл)",
            Action::None => "нет",
        }
    }
}

/// Все действия, которые показываются в палитре (без `None`).
pub const PALETTE_ACTIONS: &[Action] = &[
    Action::Save,
    Action::Open,
    Action::NewFile,
    Action::Quit,
    Action::Find,
    Action::Palette,
    Action::CutLine,
    Action::Paste,
    Action::CutWord,
    Action::Undo,
    Action::Redo,
    Action::GitPanel,
    Action::AiPanel,
    Action::Help,
    Action::ToggleWrap,
    Action::GoTop,
    Action::GoBottom,
    Action::ExtendLeft,
    Action::ExtendRight,
    Action::ExtendUp,
    Action::ExtendDown,
    Action::ExtendHome,
    Action::ExtendEnd,
    Action::Copy,
    Action::PageUp,
    Action::PageDown,
    Action::Up,
    Action::Down,
    Action::Left,
    Action::Right,
    Action::Home,
    Action::End,
    Action::Newline,
    Action::Backspace,
    Action::DeleteForward,
    Action::InsertTab,
];

/// Привязанная клавиша: нормализованный код + биты модификаторов.
pub type KeyDef = (KeyCode, u8);

fn bits(m: KeyModifiers) -> u8 {
    m.bits()
}

/// Нормализация для поиска: у символьных клавиш убираем SHIFT и приводим
/// регистр к нижнему (терминал присылает 'S'+SHIFT, а привязка может быть "s").
pub fn normalize_key(code: KeyCode, mods: KeyModifiers) -> KeyDef {
    match code {
        KeyCode::Char(c) => (
            KeyCode::Char(c.to_ascii_lowercase()),
            bits(mods) & !bits(KeyModifiers::SHIFT),
        ),
        _ => (code, bits(mods)),
    }
}

/// Разобрать нотацию клавиши: "C-s", "M-f", "C-S-k", "F5", "PageUp", "Space".
pub fn parse_key(notation: &str) -> Result<KeyDef, String> {
    let parts: Vec<&str> = notation
        .split(['-', '+'])
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(format!("пустая нотация клавиши: {notation:?}"));
    }
    let (mod_parts, key_part) = parts.split_at(parts.len() - 1);
    let mut mods: u8 = 0;
    for m in mod_parts {
        mods |= match m.to_ascii_lowercase().as_str() {
            "c" | "ctrl" | "control" => bits(KeyModifiers::CONTROL),
            "m" | "alt" | "meta" => bits(KeyModifiers::ALT),
            "s" | "shift" => bits(KeyModifiers::SHIFT),
            other => return Err(format!("неизвестный модификатор: {other}")),
        };
    }
    let key = key_part[0];
    let lower = key.to_ascii_lowercase();
    let code = if lower.len() >= 2
        && lower.starts_with('f')
        && lower[1..].chars().all(|c| c.is_ascii_digit())
    {
        match lower[1..].parse::<u8>() {
            Ok(n) if (1..=12).contains(&n) => KeyCode::F(n),
            _ => return Err(format!("неизвестная клавиша: {key}")),
        }
    } else {
        match lower.as_str() {
            "enter" | "return" | "cr" => KeyCode::Enter,
            "space" => KeyCode::Char(' '),
            "tab" => KeyCode::Tab,
            "esc" | "escape" => KeyCode::Esc,
            "bs" | "backspace" => KeyCode::Backspace,
            "del" | "delete" => KeyCode::Delete,
            "ins" | "insert" => KeyCode::Insert,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" | "pgup" => KeyCode::PageUp,
            "pagedown" | "pgdn" => KeyCode::PageDown,
            _ if lower.chars().count() == 1 => KeyCode::Char(lower.chars().next().unwrap()),
            _ => return Err(format!("неизвестная клавиша: {key}")),
        }
    };
    Ok(normalize_key(code, KeyModifiers::from_bits_truncate(mods)))
}

/// Привязки по умолчанию. Lua-конфиг может переопределить любую через `bimu.map`.
pub fn default_bindings() -> HashMap<KeyDef, Action> {
    let mut m = HashMap::new();
    let c = bits(KeyModifiers::CONTROL);

    // Редактирование
    m.insert((KeyCode::Enter, 0), Action::Newline);
    m.insert((KeyCode::Backspace, 0), Action::Backspace);
    m.insert((KeyCode::Delete, 0), Action::DeleteForward);
    m.insert((KeyCode::Tab, 0), Action::InsertTab);
    m.insert((KeyCode::Char('z'), c), Action::Undo);
    m.insert((KeyCode::Char('y'), c), Action::Redo);

    // Навигация
    m.insert((KeyCode::Left, 0), Action::Left);
    m.insert((KeyCode::Right, 0), Action::Right);
    m.insert((KeyCode::Up, 0), Action::Up);
    m.insert((KeyCode::Down, 0), Action::Down);
    m.insert((KeyCode::Home, 0), Action::Home);
    m.insert((KeyCode::End, 0), Action::End);
    m.insert((KeyCode::PageUp, 0), Action::PageUp);
    m.insert((KeyCode::PageDown, 0), Action::PageDown);
    m.insert((KeyCode::Home, c), Action::GoTop);
    m.insert((KeyCode::End, c), Action::GoBottom);

    // Выделение: Shift+стрелки и Shift+Home/End
    let s = bits(KeyModifiers::SHIFT);
    m.insert((KeyCode::Left, s), Action::ExtendLeft);
    m.insert((KeyCode::Right, s), Action::ExtendRight);
    m.insert((KeyCode::Up, s), Action::ExtendUp);
    m.insert((KeyCode::Down, s), Action::ExtendDown);
    m.insert((KeyCode::Home, s), Action::ExtendHome);
    m.insert((KeyCode::End, s), Action::ExtendEnd);

    // Файлы
    m.insert((KeyCode::Char('s'), c), Action::Save);
    m.insert((KeyCode::Char('o'), c), Action::Open);
    m.insert((KeyCode::Char('n'), c), Action::NewFile);
    m.insert((KeyCode::Char('q'), c), Action::Quit);
    m.insert((KeyCode::Char('x'), c), Action::Quit);
    // Ctrl+C: с выделением — копировать, без выделения — выйти (как раньше)
    m.insert((KeyCode::Char('c'), c), Action::Copy);

    // Поиск
    m.insert((KeyCode::Char('f'), c), Action::Find);

    // Буфер обмена
    m.insert((KeyCode::Char('k'), c), Action::CutLine);
    m.insert((KeyCode::Char('u'), c), Action::Paste);
    m.insert((KeyCode::Char('w'), c), Action::CutWord);

    // Панели
    m.insert((KeyCode::Char('g'), c), Action::GitPanel);
    m.insert((KeyCode::Char('a'), c), Action::AiPanel);

    // Справка
    m.insert((KeyCode::F(1), 0), Action::Help);

    // Вид
    m.insert((KeyCode::F(2), 0), Action::ToggleWrap);

    // Командная палитра
    m.insert((KeyCode::Char('p'), c), Action::Palette);

    m
}

/// Человекочитаемое представление клавиши: "Ctrl+Shift+K", "F5", "Enter".
pub fn format_key(code: KeyCode, mods: u8) -> String {
    let m = KeyModifiers::from_bits_truncate(mods);
    let mut s = String::new();
    if m.contains(KeyModifiers::CONTROL) {
        s.push_str("Ctrl+");
    }
    if m.contains(KeyModifiers::SHIFT) {
        s.push_str("Shift+");
    }
    if m.contains(KeyModifiers::ALT) {
        s.push_str("Alt+");
    }
    s.push_str(&match code {
        KeyCode::Char(c) => c.to_uppercase().to_string(),
        KeyCode::F(n) => format!("F{n}"),
        KeyCode::Enter => "Enter".into(),
        KeyCode::Tab => "Tab".into(),
        KeyCode::Backspace => "Backspace".into(),
        KeyCode::Esc => "Esc".into(),
        KeyCode::Delete => "Delete".into(),
        KeyCode::Insert => "Insert".into(),
        KeyCode::Up => "Up".into(),
        KeyCode::Down => "Down".into(),
        KeyCode::Left => "Left".into(),
        KeyCode::Right => "Right".into(),
        KeyCode::Home => "Home".into(),
        KeyCode::End => "End".into(),
        KeyCode::PageUp => "PageUp".into(),
        KeyCode::PageDown => "PageDown".into(),
        other => format!("{other:?}"),
    });
    s
}

/// Все привязки действия в человекочитаемом виде ("Ctrl+S"), отсортированно.
pub fn keys_for(bindings: &HashMap<KeyDef, Action>, action: Action) -> String {
    let mut keys: Vec<String> = bindings
        .iter()
        .filter(|(_, a)| **a == action)
        .map(|((code, mods), _)| format_key(*code, *mods))
        .collect();
    keys.sort();
    if keys.is_empty() {
        "—".into()
    } else {
        keys.join(", ")
    }
}