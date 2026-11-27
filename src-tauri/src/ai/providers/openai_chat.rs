//! OpenAI Chat Completions over raw HTTP, for OpenAI itself and for any
//! OpenAI compatible base URL (a local model server, a gateway): streamed,
//! with DH Studio's tools as function tools.

use super::sse::SseBuffer;
use super::{
    parse_input, status_error, Block, ModelList, Msg, ProviderError, Role, Stop, TurnOut,
    TurnRequest, Usage,
};
use crate::ai::events::ModelView;
use crate::ai::settings::{ApiKind, ProviderConfig};
use futures_util::StreamExt;
use serde_json::{json, Value};

const OPENAI_BASE: &str = "https://api.openai.com/v1";
/// Words in an OpenAI model id that mark it as not a chat model.
const NOT_CHAT: [&str; 10] = [
    "audio",
    "realtime",
    "tts",
    "transcribe",
    "image",
    "search",
    "embedding",
    "instruct",
    "moderation",
    "dall-e",
];

fn base_url(cfg: &ProviderConfig) -> String {
    match cfg.api {
        Some(ApiKind::OpenaiCompat) => cfg
            .base_url
            .as_deref()
            .unwrap_or_default()
            .trim()
            .trim_end_matches('/')
            .to_string(),
        _ => OPENAI_BASE.to_string(),
    }
}

/// An OpenAI compatible server may take no key at all.
fn authed(req: reqwest::RequestBuilder, key: Option<&str>) -> reqwest::RequestBuilder {
    match key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => req.bearer_auth(k),
        None => req,
    }
}

pub async fn stream_turn(
    cfg: &ProviderConfig,
    key: Option<&str>,
    req: TurnRequest<'_>,
    on_text: &mut (dyn FnMut(&str) + Send),
) -> Result<TurnOut, ProviderError> {
    let model = cfg.model.as_deref().unwrap_or_default();
    let resp = authed(
        super::http().post(format!("{}/chat/completions", base_url(cfg))),
        key,
    )
    .json(&request_body(model, &req))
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
            if data.trim() == "[DONE]" {
                return Ok(turn.finish());
            }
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

/// The models this key or server offers. OpenAI lists every model it has,
/// so only chat models are kept there; a compatible server's list is taken
/// as it is.
pub async fn list_models(
    cfg: &ProviderConfig,
    key: Option<&str>,
) -> Result<ModelList, ProviderError> {
    let resp = authed(super::http().get(format!("{}/models", base_url(cfg))), key)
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
    let compat = cfg.api == Some(ApiKind::OpenaiCompat);
    Ok(pick(&body, compat, cfg.model.as_deref()))
}

fn is_chat_model(id: &str) -> bool {
    let chat_family = id.starts_with("gpt-")
        || id.starts_with("chatgpt-")
        || (id.starts_with('o') && id[1..].starts_with(|c: char| c.is_ascii_digit()));
    chat_family && !NOT_CHAT.iter().any(|w| id.contains(w))
}

/// The list and its default: the saved model when offered, else (OpenAI)
/// the newest full size chat model, else the first.
fn pick(body: &Value, compat: bool, saved: Option<&str>) -> ModelList {
    let mut found: Vec<(String, u64)> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            Some((
                m["id"].as_str()?.to_string(),
                m["created"].as_u64().unwrap_or(0),
            ))
        })
        .filter(|(id, _)| compat || is_chat_model(id))
        .collect();
    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
    let default = saved
        .filter(|s| ids.contains(s))
        .or_else(|| {
            (!compat)
                .then(|| {
                    ids.iter()
                        .find(|id| {
                            id.starts_with("gpt-") && !id.contains("mini") && !id.contains("nano")
                        })
                        .copied()
                })
                .flatten()
        })
        .or(ids.first().copied())
        .unwrap_or_default()
        .to_string();
    ModelList {
        models: found
            .iter()
            .map(|(id, _)| ModelView {
                id: id.clone(),
                label: id.clone(),
            })
            .collect(),
        default,
    }
}

fn request_body(model: &str, req: &TurnRequest<'_>) -> Value {
    let mut messages = vec![json!({ "role": "system", "content": req.system })];
    for msg in req.messages {
        messages.extend(message_json(msg));
    }
    let mut body = json!({
        "model": model,
        "stream": true,
        "stream_options": { "include_usage": true },
        "messages": messages,
    });
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.schema,
                    },
                })
            })
            .collect();
    }
    body
}

/// One neutral message as Chat Completions messages: tool results become
/// `tool` messages, placed before any text you added after them.
fn message_json(msg: &Msg) -> Vec<Value> {
    let text = msg
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Text(t) if !t.is_empty() => Some(t.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    match msg.role {
        Role::User => {
            let mut out: Vec<Value> = msg
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::ToolResult { id, content, .. } => Some(json!({
                        "role": "tool",
                        "tool_call_id": id,
                        "content": content,
                    })),
                    _ => None,
                })
                .collect();
            if !text.is_empty() {
                out.push(json!({ "role": "user", "content": text }));
            }
            out
        }
        Role::Assistant => {
            let calls: Vec<Value> = msg
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::ToolUse { id, name, input } => Some(json!({
                        "id": id,
                        "type": "function",
                        "function": { "name": name, "arguments": input.to_string() },
                    })),
                    _ => None,
                })
                .collect();
            let mut m = json!({
                "role": "assistant",
                "content": if text.is_empty() { Value::Null } else { json!(text) },
            });
            if !calls.is_empty() {
                m["tool_calls"] = json!(calls);
            }
            vec![m]
        }
    }
}

/// One function call while its arguments stream in.
struct Call {
    index: u64,
    id: String,
    name: String,
    args: String,
}

/// Assembles a streamed completion from its chunks.
#[derive(Default)]
struct TurnBuilder {
    text: String,
    calls: Vec<Call>,
    finish: Option<String>,
    usage: Usage,
}

impl TurnBuilder {
    /// Applies one chunk; returns answer text to show, if any.
    fn feed(&mut self, ev: &Value) -> Result<Option<String>, ProviderError> {
        if let Some(err) = ev.get("error").filter(|e| e.is_object()) {
            let message = err["message"]
                .as_str()
                .unwrap_or("stream error")
                .to_string();
            return Err(ProviderError::Server(message));
        }
        if let Some(u) = ev.get("usage").filter(|u| u.is_object()) {
            self.usage = Usage {
                input_tokens: u["prompt_tokens"].as_u64().unwrap_or(0),
                output_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
            };
        }
        let Some(choice) = ev["choices"].as_array().and_then(|c| c.first()) else {
            return Ok(None);
        };
        if let Some(f) = choice["finish_reason"].as_str() {
            self.finish = Some(f.to_string());
        }
        let delta = &choice["delta"];
        for tc in delta["tool_calls"].as_array().into_iter().flatten() {
            let index = tc["index"].as_u64().unwrap_or(self.calls.len() as u64);
            let pos = match self.calls.iter().position(|c| c.index == index) {
                Some(p) => p,
                None => {
                    self.calls.push(Call {
                        index,
                        id: String::new(),
                        name: String::new(),
                        args: String::new(),
                    });
                    self.calls.len() - 1
                }
            };
            let call = &mut self.calls[pos];
            if let Some(id) = tc["id"].as_str().filter(|s| !s.is_empty()) {
                call.id = id.to_string();
            }
            if let Some(name) = tc["function"]["name"].as_str() {
                call.name.push_str(name);
            }
            call.args
                .push_str(tc["function"]["arguments"].as_str().unwrap_or_default());
        }
        match delta["content"].as_str().filter(|t| !t.is_empty()) {
            Some(piece) => {
                self.text.push_str(piece);
                Ok(Some(piece.to_string()))
            }
            None => Ok(None),
        }
    }

    fn finish(self) -> TurnOut {
        let mut blocks = Vec::new();
        if !self.text.is_empty() {
            blocks.push(Block::Text(self.text));
        }
        let has_calls = !self.calls.is_empty();
        let mut bad_input = Vec::new();
        for (n, call) in self.calls.into_iter().enumerate() {
            // Some compatible servers send no id; the reply needs one.
            let id = if call.id.is_empty() {
                format!("call_{n}")
            } else {
                call.id
            };
            let input = parse_input(&call.args);
            if input.is_none() {
                bad_input.push(id.clone());
            }
            blocks.push(Block::ToolUse {
                id,
                name: call.name,
                input: input.unwrap_or_else(|| json!({})),
            });
        }
        let stop = match self.finish.as_deref() {
            Some("length") => Stop::MaxTokens,
            Some("content_filter") => Stop::Refusal,
            _ if has_calls => Stop::ToolUse,
            Some("stop") => Stop::EndTurn,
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
    fn assembles_text_tool_calls_and_usage() {
        let (out, text) = run(&[
            json!({"choices":[{"index":0,"delta":{"role":"assistant","content":"Let me "}}]}),
            json!({"choices":[{"index":0,"delta":{"content":"look."}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"list_objects","arguments":""}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"sch"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"ema\":\"public\"}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
            json!({"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":30}}),
        ]);
        assert_eq!(text, "Let me look.");
        assert_eq!(out.stop, Stop::ToolUse);
        assert_eq!(
            out.usage,
            Usage {
                input_tokens: 12,
                output_tokens: 30
            }
        );
        assert_eq!(out.blocks[0], Block::Text("Let me look.".into()));
        assert_eq!(
            out.blocks[1],
            Block::ToolUse {
                id: "c1".into(),
                name: "list_objects".into(),
                input: json!({"schema":"public"})
            }
        );
    }

    #[test]
    fn a_missing_id_gets_one_and_bad_json_is_flagged() {
        let (out, _) = run(&[
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"describe_object","arguments":"{\"name\": \"us"}}]},"finish_reason":"length"}]}),
        ]);
        assert_eq!(out.stop, Stop::MaxTokens);
        assert_eq!(out.bad_input, vec!["call_0".to_string()]);
    }

    #[test]
    fn tool_results_come_before_your_text() {
        let msg = Msg {
            role: Role::User,
            blocks: vec![
                Block::ToolResult {
                    id: "c1".into(),
                    content: "{}".into(),
                    is_error: false,
                },
                Block::Text("and also".into()),
            ],
        };
        let out = message_json(&msg);
        assert_eq!(out[0]["role"], "tool");
        assert_eq!(out[0]["tool_call_id"], "c1");
        assert_eq!(out[1], json!({"role":"user","content":"and also"}));
        let reply = message_json(&Msg {
            role: Role::Assistant,
            blocks: vec![Block::ToolUse {
                id: "c1".into(),
                name: "list_objects".into(),
                input: json!({}),
            }],
        });
        assert_eq!(reply[0]["content"], Value::Null);
        assert_eq!(reply[0]["tool_calls"][0]["function"]["arguments"], "{}");
    }

    #[test]
    fn openai_keeps_chat_models_and_prefers_the_newest_full_size() {
        let body = json!({"data":[
            {"id":"gpt-old","created":1},
            {"id":"gpt-new-mini","created":9},
            {"id":"gpt-new","created":8},
            {"id":"text-embedding-3-large","created":10},
            {"id":"gpt-new-realtime","created":11},
            {"id":"o4","created":5},
        ]});
        let list = pick(&body, false, None);
        let ids: Vec<&str> = list.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["gpt-new-mini", "gpt-new", "o4", "gpt-old"]);
        assert_eq!(list.default, "gpt-new");
        assert_eq!(pick(&body, false, Some("o4")).default, "o4");
        let compat = pick(
            &json!({"data":[{"id":"llama"},{"id":"qwen"}]}),
            true,
            Some("gone"),
        );
        assert_eq!(compat.models.len(), 2);
        assert_eq!(compat.default, "llama");
    }
}
