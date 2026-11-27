//! A JSON-RPC client for `codex app-server` over the child's stdio: one
//! JSON object a line, the `jsonrpc` field left out. Requests wait for
//! their answer by id; notifications and the requests Codex sends DH
//! Studio go to the handler the caller gives.

use crate::ai::agent::process::StderrRing;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

/// What to start, and where.
#[derive(Debug, Clone)]
pub struct Program {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub env: Vec<(String, String)>,
}

/// A line Codex sent that is not an answer to DH Studio.
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// A line that is not JSON-RPC: only its kind is kept.
    Unparsed(String),
}

pub type Handler = Arc<dyn Fn(Incoming) + Send + Sync>;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;

/// An error answer, or the process gone before it answered.
#[derive(Debug, Clone)]
pub struct RpcError {
    pub message: String,
}

pub struct Rpc {
    tx: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
    pub pid: Option<u32>,
    pub ring: Arc<StderrRing>,
    /// Resolves with the exit code once the process ends.
    pub exited: Mutex<Option<oneshot::Receiver<Option<i32>>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Rpc {
    /// Starts the program in its own process group and reads its output.
    pub fn spawn(p: &Program, handler: Handler) -> Result<Self, String> {
        let mut cmd = tokio::process::Command::new(&p.program);
        cmd.args(&p.args)
            .envs(p.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&p.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd.spawn().map_err(|e| {
            log::info!("ai codex failed to start: {e}");
            "spawn_failed".to_string()
        })?;
        let pid = child.id();
        let (Some(mut stdin), Some(stdout), Some(mut stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("spawn_failed".into());
        };
        let ring = Arc::new(StderrRing::default());
        let pending: Pending = Arc::default();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let (exit_tx, exit_rx) = oneshot::channel();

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
        // Never logged: an agent may print what you asked.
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
            let pending = pending.clone();
            async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(incoming) = route(&pending, &line) {
                        handler(incoming);
                    }
                }
            }
        });
        tauri::async_runtime::spawn({
            let pending = pending.clone();
            async move {
                let status = child.wait().await;
                let _ = tokio::time::timeout(Duration::from_secs(1), reader).await;
                for (_, waiter) in lock(&pending).drain() {
                    let _ = waiter.send(Err(RpcError {
                        message: "Codex ended before it answered.".into(),
                    }));
                }
                let _ = exit_tx.send(status.ok().and_then(|s| s.code()));
            }
        });
        Ok(Self {
            tx,
            pending,
            next: AtomicU64::new(0),
            pid,
            ring,
            exited: Mutex::new(Some(exit_rx)),
        })
    }

    fn write(&self, v: Value) -> Result<(), RpcError> {
        self.tx.send(v.to_string()).map_err(|_| RpcError {
            message: "session_ended".into(),
        })
    }

    /// Sends a request and waits for its answer.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, tx);
        if let Err(e) = self.write(json!({ "id": id, "method": method, "params": params })) {
            lock(&self.pending).remove(&id);
            return Err(e);
        }
        rx.await.unwrap_or_else(|_| {
            Err(RpcError {
                message: "session_ended".into(),
            })
        })
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.write(json!({ "method": method, "params": params }));
    }

    /// Answers a request Codex sent.
    pub fn respond(&self, id: Value, result: Result<Value, String>) {
        let line = match result {
            Ok(result) => json!({ "id": id, "result": result }),
            Err(message) => json!({ "id": id, "error": { "code": -32000, "message": message } }),
        };
        let _ = self.write(line);
    }

    /// The handshake every connection starts with.
    pub async fn initialize(&self) -> Result<Value, RpcError> {
        let r = self
            .request(
                "initialize",
                json!({
                    "clientInfo": { "name": "dh-studio", "title": "DH Studio", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": null,
                }),
            )
            .await?;
        self.notify("initialized", json!({}));
        Ok(r)
    }
}

/// Hands an answer to its waiting request, or returns what else came.
fn route(pending: &Pending, line: &str) -> Option<Incoming> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Some(Incoming::Unparsed("not_json".into()));
    };
    let method = v["method"].as_str().map(str::to_string);
    match (method, v.get("id")) {
        (Some(method), Some(id)) => Some(Incoming::Request {
            id: id.clone(),
            method,
            params: v["params"].clone(),
        }),
        (Some(method), None) => Some(Incoming::Notification {
            method,
            params: v["params"].clone(),
        }),
        (None, Some(id)) => {
            let waiter = id.as_u64().and_then(|id| lock(pending).remove(&id));
            if let Some(waiter) = waiter {
                let answer = match v.get("error") {
                    Some(e) => Err(RpcError {
                        message: e["message"].as_str().unwrap_or("error").to_string(),
                    }),
                    None => Ok(v["result"].clone()),
                };
                let _ = waiter.send(answer);
            }
            None
        }
        (None, None) => Some(Incoming::Unparsed("no_method".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_go_to_their_request_and_the_rest_to_the_handler() {
        let pending: Pending = Arc::default();
        let (tx, mut rx) = oneshot::channel();
        lock(&pending).insert(3, tx);
        assert!(route(&pending, r#"{"id":3,"result":{"ok":true}}"#).is_none());
        assert_eq!(rx.try_recv().unwrap().unwrap()["ok"], true);
        assert!(matches!(
            route(&pending, r#"{"method":"turn/started","params":{}}"#),
            Some(Incoming::Notification { .. })
        ));
        assert!(matches!(
            route(
                &pending,
                r#"{"id":"r1","method":"item/fileChange/requestApproval","params":{}}"#
            ),
            Some(Incoming::Request { .. })
        ));
        assert!(matches!(
            route(&pending, "garbage"),
            Some(Incoming::Unparsed(_))
        ));
        assert!(route(&pending, "  ").is_none());
    }
}
