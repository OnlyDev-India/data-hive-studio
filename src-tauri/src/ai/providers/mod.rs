//! API key providers behind one streaming call, so the loop in `api_loop.rs`
//! never knows which provider it talks to. Each provider maps the neutral
//! transcript below to its own wire format and back.

mod anthropic;
mod gemini;
mod openai_chat;
mod sse;
#[cfg(test)]
mod tests_server;

use super::settings::{ApiKind, ProviderConfig};
use super::tools::ToolDef;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        content: String,
        is_error: bool,
    },
    /// A provider's own block passed back unchanged (Anthropic thinking
    /// blocks). Never crosses providers: switching provider starts a fresh
    /// conversation.
    Opaque(Value),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Msg {
    pub role: Role,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal,
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone)]
pub struct TurnOut {
    pub blocks: Vec<Block>,
    pub stop: Stop,
    pub usage: Usage,
    /// Tool calls whose streamed input was not valid JSON. They stay in the
    /// transcript with `{}` as input and get an error result instead of
    /// running.
    pub bad_input: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    KeyRejected(String),
    RateLimited(String),
    Server(String),
    Unreachable(String),
    Rejected(String),
}

impl ProviderError {
    pub fn kind(&self) -> &'static str {
        match self {
            ProviderError::KeyRejected(_) => "key_rejected",
            ProviderError::RateLimited(_) => "rate_limited",
            ProviderError::Server(_) => "server_error",
            ProviderError::Unreachable(_) => "unreachable",
            ProviderError::Rejected(_) => "request_rejected",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            ProviderError::KeyRejected(m)
            | ProviderError::RateLimited(m)
            | ProviderError::Server(m)
            | ProviderError::Unreachable(m)
            | ProviderError::Rejected(m) => m,
        }
    }
}

#[derive(Clone, Copy)]
pub struct TurnRequest<'a> {
    pub system: &'a str,
    pub tools: &'a [ToolDef],
    pub messages: &'a [Msg],
}

/// The models a provider offers and the one to preselect (0026 AC-4).
#[derive(Debug, Clone, PartialEq)]
pub struct ModelList {
    pub models: Vec<crate::ai::events::ModelView>,
    pub default: String,
}

/// Retries after a rate limit or server error, before an error step
/// (0026 AC-18).
const RETRIES: u32 = 2;
/// Tests wait milliseconds instead, so the fake server runs fast.
const BACKOFF_MS: [u64; 2] = if cfg!(test) { [10, 30] } else { [1000, 3000] };

/// True when this provider can run a session today: an OpenAI compatible
/// provider also needs its base URL.
pub fn supported(cfg: &ProviderConfig) -> bool {
    match cfg.api {
        Some(ApiKind::Anthropic | ApiKind::Openai | ApiKind::Gemini) => true,
        Some(ApiKind::OpenaiCompat) => cfg
            .base_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty()),
        None => false,
    }
}

/// Only an OpenAI compatible server may work without a key.
pub fn needs_key(cfg: &ProviderConfig) -> bool {
    cfg.api != Some(ApiKind::OpenaiCompat)
}

/// The key a call needs, or the error that no key is saved.
fn key_for<'a>(cfg: &ProviderConfig, key: Option<&'a str>) -> Result<&'a str, ProviderError> {
    match key {
        Some(k) if !k.trim().is_empty() => Ok(k),
        _ if !needs_key(cfg) => Ok(""),
        _ => Err(ProviderError::KeyRejected("No API key saved.".into())),
    }
}

/// The models the chat's picker offers before the provider's own list
/// arrives (spec 0029 AC-34): the known Anthropic models, the saved model
/// first when it is not one of them.
pub fn models(cfg: &ProviderConfig) -> Vec<crate::ai::events::ModelView> {
    use crate::ai::events::ModelView;
    let known: &[(&str, &str)] = match cfg.api {
        Some(ApiKind::Anthropic) => &anthropic::MODELS,
        _ => &[],
    };
    let mut out: Vec<ModelView> = known
        .iter()
        .map(|(id, label)| ModelView {
            id: (*id).into(),
            label: (*label).into(),
        })
        .collect();
    if let Some(m) = cfg
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        if !out.iter().any(|v| v.id == m) {
            out.insert(
                0,
                ModelView {
                    id: m.into(),
                    label: m.into(),
                },
            );
        }
    }
    out
}

/// Fetches the provider's model list (`ai_list_models`).
pub async fn list_models(
    cfg: &ProviderConfig,
    key: Option<&str>,
) -> Result<ModelList, ProviderError> {
    let key = key_for(cfg, key)?;
    match cfg.api {
        Some(ApiKind::Anthropic) => anthropic::list_models(cfg, key).await,
        Some(ApiKind::Gemini) => gemini::list_models(cfg, key).await,
        Some(ApiKind::Openai | ApiKind::OpenaiCompat) if supported(cfg) => {
            openai_chat::list_models(cfg, Some(key)).await
        }
        _ => Err(ProviderError::Rejected(
            "This provider isn't supported yet.".into(),
        )),
    }
}

/// Streams one model turn. `on_text` gets each piece of answer text as it
/// arrives. A rate limit or server error is retried twice with backoff,
/// but only before any text was shown, so nothing streams twice.
pub async fn stream_turn(
    cfg: &ProviderConfig,
    key: Option<&str>,
    req: TurnRequest<'_>,
    on_text: &mut (dyn FnMut(&str) + Send),
) -> Result<TurnOut, ProviderError> {
    let key = key_for(cfg, key)?;
    let mut attempt = 0;
    loop {
        let mut streamed = false;
        let out = {
            let mut tracked = |t: &str| {
                streamed = true;
                on_text(t);
            };
            stream_once(cfg, key, req, &mut tracked).await
        };
        match out {
            Err(ProviderError::RateLimited(_) | ProviderError::Server(_))
                if !streamed && attempt < RETRIES =>
            {
                log::info!("ai provider busy, retry {}", attempt + 1);
                tokio::time::sleep(std::time::Duration::from_millis(
                    BACKOFF_MS[attempt as usize],
                ))
                .await;
                attempt += 1;
            }
            out => return out,
        }
    }
}

async fn stream_once(
    cfg: &ProviderConfig,
    key: &str,
    req: TurnRequest<'_>,
    on_text: &mut (dyn FnMut(&str) + Send),
) -> Result<TurnOut, ProviderError> {
    match cfg.api {
        Some(ApiKind::Anthropic) => anthropic::stream_turn(cfg, key, req, on_text).await,
        Some(ApiKind::Gemini) => gemini::stream_turn(cfg, key, req, on_text).await,
        Some(ApiKind::Openai | ApiKind::OpenaiCompat) if supported(cfg) => {
            openai_chat::stream_turn(cfg, Some(key), req, on_text).await
        }
        _ => Err(ProviderError::Rejected(
            "This provider isn't supported yet.".into(),
        )),
    }
}

/// A streamed tool input: empty means no arguments; anything but a JSON
/// object is invalid and the call is not run.
pub(super) fn parse_input(json: &str) -> Option<Value> {
    if json.trim().is_empty() {
        return Some(serde_json::json!({}));
    }
    serde_json::from_str::<Value>(json)
        .ok()
        .filter(Value::is_object)
}

/// An HTTP error status as a provider error, with the message from the
/// usual `{"error": {"message": …}}` body when there is one.
pub(super) fn status_error(status: u16, body: &str) -> ProviderError {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| format!("HTTP {status}"));
    match status {
        401 | 403 => ProviderError::KeyRejected(message),
        429 => ProviderError::RateLimited(message),
        500..=599 => ProviderError::Server(message),
        _ => ProviderError::Rejected(message),
    }
}

/// One shared HTTP client. rustls needs a crypto provider installed before
/// the first TLS connection; use ring, the same one the updater installs.
pub(crate) fn http() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .build()
            .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::settings::ProviderKind;

    fn cfg(api: ApiKind, base_url: Option<&str>) -> ProviderConfig {
        ProviderConfig {
            id: "p".into(),
            kind: ProviderKind::Api,
            label: "p".into(),
            agent: None,
            command: None,
            args: Vec::new(),
            api: Some(api),
            base_url: base_url.map(str::to_string),
            model: Some("m".into()),
        }
    }

    #[test]
    fn every_api_kind_runs_and_only_a_compatible_url_skips_the_key() {
        assert!(supported(&cfg(ApiKind::Openai, None)));
        assert!(supported(&cfg(ApiKind::Gemini, None)));
        assert!(!supported(&cfg(ApiKind::OpenaiCompat, Some(" "))));
        assert!(supported(&cfg(
            ApiKind::OpenaiCompat,
            Some("http://localhost:11434/v1")
        )));
        assert!(key_for(&cfg(ApiKind::Openai, None), None).is_err());
        assert!(key_for(&cfg(ApiKind::Gemini, None), Some("  ")).is_err());
        assert_eq!(
            key_for(&cfg(ApiKind::OpenaiCompat, Some("x")), None),
            Ok("")
        );
    }

    #[test]
    fn maps_http_errors() {
        assert_eq!(
            status_error(401, r#"{"error":{"message":"bad key"}}"#),
            ProviderError::KeyRejected("bad key".into())
        );
        assert!(matches!(
            status_error(429, ""),
            ProviderError::RateLimited(_)
        ));
        assert!(matches!(status_error(529, ""), ProviderError::Server(_)));
        assert_eq!(parse_input(""), Some(serde_json::json!({})));
        assert_eq!(parse_input("[1]"), None);
    }
}
