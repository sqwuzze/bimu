//! AI-панель: запросы к локальному серверу llama.cpp (OpenAI-совместимый API).
//!
//! Запрос уходит в отдельный поток, чтобы редактор не зависал: цикл событий
//! опрашивает `App::poll_ai` и получает готовый ответ.

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::app::{App, Panel};

/// Настройки AI. Правятся Lua-конфигом через `bimu.set("ai.*", ...)`.
#[derive(Debug, Clone)]
pub struct AiConfig {
    /// Базовый URL сервера llama.cpp (llama-server по умолчанию :8080)
    pub url: String,
    /// Имя модели; пусто — сервер выберет сам
    pub model: String,
    pub temperature: f64,
    pub max_tokens: u32,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8080".to_string(),
            model: String::new(),
            temperature: 0.7,
            max_tokens: 512,
        }
    }
}

/// Сколько последних сообщений истории отправлять в контекст.
const HISTORY_LIMIT: usize = 20;

/// Открыть/закрыть AI-панель (Ctrl+A).
pub fn toggle_panel(app: &mut App) {
    if let Some(Panel::Ai(_)) = app.panel {
        app.panel = None;
        app.prompt = None;
        app.prompt_input.clear();
        return;
    }
    app.panel = Some(Panel::Ai(Default::default()));
    app.prompt = Some(crate::app::Prompt::AiAsk);
    app.prompt_input.clear();
}

/// Отправить вопрос из prompt-ввода. Запрос — в отдельном потоке.
pub fn send(app: &mut App, question: String) {
    let Some(Panel::Ai(panel)) = app.panel.as_mut() else {
        return;
    };
    if panel.busy {
        app.message = Some("AI уже генерирует ответ…".into());
        return;
    }
    panel.busy = true;
    panel.history.push((true, question));

    // Обрезанная история + вопрос — как messages для chat/completions
    let messages: Vec<(String, String)> = {
        let hist = &panel.history;
        let start = hist.len().saturating_sub(HISTORY_LIMIT);
        hist[start..]
            .iter()
            .map(|(user, text)| {
                (
                    if *user { "user" } else { "assistant" }.to_string(),
                    text.clone(),
                )
            })
            .collect()
    };

    let cfg = app.ai.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(request(&cfg, &messages));
    });
    app.ai_rx = Some(rx);

    // На время генерации prompt закрывается
    app.prompt = None;
    app.prompt_input.clear();
}

/// Заблокировать HTTP-запрос к серверу (выполняется в отдельном потоке).
fn request(cfg: &AiConfig, messages: &[(String, String)]) -> Result<String, String> {
    let url = format!("{}/v1/chat/completions", cfg.url.trim_end_matches('/'));
    let mut body = json!({
        "messages": messages
            .iter()
            .map(|(role, text)| json!({ "role": role, "content": text }))
            .collect::<Vec<_>>(),
        "temperature": cfg.temperature,
        "max_tokens": cfg.max_tokens,
        "stream": false,
    });
    if !cfg.model.is_empty() {
        body["model"] = json!(cfg.model);
    }

    let resp: Value = ureq::post(&url)
        .timeout(Duration::from_secs(120))
        .send_json(&body)
        .map_err(|e| format!("{e}"))?
        .into_json()
        .map_err(|e| format!("ответ не JSON: {e}"))?;

    resp["choices"][0]["message"]["content"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| format!("неожиданный формат ответа: {}", truncate(&resp.to_string())))
}

fn truncate(s: &str) -> String {
    s.chars().take(120).collect()
}