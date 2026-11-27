//! The API key path on the app wide chat (spec 0029 AC-34): a driver like
//! the installed agents' ones, except that the tool loop runs here. It
//! streams the provider's turns, runs DH Studio's tools in process through
//! the same `tools::call` the MCP server uses, and reports the same
//! `ChatEvent`s, so the panel, steps, cards, queue and gates are shared.
//! Each finished turn is saved as a KeyChat without result rows (AC-30).

use super::keychats::{self, KeyChat, KeyMessage, Role as KeyRole, StepSummary};
use super::message::unwrap_sent;
use super::{lock, now_ms, tools, ChatSession};
use crate::ai::agent::driver::{AgentDriver, ChatEvent, Sink};
use crate::ai::agent::workspace::APP_CONTEXT;
use crate::ai::events::{ChatUsage, Supports};
use crate::ai::providers::{self, Block, Msg, ProviderError, Role, Stop, TurnRequest};
use crate::ai::settings::ProviderConfig;
use crate::ai::tools::ToolDef;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;
use tokio::sync::Notify;

/// Titles are your first message cut to this many characters.
const TITLE_CHARS: usize = 60;

/// The rules the installed agents read from their context file, as a
/// system prompt.
fn system() -> String {
    APP_CONTEXT
        .replacen(
            "DH Studio rewrites this file at the start of every assistant session. Edits here are lost.\n\n",
            "",
            1,
        )
        .replace(
            "those of the `dhstudio` MCP server",
            "DH Studio's tools",
        )
}

struct Inner {
    session: Weak<ChatSession>,
    provider: Mutex<ProviderConfig>,
    key: Option<String>,
    app_data: PathBuf,
    system: String,
    tools: Vec<ToolDef>,
    sink: Sink,
    msgs: Mutex<Vec<Msg>>,
    chat: Mutex<KeyChat>,
    /// Wakes the turn in flight on Stop; a fresh one per turn.
    stop: Mutex<Arc<Notify>>,
    stopped: AtomicBool,
    ended: AtomicBool,
}

pub struct KeyDriver {
    inner: Arc<Inner>,
}

/// A chat from History as the provider reads it again: your words and the
/// replies, in turn. Steps and the app state are not kept.
fn transcript(chat: &KeyChat) -> Vec<Msg> {
    let mut out: Vec<Msg> = Vec::new();
    for m in chat.messages.iter().filter(|m| !m.text.trim().is_empty()) {
        let role = match m.role {
            KeyRole::User => Role::User,
            KeyRole::Assistant => Role::Assistant,
        };
        match out.last_mut() {
            Some(last) if last.role == role => last.blocks.push(Block::Text(m.text.clone())),
            _ => out.push(Msg {
                role,
                blocks: vec![Block::Text(m.text.clone())],
            }),
        }
    }
    // The provider wants the last message from the assistant before yours.
    if out.last().is_some_and(|m| m.role == Role::User) {
        out.pop();
    }
    out
}

fn cut(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(TITLE_CHARS) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line,
    }
}

/// Adds your text, merged into a trailing user message (a stopped or failed
/// turn can leave one) so turns keep alternating.
fn push_user_text(msgs: &mut Vec<Msg>, text: String) {
    match msgs.last_mut() {
        Some(last) if last.role == Role::User => last.blocks.push(Block::Text(text)),
        _ => msgs.push(Msg {
            role: Role::User,
            blocks: vec![Block::Text(text)],
        }),
    }
}

fn error_block(id: &str, message: &str) -> Block {
    Block::ToolResult {
        id: id.to_string(),
        content: json!({ "error": message }).to_string(),
        is_error: true,
    }
}

/// What a saved step names: the connection and statement it was given.
fn summary(name: &str, input: &Value, is_error: bool, ms: u64) -> StepSummary {
    let arg = |k: &str| {
        input[k]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    StepSummary {
        tool: name.to_string(),
        connection: arg("connection"),
        statement: arg("statement"),
        status: if is_error { "failed" } else { "ok" }.into(),
        ms,
    }
}

impl KeyDriver {
    /// Starts the key path on `session`. `past` continues a chat picked from
    /// History: the provider reads its words and replies again, and saving
    /// goes on in the same file.
    pub fn start(
        session: &Arc<ChatSession>,
        key: Option<String>,
        app_data: PathBuf,
        past: Option<KeyChat>,
        sink: Sink,
    ) -> Self {
        let provider = session.provider.clone();
        let now = now_ms();
        let chat = past.unwrap_or_else(|| KeyChat {
            id: uuid::Uuid::new_v4().to_string(),
            title: String::new(),
            provider_id: provider.id.clone(),
            model: provider.model.clone().unwrap_or_default(),
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
        });
        let inner = Arc::new(Inner {
            session: Arc::downgrade(session),
            msgs: Mutex::new(transcript(&chat)),
            chat: Mutex::new(chat),
            key,
            app_data,
            system: system(),
            tools: tools::api_defs(),
            sink: sink.clone(),
            stop: Mutex::new(Arc::new(Notify::new())),
            stopped: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            provider: Mutex::new(provider.clone()),
        });
        sink(ready(providers::models(&provider), &provider));
        tauri::async_runtime::spawn(fetch_models(inner.clone()));
        Self { inner }
    }
}

fn ready(models: Vec<crate::ai::ModelView>, provider: &ProviderConfig) -> ChatEvent {
    ChatEvent::Ready {
        models,
        current_model: provider.model.clone(),
        supports: Supports {
            interrupt: true,
            history: true,
            resume: false,
            usage: true,
        },
    }
}

/// Replaces the picker's first list with the provider's own (0026 AC-4).
/// A failed fetch keeps the first list; the next turn reports any key or
/// network problem.
async fn fetch_models(inner: Arc<Inner>) {
    let provider = lock(&inner.provider).clone();
    match providers::list_models(&provider, inner.key.as_deref()).await {
        Ok(list) if !list.models.is_empty() && !inner.ended.load(Ordering::SeqCst) => {
            // Your pick may have changed while the list loaded.
            let provider = lock(&inner.provider).clone();
            let mut models = list.models;
            if let Some(m) = provider.model.as_deref() {
                if !models.iter().any(|v| v.id == m) {
                    models.insert(
                        0,
                        crate::ai::ModelView {
                            id: m.into(),
                            label: m.into(),
                        },
                    );
                }
            }
            (inner.sink)(ready(models, &provider));
        }
        Ok(_) => {}
        Err(e) => log::info!("ai chat key model list failed: {}", e.kind()),
    }
}

/// Starts `session` on the API key path: no process and no MCP server, so
/// it is ready at once.
pub fn start(
    session: &Arc<ChatSession>,
    key: Option<String>,
    app_data: PathBuf,
    past: Option<KeyChat>,
) {
    let sink: Sink = {
        let weak = Arc::downgrade(session);
        Arc::new(move |e: ChatEvent| {
            if let Some(s) = weak.upgrade() {
                s.handle(e);
            }
        })
    };
    let driver = KeyDriver::start(session, key, app_data, past, sink);
    *lock(&session.driver) = Some(Arc::new(driver));
    log::info!("ai chat {} start: api key", session.id);
}

impl AgentDriver for KeyDriver {
    fn send(&self, text: &str) -> Result<(), String> {
        if self.inner.ended.load(Ordering::SeqCst) {
            return Err("session_ended".into());
        }
        *lock(&self.inner.stop) = Arc::new(Notify::new());
        self.inner.stopped.store(false, Ordering::SeqCst);
        let inner = self.inner.clone();
        let text = text.to_string();
        tauri::async_runtime::spawn(async move { turn(inner, text).await });
        Ok(())
    }

    fn interrupt(&self) {
        self.inner.stopped.store(true, Ordering::SeqCst);
        lock(&self.inner.stop).notify_one();
    }

    fn set_model(&self, model: &str) -> Result<(), String> {
        lock(&self.inner.provider).model = Some(model.to_string());
        lock(&self.inner.chat).model = model.to_string();
        Ok(())
    }

    fn shutdown(&self) {
        self.inner.ended.store(true, Ordering::SeqCst);
        self.interrupt();
    }
}

/// One message you sent, to the turn's end: model turns and tool calls
/// until the model answers without a tool, you Stop, or it fails.
async fn turn(inner: Arc<Inner>, text: String) {
    let sink = inner.sink.clone();
    let stop = lock(&inner.stop).clone();
    let (label, own) = unwrap_sent(&text);
    let own = if own.is_empty() {
        label.unwrap_or_default().to_string()
    } else {
        own
    };
    let mut msgs = lock(&inner.msgs).clone();
    push_user_text(&mut msgs, text);
    let mut reply = String::new();
    let mut steps = Vec::new();
    let mut usage = None;
    let mut error = None;

    loop {
        if inner.stopped.load(Ordering::SeqCst) || inner.ended.load(Ordering::SeqCst) {
            break;
        }
        let provider = lock(&inner.provider).clone();
        let mut started = false;
        let mut shown = String::new();
        let mut on_text = |t: &str| {
            if !started {
                started = true;
                sink(ChatEvent::ReplyStart);
            }
            shown.push_str(t);
            sink(ChatEvent::ReplyDelta(t.to_string()));
        };
        let req = TurnRequest {
            system: &inner.system,
            tools: &inner.tools,
            messages: &msgs,
        };
        let out = tokio::select! {
            out = providers::stream_turn(&provider, inner.key.as_deref(), req, &mut on_text) => Some(out),
            () = stop.notified() => None,
        };
        if started {
            sink(ChatEvent::ReplyEnd);
        }
        append(&mut reply, &shown);
        let out = match out {
            None => break,
            Some(Err(e)) => {
                log::info!("ai chat key provider error: {}", e.kind());
                error = Some(match e {
                    ProviderError::KeyRejected(_) => {
                        "The provider rejected the API key. Check it in Settings → AI.".into()
                    }
                    other => other.message().to_string(),
                });
                break;
            }
            Some(Ok(out)) => out,
        };
        let used = out.usage.input_tokens + out.usage.output_tokens;
        usage = Some(ChatUsage {
            used,
            window: None,
            cost: None,
        });
        if out.stop == Stop::Refusal {
            // A declined turn is not echoed back; your message stays so you
            // can rephrase.
            error = Some("The model declined this request.".into());
            break;
        }
        let calls: Vec<(String, String, Value)> = out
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
            if out.stop == Stop::MaxTokens {
                error = Some("The answer was cut off at the length limit.".into());
            }
            break;
        }
        // A cut off turn may hold a truncated tool input: run none of it.
        let cut_off = out.stop == Stop::MaxTokens;
        let mut results = Vec::with_capacity(calls.len());
        for (id, name, input) in &calls {
            sink(ChatEvent::ToolUse {
                id: id.clone(),
                name: name.clone(),
                ours: true,
            });
            let result = if cut_off {
                error_block(id, "The reply was cut off; send the call again.")
            } else if out.bad_input.contains(id) {
                error_block(
                    id,
                    "The tool input was not valid JSON; send the call again.",
                )
            } else if inner.stopped.load(Ordering::SeqCst) {
                error_block(id, "The user stopped the task.")
            } else if let Some(session) = inner.session.upgrade() {
                let at = Instant::now();
                let r = tools::call(&session, name, input).await;
                steps.push(summary(
                    name,
                    input,
                    r.is_error,
                    at.elapsed().as_millis() as u64,
                ));
                Block::ToolResult {
                    id: id.clone(),
                    content: r.content,
                    is_error: r.is_error,
                }
            } else {
                error_block(id, "The session ended.")
            };
            let is_error = matches!(&result, Block::ToolResult { is_error: true, .. });
            sink(ChatEvent::ToolResult {
                id: id.clone(),
                is_error,
            });
            results.push(result);
        }
        msgs.push(Msg {
            role: Role::User,
            blocks: results,
        });
    }

    *lock(&inner.msgs) = msgs;
    if !inner.ended.load(Ordering::SeqCst) {
        save(&inner, own, reply, steps);
    }
    sink(ChatEvent::TurnEnd { usage, error });
}

fn append(reply: &mut String, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if !reply.is_empty() {
        reply.push_str("\n\n");
    }
    reply.push_str(text);
}

/// Saves the chat with this turn: your words, the reply and the step
/// summaries. A failed save only logs; the chat goes on.
fn save(inner: &Inner, own: String, reply: String, steps: Vec<StepSummary>) {
    let mut chat = lock(&inner.chat);
    let now = now_ms();
    if chat.title.is_empty() {
        chat.title = cut(&own);
    }
    chat.messages.push(KeyMessage {
        role: KeyRole::User,
        text: own,
        at: now,
        steps: Vec::new(),
    });
    chat.messages.push(KeyMessage {
        role: KeyRole::Assistant,
        text: reply,
        at: now,
        steps,
    });
    chat.updated_at = now;
    if let Err(e) = keychats::save(&inner.app_data, &chat) {
        log::info!("ai chat key history save failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: KeyRole, text: &str) -> KeyMessage {
        KeyMessage {
            role,
            text: text.into(),
            at: 1,
            steps: Vec::new(),
        }
    }

    #[test]
    fn a_reopened_chat_alternates_and_ends_on_a_reply() {
        let chat = KeyChat {
            id: "x".into(),
            title: "t".into(),
            provider_id: "p".into(),
            model: "m".into(),
            created_at: 1,
            updated_at: 1,
            messages: vec![
                msg(KeyRole::User, "how many orders?"),
                msg(KeyRole::Assistant, "12."),
                msg(KeyRole::User, "and today?"),
                msg(KeyRole::Assistant, ""),
            ],
        };
        let t = transcript(&chat);
        assert_eq!(t.len(), 2, "the unanswered last message is dropped");
        assert_eq!(t[0].role, Role::User);
        assert_eq!(t[1].role, Role::Assistant);
    }

    #[test]
    fn the_system_prompt_names_no_mcp_server_and_no_rewrite_note() {
        let s = system();
        assert!(!s.contains("rewrites this file"));
        assert!(!s.contains("MCP"));
        assert!(s.contains("propose_write"));
    }

    #[test]
    fn a_step_summary_keeps_where_and_what_never_rows() {
        let s = summary(
            "run_read_query",
            &json!({ "connection": "shop", "statement": "select 1", "rows": [1] }),
            false,
            4,
        );
        assert_eq!(s.connection.as_deref(), Some("shop"));
        assert_eq!(s.statement.as_deref(), Some("select 1"));
        assert_eq!(s.status, "ok");
        assert_eq!(cut(&"a ".repeat(80)).chars().count(), TITLE_CHARS + 1);
    }
}
