//! Codex behind the app wide chat (spec 0029): `codex app-server` with its
//! own tools switched off (`launch.rs`), as a child process in its own
//! process group, spoken to over JSON-RPC on its stdio (`rpc.rs`). One
//! Codex thread is one chat: `thread/start` or `thread/resume`, then one
//! `turn/start` per message and `turn/interrupt` for Stop. Every approval
//! Codex asks for a tool that is not DH Studio's is declined.

pub mod history;
pub mod launch;
pub mod rpc;
pub mod stream;

use crate::ai::agent::driver::{AgentDriver, ChatEvent, Sink};
use crate::ai::agent::process::kill_tree;
use crate::ai::events::{ModelView, Supports};
use rpc::{Incoming, Program, Rpc};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use stream::{Mapper, Note, TurnOutcome};
use tokio::sync::mpsc;

/// What to start, and where.
#[derive(Debug, Clone)]
pub struct Start {
    pub program: PathBuf,
    pub dir: PathBuf,
    pub env: Vec<(String, String)>,
    pub mcp_url: String,
    pub model: Option<String>,
    pub resume: Option<String>,
}

struct Shared {
    sink: Sink,
    mapper: Mutex<Mapper>,
    thread: Mutex<Option<String>>,
    turn: Mutex<Option<String>>,
    model: Mutex<Option<String>>,
    /// Set before DH Studio ends Codex, so that exit is not reported.
    closing: AtomicBool,
}

pub struct CodexDriver {
    rpc: Arc<Rpc>,
    shared: Arc<Shared>,
    tasks: Mutex<Vec<tauri::async_runtime::JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The program as the chat and History start it: same switches, same
/// folder. History passes no `mcp_url`.
pub fn program(
    program: PathBuf,
    dir: PathBuf,
    env: Vec<(String, String)>,
    mcp_url: Option<&str>,
) -> Program {
    let servers = launch::user_mcp_servers(launch::codex_home().as_deref());
    Program {
        program,
        args: launch::args(mcp_url, &servers),
        dir,
        env,
    }
}

/// The models Codex offers: `model` is what `turn/start` takes.
fn models(r: &Value) -> Vec<ModelView> {
    r["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["hidden"].as_bool() != Some(true))
        .filter_map(|m| {
            let id = m["model"].as_str().or(m["id"].as_str())?.to_string();
            let label = m["displayName"].as_str().unwrap_or(&id).to_string();
            Some(ModelView { id, label })
        })
        .collect()
}

impl Shared {
    fn sign_in(&self, reason: &str) {
        (self.sink)(ChatEvent::SignIn {
            reason: reason.to_string(),
            command: launch::SIGN_IN_COMMAND.to_string(),
        });
    }

    fn turn_done(&self, o: TurnOutcome) {
        *lock(&self.turn) = None;
        let error = match o.status.as_str() {
            "failed" => {
                let message = o.message.unwrap_or_else(|| "The turn failed.".into());
                match launch::sign_in_reason(o.error_info.as_deref(), &message) {
                    Some(reason) => {
                        self.sign_in(reason);
                        None
                    }
                    None => Some(message),
                }
            }
            _ => None,
        };
        let end = lock(&self.mapper).turn_end(error);
        (self.sink)(end);
    }
}

impl CodexDriver {
    /// Starts Codex; events follow on `sink`, `Ready` once its thread is
    /// open.
    pub fn start(start: Start, sink: Sink) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            sink,
            mapper: Mutex::new(Mapper::default()),
            thread: Mutex::new(None),
            turn: Mutex::new(None),
            model: Mutex::new(start.model.clone()),
            closing: AtomicBool::new(false),
        });
        let (in_tx, mut in_rx) = mpsc::unbounded_channel::<Incoming>();
        let p = program(
            start.program.clone(),
            start.dir.clone(),
            start.env.clone(),
            Some(&start.mcp_url),
        );
        let rpc = Arc::new(Rpc::spawn(
            &p,
            Arc::new(move |i| {
                let _ = in_tx.send(i);
            }),
        )?);
        let mut tasks = Vec::new();

        tasks.push(tauri::async_runtime::spawn({
            let (rpc, shared) = (rpc.clone(), shared.clone());
            async move {
                while let Some(i) = in_rx.recv().await {
                    match i {
                        Incoming::Notification { method, params } => {
                            let note = lock(&shared.mapper).notification(&method, &params);
                            match note {
                                Note::Events(events) => {
                                    events.into_iter().for_each(|e| (shared.sink)(e))
                                }
                                Note::TurnStarted(id) => *lock(&shared.turn) = Some(id),
                                Note::TurnDone(o) => shared.turn_done(o),
                            }
                        }
                        Incoming::Request { id, method, params } => {
                            let (denied, answer) = stream::answer(&method, &params);
                            if let Some(name) = denied {
                                log::info!("ai codex request denied for a non DH Studio tool");
                                (shared.sink)(ChatEvent::Denied { name });
                            }
                            rpc.respond(id, answer);
                        }
                        Incoming::Unparsed(kind) => (shared.sink)(ChatEvent::Unparsed { kind }),
                    }
                }
            }
        }));
        let exited = lock(&rpc.exited).take();
        tasks.push(tauri::async_runtime::spawn({
            let (ring, shared) = (rpc.ring.clone(), shared.clone());
            async move {
                let Some(exited) = exited else { return };
                let code = exited.await.ok().flatten();
                if shared.closing.load(Ordering::SeqCst) {
                    return;
                }
                log::info!("ai codex exited with {code:?}");
                let tail = ring.tail();
                if let Some(reason) = launch::sign_in_reason(None, &tail) {
                    shared.sign_in(reason);
                }
                (shared.sink)(ChatEvent::Exited { code, tail });
            }
        }));
        tasks.push(tauri::async_runtime::spawn({
            let (rpc, shared) = (rpc.clone(), shared.clone());
            async move {
                if let Err(e) = open(&rpc, &shared, &start).await {
                    if !shared.closing.load(Ordering::SeqCst) {
                        log::info!("ai codex start failed: {}", e.message);
                        (shared.sink)(ChatEvent::Notice(e.message));
                    }
                }
            }
        }));
        Ok(Self {
            rpc,
            shared,
            tasks: Mutex::new(tasks),
        })
    }
}

/// The handshake, the sign in check, the models, then the thread.
async fn open(rpc: &Rpc, shared: &Shared, start: &Start) -> Result<(), rpc::RpcError> {
    rpc.initialize().await?;
    let account = rpc
        .request("account/read", json!({}))
        .await
        .unwrap_or_default();
    if account["account"].is_null() && account["requiresOpenaiAuth"].as_bool() == Some(true) {
        shared.sign_in("Codex is not signed in.");
        return Ok(());
    }
    let models = match rpc.request("model/list", json!({ "limit": 100 })).await {
        Ok(r) => models(&r),
        Err(e) => {
            log::info!("ai codex model list refused: {}", e.message);
            Vec::new()
        }
    };
    let mut params = json!({
        "cwd": start.dir.display().to_string(),
        "approvalPolicy": launch::APPROVAL_POLICY,
        "sandbox": launch::SANDBOX,
    });
    let model = lock(&shared.model).clone();
    if let Some(m) = model.filter(|m| models.is_empty() || models.iter().any(|x| &x.id == m)) {
        params["model"] = json!(m);
    }
    let r = match start.resume.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => {
            params["threadId"] = json!(id);
            rpc.request("thread/resume", params).await?
        }
        None => rpc.request("thread/start", params).await?,
    };
    let thread = r["thread"]["id"].as_str().unwrap_or_default().to_string();
    if thread.is_empty() {
        return Err(rpc::RpcError {
            message: "Codex did not open a conversation.".into(),
        });
    }
    *lock(&shared.thread) = Some(thread.clone());
    (shared.sink)(ChatEvent::SessionId(thread));
    let current = r["model"].as_str().map(str::to_string);
    *lock(&shared.model) = current.clone();
    (shared.sink)(ChatEvent::Ready {
        models,
        current_model: current,
        supports: Supports {
            interrupt: true,
            history: true,
            resume: true,
            usage: true,
        },
    });
    Ok(())
}

impl AgentDriver for CodexDriver {
    fn send(&self, text: &str) -> Result<(), String> {
        if self.shared.closing.load(Ordering::SeqCst) {
            return Err("session_ended".into());
        }
        let thread = lock(&self.shared.thread)
            .clone()
            .ok_or_else(|| "session_ended".to_string())?;
        let mut params = json!({
            "threadId": thread,
            "input": [{ "type": "text", "text": text, "text_elements": [] }],
        });
        if let Some(m) = lock(&self.shared.model).clone() {
            params["model"] = json!(m);
        }
        let (rpc, shared) = (self.rpc.clone(), self.shared.clone());
        tauri::async_runtime::spawn(async move {
            match rpc.request("turn/start", params).await {
                Ok(r) => {
                    if let Some(id) = r["turn"]["id"].as_str() {
                        lock(&shared.turn).get_or_insert_with(|| id.to_string());
                    }
                }
                Err(e) if !shared.closing.load(Ordering::SeqCst) => {
                    shared.turn_done(TurnOutcome {
                        status: "failed".into(),
                        message: Some(e.message),
                        error_info: None,
                    });
                }
                Err(_) => {}
            }
        });
        Ok(())
    }

    fn interrupt(&self) {
        let thread = lock(&self.shared.thread).clone();
        let turn = lock(&self.shared.turn).clone();
        let (Some(thread), Some(turn)) = (thread, turn) else {
            return;
        };
        let rpc = self.rpc.clone();
        tauri::async_runtime::spawn(async move {
            let ask = rpc.request(
                "turn/interrupt",
                json!({ "threadId": thread, "turnId": turn }),
            );
            if let Ok(Err(e)) = tokio::time::timeout(Duration::from_secs(10), ask).await {
                log::info!("ai codex interrupt refused: {}", e.message);
            }
        });
    }

    fn set_model(&self, model: &str) -> Result<(), String> {
        if self.shared.closing.load(Ordering::SeqCst) {
            return Err("session_ended".into());
        }
        // `turn/start` takes it for this turn and the ones after.
        *lock(&self.shared.model) = Some(model.to_string());
        Ok(())
    }

    fn shutdown(&self) {
        self.shared.closing.store(true, Ordering::SeqCst);
        if let Some(pid) = self.rpc.pid {
            kill_tree(pid);
        }
        for t in lock(&self.tasks).drain(..) {
            t.abort();
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
