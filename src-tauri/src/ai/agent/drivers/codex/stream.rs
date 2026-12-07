//! Codex app server notifications and requests, mapped to `ChatEvent`s.
//! Pure: no process, no I/O, so every shape is testable.
//!
//! Reply text streams through `item/agentMessage/delta`; an agent message
//! that never streamed is shown whole when it completes. Every tool item
//! that is not a DH Studio MCP call is reported as a foreign tool, and one
//! that completes trips the chat's tripwire (AC-4).

use super::launch;
use crate::ai::agent::driver::ChatEvent;
use crate::ai::events::ChatUsage;
use serde_json::{json, Value};
use std::collections::HashSet;

/// The tool items Codex runs itself, with the name the chat shows.
fn own_tool(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "commandExecution" => "shell",
        "fileChange" => "apply_patch",
        "webSearch" => "web_search",
        "imageView" => "view_image",
        "imageGeneration" => "image_generation",
        "dynamicToolCall" => "dynamic_tool",
        "collabAgentToolCall" => "subagent",
        _ => return None,
    })
}

/// What a turn ended with, read from `turn/completed`.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnOutcome {
    pub status: String,
    pub message: Option<String>,
    pub error_info: Option<String>,
}

/// One notification, read.
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    Events(Vec<ChatEvent>),
    TurnStarted(String),
    TurnDone(TurnOutcome),
}

#[derive(Default)]
pub struct Mapper {
    /// Agent messages that streamed at least one delta.
    streamed: HashSet<String>,
    /// Items that already showed their start.
    started: HashSet<String>,
    usage: Option<ChatUsage>,
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// The `codexErrorInfo` of an error as a plain name, when it is one.
fn error_info(e: &Value) -> Option<String> {
    match &e["codexErrorInfo"] {
        Value::String(name) => Some(name.clone()),
        Value::Object(o) => o.keys().next().cloned(),
        _ => None,
    }
}

impl Mapper {
    pub fn notification(&mut self, method: &str, p: &Value) -> Note {
        let events = match method {
            "item/started" => self.item_started(&p["item"]),
            "item/completed" => self.item_completed(&p["item"]),
            "item/agentMessage/delta" => {
                let id = s(&p["itemId"]);
                let mut out = Vec::new();
                if self.started.insert(id.clone()) {
                    out.push(ChatEvent::ReplyStart);
                }
                self.streamed.insert(id);
                out.push(ChatEvent::ReplyDelta(s(&p["delta"])));
                out
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                let mut out = Vec::new();
                if self.started.insert(s(&p["itemId"])) {
                    out.push(ChatEvent::ThinkingStart);
                }
                out.push(ChatEvent::ThinkingDelta(s(&p["delta"])));
                out
            }
            "thread/tokenUsage/updated" => {
                let u = &p["tokenUsage"];
                if let Some(used) = u["last"]["totalTokens"].as_u64() {
                    self.usage = Some(ChatUsage {
                        used,
                        window: u["modelContextWindow"].as_u64(),
                        cost: None,
                    });
                }
                Vec::new()
            }
            "thread/started" => vec![ChatEvent::SessionId(s(&p["thread"]["id"]))],
            "turn/started" => return Note::TurnStarted(s(&p["turn"]["id"])),
            "turn/completed" => {
                let t = &p["turn"];
                return Note::TurnDone(TurnOutcome {
                    status: s(&t["status"]),
                    message: t["error"]["message"].as_str().map(str::to_string),
                    error_info: error_info(&t["error"]),
                });
            }
            // A retry the agent makes on its own is not shown; the turn's
            // final error is.
            "error" if p["willRetry"].as_bool() != Some(true) => {
                vec![ChatEvent::Notice(
                    p["error"]["message"]
                        .as_str()
                        .unwrap_or("Codex reported an error.")
                        .to_string(),
                )]
            }
            _ => Vec::new(),
        };
        Note::Events(events)
    }

    fn item_started(&mut self, item: &Value) -> Vec<ChatEvent> {
        let id = s(&item["id"]);
        let kind = item["type"].as_str().unwrap_or_default();
        let tracked = matches!(kind, "agentMessage" | "reasoning" | "mcpToolCall")
            || own_tool(kind).is_some();
        if !tracked || !self.started.insert(id.clone()) {
            return Vec::new();
        }
        match (kind, own_tool(kind)) {
            ("agentMessage", _) => vec![ChatEvent::ReplyStart],
            ("reasoning", _) => vec![ChatEvent::ThinkingStart],
            ("mcpToolCall", _) => vec![tool_use(item, id)],
            (_, Some(name)) => vec![ChatEvent::ToolUse {
                id,
                name: name.into(),
                ours: false,
            }],
            _ => Vec::new(),
        }
    }

    fn item_completed(&mut self, item: &Value) -> Vec<ChatEvent> {
        let id = s(&item["id"]);
        let kind = item["type"].as_str().unwrap_or_default();
        let mut out = self.item_started(item);
        match kind {
            "agentMessage" => {
                if !self.streamed.remove(&id) {
                    let text = s(&item["text"]);
                    if !text.is_empty() {
                        out.push(ChatEvent::ReplyDelta(text));
                    }
                }
                out.push(ChatEvent::ReplyEnd);
            }
            "reasoning" => out.push(ChatEvent::ThinkingEnd),
            "mcpToolCall" => out.push(tool_result(item, id)),
            k if own_tool(k).is_some() => out.push(tool_result(item, id)),
            _ => {}
        }
        out
    }

    /// The turn's end, with the last usage Codex reported.
    pub fn turn_end(&mut self, error: Option<String>) -> ChatEvent {
        self.streamed.clear();
        self.started.clear();
        ChatEvent::TurnEnd {
            usage: self.usage,
            error,
        }
    }
}

fn tool_use(item: &Value, id: String) -> ChatEvent {
    let (server, tool) = (s(&item["server"]), s(&item["tool"]));
    let ours = launch::is_ours(&server, &tool);
    ChatEvent::ToolUse {
        id,
        name: if ours {
            tool
        } else {
            format!("{server}/{tool}")
        },
        ours,
    }
}

/// A tool item that finished. One with no status ran to its end.
fn tool_result(item: &Value, id: String) -> ChatEvent {
    let status = item["status"].as_str();
    ChatEvent::ToolResult {
        id,
        is_error: status.is_some_and(|st| st != "completed"),
    }
}

/// The answer to a request Codex sends DH Studio: `Ok` with the result,
/// or `Err` with a JSON-RPC error message. The name is set when a tool
/// that is not DH Studio's was denied.
pub fn answer(method: &str, p: &Value) -> (Option<String>, Result<Value, String>) {
    match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            (Some("shell".into()), Ok(json!({ "decision": "decline" })))
        }
        "item/fileChange/requestApproval" | "applyPatchApproval" => (
            Some("apply_patch".into()),
            Ok(json!({ "decision": "decline" })),
        ),
        // DH Studio's own tools hold their own gates, so a question from
        // its server is accepted; any other server is declined.
        "mcpServer/elicitation/request" => {
            let server = p["serverName"].as_str().unwrap_or_default();
            if server == crate::ai::detect::MCP_SERVER_NAME {
                (
                    None,
                    Ok(json!({ "action": "accept", "content": null, "_meta": null })),
                )
            } else {
                (
                    Some(format!("{server} MCP server")),
                    Ok(json!({ "action": "decline", "content": null, "_meta": null })),
                )
            }
        }
        "item/permissions/requestApproval" => (
            Some("permissions".into()),
            Err("DH Studio allows only its own tools.".into()),
        ),
        "item/tool/requestUserInput" => (
            None,
            Err("DH Studio does not answer questions from the agent.".into()),
        ),
        _ => (None, Err(format!("DH Studio does not handle {method}."))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(m: &mut Mapper, method: &str, p: Value) -> Vec<ChatEvent> {
        match m.notification(method, &p) {
            Note::Events(e) => e,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_reply_streams_and_ends_once() {
        let mut m = Mapper::default();
        let msg = json!({ "type": "agentMessage", "id": "a1", "text": "" });
        assert_eq!(
            events(&mut m, "item/started", json!({ "item": msg })),
            vec![ChatEvent::ReplyStart]
        );
        assert_eq!(
            events(
                &mut m,
                "item/agentMessage/delta",
                json!({ "itemId": "a1", "delta": "hi" })
            ),
            vec![ChatEvent::ReplyDelta("hi".into())]
        );
        let done = json!({ "type": "agentMessage", "id": "a1", "text": "hi" });
        assert_eq!(
            events(&mut m, "item/completed", json!({ "item": done })),
            vec![ChatEvent::ReplyEnd]
        );
        // One that never streamed shows whole.
        let whole = json!({ "type": "agentMessage", "id": "a2", "text": "all" });
        assert_eq!(
            events(&mut m, "item/completed", json!({ "item": whole })),
            vec![
                ChatEvent::ReplyStart,
                ChatEvent::ReplyDelta("all".into()),
                ChatEvent::ReplyEnd
            ]
        );
    }

    #[test]
    fn reasoning_shows_as_thinking() {
        let mut m = Mapper::default();
        let got = events(
            &mut m,
            "item/reasoning/summaryTextDelta",
            json!({ "itemId": "r1", "delta": "x" }),
        );
        assert_eq!(
            got,
            vec![
                ChatEvent::ThinkingStart,
                ChatEvent::ThinkingDelta("x".into())
            ]
        );
        let done = json!({ "type": "reasoning", "id": "r1", "summary": [], "content": [] });
        assert_eq!(
            events(&mut m, "item/completed", json!({ "item": done })),
            vec![ChatEvent::ThinkingEnd]
        );
    }

    #[test]
    fn dh_studio_calls_are_ours_and_codex_own_tools_are_foreign() {
        let mut m = Mapper::default();
        let call = json!({ "type": "mcpToolCall", "id": "t1", "server": "dhstudio", "tool": "run_read_query", "status": "completed" });
        assert_eq!(
            events(&mut m, "item/completed", json!({ "item": call })),
            vec![
                ChatEvent::ToolUse {
                    id: "t1".into(),
                    name: "run_read_query".into(),
                    ours: true
                },
                ChatEvent::ToolResult {
                    id: "t1".into(),
                    is_error: false
                },
            ]
        );
        let shell = json!({ "type": "commandExecution", "id": "c1", "command": "ls", "status": "inProgress" });
        assert_eq!(
            events(&mut m, "item/started", json!({ "item": shell })),
            vec![ChatEvent::ToolUse {
                id: "c1".into(),
                name: "shell".into(),
                ours: false
            }]
        );
        let ran = json!({ "type": "commandExecution", "id": "c1", "status": "completed" });
        assert_eq!(
            events(&mut m, "item/completed", json!({ "item": ran })),
            vec![ChatEvent::ToolResult {
                id: "c1".into(),
                is_error: false
            }],
            "a shell command that ran trips the tripwire"
        );
        let declined =
            json!({ "type": "fileChange", "id": "f1", "changes": [], "status": "declined" });
        assert!(
            events(&mut m, "item/completed", json!({ "item": declined })).contains(
                &ChatEvent::ToolResult {
                    id: "f1".into(),
                    is_error: true
                }
            )
        );
        let other = json!({ "type": "mcpToolCall", "id": "t2", "server": "github", "tool": "run_read_query" });
        assert_eq!(
            events(&mut m, "item/started", json!({ "item": other })),
            vec![ChatEvent::ToolUse {
                id: "t2".into(),
                name: "github/run_read_query".into(),
                ours: false
            }]
        );
        let search = json!({ "type": "webSearch", "id": "w1", "query": "x" });
        assert!(
            events(&mut m, "item/completed", json!({ "item": search })).contains(
                &ChatEvent::ToolResult {
                    id: "w1".into(),
                    is_error: false
                }
            )
        );
    }

    #[test]
    fn the_turn_end_carries_usage_and_the_error() {
        let mut m = Mapper::default();
        events(
            &mut m,
            "thread/tokenUsage/updated",
            json!({ "tokenUsage": { "last": { "totalTokens": 1200 }, "total": {}, "modelContextWindow": 272000 } }),
        );
        let note = m.notification(
            "turn/completed",
            &json!({ "turn": { "id": "u1", "status": "failed", "error": { "message": "nope", "codexErrorInfo": "unauthorized" } } }),
        );
        assert_eq!(
            note,
            Note::TurnDone(TurnOutcome {
                status: "failed".into(),
                message: Some("nope".into()),
                error_info: Some("unauthorized".into()),
            })
        );
        assert_eq!(
            m.turn_end(None),
            ChatEvent::TurnEnd {
                usage: Some(ChatUsage {
                    used: 1200,
                    window: Some(272000),
                    cost: None
                }),
                error: None
            }
        );
        assert_eq!(
            m.notification("turn/started", &json!({ "turn": { "id": "u2" } })),
            Note::TurnStarted("u2".into())
        );
        assert_eq!(
            events(
                &mut m,
                "error",
                json!({ "willRetry": true, "error": { "message": "x" } })
            ),
            vec![]
        );
    }

    #[test]
    fn approvals_are_declined_except_for_dh_studio() {
        let (denied, r) = answer("item/commandExecution/requestApproval", &json!({}));
        assert_eq!(
            (denied.as_deref(), r),
            (Some("shell"), Ok(json!({ "decision": "decline" })))
        );
        let (denied, r) = answer("item/fileChange/requestApproval", &json!({}));
        assert_eq!(
            (denied.as_deref(), r),
            (Some("apply_patch"), Ok(json!({ "decision": "decline" })))
        );
        let (denied, r) = answer(
            "mcpServer/elicitation/request",
            &json!({ "serverName": "dhstudio" }),
        );
        assert_eq!(denied, None);
        assert_eq!(r.unwrap()["action"], "accept");
        let (denied, r) = answer(
            "mcpServer/elicitation/request",
            &json!({ "serverName": "github" }),
        );
        assert_eq!(denied.as_deref(), Some("github MCP server"));
        assert_eq!(r.unwrap()["action"], "decline");
        assert!(answer("item/tool/call", &json!({})).1.is_err());
    }
}
