//! Claude Code's stream JSON output, one line at a time, mapped to
//! `ChatEvent`s. Pure: no process, no I/O, so every shape is testable.
//!
//! Reply text streams through `stream_event` lines (`--include-partial-
//! messages`). The whole `assistant` message that follows is ignored once
//! its text streamed; one that never streamed (a sign in error, an older
//! CLI) is shown from the whole message instead.

use super::launch::is_ours;
use crate::ai::agent::driver::ChatEvent;
use crate::ai::events::ChatUsage;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// One line, read.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Event(ChatEvent),
    /// The answer to a control request DH Studio sent.
    ControlResponse {
        request_id: String,
        ok: bool,
        response: Value,
    },
    /// The CLI asks whether a tool may run.
    PermissionRequest {
        request_id: String,
        tool: String,
        input: Value,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Block {
    Text,
    Thinking,
    Other,
}

#[derive(Default)]
pub struct Parser {
    /// The content blocks of the message that is streaming, by index.
    blocks: HashMap<u64, Block>,
    message: Option<String>,
    /// Messages whose content already streamed.
    streamed: HashSet<String>,
}

impl Parser {
    pub fn parse(&mut self, line: &str) -> Vec<Line> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return vec![ev(ChatEvent::Unparsed {
                kind: "not_json".into(),
            })];
        };
        match v["type"].as_str().unwrap_or_default() {
            "system" => match v["subtype"].as_str() {
                Some("init") => v["session_id"]
                    .as_str()
                    .map(|id| vec![ev(ChatEvent::SessionId(id.to_string()))])
                    .unwrap_or_default(),
                _ => Vec::new(),
            },
            "stream_event" => self.stream_event(&v["event"]),
            "assistant" => self.whole_message(&v["message"]),
            "user" => tool_results(&v["message"]),
            "result" => vec![ev(turn_end(&v))],
            "control_response" => {
                let r = &v["response"];
                vec![Line::ControlResponse {
                    request_id: r["request_id"].as_str().unwrap_or_default().to_string(),
                    ok: r["subtype"] == "success",
                    response: r["response"].clone(),
                }]
            }
            "control_request" if v["request"]["subtype"] == "can_use_tool" => {
                vec![Line::PermissionRequest {
                    request_id: v["request_id"].as_str().unwrap_or_default().to_string(),
                    tool: v["request"]["tool_name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    input: v["request"]["input"].clone(),
                }]
            }
            "rate_limit_event" | "control_request" | "control_cancel_request" | "keep_alive" => {
                Vec::new()
            }
            other => vec![ev(ChatEvent::Unparsed {
                kind: other.to_string(),
            })],
        }
    }

    fn stream_event(&mut self, e: &Value) -> Vec<Line> {
        let index = e["index"].as_u64().unwrap_or_default();
        match e["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.blocks.clear();
                self.message = e["message"]["id"].as_str().map(str::to_string);
                Vec::new()
            }
            "content_block_start" => {
                let block = &e["content_block"];
                self.mark_streamed();
                match block["type"].as_str() {
                    Some("text") => {
                        self.blocks.insert(index, Block::Text);
                        let mut out = vec![ev(ChatEvent::ReplyStart)];
                        if let Some(t) = block["text"].as_str().filter(|t| !t.is_empty()) {
                            out.push(ev(ChatEvent::ReplyDelta(t.to_string())));
                        }
                        out
                    }
                    Some("tool_use" | "server_tool_use" | "mcp_tool_use") => {
                        self.blocks.insert(index, Block::Other);
                        vec![ev(tool_use(block))]
                    }
                    Some("thinking" | "redacted_thinking") => {
                        self.blocks.insert(index, Block::Thinking);
                        vec![ev(ChatEvent::ThinkingStart)]
                    }
                    _ => {
                        self.blocks.insert(index, Block::Other);
                        Vec::new()
                    }
                }
            }
            "content_block_delta" => match (self.blocks.get(&index), e["delta"]["type"].as_str()) {
                (Some(Block::Text), Some("text_delta")) => e["delta"]["text"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .map(|t| vec![ev(ChatEvent::ReplyDelta(t.to_string()))])
                    .unwrap_or_default(),
                (Some(Block::Thinking), Some("thinking_delta")) => e["delta"]["thinking"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .map(|t| vec![ev(ChatEvent::ThinkingDelta(t.to_string()))])
                    .unwrap_or_default(),
                _ => Vec::new(),
            },
            "content_block_stop" => match self.blocks.remove(&index) {
                Some(Block::Text) => vec![ev(ChatEvent::ReplyEnd)],
                Some(Block::Thinking) => vec![ev(ChatEvent::ThinkingEnd)],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn mark_streamed(&mut self) {
        if let Some(id) = &self.message {
            self.streamed.insert(id.clone());
        }
    }

    fn whole_message(&mut self, m: &Value) -> Vec<Line> {
        if m["id"].as_str().is_some_and(|id| self.streamed.remove(id)) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for block in m["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") => {
                    if let Some(t) = block["text"].as_str().filter(|t| !t.is_empty()) {
                        out.push(ev(ChatEvent::ReplyStart));
                        out.push(ev(ChatEvent::ReplyDelta(t.to_string())));
                        out.push(ev(ChatEvent::ReplyEnd));
                    }
                }
                Some("tool_use" | "server_tool_use" | "mcp_tool_use") => {
                    out.push(ev(tool_use(block)))
                }
                Some("thinking" | "redacted_thinking") => {
                    out.push(ev(ChatEvent::ThinkingStart));
                    if let Some(t) = block["thinking"].as_str().filter(|t| !t.is_empty()) {
                        out.push(ev(ChatEvent::ThinkingDelta(t.to_string())));
                    }
                    out.push(ev(ChatEvent::ThinkingEnd));
                }
                _ => {}
            }
        }
        out
    }
}

fn ev(e: ChatEvent) -> Line {
    Line::Event(e)
}

fn tool_use(block: &Value) -> ChatEvent {
    let name = block["name"].as_str().unwrap_or_default().to_string();
    ChatEvent::ToolUse {
        id: block["id"].as_str().unwrap_or_default().to_string(),
        ours: is_ours(&name),
        name,
    }
}

fn tool_results(m: &Value) -> Vec<Line> {
    m["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "tool_result")
        .map(|b| {
            ev(ChatEvent::ToolResult {
                id: b["tool_use_id"].as_str().unwrap_or_default().to_string(),
                is_error: b["is_error"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

/// `result` ends a turn: usage summed over input, cache and output, the
/// largest context window any model reported, and the cost.
fn turn_end(v: &Value) -> ChatEvent {
    let u = &v["usage"];
    let tokens = |k: &str| u[k].as_u64().unwrap_or(0);
    let used = tokens("input_tokens")
        + tokens("cache_creation_input_tokens")
        + tokens("cache_read_input_tokens")
        + tokens("output_tokens");
    let window = v["modelUsage"]
        .as_object()
        .and_then(|m| m.values().filter_map(|x| x["contextWindow"].as_u64()).max());
    let usage = (u.is_object() && used > 0).then_some(ChatUsage {
        used,
        window,
        cost: v["total_cost_usd"].as_f64(),
    });
    let error = v["is_error"].as_bool().unwrap_or(false).then(|| {
        v["result"]
            .as_str()
            .filter(|r| !r.trim().is_empty())
            .or(v["subtype"].as_str())
            .unwrap_or("The agent reported an error.")
            .to_string()
    });
    ChatEvent::TurnEnd { usage, error }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(lines: &[&str]) -> Vec<Line> {
        let mut p = Parser::default();
        lines.iter().flat_map(|l| p.parse(l)).collect()
    }

    #[test]
    fn a_streamed_reply_arrives_once_in_deltas() {
        let out = events(&[
            r#"{"type":"system","subtype":"init","session_id":"s1","tools":[]}"#,
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m1"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"lo"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Hello"}]}}"#,
            r#"{"type":"rate_limit_event"}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":2,"cache_read_input_tokens":8,"output_tokens":4},"total_cost_usd":0.01,"modelUsage":{"m":{"contextWindow":200000}}}"#,
        ]);
        assert_eq!(
            out,
            vec![
                ev(ChatEvent::SessionId("s1".into())),
                ev(ChatEvent::ReplyStart),
                ev(ChatEvent::ReplyDelta("Hel".into())),
                ev(ChatEvent::ReplyDelta("lo".into())),
                ev(ChatEvent::ReplyEnd),
                ev(ChatEvent::TurnEnd {
                    usage: Some(ChatUsage {
                        used: 14,
                        window: Some(200000),
                        cost: Some(0.01)
                    }),
                    error: None,
                }),
            ]
        );
    }

    #[test]
    fn thinking_streams_as_its_own_block() {
        let out = events(&[
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m4"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Look at orders"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"x"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        ]);
        assert_eq!(
            out,
            vec![
                ev(ChatEvent::ThinkingStart),
                ev(ChatEvent::ThinkingDelta("Look at orders".into())),
                ev(ChatEvent::ThinkingEnd),
            ]
        );
    }

    #[test]
    fn a_message_that_never_streamed_shows_whole_and_errors_end_the_turn() {
        let out = events(&[
            r#"{"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"Invalid API key · Please run /login"}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key · Please run /login"}"#,
        ]);
        assert_eq!(
            out[1],
            ev(ChatEvent::ReplyDelta(
                "Invalid API key · Please run /login".into()
            ))
        );
        assert_eq!(
            out[3],
            ev(ChatEvent::TurnEnd {
                usage: None,
                error: Some("Invalid API key · Please run /login".into())
            })
        );
    }

    #[test]
    fn tools_are_told_apart_and_their_results_followed() {
        let out = events(&[
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m3"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"mcp__dhstudio__open_object"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t2","name":"Bash"}}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","is_error":true}]}}"#,
            r#"{"type":"control_request","request_id":"r9","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#,
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"init","response":{"models":[]}}}"#,
            "garbage",
        ]);
        assert_eq!(
            out[0],
            ev(ChatEvent::ToolUse {
                id: "t1".into(),
                name: "mcp__dhstudio__open_object".into(),
                ours: true
            })
        );
        assert_eq!(
            out[1],
            ev(ChatEvent::ToolUse {
                id: "t2".into(),
                name: "Bash".into(),
                ours: false
            })
        );
        assert_eq!(
            out[2],
            ev(ChatEvent::ToolResult {
                id: "t2".into(),
                is_error: true
            })
        );
        assert!(
            matches!(&out[3], Line::PermissionRequest { request_id, tool, .. } if request_id == "r9" && tool == "Bash")
        );
        assert!(
            matches!(&out[4], Line::ControlResponse { request_id, ok: true, .. } if request_id == "init")
        );
        assert_eq!(
            out[5],
            ev(ChatEvent::Unparsed {
                kind: "not_json".into()
            })
        );
    }
}
