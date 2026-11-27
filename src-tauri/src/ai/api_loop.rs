//! The tool loop on the API key path: send the transcript, run the tools the
//! model asks for, send their results back, until it answers without one.

use super::events::{AiEvent, DoneReason};
use super::prompt::{self, Mode, SendRequest};
use super::providers::{self, Block, Msg, Role, Stop, TurnRequest};
use super::session::{Session, StopFlag};
use super::tools::{self, TaskLimits, ToolResult};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Adds the user's text, merged into a trailing user message (a stopped or
/// failed task can leave one) so turns keep alternating.
fn push_user_text(msgs: &mut Vec<Msg>, text: String) {
    match msgs.last_mut() {
        Some(last) if last.role == Role::User => last.blocks.push(Block::Text(text)),
        _ => msgs.push(Msg {
            role: Role::User,
            blocks: vec![Block::Text(text)],
        }),
    }
}

fn result_block(id: &str, r: ToolResult) -> Block {
    Block::ToolResult {
        id: id.to_string(),
        content: r.content,
        is_error: r.is_error,
    }
}

fn error_result(id: &str, message: &str) -> Block {
    result_block(
        id,
        ToolResult {
            content: serde_json::json!({ "error": message }).to_string(),
            is_error: true,
        },
    )
}

pub async fn run_task(
    session: Arc<Session>,
    req: SendRequest,
    key: Option<String>,
    limits: TaskLimits,
    stop: StopFlag,
) {
    let reason = run(&session, req, key, limits, &stop).await;
    session.finish(reason);
}

/// The one fenced code block in `text` when its language fits the
/// connection (no tag, or a SQL or shell tag), else `None`. Used when a
/// reply holds a query but never called `suggest_editor_text`.
pub(super) fn single_fenced_block(text: &str, mongo: bool) -> Option<String> {
    let mut blocks = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(tag) = line.trim_start().strip_prefix("```") else {
            continue;
        };
        let tag = tag.trim().to_ascii_lowercase();
        let mut body = Vec::new();
        for inner in lines.by_ref() {
            if inner.trim_start().starts_with("```") {
                break;
            }
            body.push(inner);
        }
        blocks.push((tag, body.join("\n")));
    }
    let [(tag, body)] = blocks.as_slice() else {
        return None;
    };
    let fits = tag.is_empty()
        || if mongo {
            matches!(
                tag.as_str(),
                "js" | "javascript" | "mongo" | "mongodb" | "mongosh" | "shell"
            )
        } else {
            matches!(
                tag.as_str(),
                "sql"
                    | "postgresql"
                    | "postgres"
                    | "mysql"
                    | "sqlite"
                    | "mariadb"
                    | "pgsql"
                    | "plsql"
            )
        };
    (fits && !body.trim().is_empty()).then(|| body.clone())
}

async fn run(
    session: &Session,
    req: SendRequest,
    key: Option<String>,
    limits: TaskLimits,
    stop: &StopFlag,
) -> DoneReason {
    let max_tool_calls = limits.max_tool_calls;
    let mode = req.mode;
    let mongo = prompt::is_mongo(session.ctx.kind);
    let mut suggested = false;
    let mut msgs = session.transcript();
    push_user_text(&mut msgs, prompt::user_message(&req));
    let tool_defs = tools::defs(&session.ctx);
    let emit = |ev: AiEvent| session.emit(ev);
    let mut used = 0u32;

    loop {
        let mut on_text = |t: &str| {
            session.emit(AiEvent::TextDelta {
                id: None,
                text: t.to_string(),
            })
        };
        let turn = providers::stream_turn(
            &session.provider,
            key.as_deref(),
            TurnRequest {
                system: &session.system,
                tools: &tool_defs,
                messages: &msgs,
            },
            &mut on_text,
        )
        .await;
        let out = match turn {
            Ok(out) => out,
            Err(e) => {
                log::info!("ai provider error: {}", e.kind());
                session.commit(&msgs);
                emit(AiEvent::Error {
                    kind: e.kind().into(),
                    message: e.message().into(),
                    stderr_tail: None,
                });
                return DoneReason::Error;
            }
        };
        emit(AiEvent::Usage {
            input_tokens: out.usage.input_tokens,
            output_tokens: out.usage.output_tokens,
        });

        if out.stop == Stop::Refusal {
            // A declined turn is not echoed back; the request stays so you
            // can rephrase.
            session.commit(&msgs);
            emit(AiEvent::Error {
                kind: "refused".into(),
                message: "The model declined this request.".into(),
                stderr_tail: None,
            });
            return DoneReason::Error;
        }

        let calls: Vec<(String, String, serde_json::Value)> = out
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::ToolUse { id, name, input } => {
                    Some((id.clone(), name.clone(), input.clone()))
                }
                _ => None,
            })
            .collect();
        msgs.push(Msg {
            role: Role::Assistant,
            blocks: out.blocks,
        });

        if calls.is_empty() {
            if !suggested && mode != Mode::Explain {
                let text: String = msgs
                    .last()
                    .map(|m| {
                        m.blocks
                            .iter()
                            .filter_map(|b| match b {
                                Block::Text(t) => Some(t.as_str()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                if let Some(block) = single_fenced_block(&text, mongo) {
                    emit(AiEvent::EditorSuggestion {
                        text: block,
                        note: String::new(),
                    });
                }
            }
            session.commit(&msgs);
            if out.stop == Stop::MaxTokens {
                emit(AiEvent::Error {
                    kind: "max_tokens".into(),
                    message: "The answer was cut off at the length limit.".into(),
                    stderr_tail: None,
                });
            }
            return DoneReason::Finished;
        }

        // A cut off turn may hold a truncated tool input: run none of it.
        let cut_off = out.stop == Stop::MaxTokens;
        let mut results = Vec::with_capacity(calls.len());
        let mut limit_hit = false;
        for (id, name, input) in &calls {
            if cut_off {
                results.push(error_result(
                    id,
                    "The reply was cut off; send the call again.",
                ));
            } else if out.bad_input.contains(id) {
                results.push(error_result(
                    id,
                    "The tool input was not valid JSON; send the call again.",
                ));
            } else if used >= max_tool_calls {
                limit_hit = true;
                results.push(error_result(id, "Tool call limit reached for this task."));
            } else {
                used += 1;
                suggested |= name == "suggest_editor_text";
                let r = tools::run(session, &session.ctx, limits, id, name, input).await;
                results.push(result_block(id, r));
            }
        }
        msgs.push(Msg {
            role: Role::User,
            blocks: results,
        });
        session.commit(&msgs);
        // Stopped while a tool wound down: nothing more goes to the provider.
        if stop.load(Ordering::SeqCst) {
            return DoneReason::Stopped;
        }
        if limit_hit {
            emit(AiEvent::Error {
                kind: "limit".into(),
                message: format!(
                    "Stopped after {max_tool_calls} tool calls (Settings → AI sets the limit)."
                ),
                stderr_tail: None,
            });
            return DoneReason::Limit;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_fenced_query_is_the_fallback_suggestion() {
        let one = "Here you go:\n```sql\nselect 1;\n```\nDone.";
        assert_eq!(
            single_fenced_block(one, false).as_deref(),
            Some("select 1;")
        );
        assert_eq!(single_fenced_block(one, true), None);
        let two = "```sql\nselect 1;\n```\nor\n```sql\nselect 2;\n```";
        assert_eq!(single_fenced_block(two, false), None);
        let shell = "```js\ndb.orders.find({})\n```";
        assert_eq!(
            single_fenced_block(shell, true).as_deref(),
            Some("db.orders.find({})")
        );
        assert_eq!(single_fenced_block("no code here", false), None);
    }

    #[test]
    fn user_text_merges_into_a_trailing_user_message() {
        let mut msgs = vec![Msg {
            role: Role::User,
            blocks: vec![Block::Text("first".into())],
        }];
        push_user_text(&mut msgs, "second".into());
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].blocks.len(), 2);
        msgs.push(Msg {
            role: Role::Assistant,
            blocks: vec![Block::Text("ok".into())],
        });
        push_user_text(&mut msgs, "third".into());
        assert_eq!(msgs.len(), 3);
    }
}
