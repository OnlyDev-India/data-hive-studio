//! Live conversations, in memory only (AC-21): one per editor tab, bound to
//! that tab's connection and database. Nothing here is ever written to disk.

use super::events::{AiEvent, DoneReason, WriteStatus};
use super::providers::Msg;
use super::settings::{AiSettings, ProviderConfig};
use super::tools::{TaskLimits, ToolCtx};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tokio::sync::oneshot;

/// Your answer to a write card.
#[derive(Debug)]
pub enum WriteDecision {
    /// Run this text: the proposal after bind values, past the gate.
    Run(String),
    Reject,
}

/// The one write card a session may hold (AC-11): `propose_write` waits on
/// the receiving end until you decide or the task stops.
#[derive(Default)]
pub struct WriteSlot(Option<(String, oneshot::Sender<WriteDecision>)>);

impl WriteSlot {
    pub fn hold(&mut self, call_id: &str) -> Result<oneshot::Receiver<WriteDecision>, String> {
        if self.0.is_some() {
            return Err("another write is already waiting for the user".into());
        }
        let (tx, rx) = oneshot::channel();
        self.0 = Some((call_id.to_string(), tx));
        Ok(rx)
    }

    pub fn resolve(&mut self, call_id: &str, decision: WriteDecision) -> Result<(), String> {
        match self.0.take() {
            Some((id, tx)) if id == call_id => tx
                .send(decision)
                .map_err(|_| "no_pending_write".to_string()),
            other => {
                self.0 = other;
                Err("no_pending_write".into())
            }
        }
    }

    /// Drops the card, if one waits, and returns its call id.
    pub fn take(&mut self) -> Option<String> {
        self.0.take().map(|(id, _)| id)
    }
}

/// Set when the task it belongs to is stopped, so a tool that is still
/// winding down never starts another provider call.
pub type StopFlag = Arc<AtomicBool>;

/// The live agent process behind a session on an installed agent: Stop
/// cancels its turn, the session's end stops it and its children.
pub trait AgentHandle: Send + Sync {
    /// Hands one request to the agent; the task's events follow on the
    /// session's channel. Fails once the agent process is gone.
    fn send(&self, req: &super::prompt::SendRequest) -> Result<(), String>;
    /// Signs in with one of the agent's methods, or tries again (`None`).
    fn authenticate(&self, method_id: Option<String>) -> Result<(), String>;
    fn cancel(&self);
    fn shutdown(&self);
    /// The real CLI in a terminal (spec 0027): it takes your keys directly
    /// and calls DH Studio's tools whenever you ask it something there.
    fn is_terminal(&self) -> bool {
        false
    }
    /// Keys you typed in the terminal view.
    fn input(&self, _data: &[u8]) -> Result<(), String> {
        Err("unsupported".into())
    }
    fn resize(&self, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("unsupported".into())
    }
    /// The kept output a new terminal view redraws from.
    fn snapshot(&self) -> Result<Vec<u8>, String> {
        Err("unsupported".into())
    }
    /// A header or waiting card action (spec 0027 AC-8, AC-9). True when
    /// it opens one of the CLI's own screens.
    fn action(&self, _action: &super::agent::AgentAction) -> Result<bool, String> {
        Err("unsupported".into())
    }
    /// The slash menu's commands (AC-7).
    fn commands(&self) -> Result<Vec<super::agent::AgentCommand>, String> {
        Err("unsupported".into())
    }
}

pub struct Session {
    pub id: String,
    /// The saved connection this session reads, so changing its access
    /// level can end it. `None` for a connection that isn't saved.
    pub saved_name: Option<String>,
    pub provider: ProviderConfig,
    pub ctx: ToolCtx,
    pub system: String,
    channel: Channel<AiEvent>,
    /// Only ever a consistent history: every tool call followed by its
    /// result. A stopped task leaves the last consistent one.
    transcript: Mutex<Vec<Msg>>,
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    stop_flag: Mutex<StopFlag>,
    /// The run id of the agent read in flight, so Stop can cancel it in
    /// the database (AC-15), not only drop its future.
    read_run: Mutex<Option<String>>,
    pending_write: Mutex<WriteSlot>,
    /// The running task's limits, for tool calls that arrive over MCP.
    limits: Mutex<TaskLimits>,
    tool_calls: AtomicU32,
    /// Whether this task already sent an editor suggestion.
    suggested: AtomicBool,
    agent: Mutex<Option<Arc<dyn AgentHandle>>>,
    busy: AtomicBool,
    ended: AtomicBool,
}

impl Session {
    pub fn new(
        saved_name: Option<String>,
        provider: ProviderConfig,
        ctx: ToolCtx,
        system: String,
        channel: Channel<AiEvent>,
        limits: TaskLimits,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            saved_name,
            provider,
            ctx,
            system,
            channel,
            transcript: Mutex::new(Vec::new()),
            task: Mutex::new(None),
            stop_flag: Mutex::new(Arc::new(AtomicBool::new(false))),
            read_run: Mutex::new(None),
            pending_write: Mutex::new(WriteSlot::default()),
            limits: Mutex::new(limits),
            tool_calls: AtomicU32::new(0),
            suggested: AtomicBool::new(false),
            agent: Mutex::new(None),
            busy: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        }
    }

    pub fn emit(&self, event: AiEvent) {
        if !self.ended.load(Ordering::SeqCst) {
            let _ = self.channel.send(event);
        }
    }

    pub fn transcript(&self) -> Vec<Msg> {
        self.transcript
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn commit(&self, msgs: &[Msg]) {
        if !self.ended.load(Ordering::SeqCst) {
            *self.transcript.lock().unwrap_or_else(|e| e.into_inner()) = msgs.to_vec();
        }
    }

    /// Claims the session for one task, with the flag its Stop sets; `None`
    /// while another is running.
    pub fn try_begin(&self) -> Option<StopFlag> {
        if self.ended.load(Ordering::SeqCst) || self.busy.swap(true, Ordering::SeqCst) {
            return None;
        }
        let flag: StopFlag = Arc::new(AtomicBool::new(false));
        *lock(&self.stop_flag) = flag.clone();
        self.tool_calls.store(0, Ordering::SeqCst);
        self.suggested.store(false, Ordering::SeqCst);
        Some(flag)
    }

    pub fn is_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    /// Whether a tool call over MCP may run now: while a task you sent is
    /// running, or at any time on a terminal agent, where you ask the CLI
    /// directly and DH Studio sees no task start.
    pub fn accepts_tool_calls(&self) -> bool {
        !self.is_ended() && (self.is_busy() || self.agent().is_some_and(|a| a.is_terminal()))
    }

    /// A new request reached a terminal agent (you pressed Enter in it):
    /// its tool calls count against the limit afresh.
    pub fn new_turn(&self) {
        self.tool_calls.store(0, Ordering::SeqCst);
        self.suggested.store(false, Ordering::SeqCst);
    }

    pub fn set_limits(&self, limits: TaskLimits) {
        *lock(&self.limits) = limits;
    }

    pub fn limits(&self) -> TaskLimits {
        *lock(&self.limits)
    }

    /// Counts one tool call against the running task's limit (AC-15);
    /// false once the limit is used up.
    pub fn count_tool_call(&self) -> bool {
        let max = self.limits().max_tool_calls;
        self.tool_calls.fetch_add(1, Ordering::SeqCst) < max
    }

    /// An agent's task used up its tool calls: tell the panel, cancel the
    /// agent's turn and end the task with `limit`.
    pub fn hit_limit(&self) {
        let max = self.limits().max_tool_calls;
        self.emit(AiEvent::Error {
            kind: "limit".into(),
            message: format!("Stopped after {max} tool calls (Settings → AI sets the limit)."),
            stderr_tail: None,
        });
        if let Some(agent) = self.agent() {
            agent.cancel();
        }
        self.finish(DoneReason::Limit);
    }

    pub fn suggested(&self) -> bool {
        self.suggested.load(Ordering::SeqCst)
    }

    /// The agent behind the session failed: cancel a pending write card and
    /// end the running task with `error`.
    pub fn fail(&self) {
        self.drop_write();
        self.finish(DoneReason::Error);
    }

    pub fn set_agent(&self, agent: Arc<dyn AgentHandle>) {
        *lock(&self.agent) = Some(agent);
    }

    pub fn agent(&self) -> Option<Arc<dyn AgentHandle>> {
        lock(&self.agent).clone()
    }

    /// Hands your answer to the waiting `propose_write`.
    pub fn resolve_write(&self, call_id: &str, decision: WriteDecision) -> Result<(), String> {
        lock(&self.pending_write).resolve(call_id, decision)
    }

    /// Cancels a pending card (Stop, the session's end).
    fn drop_write(&self) {
        if let Some(call_id) = lock(&self.pending_write).take() {
            self.emit(AiEvent::WriteResolved {
                call_id,
                status: WriteStatus::Stopped,
                rows_affected: None,
                error: None,
            });
        }
    }

    pub fn set_task(&self, handle: tauri::async_runtime::JoinHandle<()>) {
        *self.task.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    }

    /// Ends the running task with `reason`. Only the first caller emits
    /// `done`, so a Stop racing the task's own end reports once.
    pub fn finish(&self, reason: DoneReason) {
        if self.busy.swap(false, Ordering::SeqCst) {
            self.emit(AiEvent::Done { reason });
        }
    }

    /// Stop (AC-15): ends the task at once and cancels a pending write card.
    /// A read in flight is cancelled in the database first (dropping its
    /// future alone would leave the statement running), then the task is
    /// aborted; nothing it does in between reaches the provider.
    pub fn stop(&self) {
        lock(&self.stop_flag).store(true, Ordering::SeqCst);
        self.drop_write();
        // A terminal agent's turn runs without a task here, so Stop always
        // reaches it.
        if let Some(agent) = self.agent().filter(|a| self.is_busy() || a.is_terminal()) {
            agent.cancel();
        }
        let task = lock(&self.task).take();
        let read = lock(&self.read_run).take();
        match (task, read) {
            (task, Some(run_id)) => {
                // An agent's read runs inside its MCP call, with no task here.
                let conn_id = self.ctx.conn_id.clone();
                tauri::async_runtime::spawn(async move {
                    crate::db::cancel_run(&conn_id, &run_id).await;
                    if let Some(task) = task {
                        task.abort();
                    }
                });
            }
            (Some(task), None) => task.abort(),
            _ => {}
        }
        self.finish(DoneReason::Stopped);
    }

    pub fn end(&self) {
        self.stop();
        self.ended.store(true, Ordering::SeqCst);
        if let Some(agent) = lock(&self.agent).take() {
            agent.shutdown();
        }
        log::info!("ai session {} ended", self.id);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl super::tools::ToolHost for Session {
    fn emit(&self, event: AiEvent) {
        Session::emit(self, event);
    }

    /// The per tab session reads one connection only, its own.
    fn set_read_run(&self, _conn_id: &str, run_id: Option<String>) {
        *lock(&self.read_run) = run_id;
    }

    fn hold_write(&self, call_id: &str) -> Result<oneshot::Receiver<WriteDecision>, String> {
        lock(&self.pending_write).hold(call_id)
    }

    fn mark_suggested(&self) {
        self.suggested.store(true, Ordering::SeqCst);
    }
}

/// App wide assistant state: the settings (loaded at startup, no network)
/// and the live sessions.
pub struct AiState {
    pub dir: PathBuf,
    settings: Mutex<AiSettings>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    /// The one app wide chat (spec 0029).
    chat: Mutex<Option<Arc<super::chat::ChatSession>>>,
}

impl AiState {
    pub fn new(dir: PathBuf) -> Self {
        let settings = super::settings::load(&dir);
        Self {
            dir,
            settings: Mutex::new(settings),
            sessions: Mutex::new(HashMap::new()),
            chat: Mutex::new(None),
        }
    }

    /// Makes `chat` the app wide chat, ending the one before it.
    pub fn set_chat(&self, chat: Arc<super::chat::ChatSession>) {
        if let Some(old) = lock(&self.chat).replace(chat) {
            old.end();
        }
    }

    /// The app wide chat with this id, while it lives.
    pub fn chat(&self, id: &str) -> Option<Arc<super::chat::ChatSession>> {
        lock(&self.chat)
            .clone()
            .filter(|c| c.id == id && !c.is_ended())
    }

    pub fn end_chat(&self, id: &str) -> bool {
        let mut slot = lock(&self.chat);
        if slot.as_ref().is_some_and(|c| c.id == id) {
            if let Some(c) = slot.take() {
                c.end();
            }
            return true;
        }
        false
    }

    /// Whether a per tab session runs an installed agent (spec 0027), so
    /// its per connection workspace folder is in use.
    pub fn has_agent_sessions(&self) -> bool {
        lock(&self.sessions).values().any(|s| s.agent().is_some())
    }

    pub fn settings(&self) -> AiSettings {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_settings(&self, next: AiSettings) {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = next;
    }

    pub fn insert(&self, session: Arc<Session>) {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session.id.clone(), session);
    }

    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    pub fn end(&self, id: &str) {
        let removed = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        if let Some(s) = removed {
            s.end();
        }
    }

    /// Turning the assistant off, or quitting, ends every session at once.
    pub fn end_all(&self) {
        if let Some(c) = lock(&self.chat).take() {
            c.end();
        }
        self.end_where(|_| true);
    }

    /// Changing a connection's access level ends its sessions, so the next
    /// question starts under the new level and nothing is sent under the old.
    pub fn end_for_saved(&self, name: &str) {
        self.end_where(|s| s.saved_name.as_deref() == Some(name));
    }

    /// Ends the sessions on these open connections (spec 0030 AC-9).
    pub fn end_for_conns(&self, conn_ids: &[String]) {
        self.end_where(|s| conn_ids.contains(&s.ctx.conn_id));
    }

    fn end_where(&self, pick: impl Fn(&Session) -> bool) {
        let picked: Vec<_> = {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let ids: Vec<String> = sessions
                .values()
                .filter(|s| pick(s))
                .map(|s| s.id.clone())
                .collect();
            ids.iter().filter_map(|id| sessions.remove(id)).collect()
        };
        for s in picked {
            s.end();
        }
    }
}
