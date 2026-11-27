//! What DH Studio knows about a running agent beyond its screen (spec 0027
//! AC-6 to AC-10): whether a turn is running, whether the CLI waits for an
//! answer, and the model and mode the header shows. A thread tails the
//! hooks file and the agent's session log and turns them into events.

use super::super::events::{AiEvent, ChatItem, WaitingKind};
use super::super::session::Session;
use super::hooks::{self, HookEvent};
use super::profiles::{LogKind, Profile};
use super::session_log::{claude, LogEvent, Tail};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(200);
/// A tool call with no result and no screen output for this long may be
/// waiting on you (AC-9).
const QUIET: Duration = Duration::from_secs(3);
pub const MAYBE_TEXT: &str = "The agent may be waiting for you";

struct Waiting {
    kind: WaitingKind,
}

#[derive(Default)]
struct Header {
    model: Option<String>,
    mode: Option<String>,
}

pub struct Live {
    session: Weak<Session>,
    pub profile: &'static Profile,
    busy: AtomicBool,
    attached: AtomicBool,
    last_output: Mutex<Instant>,
    waiting: Mutex<Option<Waiting>>,
    pending_tools: Mutex<HashSet<String>>,
    header: Mutex<Header>,
    agent_session_id: Mutex<Option<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Live {
    pub fn new(
        session: &Arc<Session>,
        profile: &'static Profile,
        agent_session_id: Option<String>,
    ) -> Self {
        Self {
            session: Arc::downgrade(session),
            profile,
            busy: AtomicBool::new(false),
            attached: AtomicBool::new(false),
            last_output: Mutex::new(Instant::now()),
            waiting: Mutex::new(None),
            pending_tools: Mutex::new(HashSet::new()),
            header: Mutex::new(Header::default()),
            agent_session_id: Mutex::new(agent_session_id),
        }
    }

    fn emit(&self, event: AiEvent) {
        if let Some(s) = self.session.upgrade() {
            s.emit(event);
        }
    }

    fn status(&self) {
        let h = lock(&self.header);
        self.emit(AiEvent::AgentStatus {
            model: h.model.clone(),
            mode: h.mode.clone(),
            busy: self.is_busy(),
        });
    }

    /// Only an agent with a log reader can see a turn end, so only it is
    /// ever busy.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn set_busy(&self, busy: bool) {
        let busy = busy && self.profile.log.is_some();
        if self.busy.swap(busy, Ordering::SeqCst) != busy {
            if !busy {
                lock(&self.pending_tools).clear();
            }
            self.status();
        }
    }

    pub fn agent_session_id(&self) -> Option<String> {
        lock(&self.agent_session_id).clone()
    }

    /// The header picked a model: shown until the log records another.
    pub fn model_set(&self, name: &str) {
        lock(&self.header).model = Some(name.to_string());
        self.status();
    }

    /// The mode key was pressed: the next mode in the profile's list, until
    /// the log records the real one.
    pub fn mode_cycled(&self) {
        let modes = self.profile.modes;
        if modes.is_empty() {
            return;
        }
        {
            let mut h = lock(&self.header);
            let at = h
                .mode
                .as_deref()
                .and_then(|m| modes.iter().position(|x| *x == m));
            let next = at.map_or(1 % modes.len(), |i| (i + 1) % modes.len());
            h.mode = Some(modes[next].to_string());
        }
        self.status();
    }

    pub fn on_output(&self) {
        *lock(&self.last_output) = Instant::now();
        // A "may be waiting" card rests on the quiet screen alone.
        let maybe = lock(&self.waiting)
            .as_ref()
            .is_some_and(|w| w.kind == WaitingKind::Maybe);
        if maybe {
            self.clear_waiting();
        }
    }

    /// Keys reached the CLI: whatever it waited for was answered.
    pub fn on_input(&self) {
        self.clear_waiting();
    }

    pub fn clear_waiting(&self) {
        if lock(&self.waiting).take().is_some() {
            self.emit(AiEvent::WaitingCleared);
        }
    }

    fn raise(&self, kind: WaitingKind, text: String) {
        *lock(&self.waiting) = Some(Waiting { kind });
        self.emit(AiEvent::Waiting { kind, text });
    }

    /// The CLI exited: no turn and no question are left.
    pub fn exited(&self) {
        self.clear_waiting();
        self.set_busy(false);
    }

    fn attach(&self, id: String) {
        self.attached.store(true, Ordering::SeqCst);
        *lock(&self.agent_session_id) = Some(id.clone());
        log::info!("ai agent log reader attached");
        self.emit(AiEvent::LogAttached {
            agent_session_id: id,
        });
    }

    fn hook(&self, event: HookEvent, log: &mut Option<(Tail, claude::Parser)>) {
        match event {
            HookEvent::SessionStart {
                session_id,
                transcript_path,
            } => {
                let Some(path) = transcript_path else { return };
                if log.as_ref().is_some_and(|(t, _)| t.path() == path) {
                    return;
                }
                // A new conversation (`/clear`, `/resume`): its log from the top.
                *log = Some((Tail::new(path.clone()), claude::Parser::default()));
                let id = session_id
                    .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                self.set_busy(false);
                self.attach(id);
            }
            HookEvent::Notification {
                kind: Some(kind),
                message,
            } => self.raise(kind, message),
            HookEvent::Notification { kind: None, .. } => {}
            HookEvent::Stop => self.set_busy(false),
        }
    }

    fn log_event(&self, event: LogEvent) {
        match event {
            LogEvent::Item(item) => {
                if !matches!(item, ChatItem::User { .. }) {
                    self.clear_waiting();
                }
                self.emit(AiEvent::ChatItem { item });
            }
            LogEvent::ToolStarted(id) => {
                lock(&self.pending_tools).insert(id);
            }
            LogEvent::ToolDone(id) => {
                lock(&self.pending_tools).remove(&id);
            }
            LogEvent::Model(m) => {
                let changed = lock(&self.header).model.as_deref() != Some(m.as_str());
                if changed {
                    lock(&self.header).model = Some(m);
                    self.status();
                }
            }
            LogEvent::Mode(m) => {
                lock(&self.header).mode = Some(m);
                self.status();
            }
            LogEvent::TurnStarted => self.set_busy(true),
            LogEvent::TurnEnded => self.set_busy(false),
        }
    }

    /// The 3 second rule (AC-9): no hook said so, but a tool call has no
    /// result and the screen went quiet.
    fn check_quiet(&self) {
        if !self.attached.load(Ordering::SeqCst) || lock(&self.waiting).is_some() {
            return;
        }
        if lock(&self.pending_tools).is_empty() || lock(&self.last_output).elapsed() < QUIET {
            return;
        }
        self.raise(WaitingKind::Maybe, MAYBE_TEXT.into());
    }
}

/// Tails `hooks` and the agent's log until `closing` is set. `cwd` and
/// `live.agent_session_id` find the log before a hook names it.
pub fn spawn(live: Arc<Live>, cwd: PathBuf, hooks_file: PathBuf, closing: Arc<AtomicBool>) {
    let Some(kind) = live.profile.log else { return };
    std::thread::spawn(move || {
        let mut hooks_tail = Tail::new(hooks_file);
        let mut log: Option<(Tail, claude::Parser)> = None;
        while !closing.load(Ordering::SeqCst) {
            for line in hooks_tail.lines() {
                if let Some(event) = hooks::parse(&line) {
                    live.hook(event, &mut log);
                }
            }
            if log.is_none() {
                let found = match kind {
                    LogKind::Claude => live
                        .agent_session_id()
                        .and_then(|id| claude::find(&cwd, &id).map(|p| (id, p))),
                };
                if let Some((id, path)) = found {
                    log = Some((Tail::new(path), claude::Parser::default()));
                    live.attach(id);
                }
            }
            if let Some((tail, parser)) = log.as_mut() {
                for line in tail.lines() {
                    for event in parser.parse(&line) {
                        live.log_event(event);
                    }
                }
            }
            live.check_quiet();
            std::thread::sleep(POLL);
        }
    });
}
