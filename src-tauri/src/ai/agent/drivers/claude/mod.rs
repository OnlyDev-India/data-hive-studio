//! Claude Code behind the app wide chat (spec 0029): `claude -p` with
//! stream JSON in and out, its own tools switched off (`launch.rs`), as a
//! child process in its own process group. DH Studio writes your messages
//! and two control requests (`initialize` for the model list, `interrupt`
//! for Stop) to its stdin and reads everything back from its stdout.
//!
//! If `initialize` fails, Stop ends the process and starts it again with
//! `--resume`, so the conversation goes on, and a model change does the same
//! before the next turn.

pub mod launch;
pub mod stream;

use crate::ai::agent::driver::{AgentDriver, ChatEvent, Sink};
use crate::ai::agent::process::{kill_tree, StderrRing};
use crate::ai::events::{ModelView, Supports};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

/// How long `initialize` may take before the chat opens without it.
const INIT_WAIT: Duration = Duration::from_secs(15);
const INIT_ID: &str = "dh-init";

/// What to start, and where.
#[derive(Debug, Clone)]
pub struct Start {
    pub program: PathBuf,
    pub dir: PathBuf,
    pub mcp_config: PathBuf,
    pub model: Option<String>,
    pub resume: Option<String>,
    pub env: Vec<(String, String)>,
}

/// One running `claude` process.
struct Proc {
    tx: mpsc::UnboundedSender<String>,
    pid: Option<u32>,
    /// Set before DH Studio ends it, so that exit is not reported.
    closing: Arc<AtomicBool>,
}

struct Inner {
    start: Mutex<Start>,
    sink: Sink,
    proc: Mutex<Option<Proc>>,
    /// `initialize` worked, so `interrupt` can be sent.
    control: AtomicBool,
    ready_sent: AtomicBool,
    session_id: Mutex<Option<String>>,
    /// A model was picked with no control channel: the next send starts
    /// the process again with `--model` and `--resume`.
    restart: AtomicBool,
    closed: AtomicBool,
}

pub struct ClaudeDriver {
    inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl ClaudeDriver {
    /// Starts Claude Code; events follow on `sink`, `Ready` first.
    pub fn start(start: Start, sink: Sink) -> Result<Self, String> {
        let inner = Arc::new(Inner {
            start: Mutex::new(start),
            sink,
            proc: Mutex::new(None),
            control: AtomicBool::new(false),
            ready_sent: AtomicBool::new(false),
            session_id: Mutex::new(None),
            restart: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        });
        spawn_proc(&inner)?;
        // The chat opens without the model list if `initialize` never answers.
        let weak = Arc::downgrade(&inner);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(INIT_WAIT).await;
            if let Some(inner) = weak.upgrade() {
                inner.ready(Vec::new(), false);
            }
        });
        Ok(Self { inner })
    }
}

impl Inner {
    fn write(&self, line: String) -> Result<(), String> {
        match &*lock(&self.proc) {
            Some(p) => p.tx.send(line).map_err(|_| "session_ended".to_string()),
            None => Err("session_ended".into()),
        }
    }

    fn ready(&self, models: Vec<ModelView>, control: bool) {
        if self.ready_sent.swap(true, Ordering::SeqCst) {
            return;
        }
        self.control.store(control, Ordering::SeqCst);
        (self.sink)(ChatEvent::Ready {
            models,
            current_model: lock(&self.start).model.clone(),
            supports: Supports {
                interrupt: true,
                history: true,
                resume: true,
                usage: true,
            },
        });
    }

    fn on_line(&self, parsed: stream::Line) {
        match parsed {
            stream::Line::Event(ChatEvent::SessionId(id)) => {
                *lock(&self.session_id) = Some(id.clone());
                (self.sink)(ChatEvent::SessionId(id));
            }
            // A sign in error shows the sign in card, not a plain notice.
            stream::Line::Event(ChatEvent::TurnEnd {
                usage,
                error: Some(error),
            }) => {
                let error = match launch::sign_in_reason(&error) {
                    Some(reason) => {
                        self.sign_in(reason);
                        None
                    }
                    None => Some(error),
                };
                (self.sink)(ChatEvent::TurnEnd { usage, error });
            }
            stream::Line::Event(e) => (self.sink)(e),
            stream::Line::ControlResponse {
                request_id,
                ok,
                response,
            } if request_id == INIT_ID => {
                let models = if ok { models(&response) } else { Vec::new() };
                if !ok {
                    log::info!("ai claude initialize refused; Stop will end and resume");
                }
                self.ready(models, ok);
            }
            stream::Line::ControlResponse { .. } => {}
            // Nothing should ask with `--permission-prompts none`; if
            // something does, only DH Studio's own tools are allowed.
            stream::Line::PermissionRequest {
                request_id,
                tool,
                input,
            } => {
                let answer = if launch::is_ours(&tool) {
                    json!({ "behavior": "allow", "updatedInput": input })
                } else {
                    (self.sink)(ChatEvent::Denied { name: tool });
                    json!({ "behavior": "deny", "message": "DH Studio allows only its own tools." })
                };
                let _ = self.write(
                    json!({
                        "type": "control_response",
                        "response": { "subtype": "success", "request_id": request_id, "response": answer }
                    })
                    .to_string(),
                );
            }
        }
    }

    fn sign_in(&self, reason: &str) {
        (self.sink)(ChatEvent::SignIn {
            reason: reason.to_string(),
            command: launch::SIGN_IN_COMMAND.to_string(),
        });
    }

    /// Ends the process and starts it again on the same conversation.
    fn respawn(self: &Arc<Self>) -> Result<(), String> {
        self.kill_current();
        let resume = lock(&self.session_id).clone();
        lock(&self.start).resume = resume;
        spawn_proc(self)
    }

    fn kill_current(&self) {
        if let Some(p) = lock(&self.proc).take() {
            p.closing.store(true, Ordering::SeqCst);
            match p.pid {
                Some(pid) => kill_tree(pid),
                None => drop(p.tx),
            }
        }
    }
}

/// The models `initialize` reports: `value` is what `--model` takes.
fn models(response: &Value) -> Vec<ModelView> {
    response["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["value"].as_str()?.to_string();
            let label = m["displayName"].as_str().unwrap_or(&id).to_string();
            Some(ModelView { id, label })
        })
        .collect()
}

fn spawn_proc(inner: &Arc<Inner>) -> Result<(), String> {
    let start = lock(&inner.start).clone();
    let args = launch::args(
        &start.mcp_config,
        start.model.as_deref(),
        start.resume.as_deref(),
    );
    let mut cmd = tokio::process::Command::new(&start.program);
    cmd.args(&args)
        .envs(start.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&start.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(|e| {
        log::info!("ai claude failed to start: {e}");
        "spawn_failed".to_string()
    })?;
    let pid = child.id();
    let (Some(mut stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err("spawn_failed".into());
    };
    let closing = Arc::new(AtomicBool::new(false));
    let ring = Arc::new(StderrRing::default());
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();

    tauri::async_runtime::spawn(async move {
        while let Some(line) = rx.recv().await {
            let ok = stdin.write_all(line.as_bytes()).await.is_ok()
                && stdin.write_all(b"\n").await.is_ok()
                && stdin.flush().await.is_ok();
            if !ok {
                break;
            }
        }
    });
    tauri::async_runtime::spawn({
        let ring = ring.clone();
        async move {
            let mut buf = vec![0u8; 8 * 1024];
            while let Ok(n) = stderr.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                ring.push(&buf[..n]);
            }
        }
    });
    let reader = tauri::async_runtime::spawn({
        let weak = Arc::downgrade(inner);
        let closing = closing.clone();
        async move {
            let mut parser = stream::Parser::default();
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Some(inner) = weak.upgrade() else { break };
                if closing.load(Ordering::SeqCst) {
                    break;
                }
                for parsed in parser.parse(&line) {
                    inner.on_line(parsed);
                }
            }
        }
    });
    tauri::async_runtime::spawn({
        let weak = Arc::downgrade(inner);
        let closing = closing.clone();
        async move {
            let status = child.wait().await;
            // Let the last stdout lines land before the exit shows.
            let _ = tokio::time::timeout(Duration::from_secs(1), reader).await;
            if closing.load(Ordering::SeqCst) {
                return;
            }
            if let Some(inner) = weak.upgrade() {
                let code = status.ok().and_then(|s| s.code());
                log::info!("ai claude exited with {code:?}");
                *lock(&inner.proc) = None;
                let tail = ring.tail();
                // Signed out before the first turn: the CLI ends at once.
                if let Some(reason) = launch::sign_in_reason(&tail) {
                    inner.sign_in(reason);
                }
                (inner.sink)(ChatEvent::Exited { code, tail });
            }
        }
    });

    let _ = tx.send(
        json!({ "type": "control_request", "request_id": INIT_ID, "request": { "subtype": "initialize" } }).to_string(),
    );
    *lock(&inner.proc) = Some(Proc { tx, pid, closing });
    Ok(())
}

impl AgentDriver for ClaudeDriver {
    fn send(&self, text: &str) -> Result<(), String> {
        if self.inner.closed.load(Ordering::SeqCst) {
            return Err("session_ended".into());
        }
        if self.inner.restart.swap(false, Ordering::SeqCst) {
            self.inner.respawn()?;
        }
        self.inner.write(
            json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string(),
        )
    }

    fn interrupt(&self) {
        let inner = &self.inner;
        if inner.control.load(Ordering::SeqCst) {
            let _ = inner.write(
                json!({
                    "type": "control_request",
                    "request_id": uuid::Uuid::new_v4().to_string(),
                    "request": { "subtype": "interrupt" }
                })
                .to_string(),
            );
            return;
        }
        // No control channel: end the process and resume the same session.
        if let Err(e) = inner.respawn() {
            (inner.sink)(ChatEvent::Exited {
                code: None,
                tail: e,
            });
            return;
        }
        (inner.sink)(ChatEvent::TurnEnd {
            usage: None,
            error: None,
        });
    }

    fn set_model(&self, model: &str) -> Result<(), String> {
        let inner = &self.inner;
        if inner.closed.load(Ordering::SeqCst) {
            return Err("session_ended".into());
        }
        lock(&inner.start).model = Some(model.to_string());
        if inner.control.load(Ordering::SeqCst) {
            return inner.write(
                json!({
                    "type": "control_request",
                    "request_id": uuid::Uuid::new_v4().to_string(),
                    "request": { "subtype": "set_model", "model": model }
                })
                .to_string(),
            );
        }
        inner.restart.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn shutdown(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.inner.kill_current();
    }
}

#[cfg(all(test, unix))]
mod tests;
