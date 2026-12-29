//! Панель справки (F1): все сочетания клавиш из текущей карты привязок.
//!
//! Список строится из `app.bindings`, поэтому видны и привязки,
//! переназначенные через Lua-конфиг. Когда панель скрыта, сам бинд
//! остаётся видимым в статус-строке (как `^G` в nano).

use std::collections::HashMap;

use crate::app::{App, Panel};
use crate::keymap::{self, Action, KeyDef};

/// Открыть/закрыть панель справки (по умолчанию F1).
pub fn toggle(app: &mut App) {
    if let Some(Panel::Help) = app.panel {
        app.panel = None;
    } else {
        app.panel = Some(Panel::Help);
    }
}

/// Первая привязка действия справки ("F1") — для подсказки в статус-строке.
/// `None`, если справка вообще не привязана.
pub fn first_key(bindings: &HashMap<KeyDef, Action>) -> Option<String> {
    keymap::keys_for(bindings, Action::Help)
        .split(',')
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| s != "—")
}

/// Записи «клавиши — действие» для панели: все действия из `PALETTE_ACTIONS`.
pub fn entries(bindings: &HashMap<KeyDef, Action>) -> Vec<(String, String)> {
    keymap::PALETTE_ACTIONS
        .iter()
        .map(|&action| (keys_short(bindings, action), action.name().to_string()))
        .collect()
}

/// Не более двух привязок действия через запятую; остальные — «+N»,
/// чтобы длинный список клавиш не распухал панель.
fn keys_short(bindings: &HashMap<KeyDef, Action>, action: Action) -> String {
    let mut keys: Vec<String> = bindings
        .iter()
        .filter(|(_, a)| **a == action)
        .map(|((code, mods), _)| keymap::format_key(*code, *mods))
        .collect();
    keys.sort();
    match keys.len() {
        0 => "—".into(),
        1 => keys.remove(0),
        2 => keys.join(", "),
        n => format!("{}, {} +{}", keys[0], keys[1], n - 2),
    }
}