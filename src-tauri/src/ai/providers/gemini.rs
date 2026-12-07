//! Gemini API (`generateContent`) over raw HTTP: streamed as server sent
//! events, with DH Studio's tools as function declarations.

use super::sse::SseBuffer;
use super::{
    status_error, Block, ModelList, Msg, ProviderError, Role, Stop, TurnOut, TurnRequest, Usage,
};
use crate::ai::events::ModelView;
use crate::ai::settings::ProviderConfig;
use futures_util::StreamExt;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

const BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
/// The key in an `Opaque` block that carries a function call's thought
/// signature, which Gemini needs back with that call on the next request.
const SIGNATURE: &str = "gemini_signature";
/// Words in a model id that mark it as a preview or a special purpose
/// model, never the preselected default.
const NOT_DEFAULT: [&str; 8] = [
    "preview",
    "exp",
    "tts",
    "image",
    "live",
    "embedding",
    "lite",
    "audio",
];

pub async fn stream_turn(
    cfg: &ProviderConfig,
    key: &str,
    req: TurnRequest<'_>,
    on_text: &mut (dyn FnMut(&str) + Send),
) -> Result<TurnOut, ProviderError> {
    let model = cfg.model.as_deref().unwrap_or_default();
    let resp = super::http()
        .post(format!(
            "{BASE}/models/{model}:streamGenerateContent?alt=sse"
        ))
        .header("x-goog-api-key", key)
        .json(&request_body(&req))
        .send()
        .await
        .map_err(|e| ProviderError::Unreachable(e.to_string()))?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(gemini_error(status.as_u16(), &text));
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

/// The Gemini models this key can chat with.
pub async fn list_models(cfg: &ProviderConfig, key: &str) -> Result<ModelList, ProviderError> {
    let resp = super::http()
        .get(format!("{BASE}/models?pageSize=1000"))
        .header("x-goog-api-key", key)
        .send()
        .await
        .map_err(|e| ProviderError::Unreachable(e.to_string()))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(gemini_error(status.as_u16(), &text));
    }
    let body: Value = serde_json::from_str(&text)
        .map_err(|_| ProviderError::Unreachable("The model list was not JSON.".into()))?;
    Ok(pick(&body, cfg.model.as_deref()))
}

/// Gemini answers a bad key with 400 `INVALID_ARGUMENT`, not 401.
fn gemini_error(status: u16, body: &str) -> ProviderError {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let bad_key = v["error"]["details"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|d| d["reason"] == "API_KEY_INVALID")
        || v["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("API key not valid"));
    match status_error(status, body) {
        ProviderError::Rejected(m) if bad_key => ProviderError::KeyRejected(m),
        other => other,
    }
}

/// The version number after `gemini-`, for picking the newest.
fn version(id: &str) -> f32 {
    id.strip_prefix("gemini-")
        .and_then(|rest| rest.split('-').next())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0)
}

/// The list and its default: the saved model when offered, else the newest
/// stable Pro, else the newest stable model, else the first.
fn pick(body: &Value, saved: Option<&str>) -> ModelList {
    let models: Vec<ModelView> = body["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| {
            m["supportedGenerationMethods"]
                .as_array()
                .is_some_and(|ms| ms.iter().any(|x| x == "generateContent"))
        })
        .filter_map(|m| {
            let id = m["name"].as_str()?.strip_prefix("models/")?;
            id.starts_with("gemini-").then(|| ModelView {
                id: id.to_string(),
                label: m["displayName"].as_str().unwrap_or(id).to_string(),
            })
        })
        .collect();
    let mut stable: Vec<&str> = models
        .iter()
        .map(|m| m.id.as_str())
        .filter(|id| !NOT_DEFAULT.iter().any(|w| id.contains(w)))
        .collect();
    stable.sort_by(|a, b| {
        version(b)
            .total_cmp(&version(a))
            .then_with(|| b.contains("pro").cmp(&a.contains("pro")))
    });
    let default = saved
        .filter(|s| models.iter().any(|m| m.id == *s))
        .or_else(|| {
            let newest = version(stable.first()?);
            stable
                .iter()
                .find(|id| version(id) == newest && id.contains("pro"))
                .or(stable.first())
                .copied()
        })
        .or(models.first().map(|m| m.id.as_str()))
        .unwrap_or_default()
        .to_string();
    ModelList { models, default }
}

fn request_body(req: &TurnRequest<'_>) -> Value {
    let declarations: Vec<Value> = req
        .tools
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "parametersJsonSchema": t.schema,
            })
        })
        .collect();
    let mut body = json!({
        "systemInstruction": { "parts": [{ "text": req.system }] },
        "contents": contents(req.messages),
    });
    if !declarations.is_empty() {
        body["tools"] = json!([{ "functionDeclarations": declarations }]);
    }
    body
}

/// The neutral transcript as Gemini contents. A function response names
/// its function, so call names are looked up by id; signatures go back on
/// the calls they came with.
fn contents(msgs: &[Msg]) -> Vec<Value> {
    let mut names: HashMap<&str, &str> = HashMap::new();
    let mut signatures: HashMap<&str, &Value> = HashMap::new();
    for b in msgs.iter().flat_map(|m| &m.blocks) {
        match b {
            Block::ToolUse { id, name, .. } => {
                names.insert(id, name);
            }
            Block::Opaque(v) => {
                if let Some(id) = v[SIGNATURE]["id"].as_str() {
                    signatures.insert(id, &v[SIGNATURE]["signature"]);
                }
            }
            _ => {}
        }
    }
    msgs.iter()
        .filter_map(|msg| {
            let mut parts: Vec<Value> = Vec::new();
            for b in &msg.blocks {
                match b {
                    Block::Text(t) if !t.is_empty() => parts.push(json!({ "text": t })),
                    Block::ToolUse { id, name, input } => {
                        let mut part = json!({
                            "functionCall": { "id": id, "name": name, "args": input },
                        });
                        if let Some(sig) = signatures.get(id.as_str()) {
                            part["thoughtSignature"] = (*sig).clone();
                        }
                        parts.push(part);
                    }
                    Block::ToolResult { id, content, .. } => {
                        let response = match serde_json::from_str::<Value>(content) {
                            Ok(v @ Value::Object(_)) => v,
                            Ok(v) => json!({ "result": v }),
                            Err(_) => json!({ "result": content }),
                        };
                        parts.push(json!({
                            "functionResponse": {
                                "id": id,
                                "name": names.get(id.as_str()).copied().unwrap_or_default(),
                                "response": response,
                            },
                        }));
                    }
                    _ => {}
                }
            }
            // Function responses go before any text you added after them.
            parts.sort_by_key(|p| p.get("functionResponse").is_none());
            let role = match msg.role {
                Role::User => "user",
                Role::Assistant => "model",
            };
            (!parts.is_empty()).then(|| json!({ "role": role, "parts": parts }))
        })
        .collect()
}

/// Assembles a streamed response from its chunks. Gemini sends each
/// function call whole, so only text streams.
#[derive(Default)]
struct TurnBuilder {
    text: String,
    calls: Vec<(String, String, Value, Option<Value>)>,
    finish: Option<String>,
    blocked: bool,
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
        if ev["promptFeedback"]["blockReason"].is_string() {
            self.blocked = true;
        }
        let u = &ev["usageMetadata"];
        if u.is_object() {
            self.usage = Usage {
                input_tokens: u["promptTokenCount"].as_u64().unwrap_or(0),
                output_tokens: ["candidatesTokenCount", "thoughtsTokenCount"]
                    .iter()
                    .filter_map(|k| u[k].as_u64())
                    .sum(),
            };
        }
        let Some(cand) = ev["candidates"].as_array().and_then(|c| c.first()) else {
            return Ok(None);
        };
        if let Some(f) = cand["finishReason"].as_str() {
            self.finish = Some(f.to_string());
        }
        let mut shown = String::new();
        for part in cand["content"]["parts"].as_array().into_iter().flatten() {
            if let Some(call) = part.get("functionCall") {
                let id = call["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("gemini_call_{}", self.calls.len()));
                self.calls.push((
                    id,
                    call["name"].as_str().unwrap_or_default().to_string(),
                    call["args"].clone(),
                    part.get("thoughtSignature").cloned(),
                ));
            } else if part["thought"] != true {
                if let Some(t) = part["text"].as_str() {
                    shown.push_str(t);
                }
            }
        }
        self.text.push_str(&shown);
        Ok((!shown.is_empty()).then_some(shown))
    }

    fn finish(self) -> TurnOut {
        let mut blocks = Vec::new();
        if !self.text.is_empty() {
            blocks.push(Block::Text(self.text));
        }
        let has_calls = !self.calls.is_empty();
        let mut bad_input = Vec::new();
        for (id, name, args, signature) in self.calls {
            if let Some(sig) = signature {
                blocks.push(Block::Opaque(
                    json!({ SIGNATURE: { "id": id, "signature": sig } }),
                ));
            }
            let input = match args {
                Value::Object(_) => args,
                Value::Null => Value::Object(Map::new()),
                _ => {
                    bad_input.push(id.clone());
                    json!({})
                }
            };
            blocks.push(Block::ToolUse { id, name, input });
        }
        let stop = match self.finish.as_deref() {
            _ if self.blocked => Stop::Refusal,
            Some("MAX_TOKENS") => Stop::MaxTokens,
            Some(
                "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII"
                | "IMAGE_SAFETY",
            ) => Stop::Refusal,
            _ if has_calls => Stop::ToolUse,
            Some("STOP") => Stop::EndTurn,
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
    fn assembles_text_calls_signatures_and_usage() {
        let (out, text) = run(&[
            json!({"candidates":[{"content":{"role":"model","parts":[{"text":"hidden","thought":true},{"text":"Let me "}]}}]}),
            json!({"candidates":[{"content":{"role":"model","parts":[{"text":"look."},{"functionCall":{"name":"list_objects","args":{"schema":"public"}},"thoughtSignature":"sig"}]},"finishReason":"STOP"}],
                   "usageMetadata":{"promptTokenCount":20,"candidatesTokenCount":7,"thoughtsTokenCount":3}}),
        ]);
        assert_eq!(text, "Let me look.");
        assert_eq!(out.stop, Stop::ToolUse);
        assert_eq!(
            out.usage,
            Usage {
                input_tokens: 20,
                output_tokens: 10
            }
        );
        assert_eq!(out.blocks[0], Block::Text("Let me look.".into()));
        assert_eq!(
            out.blocks[2],
            Block::ToolUse {
                id: "gemini_call_0".into(),
                name: "list_objects".into(),
                input: json!({"schema":"public"})
            }
        );
        // The signature goes back on its call, and the response names it.
        let msgs = vec![
            Msg {
                role: Role::Assistant,
                blocks: out.blocks,
            },
            Msg {
                role: Role::User,
                blocks: vec![
                    Block::Text("then count them".into()),
                    Block::ToolResult {
                        id: "gemini_call_0".into(),
                        content: "[1,2]".into(),
                        is_error: false,
                    },
                ],
            },
        ];
        let c = contents(&msgs);
        assert_eq!(c[0]["role"], "model");
        assert_eq!(c[0]["parts"][1]["thoughtSignature"], "sig");
        assert_eq!(c[0]["parts"].as_array().unwrap().len(), 2);
        let resp = &c[1]["parts"][0]["functionResponse"];
        assert_eq!(resp["name"], "list_objects");
        assert_eq!(resp["response"], json!({"result":[1,2]}));
        assert_eq!(c[1]["parts"][1]["text"], "then count them");
    }

    #[test]
    fn a_blocked_prompt_is_a_refusal_and_a_bad_key_says_so() {
        let (out, _) = run(&[json!({"promptFeedback":{"blockReason":"SAFETY"}})]);
        assert_eq!(out.stop, Stop::Refusal);
        let body = r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}"#;
        assert!(matches!(
            gemini_error(400, body),
            ProviderError::KeyRejected(_)
        ));
        assert!(matches!(
            gemini_error(400, r#"{"error":{"message":"bad schema"}}"#),
            ProviderError::Rejected(_)
        ));
    }

    #[test]
    fn prefers_the_newest_stable_pro() {
        let m = |id: &str| json!({"name": format!("models/{id}"), "displayName": id, "supportedGenerationMethods":["generateContent"]});
        let body = json!({"models":[
            m("gemini-2.5-flash"), m("gemini-2.5-pro"), m("gemini-3.0-flash"),
            m("gemini-3.0-pro"), m("gemini-3.5-pro-preview"), m("gemini-3.0-flash-lite"),
            {"name":"models/text-embedding-004","supportedGenerationMethods":["embedContent"]},
        ]});
        let list = pick(&body, None);
        assert_eq!(list.models.len(), 6);
        assert_eq!(list.default, "gemini-3.0-pro");
        assert_eq!(
            pick(&body, Some("gemini-2.5-flash")).default,
            "gemini-2.5-flash"
        );
    }
}
