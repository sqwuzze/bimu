//! bimu — терминальный редактор под свои задачи: Lua-конфиг, git, AI.

use std::io::{stdout, Result, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::{
    event::{self, Event, KeyEventKind},
    execute,
    terminal::{
        disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
    },
};

mod ai;
mod app;
mod buffer;
mod clipboard;
mod config;
mod git;
mod highlight;
mod help;
mod input;
mod keymap;
mod palette;
mod ui;
mod undo;

use app::App;

const HELP: &str = "\
bimu — терминальный редактор под свои задачи

Использование:
  bimu [файл|каталог]   открыть файл (если нет — создать новый)
                        или каталог: палитра и git ищут файлы оттуда
  bimu -h               эта справка

Конфиг: ~/.config/bimu/config.lua (или $BIMU_CONFIG) — Lua-скрипт
с привязками клавиш (bimu.map) и настройками (bimu.set).

Основные клавиши:
  Ctrl+S  сохранить        Ctrl+O  открыть       Ctrl+N  новый файл
  Ctrl+Q  выйти            Ctrl+F  поиск         Ctrl+K  вырезать строку
  Ctrl+U  вставить         Ctrl+W  вырезать слово
  Ctrl+Z  отменить         Ctrl+Y  повторить
  Ctrl+P  командная палитра (файлы + команды, fuzzy-поиск)
  Ctrl+G  панель git       Ctrl+A  панель AI (локальный llama.cpp)
  F1      справка: все сочетания клавиш (панель; Esc — закрыть)
  F2      мягкий перенос строк (вкл/выкл)
  Стрелки / Home / End / PgUp / PgDn — навигация
  Shift+стрелки — выделение; Ctrl+C — копировать, Esc — снять выделение
  Ctrl+Home / Ctrl+End — в начало / конец файла
  Мышь: ЛКМ — курсор и выделение, колесо — прокрутка

Подсветка синтаксиса включается автоматически по расширению файла
(rs, py, lua, js/ts, c, go, sh, toml/yaml/ini/json, md).
";

fn main() -> Result<()> {
    let mut path: Option<PathBuf> = None;
    let mut dir: Option<PathBuf> = None;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            _ if !arg.starts_with('-') => {
                // Аргумент — файл или каталог: каталог становится базой
                // поиска файлов (палитра, git), файл открывается в буфер
                let p = PathBuf::from(arg);
                if p.is_dir() {
                    dir = Some(p);
                } else {
                    path = Some(p);
                }
            }
            other => eprintln!("неизвестный аргумент: {other}"),
        }
    }

    let mut app = App::new(path);
    if let Some(p) = dir {
        app.base_dir = p.clone();
        app.message = Some(format!("каталог: {}", p.display()));
    } else if let Some(p) = app.path.clone() {
        app.base_dir = p.parent().unwrap_or(Path::new(".")).to_path_buf();
        load_file(&mut app, &p);
    }

    // Конфигурация: привязки клавиш, настройки AI, сообщения.
    // Явное bimu.message() важнее служебного «открыт: файл».
    let cfg = config::load();
    app.bindings = cfg.bindings;
    app.ai = cfg.ai;
    if let Some(err) = cfg.errors.first() {
        app.message = Some(format!("конфиг: {err}"));
    } else if let Some(msg) = cfg.messages.last() {
        app.message = Some(msg.clone());
    }

    enable_raw_mode()?;
    let mut out = stdout();
    execute!(out, EnterAlternateScreen, event::EnableMouseCapture)?;
    let result = run(&mut app, &mut out);
    disable_raw_mode()?;
    execute!(out, LeaveAlternateScreen, event::DisableMouseCapture)?;
    result
}

/// Файлы этого размера и больше открываются через mmap (см. `read_file`).
const MMAP_THRESHOLD: u64 = 8 * 1024 * 1024; // 8 МиБ

/// Содержимое файла: либо прочитанное целиком в память, либо отображённое.
enum FileBytes {
    /// Обычное чтение: весь файл в памяти
    Read(Vec<u8>),
    /// mmap: страницы подгружаются по требованию, без буфера на весь файл
    Mapped(memmap2::Mmap),
}

impl FileBytes {
    fn as_bytes(&self) -> &[u8] {
        match self {
            FileBytes::Read(v) => v,
            FileBytes::Mapped(m) => m,
        }
    }
}

/// Прочитать файл: большие (>= `threshold`) — через mmap, маленькие и
/// в случае неудачи mmap — обычным чтением.
fn read_file(path: &Path, threshold: u64) -> std::io::Result<FileBytes> {
    let meta = std::fs::metadata(path)?;
    if meta.is_file() && meta.len() >= threshold {
        let file = std::fs::File::open(path)?;
        // SAFETY: файл открыт только на чтение; на время жизни отображения
        // мы его не меняем (правки идут в память Buffer'а, а не в файл).
        // При неудаче mmap (специальный файл и т.п.) — откат на чтение.
        if let Ok(mmap) = unsafe { memmap2::Mmap::map(&file) } {
            return Ok(FileBytes::Mapped(mmap));
        }
    }
    Ok(FileBytes::Read(std::fs::read(path)?))
}

fn load_file(app: &mut App, path: &Path) {
    match read_file(path, MMAP_THRESHOLD) {
        Ok(data) => {
            let bytes = data.as_bytes();
            match std::str::from_utf8(bytes) {
                Ok(text) => {
                    app.buffer.load(text);
                    app.message = Some(format!("открыт: {}", path.display()));
                }
                Err(_) => {
                    // Логи и прочее не всегда валидный UTF-8 — грузим с заменой
                    app.buffer.load(&String::from_utf8_lossy(bytes));
                    app.message = Some("внимание: файл не валидный UTF-8, загружен с заменой".into());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            app.message = Some("новый файл (не существует)".into());
        }
        Err(e) => app.message = Some(format!("ошибка чтения файла: {e}")),
    }
}

fn run(app: &mut App, out: &mut impl Write) -> Result<()> {
    loop {
        let (w, h) = crossterm::terminal::size()?;
        app.adjust_view(w, h);
        ui::render(app, out, w, h)?;

        // Копирование выделения в буфер обмена терминала (OSC 52)
        if let Some(text) = app.copy_pending.take() {
            clipboard::copy(out, &text)?;
            out.flush()?;
        }

        // Готовый ответ AI (если запрос в фоновом потоке завершён)
        app.poll_ai();

        // poll вместо блокирующего read: пока ждём клавишу, можно
        // получать ответы AI и обрабатывать изменения размера терминала
        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key) => {
                    if key.kind == KeyEventKind::Press && input::handle_key(app, key) {
                        return Ok(());
                    }
                }
                Event::Mouse(ev) => {
                    input::handle_mouse(app, ev);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("bimu-mmap-tests");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn read_file_small_goes_through_read() {
        let path = temp_path("small.txt");
        std::fs::write(&path, "aaa\nбб\n").unwrap();
        let data = read_file(&path, 1024 * 1024).unwrap();
        assert!(matches!(data, FileBytes::Read(_)));
        assert_eq!(data.as_bytes(), "aaa\nбб\n".as_bytes());
    }

    #[test]
    fn read_file_large_goes_through_mmap() {
        let path = temp_path("large.txt");
        std::fs::write(&path, "aaa\nбб\n").unwrap();
        // Порог 0 — любой файл идёт через mmap
        let data = read_file(&path, 0).unwrap();
        assert!(matches!(data, FileBytes::Mapped(_)));
        assert_eq!(data.as_bytes(), "aaa\nбб\n".as_bytes());
    }

    #[test]
    fn read_file_missing_is_err() {
        let path = temp_path("no-such-file.txt");
        let _ = std::fs::remove_file(&path);
        assert!(read_file(&path, 0).is_err());
    }

    #[test]
    fn load_file_sets_buffer_and_message() {
        let path = temp_path("load.txt");
        std::fs::write(&path, "раз\nдва\n").unwrap();
        let mut app = App::new(None);
        load_file(&mut app, &path);
        assert_eq!(app.buffer.text(), "раз\nдва\n");
        assert!(app
            .message
            .as_deref()
            .is_some_and(|m| m.starts_with("открыт:")));
    }

    #[test]
    fn load_file_invalid_utf8_is_lossy() {
        let path = temp_path("bad.bin");
        std::fs::write(&path, [0xff, 0xfe, b'o', b'k']).unwrap();
        let mut app = App::new(None);
        load_file(&mut app, &path);
        assert!(app
            .message
            .as_deref()
            .is_some_and(|m| m.contains("не валидный UTF-8")));
        // Невалидные байты заменены на U+FFFD, валидная часть сохранена
        assert!(app.buffer.text().ends_with("ok"));
    }

    #[test]
    fn load_file_missing_is_new_file() {
        let path = temp_path("no-such-load.txt");
        let _ = std::fs::remove_file(&path);
        let mut app = App::new(None);
        load_file(&mut app, &path);
        assert_eq!(app.message.as_deref(), Some("новый файл (не существует)"));
    }
}