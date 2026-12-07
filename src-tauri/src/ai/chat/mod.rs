//! The app wide chat (spec 0029): one session at a time for the whole app,
//! in the docked right panel. Rust owns the agent (through its driver), the
//! MCP server with DH Studio's tools, and the app action round trip; the
//! webview only draws the events and carries out app actions.
//!
//! Beside the per tab `Session` until build step 9 removes that path.

mod agent_tab;
mod app;
pub mod app_state;
mod db;
mod drive;
pub mod history;
pub mod keychats;
pub mod keys;
pub mod message;
mod queue;
mod start;
mod tools;
mod waits;

pub use start::{codex_history_program, history_program, offered, start};

use super::agent::driver::{AgentDriver, ChatEvent};
use super::agent::workspace;
use super::events::{AiEvent, ModelView};
use super::mcp::McpServer;
use super::session::WriteSlot;
use super::settings::ProviderConfig;
use super::tools::TaskLimits;
use crate::local_connections::LocalConnMeta;
use app_state::Picture;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::ipc::Channel;
use tokio::sync::oneshot;

/// Text deltas reach the webview at most this often.
const BATCH_EVERY: Duration = Duration::from_millis(16);
/// How long the webview may take to carry out an app action.
const ACTION_WAIT: Duration = Duration::from_secs(10);
/// How long a card or a save dialog waits for you (AC-15, AC-17).
pub(super) const YOU_WAIT: Duration = Duration::from_secs(5 * 60);

/// Reads the saved connections at the moment of a tool call, so an access
/// level changed mid chat applies to the next call.
pub type SavedLookup = Arc<dyn Fn() -> Vec<LocalConnMeta> + Send + Sync>;

type ActionAnswer = Result<Value, String>;

/// The reply that is streaming, and the agent's tool calls in this turn.
#[derive(Default)]
struct Stream {
    reply: Option<String>,
    pending: String,
    flushed: Option<Instant>,
    /// Foreign tool calls by id, waiting for their result (AC-4).
    foreign: HashMap<String, String>,
    /// Tools already shown as Blocked by a denied permission request.
    denied: HashSet<String>,
    /// One "could not be shown" row per turn.
    unparsed_shown: bool,
    /// The thinking block that is streaming: its row id, start and text.
    thinking: Option<(String, Instant, String)>,
}

pub struct ChatSession {
    pub id: String,
    pub provider: ProviderConfig,
    channel: Channel<AiEvent>,
    saved: SavedLookup,
    dir: PathBuf,
    driver: Mutex<Option<Arc<dyn AgentDriver>>>,
    mcp: Mutex<Option<McpServer>>,
    picture: Mutex<Picture>,
    actions: Mutex<HashMap<String, oneshot::Sender<ActionAnswer>>>,
    /// Connect cards waiting for your answer, by request id (AC-17).
    cards: Mutex<HashMap<String, oneshot::Sender<String>>>,
    /// Settings changed in this chat, by step id, with the value Undo puts
    /// back (AC-16).
    undo: Mutex<HashMap<String, (String, Value)>>,
    stream: Mutex<Stream>,
    queue: Mutex<queue::Queue>,
    /// The models the agent reported, for `ai_model_set`.
    models: Mutex<Vec<ModelView>>,
    agent_session_id: Mutex<Option<String>>,
    max_tool_calls: AtomicU32,
    read_timeout_secs: AtomicU32,
    tool_calls: AtomicU32,
    /// The write card waiting for you (0026 AC-11).
    pending_write: Mutex<WriteSlot>,
    /// The agent's read in flight, as (connection, run id), so Stop
    /// cancels it in the database.
    read_run: Mutex<Option<(String, String)>>,
    busy: AtomicBool,
    stopping: AtomicBool,
    ended: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl ChatSession {
    pub fn new(
        provider: ProviderConfig,
        dir: PathBuf,
        channel: Channel<AiEvent>,
        saved: SavedLookup,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            provider,
            channel,
            saved,
            dir,
            driver: Mutex::new(None),
            mcp: Mutex::new(None),
            picture: Mutex::new(Picture::default()),
            actions: Mutex::new(HashMap::new()),
            cards: Mutex::new(HashMap::new()),
            undo: Mutex::new(HashMap::new()),
            stream: Mutex::new(Stream::default()),
            queue: Mutex::new(queue::Queue::default()),
            models: Mutex::new(Vec::new()),
            agent_session_id: Mutex::new(None),
            max_tool_calls: AtomicU32::new(25),
            read_timeout_secs: AtomicU32::new(30),
            tool_calls: AtomicU32::new(0),
            pending_write: Mutex::new(WriteSlot::default()),
            read_run: Mutex::new(None),
            busy: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        }
    }

    pub fn emit(&self, event: AiEvent) {
        if !self.ended.load(Ordering::SeqCst) {
            let _ = self.channel.send(event);
        }
    }

    pub fn is_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// Tool calls over MCP run only while a turn you sent is running.
    pub fn accepts_tool_calls(&self) -> bool {
        !self.is_ended() && self.busy.load(Ordering::SeqCst)
    }

    /// Counts one call against the turn's limit; false once it is used up.
    pub fn count_tool_call(&self) -> bool {
        self.tool_calls.fetch_add(1, Ordering::SeqCst) < self.max_tool_calls.load(Ordering::SeqCst)
    }

    pub fn picture(&self) -> Picture {
        lock(&self.picture).clone()
    }

    pub fn set_picture(&self, picture: Picture) {
        *lock(&self.picture) = picture;
    }

    pub fn saved(&self) -> Vec<LocalConnMeta> {
        (self.saved)()
    }

    pub fn saved_meta(&self, name: &str) -> Option<LocalConnMeta> {
        self.saved().into_iter().find(|m| m.name == name)
    }

    pub fn limits(&self) -> TaskLimits {
        TaskLimits {
            max_tool_calls: self.max_tool_calls.load(Ordering::SeqCst),
            read_timeout_secs: self.read_timeout_secs.load(Ordering::SeqCst),
        }
    }

    /// Uses `model` from the next turn on (AC-23). Only a model the agent
    /// reported is taken.
    pub fn set_model(&self, model: &str) -> Result<(), String> {
        if self.is_ended() {
            return Err("session_ended".into());
        }
        if !lock(&self.models).iter().any(|m| m.id == model) {
            return Err("unsupported".into());
        }
        lock(&self.driver)
            .clone()
            .ok_or("not_ready")?
            .set_model(model)
    }

    /// Stop: ends the turn, cancels any app action or write card still
    /// waiting, cancels a read in flight in the database (0026 AC-15) and
    /// pauses the queue (AC-26).
    pub fn stop(&self) {
        self.pause_queue();
        self.cancel_actions("The user stopped the task.");
        self.cancel_cards();
        self.drop_write();
        if let Some((conn_id, run_id)) = lock(&self.read_run).take() {
            tauri::async_runtime::spawn(async move {
                crate::db::cancel_run(&conn_id, &run_id).await;
            });
        }
        if self.busy.load(Ordering::SeqCst) {
            self.stopping.store(true, Ordering::SeqCst);
            if let Some(d) = lock(&self.driver).clone() {
                d.interrupt();
            }
        }
    }

    /// Ends the agent, its processes and the MCP server; `.dhstudio/` is
    /// emptied so the token goes with the session.
    pub fn end(&self) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        self.cancel_actions("The session ended.");
        self.cancel_cards();
        self.drop_write();
        if let Some(d) = lock(&self.driver).take() {
            d.shutdown();
        }
        if let Some(m) = lock(&self.mcp).take() {
            m.stop();
        }
        workspace::clear_session(&self.dir);
        log::info!("ai chat {} ended", self.id);
    }

    /// Asks the webview to carry out an app action and waits for its answer.
    pub async fn app_action(&self, action: &str, args: Value) -> ActionAnswer {
        self.app_action_within(action, args, ACTION_WAIT).await
    }

    /// `app_action` for one that waits on you, such as a save dialog.
    pub async fn app_action_within(
        &self,
        action: &str,
        args: Value,
        wait: Duration,
    ) -> ActionAnswer {
        let request_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        lock(&self.actions).insert(request_id.clone(), tx);
        self.emit(AiEvent::AppAction {
            request_id: request_id.clone(),
            action: action.to_string(),
            args,
        });
        let answer = tokio::time::timeout(wait, rx).await;
        lock(&self.actions).remove(&request_id);
        match answer {
            Ok(Ok(a)) => a,
            Ok(Err(_)) => Err("The task was stopped.".into()),
            Err(_) => Err("DH Studio did not answer in time.".into()),
        }
    }

    /// Whether an app action is still waiting for the webview's answer.
    pub fn awaits_action(&self, request_id: &str) -> bool {
        lock(&self.actions).contains_key(request_id)
    }

    /// The webview's answer to an app action.
    pub fn answer_action(&self, request_id: &str, answer: ActionAnswer) -> Result<(), String> {
        let tx = lock(&self.actions).remove(request_id).ok_or("not_found")?;
        tx.send(answer).map_err(|_| "not_found".to_string())
    }

    fn cancel_actions(&self, why: &str) {
        for (_, tx) in lock(&self.actions).drain() {
            let _ = tx.send(Err(why.to_string()));
        }
    }

    fn flush(&self, s: &mut Stream) {
        if let (Some(id), false) = (&s.reply, s.pending.is_empty()) {
            self.emit(AiEvent::TextDelta {
                id: Some(id.clone()),
                text: std::mem::take(&mut s.pending),
            });
        }
        s.flushed = Some(Instant::now());
    }

    /// Ends the thinking row with how long it took and what it said.
    fn close_thinking(&self, s: &mut Stream) {
        if let Some((id, started, text)) = s.thinking.take() {
            self.emit(AiEvent::Thinking {
                id,
                done: true,
                duration_ms: Some(started.elapsed().as_millis() as u64),
                text: (!text.trim().is_empty()).then_some(text),
                at: now_ms(),
            });
        }
    }

    fn close_reply(&self, s: &mut Stream) {
        self.flush(s);
        if let Some(id) = s.reply.take() {
            self.emit(AiEvent::MessageEnd { id });
        }
    }

    /// One event from the driver.
    pub fn handle(self: &Arc<Self>, event: ChatEvent) {
        let mut s = lock(&self.stream);
        match event {
            ChatEvent::Ready {
                models,
                current_model,
                supports,
            } => {
                lock(&self.models).clone_from(&models);
                self.emit(AiEvent::Ready {
                    models,
                    current_model,
                    supports,
                });
            }
            ChatEvent::SessionId(id) => {
                *lock(&self.agent_session_id) = Some(id.clone());
                self.emit(AiEvent::AgentSession { id });
            }
            ChatEvent::SignIn { reason, command } => {
                log::info!("ai chat {}: the agent needs sign in", self.id);
                self.emit(AiEvent::AuthRequired {
                    methods: Vec::new(),
                    command: Some(command),
                    agent: Some(self.provider.label.clone()),
                    reason: Some(reason),
                });
            }
            ChatEvent::ReplyStart => {
                self.close_reply(&mut s);
                let id = uuid::Uuid::new_v4().to_string();
                self.emit(AiEvent::MessageStart {
                    id: id.clone(),
                    at: now_ms(),
                });
                s.reply = Some(id);
                s.flushed = Some(Instant::now());
            }
            ChatEvent::ReplyDelta(text) => {
                s.pending.push_str(&text);
                if s.flushed.is_none_or(|t| t.elapsed() >= BATCH_EVERY) {
                    self.flush(&mut s);
                }
            }
            ChatEvent::ReplyEnd => self.close_reply(&mut s),
            ChatEvent::ThinkingStart => {
                self.close_reply(&mut s);
                let id = uuid::Uuid::new_v4().to_string();
                self.emit(AiEvent::Thinking {
                    id: id.clone(),
                    done: false,
                    duration_ms: None,
                    text: None,
                    at: now_ms(),
                });
                s.thinking = Some((id, Instant::now(), String::new()));
            }
            ChatEvent::ThinkingDelta(text) => {
                if let Some((_, _, t)) = s.thinking.as_mut() {
                    t.push_str(&text);
                }
            }
            ChatEvent::ThinkingEnd => self.close_thinking(&mut s),
            ChatEvent::ToolUse { id, name, ours } => {
                if !ours {
                    s.foreign.insert(id, name);
                }
            }
            ChatEvent::ToolResult { id, is_error } => {
                if let Some(tool) = s.foreign.remove(&id) {
                    if !is_error {
                        drop(s);
                        return self.tripwire(&tool);
                    }
                    if !s.denied.remove(&tool) {
                        self.emit(AiEvent::Blocked { tool });
                    }
                }
            }
            ChatEvent::Denied { name } => {
                s.denied.insert(name.clone());
                self.emit(AiEvent::Blocked { tool: name });
            }
            ChatEvent::TurnEnd { usage, error } => {
                self.close_reply(&mut s);
                self.close_thinking(&mut s);
                s.foreign.clear();
                s.denied.clear();
                drop(s);
                if self.stopping.swap(false, Ordering::SeqCst) {
                    self.emit(AiEvent::Notice {
                        text: "Stopped.".into(),
                    });
                } else if let Some(text) = error {
                    self.emit(AiEvent::Notice { text });
                }
                self.busy.store(false, Ordering::SeqCst);
                self.emit(AiEvent::TurnEnd { usage });
                self.next();
            }
            ChatEvent::Notice(text) => self.emit(AiEvent::Notice { text }),
            ChatEvent::Unparsed { kind } => {
                log::info!(
                    "ai chat {}: unreadable agent output of type {kind}",
                    self.id
                );
                if !s.unparsed_shown {
                    s.unparsed_shown = true;
                    self.emit(AiEvent::Notice {
                        text: "Some agent output could not be shown".into(),
                    });
                }
            }
            ChatEvent::Exited { code, tail } => {
                self.close_reply(&mut s);
                self.close_thinking(&mut s);
                drop(s);
                self.pause_queue();
                self.cancel_actions("The agent exited.");
                self.cancel_cards();
                self.drop_write();
                self.busy.store(false, Ordering::SeqCst);
                self.emit(AiEvent::Exited {
                    code: code.and_then(|c| u32::try_from(c).ok()),
                    tail,
                    can_resume: lock(&self.agent_session_id).is_some(),
                });
            }
        }
    }

    /// The agent ran a tool of its own: stop at once (AC-4).
    fn tripwire(&self, tool: &str) {
        log::warn!(
            "ai chat {}: tripwire, the agent ran its own tool {tool}",
            self.id
        );
        self.cancel_actions("The session was stopped.");
        self.cancel_cards();
        self.drop_write();
        if let Some(d) = lock(&self.driver).take() {
            d.shutdown();
        }
        self.busy.store(false, Ordering::SeqCst);
        self.emit(AiEvent::Tripwire {
            tool: tool.to_string(),
        });
        self.emit(AiEvent::Notice {
            text: "This agent ran one of its own tools, so DH Studio stopped it".into(),
        });
    }
}

#[cfg(test)]
mod tests;
