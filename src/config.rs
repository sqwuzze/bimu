//! Конфигурация пользователя: Lua-скрипт `~/.config/bimu/config.lua`
//! (или `$BIMU_CONFIG`).
//!
//! API внутри скрипта:
//!   bimu.version                      — строка версии
//!   bimu.map("C-s", "save")           — привязать клавишу к действию
//!   bimu.unmap("C-s")                 — убрать привязку
//!   bimu.set("ai.url", "http://...")  — настройка (ai.url, ai.model,
//!                                       ai.temperature, ai.max_tokens)
//!   bimu.message("текст")             — сообщение в статус-строке
//!
//! Ошибки в скрипте не роняют редактор: они копятся и показываются в
//! статус-строке.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use mlua::{Lua, Value};

use crate::ai::AiConfig;
use crate::keymap::{self, Action, KeyDef};

/// Изменения относительно значений по умолчанию.
#[derive(Debug, Default)]
pub struct ConfigState {
    pub bindings: HashMap<KeyDef, Action>,
    pub ai: AiConfig,
    pub messages: Vec<String>,
    pub errors: Vec<String>,
}

/// Путь к конфигу: `$BIMU_CONFIG`, иначе `$XDG_CONFIG_HOME/bimu/config.lua`
/// (по умолчанию `~/.config/bimu/config.lua`).
fn config_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("BIMU_CONFIG") {
        return Some(PathBuf::from(p));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("bimu").join("config.lua"))
}

/// Загрузить конфигурацию. Отсутствие файла — не ошибка.
pub fn load() -> ConfigState {
    let mut state = ConfigState {
        bindings: keymap::default_bindings(),
        ai: AiConfig::default(),
        messages: Vec::new(),
        errors: Vec::new(),
    };
    let explicit = std::env::var_os("BIMU_CONFIG").is_some();
    let Some(path) = config_path() else { return state };

    match std::fs::read_to_string(&path) {
        Ok(source) => apply_script(&mut state, &path, &source),
        Err(_) if explicit => state
            .errors
            .push(format!("BIMU_CONFIG: файл не найден: {}", path.display())),
        // Конфиг по умолчанию отсутствует — обычная ситуация
        Err(_) => {}
    }
    state
}

/// Выполнить Lua-скрипт и перенести изменения в `state`.
fn apply_script(state: &mut ConfigState, path: &Path, source: &str) {
    // Разделяем состояние на части, по одной на замыкание API,
    // чтобы mlua-колбэки не конфликтовали по заимствованиям.
    let bindings = Rc::new(RefCell::new(std::mem::take(&mut state.bindings)));
    let ai = Rc::new(RefCell::new(std::mem::take(&mut state.ai)));
    let messages = Rc::new(RefCell::new(std::mem::take(&mut state.messages)));
    let errors = Rc::new(RefCell::new(std::mem::take(&mut state.errors)));

    {
        let lua = Lua::new();
        if let Err(e) = setup_api(&lua, &bindings, &ai, &messages, &errors) {
            errors.borrow_mut().push(format!("сбой API конфига: {e}"));
        }
        if let Err(e) = lua.load(source).set_name(path.display().to_string()).exec() {
            errors.borrow_mut().push(format!("{}: {e}", path.display()));
        }
    } // lua уничтожается здесь — замыкания освобождают Rc

    state.bindings = bindings.borrow().clone();
    state.ai = ai.borrow().clone();
    state.messages = messages.borrow().clone();
    state.errors = errors.borrow().clone();
}

/// Зарегистрировать таблицу `bimu` в глобальном окружении Lua.
fn setup_api(
    lua: &Lua,
    bindings: &Rc<RefCell<HashMap<KeyDef, Action>>>,
    ai: &Rc<RefCell<AiConfig>>,
    messages: &Rc<RefCell<Vec<String>>>,
    errors: &Rc<RefCell<Vec<String>>>,
) -> mlua::Result<()> {
    let bimu = lua.create_table()?;
    bimu.set("version", env!("CARGO_PKG_VERSION"))?;

    // bimu.map("C-s", "save")
    let (b, e) = (bindings.clone(), errors.clone());
    bimu.set(
        "map",
        lua.create_function(move |_, (key, action): (String, String)| {
            match (keymap::parse_key(&key), Action::parse(&action)) {
                (Ok(def), Ok(act)) => {
                    b.borrow_mut().insert(def, act);
                }
                (Err(err), _) | (_, Err(err)) => {
                    e.borrow_mut()
                        .push(format!("bimu.map({key:?}, {action:?}): {err}"));
                }
            }
            Ok(())
        })?,
    )?;

    // bimu.unmap("C-s")
    let (b, e) = (bindings.clone(), errors.clone());
    bimu.set(
        "unmap",
        lua.create_function(move |_, key: String| {
            match keymap::parse_key(&key) {
                Ok(def) => {
                    b.borrow_mut().remove(&def);
                }
                Err(err) => e.borrow_mut().push(format!("bimu.unmap({key:?}): {err}")),
            }
            Ok(())
        })?,
    )?;

    // bimu.set("ai.url", "..."), bimu.set("ai.temperature", 0.2) и т.п.
    let (a, e) = (ai.clone(), errors.clone());
    bimu.set(
        "set",
        lua.create_function(move |_, (name, value): (String, Value)| {
            let mut ai = a.borrow_mut();
            match name.as_str() {
                "ai.url" | "ai.model" => match value_as_string(&value) {
                    Some(s) => {
                        if name == "ai.url" {
                            ai.url = s;
                        } else {
                            ai.model = s;
                        }
                    }
                    None => e.borrow_mut().push(format!("bimu.set({name:?}): ожидается строка")),
                },
                "ai.temperature" | "ai.max_tokens" => {
                    let num = match value {
                        Value::Integer(n) => n as f64,
                        Value::Number(n) => n,
                        _ => {
                            e.borrow_mut()
                                .push(format!("bimu.set({name:?}): ожидается число"));
                            return Ok(());
                        }
                    };
                    if name == "ai.temperature" {
                        ai.temperature = num;
                    } else {
                        ai.max_tokens = (num as u64).max(1) as u32;
                    }
                }
                other => e
                    .borrow_mut()
                    .push(format!("bimu.set: неизвестная настройка: {other}")),
            }
            Ok(())
        })?,
    )?;

    // bimu.message("текст")
    let m = messages.clone();
    bimu.set(
        "message",
        lua.create_function(move |_, text: String| {
            m.borrow_mut().push(text);
            Ok(())
        })?,
    )?;

    lua.globals().set("bimu", bimu)?;
    Ok(())
}

/// Значение Lua → строка (для настроек, где допустимы строка и числа).
fn value_as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => s.to_str().ok().map(|s| s.to_string()),
        Value::Integer(n) => Some(n.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}