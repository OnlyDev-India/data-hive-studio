//! Turns ACP `session/update`s into the chat's events: reply and thinking
//! blocks, tool calls held to the lockdown, and usage for the meter.
//! Pure, so the protocol mapping is tested without a process.

use super::launch;
use crate::ai::agent::driver::ChatEvent;
use crate::ai::events::ChatUsage;
use agent_client_protocol::schema::v1::{
    ContentBlock, SessionUpdate, ToolCallStatus, ToolCallUpdateFields,
};
use std::collections::HashMap;

#[derive(Default)]
pub struct Mapper {
    in_reply: bool,
    in_thinking: bool,
    /// Tool calls seen this turn: their name, and whether their result
    /// was reported.
    tools: HashMap<String, (String, bool)>,
    usage: Option<ChatUsage>,
}

/// The name a tool call goes by: its name, else its title.
pub fn tool_name(name: Option<&str>, title: Option<&str>) -> String {
    name.or(title)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("agent tool")
        .to_string()
}

impl Mapper {
    pub fn map(&mut self, update: SessionUpdate) -> Vec<ChatEvent> {
        let mut out = Vec::new();
        match update {
            SessionUpdate::AgentMessageChunk(c) => {
                if let ContentBlock::Text(t) = c.content {
                    self.end_thinking(&mut out);
                    if !self.in_reply {
                        self.in_reply = true;
                        out.push(ChatEvent::ReplyStart);
                    }
                    out.push(ChatEvent::ReplyDelta(t.text));
                }
            }
            SessionUpdate::AgentThoughtChunk(c) => {
                if let ContentBlock::Text(t) = c.content {
                    self.end_reply(&mut out);
                    if !self.in_thinking {
                        self.in_thinking = true;
                        out.push(ChatEvent::ThinkingStart);
                    }
                    out.push(ChatEvent::ThinkingDelta(t.text));
                }
            }
            SessionUpdate::ToolCall(call) => {
                self.end_blocks(&mut out);
                let id = call.tool_call_id.to_string();
                let name = tool_name(call.name.as_deref(), Some(&call.title));
                self.tool(&mut out, id, name, Some(call.status));
            }
            SessionUpdate::ToolCallUpdate(u) => {
                let id = u.tool_call_id.to_string();
                let ToolCallUpdateFields {
                    name,
                    title,
                    status,
                    ..
                } = u.fields;
                let name = match self.tools.get(&id) {
                    Some((known, _)) if name.is_none() && title.is_none() => known.clone(),
                    _ => tool_name(name.as_deref(), title.as_deref()),
                };
                self.tool(&mut out, id, name, status);
            }
            SessionUpdate::UsageUpdate(u) => {
                self.usage = Some(ChatUsage {
                    used: u.used,
                    window: (u.size > 0).then_some(u.size),
                    cost: u.cost.map(|c| c.amount),
                });
            }
            // Agent commands, modes, plans and the rest are not part of
            // DH Studio's chat (AC-24).
            _ => {}
        }
        out
    }

    /// A tool call or its update. `ToolUse` once per call; a result once,
    /// and only for `completed` or `failed`: a refused call passes
    /// through `in_progress` first (OpenCode), so that is not a run.
    fn tool(
        &mut self,
        out: &mut Vec<ChatEvent>,
        id: String,
        name: String,
        status: Option<ToolCallStatus>,
    ) {
        let seen = self.tools.get(&id).map(|(_, done)| *done);
        if seen.is_none() {
            out.push(ChatEvent::ToolUse {
                id: id.clone(),
                name: name.clone(),
                ours: launch::is_ours(&name),
            });
        }
        let done = seen.unwrap_or(false);
        let result = match status {
            Some(ToolCallStatus::Completed) if !done => Some(false),
            Some(ToolCallStatus::Failed) if !done => Some(true),
            _ => None,
        };
        if let Some(is_error) = result {
            out.push(ChatEvent::ToolResult {
                id: id.clone(),
                is_error,
            });
        }
        self.tools.insert(id, (name, done || result.is_some()));
    }

    fn end_reply(&mut self, out: &mut Vec<ChatEvent>) {
        if std::mem::take(&mut self.in_reply) {
            out.push(ChatEvent::ReplyEnd);
        }
    }

    fn end_thinking(&mut self, out: &mut Vec<ChatEvent>) {
        if std::mem::take(&mut self.in_thinking) {
            out.push(ChatEvent::ThinkingEnd);
        }
    }

    fn end_blocks(&mut self, out: &mut Vec<ChatEvent>) {
        self.end_reply(out);
        self.end_thinking(out);
    }

    /// The turn is over: open blocks close, and the turn's usage goes with
    /// its end.
    pub fn turn_end(&mut self, error: Option<String>) -> Vec<ChatEvent> {
        let mut out = Vec::new();
        self.end_blocks(&mut out);
        self.tools.clear();
        out.push(ChatEvent::TurnEnd {
            usage: self.usage.take(),
            error,
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn update(v: serde_json::Value) -> SessionUpdate {
        serde_json::from_value(v).unwrap()
    }

    fn text(kind: &str, t: &str) -> SessionUpdate {
        update(json!({ "sessionUpdate": kind, "content": { "type": "text", "text": t } }))
    }

    #[test]
    fn replies_and_thinking_open_and_close_in_order() {
        let mut m = Mapper::default();
        let mut got = Vec::new();
        got.extend(m.map(text("agent_thought_chunk", "hmm")));
        got.extend(m.map(text("agent_message_chunk", "hi ")));
        got.extend(m.map(text("agent_message_chunk", "there")));
        got.extend(m.turn_end(None));
        assert_eq!(
            got,
            vec![
                ChatEvent::ThinkingStart,
                ChatEvent::ThinkingDelta("hmm".into()),
                ChatEvent::ThinkingEnd,
                ChatEvent::ReplyStart,
                ChatEvent::ReplyDelta("hi ".into()),
                ChatEvent::ReplyDelta("there".into()),
                ChatEvent::ReplyEnd,
                ChatEvent::TurnEnd {
                    usage: None,
                    error: None
                },
            ]
        );
    }

    /// The exact sequence OpenCode 2.2.2 sent for a tool it had switched
    /// off: pending, in progress, failed. That is a refusal, not a run.
    #[test]
    fn a_refused_tool_reports_one_failed_result_and_never_a_run() {
        let mut m = Mapper::default();
        let mut got = Vec::new();
        got.extend(m.map(update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "t1", "name": "execute",
            "title": "execute", "kind": "other", "status": "pending"
        }))));
        got.extend(m.map(update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "t1",
            "status": "in_progress", "title": "execute"
        }))));
        got.extend(m.map(update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "t1",
            "status": "failed", "title": "execute"
        }))));
        assert_eq!(
            got,
            vec![
                ChatEvent::ToolUse {
                    id: "t1".into(),
                    name: "execute".into(),
                    ours: false
                },
                ChatEvent::ToolResult {
                    id: "t1".into(),
                    is_error: true
                },
            ]
        );
    }

    #[test]
    fn a_foreign_tool_that_completes_reports_a_run_once() {
        let mut m = Mapper::default();
        let first = m.map(update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "t2", "status": "completed", "title": "bash"
        })));
        assert_eq!(first.len(), 2, "{first:?}");
        assert!(matches!(
            &first[1],
            ChatEvent::ToolResult {
                is_error: false,
                ..
            }
        ));
        let again = m.map(update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "t2", "status": "completed"
        })));
        assert!(again.is_empty(), "{again:?}");
    }

    #[test]
    fn dh_studio_tools_are_ours_and_usage_rides_on_the_turn_end() {
        let mut m = Mapper::default();
        let got = m.map(update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "t3",
            "title": "dhstudio_run_read_query", "kind": "other", "status": "pending"
        })));
        assert!(matches!(&got[0], ChatEvent::ToolUse { ours: true, .. }));
        m.map(update(json!({
            "sessionUpdate": "usage_update", "used": 1061, "size": 256000,
            "cost": { "amount": 0.25, "currency": "USD" }
        })));
        let end = m.turn_end(Some("boom".into()));
        assert_eq!(
            end,
            vec![ChatEvent::TurnEnd {
                usage: Some(ChatUsage {
                    used: 1061,
                    window: Some(256000),
                    cost: Some(0.25)
                }),
                error: Some("boom".into())
            }]
        );
        assert_eq!(
            m.turn_end(None),
            vec![ChatEvent::TurnEnd {
                usage: None,
                error: None
            }]
        );
    }
}
