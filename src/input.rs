//! Обработка нажатий клавиш: prompt'ы, панели, диспетчеризация по привязкам.

use crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::ai;
use crate::app::{App, Panel, Prompt};
use crate::git;
use crate::help;
use crate::keymap::{self, Action};
use crate::palette;

/// Обработать нажатие. Вернуть `true`, если приложение должно завершиться.
pub fn handle_key(app: &mut App, key: KeyEvent) -> bool {
    // Ввод в статус-строке и открытая панель перехватывают все клавиши
    if app.prompt.is_some() {
        return handle_prompt_key(app, key);
    }
    if app.panel.is_some() {
        return handle_panel_key(app, key);
    }
    // Статусное сообщение живёт до следующего нажатия
    app.message = None;

    // Esc снимает выделение (в остальном режиме молча ничего не делает)
    if key.code == KeyCode::Esc {
        if app.selection.is_some() {
            app.clear_selection();
            app.message = Some("выделение снято".into());
        }
        return false;
    }

    // На всякий случай: некоторые терминалы/конфиги шлют LF вместо CR
    if key.code == KeyCode::Char('\n') {
        app.newline();
        return false;
    }
    // Обычный символ без управляющих модификаторов — просто вставка;
    // привязки клавиш относятся к остальным сочетаниям
    if let KeyCode::Char(c) = key.code {
        if !key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT)
        {
            app.insert(c);
            return false;
        }
    }

    let def = keymap::normalize_key(key.code, key.modifiers);
    let action = app.bindings.get(&def).copied().unwrap_or(Action::None);
    dispatch(app, action)
}

/// Обработать событие мыши: ЛКМ — курсор и выделение, колесо — прокрутка.
/// Вернуть `true`, если приложение должно завершиться.
pub fn handle_mouse(app: &mut App, ev: MouseEvent) -> bool {
    // Пока открыт prompt или панель, мышь не трогает текст
    if app.prompt.is_some() || app.panel.is_some() {
        return false;
    }
    // Как при нажатии клавиши: статусное сообщение живёт до следующего события,
    // иначе после выделения в статус-строке висит старое «открыт: …»
    app.message = None;
    match ev.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if let Some((row, col)) = app.pos_from_screen(ev.column, ev.row) {
                app.set_cursor(row, col);
                app.selection = Some((row, col)); // якорь — место клика
            }
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            if let Some((row, col)) = app.pos_from_screen(ev.column, ev.row) {
                if app.selection.is_none() {
                    // Кнопку нажали вне рабочей области — якорь на курсоре
                    app.selection = Some((app.row, app.col));
                }
                app.extend_to(row, col);
            }
        }
        MouseEventKind::Up(MouseButton::Left) => {} // выделение остаётся
        MouseEventKind::ScrollUp => app.scroll_view(-3),
        MouseEventKind::ScrollDown => app.scroll_view(3),
        _ => {}
    }
    false
}

/// Выполнить действие, привязанное к клавише.
pub(crate) fn dispatch(app: &mut App, action: Action) -> bool {
    match action {
        // Редактирование
        Action::Newline => app.newline(),
        Action::Backspace => app.backspace(),
        Action::DeleteForward => app.delete_forward(),
        Action::InsertTab => app.insert('\t'),
        Action::CutWord => app.cut_word(),
        Action::Undo => app.undo(),
        Action::Redo => app.redo(),
        // Навигация: обычное движение курсора снимает выделение
        Action::Left => {
            app.clear_selection();
            app.move_left();
        }
        Action::Right => {
            app.clear_selection();
            app.move_right();
        }
        Action::Up => {
            app.clear_selection();
            app.move_up();
        }
        Action::Down => {
            app.clear_selection();
            app.move_down();
        }
        Action::Home => {
            app.clear_selection();
            app.move_home();
        }
        Action::End => {
            app.clear_selection();
            app.move_end();
        }
        Action::PageUp => {
            app.clear_selection();
            app.page_up();
        }
        Action::PageDown => {
            app.clear_selection();
            app.page_down();
        }
        Action::GoTop => {
            app.clear_selection();
            app.goto_top();
        }
        Action::GoBottom => {
            app.clear_selection();
            app.goto_bottom();
        }
        // Выделение: курсор — конец, якорь остаётся (Shift+стрелки)
        Action::ExtendLeft => app.extend_left(),
        Action::ExtendRight => app.extend_right(),
        Action::ExtendUp => app.extend_up(),
        Action::ExtendDown => app.extend_down(),
        Action::ExtendHome => app.extend_home(),
        Action::ExtendEnd => app.extend_end(),
        // Файлы
        Action::Save => app.save(),
        Action::Open => {
            app.prompt = Some(Prompt::OpenFile);
            app.prompt_input.clear();
        }
        Action::NewFile => {
            if app.dirty {
                app.message = Some("есть несохранённые изменения — сначала Ctrl+S".into());
            } else {
                app.new_file();
            }
        }
        Action::Quit => return request_quit(app),
        // Ctrl+C: с выделением — копировать, без выделения — выйти (как раньше)
        Action::Copy => {
            if app.selection_norm().is_some() {
                app.copy_selection();
            } else {
                return request_quit(app);
            }
        }
        // Поиск
        Action::Find => {
            app.prompt = Some(Prompt::Find);
            app.prompt_input = app.last_find.clone().unwrap_or_default();
        }
        // Буфер обмена
        Action::CutLine => app.cut_line(),
        Action::Paste => app.paste(),
        // Панели
        Action::GitPanel => git::toggle(app),
        Action::AiPanel => ai::toggle_panel(app),
        // Справка
        Action::Help => help::toggle(app),
        // Вид
        Action::ToggleWrap => app.toggle_wrap(),
        // Командная палитра
        Action::Palette => palette::toggle(app),
        Action::None => {}
    }
    false
}

fn request_quit(app: &mut App) -> bool {
    if app.dirty {
        app.prompt = Some(Prompt::ConfirmQuit);
        false
    } else {
        true
    }
}

/// Клавиши при открытой панели (prompt уже обработан выше).
fn handle_panel_key(app: &mut App, key: KeyEvent) -> bool {
    match &app.panel {
        Some(Panel::Git(_)) => match key.code {
            // Закрыть (учтена и русская раскладка: й/q, к/r)
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('й') => app.panel = None,
            KeyCode::Char('r') | KeyCode::Char('к') => git::refresh(app),
            _ => {}
        },
        Some(Panel::Ai(panel)) => {
            let ctrl_a =
                key.code == KeyCode::Char('a') && key.modifiers.contains(KeyModifiers::CONTROL);
            if ctrl_a || key.code == KeyCode::Esc {
                app.panel = None;
            } else if !panel.busy {
                // Панель открыта без prompt (редко) — клавиша начинает новый вопрос
                if let KeyCode::Char(c) = key.code {
                    app.prompt = Some(Prompt::AiAsk);
                    app.prompt_input.push(c);
                }
            }
        }
        Some(Panel::Palette(_)) => {
            // Палитра всегда работает вместе с prompt; насякий случай — Esc закрывает
            if key.code == KeyCode::Esc {
                app.panel = None;
            }
        }
        Some(Panel::Help) => {
            // Закрыть: Esc или сама клавиша справки (как бы она ни была привязана)
            if key.code == KeyCode::Esc {
                app.panel = None;
            } else {
                let def = keymap::normalize_key(key.code, key.modifiers);
                if app.bindings.get(&def) == Some(&Action::Help) {
                    app.panel = None;
                }
            }
        }
        None => {}
    }
    false
}

fn handle_prompt_key(app: &mut App, key: KeyEvent) -> bool {
    // Палитра обрабатывает клавиши сама (fuzzy-фильтр, навигация, Enter)
    if app.prompt == Some(Prompt::Palette) {
        if key.code == KeyCode::Esc || key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            app.panel = None;
            app.prompt = None;
            app.prompt_input.clear();
            return false;
        }
        return palette::handle_key(app, key);
    }

    match key.code {
        KeyCode::Esc => {
            let was_panel_prompt =
                app.prompt == Some(Prompt::AiAsk) || app.prompt == Some(Prompt::Palette);
            app.prompt = None;
            app.prompt_input.clear();
            app.quit_pending = false;
            if was_panel_prompt {
                app.panel = None;
            }
            return false;
        }
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            // Ctrl+C в prompt — отмена ввода
            let was_panel_prompt =
                app.prompt == Some(Prompt::AiAsk) || app.prompt == Some(Prompt::Palette);
            app.prompt = None;
            app.prompt_input.clear();
            app.quit_pending = false;
            if was_panel_prompt {
                app.panel = None;
            }
            return false;
        }
        _ => {}
    }

    match app.prompt {
        Some(Prompt::ConfirmQuit) => match key.code {
            // Да: сохранить (если есть имя файла) и выйти
            KeyCode::Char('y')
            | KeyCode::Char('Y')
            | KeyCode::Char('н')
            | KeyCode::Char('Н')
            | KeyCode::Enter => {
                if app.path.is_some() {
                    app.save();
                    if !app.dirty {
                        return true; // сохранение удалось
                    }
                    // Ошибка сохранения — остаёмся, текст ошибки в статус-строке
                    app.prompt = None;
                } else {
                    // Нет имени файла — сохраняемся под новым именем и выходим
                    app.prompt = Some(Prompt::SaveAs);
                    app.prompt_input.clear();
                    app.quit_pending = true;
                }
                false
            }
            // Нет: выйти без сохранения
            KeyCode::Char('n')
            | KeyCode::Char('N')
            | KeyCode::Char('т')
            | KeyCode::Char('Т') => true,
            _ => false,
        },
        Some(Prompt::OpenFile) => match key.code {
            KeyCode::Enter => {
                let input = std::mem::take(&mut app.prompt_input);
                app.prompt = None;
                if !input.is_empty() {
                    app.open_file(std::path::PathBuf::from(input));
                }
                false
            }
            KeyCode::Char(c) => {
                app.prompt_input.push(c);
                false
            }
            KeyCode::Backspace => {
                app.prompt_input.pop();
                false
            }
            _ => false,
        },
        Some(Prompt::SaveAs) => match key.code {
            KeyCode::Enter => {
                let input = std::mem::take(&mut app.prompt_input);
                app.prompt = None;
                if !input.is_empty() {
                    app.write_to(std::path::PathBuf::from(input));
                    if !app.dirty && app.quit_pending {
                        return true;
                    }
                }
                app.quit_pending = false;
                false
            }
            KeyCode::Char(c) => {
                app.prompt_input.push(c);
                false
            }
            KeyCode::Backspace => {
                app.prompt_input.pop();
                false
            }
            _ => false,
        },
        Some(Prompt::Find) => match key.code {
            KeyCode::Enter => {
                app.last_find = Some(std::mem::take(&mut app.prompt_input));
                app.prompt = None;
                app.find_next();
                false
            }
            KeyCode::Char(c) => {
                app.prompt_input.push(c);
                false
            }
            KeyCode::Backspace => {
                app.prompt_input.pop();
                false
            }
            _ => false,
        },
        Some(Prompt::AiAsk) => match key.code {
            KeyCode::Enter => {
                let question = std::mem::take(&mut app.prompt_input);
                if question.trim().is_empty() {
                    // Пустой вопрос — prompt остаётся открытым
                    return false;
                }
                ai::send(app, question.trim().to_string());
                false
            }
            KeyCode::Char(c) => {
                app.prompt_input.push(c);
                false
            }
            KeyCode::Backspace => {
                app.prompt_input.pop();
                false
            }
            _ => false,
        },
        // Палитра обработана выше (до этого match)
        Some(Prompt::Palette) => false,
        None => false,
    }
}