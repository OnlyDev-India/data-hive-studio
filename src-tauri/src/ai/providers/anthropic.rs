//! Anthropic Messages API over raw HTTP (Rust has no official SDK):
//! streamed, with DH Studio's tools as client tools.

use super::sse::SseBuffer;
use super::{
    parse_input, status_error, Block, ModelList, Msg, ProviderError, Role, Stop, TurnOut,
    TurnRequest, Usage,
};
use crate::ai::events::ModelView;
use crate::ai::settings::ProviderConfig;
use futures_util::StreamExt;
use serde_json::{json, Value};

const URL: &str = "https://api.anthropic.com/v1/messages";
const MODELS_URL: &str = "https://api.anthropic.com/v1/models?limit=1000";
const API_VERSION: &str = "2026-10-21";
const MAX_TOKENS: u32 = 64_000;
/// Models that accept server side refusal fallbacks (`fallbacks: "default"`).
const FALLBACK_MODELS: [&str; 4] = [
    "claude-fable-5-1",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
];
/// The chat's model picker for an Anthropic key.
pub(super) const MODELS: [(&str, &str); 4] = [
    ("claude-opus-5-5", "Claude Opus 5.5"),
    ("claude-fable-5-1", "Claude Fable 5.1"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
    ("claude-haiku-5-5", "Claude Haiku 5.5"),
];
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

pub async fn stream_turn(
    cfg: &ProviderConfig,
    key: &str,
    req: TurnRequest<'_>,
    on_text: &mut (dyn FnMut(&str) + Send),
) -> Result<TurnOut, ProviderError> {
    let model = cfg.model.as_deref().unwrap_or_default();
    let with_fallback = FALLBACK_MODELS.contains(&model);
    let body = request_body(model, &req, with_fallback);
    let mut http = super::http()
        .post(URL)
        .header("x-api-key", key)
        .header("anthropic-version", API_VERSION)
        .header("content-type", "application/json");
    if with_fallback {
        http = http.header("anthropic-beta", FALLBACK_BETA);
    }
    let resp = http
        .json(&body)
        .send()
        .await
        .map_err(|e| ProviderError::Unreachable(e.to_string()))?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(status_error(status.as_u16(), &text));
    }

    let mut sse = SseBuffer::default();
    let mut turn = TurnBuilder::default();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| ProviderError::Unreachable(e.to_string()))?;
        for data in sse.push(&chunk) {
            let Ok(event) = serde_json::from_str::<Value>(&data) else {
                continue;
            };
            if let Some(text) = turn.feed(&event)? {
                on_text(&text);
            }
        }
    }
    Ok(turn.finish())
}

/// The models this key can use, newest first as the API lists them.
pub async fn list_models(cfg: &ProviderConfig, key: &str) -> Result<ModelList, ProviderError> {
    let resp = super::http()
        .get(MODELS_URL)
        .header("x-api-key", key)
        .header("anthropic-version", API_VERSION)
        .send()
        .await
        .map_err(|e| ProviderError::Unreachable(e.to_string()))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(status_error(status.as_u16(), &text));
    }
    let body: Value = serde_json::from_str(&text)
        .map_err(|_| ProviderError::Unreachable("The model list was not JSON.".into()))?;
    Ok(pick(&body, cfg.model.as_deref()))
}

/// The list and its default: the saved model when offered, else the app's
/// default model, else the first.
fn pick(body: &Value, saved: Option<&str>) -> ModelList {
    let models: Vec<ModelView> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            Some(ModelView {
                id: id.to_string(),
                label: m["display_name"].as_str().unwrap_or(id).to_string(),
            })
        })
        .collect();
    let offered = |id: &str| models.iter().any(|m| m.id == id);
    let default = saved
        .filter(|s| offered(s))
        .or(Some(crate::ai::ANTHROPIC_DEFAULT_MODEL).filter(|d| offered(d)))
        .or(models.first().map(|m| m.id.as_str()))
        .unwrap_or_default()
        .to_string();
    ModelList { models, default }
}

fn request_body(model: &str, req: &TurnRequest<'_>, with_fallback: bool) -> Value {
    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "input_schema": t.schema,
                "eager_input_streaming": true,
            })
        })
        .collect();
    let mut body = json!({
        "model": model,
        "max_tokens": MAX_TOKENS,
        "stream": true,
        "system": req.system,
        "tools": tools,
        "messages": req.messages.iter().map(message_json).collect::<Vec<_>>(),
        // Caches the system prompt, tools and earlier turns across the
        // requests of one task.
        "cache_control": { "type": "ephemeral" },
    });
    if with_fallback {
        body["fallbacks"] = json!("default");
    }
    body
}

fn message_json(msg: &Msg) -> Value {
    let role = match msg.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    let content: Vec<Value> = msg
        .blocks
        .iter()
        .filter_map(|b| match b {
            // The API refuses empty text blocks.
            Block::Text(t) if t.is_empty() => None,
            Block::Text(t) => Some(json!({ "type": "text", "text": t })),
            Block::ToolUse { id, name, input } => {
                Some(json!({ "type": "tool_use", "id": id, "name": name, "input": input }))
            }
            Block::ToolResult {
                id,
                content,
                is_error,
            } => Some(json!({
                "type": "tool_result",
                "tool_use_id": id,
                "content": content,
                "is_error": is_error,
            })),
            Block::Opaque(v) => Some(v.clone()),
        })
        .collect();
    json!({ "role": role, "content": content })
}

/// One content block while it streams in.
enum Slot {
    Text(String),
    Tool {
        id: String,
        name: String,
        json: String,
    },
    Raw(Value),
}

/// Assembles a streamed message from its events.
#[derive(Default)]
struct TurnBuilder {
    slots: Vec<(u64, Slot)>,
    stop: Option<String>,
    usage: Usage,
}

impl TurnBuilder {
    /// Applies one event; returns answer text to show, if any.
    fn feed(&mut self, ev: &Value) -> Result<Option<String>, ProviderError> {
        let index = ev["index"].as_u64().unwrap_or(0);
        match ev["type"].as_str().unwrap_or_default() {
            "message_start" => {
                let u = &ev["message"]["usage"];
                self.usage.input_tokens = [
                    "input_tokens",
                    "cache_read_input_tokens",
                    "cache_creation_input_tokens",
                ]
                .iter()
                .filter_map(|k| u[k].as_u64())
                .sum();
            }
            "content_block_start" => {
                let block = &ev["content_block"];
                let slot = match block["type"].as_str().unwrap_or_default() {
                    "text" => Slot::Text(block["text"].as_str().unwrap_or_default().to_string()),
                    "tool_use" => Slot::Tool {
                        id: block["id"].as_str().unwrap_or_default().to_string(),
                        name: block["name"].as_str().unwrap_or_default().to_string(),
                        json: String::new(),
                    },
                    _ => Slot::Raw(block.clone()),
                };
                self.slots.push((index, slot));
            }
            "content_block_delta" => {
                let delta = &ev["delta"];
                let Some((_, slot)) = self.slots.iter_mut().rev().find(|(i, _)| *i == index) else {
                    return Ok(None);
                };
                match (delta["type"].as_str().unwrap_or_default(), slot) {
                    ("text_delta", Slot::Text(t)) => {
                        let piece = delta["text"].as_str().unwrap_or_default();
                        t.push_str(piece);
                        return Ok(Some(piece.to_string()));
                    }
                    ("input_json_delta", Slot::Tool { json, .. }) => {
                        json.push_str(delta["partial_json"].as_str().unwrap_or_default());
                    }
                    ("thinking_delta", Slot::Raw(v)) => {
                        let mut s = v["thinking"].as_str().unwrap_or_default().to_string();
                        s.push_str(delta["thinking"].as_str().unwrap_or_default());
                        v["thinking"] = json!(s);
                    }
                    ("signature_delta", Slot::Raw(v)) => {
                        v["signature"] = delta["signature"].clone();
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(s) = ev["delta"]["stop_reason"].as_str() {
                    self.stop = Some(s.to_string());
                }
                if let Some(n) = ev["usage"]["output_tokens"].as_u64() {
                    self.usage.output_tokens = n;
                }
            }
            "error" => {
                let message = ev["error"]["message"]
                    .as_str()
                    .unwrap_or("stream error")
                    .to_string();
                return Err(match ev["error"]["type"].as_str() {
                    Some("overloaded_error" | "api_error") => ProviderError::Server(message),
                    Some("rate_limit_error") => ProviderError::RateLimited(message),
                    _ => ProviderError::Rejected(message),
                });
            }
            _ => {}
        }
        Ok(None)
    }

    fn finish(self) -> TurnOut {
        // After a server side fallback, only text from before the last
        // `fallback` block is valid history; drop the other blocks there
        // and the marker itself.
        let boundary = self
            .slots
            .iter()
            .rposition(|(_, s)| matches!(s, Slot::Raw(v) if v["type"] == "fallback"));
        let mut blocks = Vec::new();
        let mut bad_input = Vec::new();
        for (pos, (_, slot)) in self.slots.into_iter().enumerate() {
            let before = boundary.is_some_and(|b| pos <= b);
            match slot {
                Slot::Text(t) => blocks.push(Block::Text(t)),
                _ if before => {}
                Slot::Tool { id, name, json } => {
                    let input = parse_input(&json);
                    if input.is_none() {
                        bad_input.push(id.clone());
                    }
                    blocks.push(Block::ToolUse {
                        id,
                        name,
                        input: input.unwrap_or_else(|| json!({})),
                    });
                }
                Slot::Raw(v) => blocks.push(Block::Opaque(v)),
            }
        }
        let stop = match self.stop.as_deref() {
            Some("end_turn") | Some("stop_sequence") => Stop::EndTurn,
            Some("tool_use") => Stop::ToolUse,
            Some("max_tokens") => Stop::MaxTokens,
            Some("refusal") => Stop::Refusal,
            _ => Stop::Other,
        };
        TurnOut {
            blocks,
            stop,
            usage: self.usage,
            bad_input,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(events: &[Value]) -> (TurnOut, String) {
        let mut b = TurnBuilder::default();
        let mut text = String::new();
        for e in events {
            if let Some(t) = b.feed(e).unwrap() {
                text.push_str(&t);
            }
        }
        (b.finish(), text)
    }

    #[test]
    fn assembles_text_thinking_and_tool_use() {
        let (out, text) = run(&[
            json!({"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":5}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hm"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig"}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Let me "}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"look."}}),
            json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t1","name":"list_objects","input":{}}}),
            json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"sch"}}),
            json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"ema\":\"public\"}"}}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":42}}),
        ]);
        assert_eq!(text, "Let me look.");
        assert_eq!(out.stop, Stop::ToolUse);
        assert_eq!(
            out.usage,
            Usage {
                input_tokens: 15,
                output_tokens: 42
            }
        );
        assert_eq!(
            out.blocks[0],
            Block::Opaque(json!({"type":"thinking","thinking":"hm","signature":"sig"}))
        );
        assert_eq!(
            out.blocks[2],
            Block::ToolUse {
                id: "t1".into(),
                name: "list_objects".into(),
                input: json!({"schema":"public"})
            }
        );
        assert!(out.bad_input.is_empty());
    }

    #[test]
    fn invalid_tool_json_is_flagged_not_run() {
        let (out, _) = run(&[
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"describe_object","input":{}}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"name\": \"us"}}),
            json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"}}),
        ]);
        assert_eq!(out.stop, Stop::MaxTokens);
        assert_eq!(out.bad_input, vec!["t1".to_string()]);
    }

    #[test]
    fn keeps_only_text_before_a_fallback() {
        let (out, _) = run(&[
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":"partial"}}),
            json!({"type":"content_block_start","index":2,"content_block":{"type":"fallback","from":{},"to":{}}}),
            json!({"type":"content_block_start","index":3,"content_block":{"type":"text","text":"rest"}}),
        ]);
        assert_eq!(
            out.blocks,
            vec![Block::Text("partial".into()), Block::Text("rest".into())]
        );
    }
}
