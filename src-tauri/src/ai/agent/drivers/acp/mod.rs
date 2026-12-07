//! Agents that speak ACP behind the app wide chat (spec 0029): Gemini CLI,
//! OpenCode and your own agent. The agent runs as a child process in the
//! assistant workspace, in its own process group, and talks ACP over its
//! stdio. DH Studio declines the file system and terminal capabilities,
//! hands the agent only its own MCP server, denies every permission request
//! for a tool that is not DH Studio's, and reports every tool call so the
//! chat's tripwire can stop an agent whose own tools still run (AC-4).

pub mod history;
pub mod launch;
mod updates;

use crate::ai::agent::driver::{AgentDriver, ChatEvent, Sink};
use crate::ai::agent::process::{kill_tree, StderrRing};
use crate::ai::detect::MCP_SERVER_NAME;
use crate::ai::events::{ModelView, Supports};
use agent_client_protocol::schema::v1::{
    CancelNotification, ClientCapabilities, ContentBlock, Error, ErrorCode, FileSystemCapabilities,
    HttpHeader, Implementation, InitializeRequest, InitializeResponse, LoadSessionRequest,
    McpServer, McpServerHttp, NewSessionRequest, PromptRequest, RequestPermissionRequest,
    ResumeSessionRequest, SessionConfigKind, SessionConfigOption, SessionConfigOptionCategory,
    SessionConfigOptionValue, SessionConfigSelectOptions, SessionId, SessionNotification,
    SetSessionConfigOptionRequest, StopReason, TextContent,
};
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::{Agent, ByteStreams, ConnectionTo};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
use updates::Mapper;

/// What to start, and where.
#[derive(Debug, Clone)]
pub struct Start {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub env: Vec<(String, String)>,
    pub mcp_url: String,
    pub mcp_token: String,
    pub model: Option<String>,
    pub resume: Option<String>,
    /// The terminal command that signs this agent in.
    pub sign_in: Option<String>,
    pub label: String,
}

enum Cmd {
    Prompt(String),
    SetModel(String),
}

/// What the connection task shares with the driver.
struct Shared {
    sink: Sink,
    /// The live connection and its ACP session, once the session is open.
    conn: Mutex<Option<(ConnectionTo<Agent>, SessionId)>>,
    mapper: Mutex<Mapper>,
    /// Set before DH Studio ends the agent, so that exit is not reported.
    closing: AtomicBool,
    /// While `session/load` replays an old conversation: none of it is
    /// shown again.
    replaying: AtomicBool,
}

pub struct AcpDriver {
    tx: mpsc::UnboundedSender<Cmd>,
    shared: Arc<Shared>,
    pid: Option<u32>,
    tasks: Mutex<Vec<tauri::async_runtime::JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn emit_all(&self, events: Vec<ChatEvent>) {
        for e in events {
            (self.sink)(e);
        }
    }
}

/// The agent's model picker: the select option in the `model` category.
fn model_option(
    options: Option<&[SessionConfigOption]>,
) -> Option<(String, Vec<ModelView>, String)> {
    let o = options?
        .iter()
        .find(|o| o.category == Some(SessionConfigOptionCategory::Model))?;
    let SessionConfigKind::Select(s) = &o.kind else {
        return None;
    };
    let list: Vec<_> = match &s.options {
        SessionConfigSelectOptions::Ungrouped(v) => v.iter().collect(),
        SessionConfigSelectOptions::Grouped(g) => g.iter().flat_map(|g| &g.options).collect(),
        _ => Vec::new(),
    };
    let models = list
        .into_iter()
        .map(|m| ModelView {
            id: m.value.to_string(),
            label: m.name.clone(),
        })
        .collect();
    Some((o.id.to_string(), models, s.current_value.to_string()))
}

impl AcpDriver {
    /// Starts the agent; events follow on `sink`, `Ready` once its session
    /// is open.
    pub fn start(start: Start, sink: Sink) -> Result<Self, String> {
        let mut cmd = tokio::process::Command::new(&start.program);
        cmd.args(&start.args)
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
            log::info!("ai acp agent {} failed to start: {e}", start.label);
            "spawn_failed".to_string()
        })?;
        let pid = child.id();
        let (Some(stdin), Some(stdout), Some(mut stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("spawn_failed".into());
        };
        let shared = Arc::new(Shared {
            sink,
            conn: Mutex::new(None),
            mapper: Mutex::new(Mapper::default()),
            closing: AtomicBool::new(false),
            replaying: AtomicBool::new(false),
        });
        let ring = Arc::new(StderrRing::default());
        let (tx, rx) = mpsc::unbounded_channel();
        let mut tasks = Vec::new();

        // Never logged: an agent may print what you asked.
        tasks.push(tauri::async_runtime::spawn({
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
        }));
        tasks.push(tauri::async_runtime::spawn({
            let shared = shared.clone();
            let label = start.label.clone();
            async move {
                let status = child.wait().await;
                // Let the last lines land before the exit shows.
                tokio::time::sleep(Duration::from_millis(200)).await;
                if shared.closing.load(Ordering::SeqCst) {
                    return;
                }
                let code = status.ok().and_then(|s| s.code());
                log::info!("ai acp agent {label} exited with {code:?}");
                *lock(&shared.conn) = None;
                (shared.sink)(ChatEvent::Exited {
                    code,
                    tail: ring.tail(),
                });
            }
        }));
        tasks.push(tauri::async_runtime::spawn(run(
            shared.clone(),
            start,
            stdin,
            stdout,
            rx,
        )));
        Ok(Self {
            tx,
            shared,
            pid,
            tasks: Mutex::new(tasks),
        })
    }
}

async fn run(
    shared: Arc<Shared>,
    start: Start,
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    rx: mpsc::UnboundedReceiver<Cmd>,
) {
    let transport = ByteStreams::new(stdin.compat_write(), stdout.compat());
    let on_update = shared.clone();
    let on_permission = shared.clone();
    let conv = shared.clone();
    let result = agent_client_protocol::Client
        .builder()
        .name("dh-studio")
        .on_receive_notification(
            async move |n: SessionNotification, _cx| {
                if !on_update.replaying.load(Ordering::SeqCst) {
                    let events = lock(&on_update.mapper).map(n.update);
                    on_update.emit_all(events);
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |req: RequestPermissionRequest, responder, _cx| {
                let (denied, answer) = launch::decide(&req);
                if let Some(name) = denied {
                    log::info!("ai acp permission denied for a non DH Studio tool");
                    (on_permission.sink)(ChatEvent::Denied { name });
                }
                responder.respond(answer)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, async |cx: ConnectionTo<Agent>| {
            converse(&conv, cx, rx, &start).await
        })
        .await;
    if let Err(e) = result {
        if !shared.closing.load(Ordering::SeqCst) {
            log::info!("ai acp connection ended: {}", e.message);
            (shared.sink)(ChatEvent::Notice(e.message));
        }
    }
}

fn is_auth(e: &Error) -> bool {
    e.code == ErrorCode::AuthRequired
}

fn mcp_servers(start: &Start) -> Vec<McpServer> {
    let server =
        McpServerHttp::new(MCP_SERVER_NAME, &start.mcp_url).headers(vec![HttpHeader::new(
            "Authorization",
            format!("Bearer {}", start.mcp_token),
        )]);
    vec![McpServer::Http(server)]
}

/// Opens the ACP session: resumes `start.resume` when the agent can (with
/// `session/resume`, else a silent `session/load`), else a new one.
async fn open_session(
    shared: &Shared,
    cx: &ConnectionTo<Agent>,
    init: &InitializeResponse,
    start: &Start,
) -> Result<(SessionId, Option<Vec<SessionConfigOption>>), Error> {
    let caps = &init.agent_capabilities;
    if let Some(id) = start.resume.as_deref().filter(|s| !s.is_empty()) {
        let sid = SessionId::new(id);
        if caps.session_capabilities.resume.is_some() {
            let r = cx
                .send_request(
                    ResumeSessionRequest::new(sid.clone(), &start.dir)
                        .mcp_servers(mcp_servers(start)),
                )
                .block_task()
                .await?;
            return Ok((sid, r.config_options));
        }
        if caps.load_session {
            shared.replaying.store(true, Ordering::SeqCst);
            let r = cx
                .send_request(
                    LoadSessionRequest::new(sid.clone(), &start.dir)
                        .mcp_servers(mcp_servers(start)),
                )
                .block_task()
                .await;
            shared.replaying.store(false, Ordering::SeqCst);
            return Ok((sid, r?.config_options));
        }
    }
    let r = cx
        .send_request(NewSessionRequest::new(&start.dir).mcp_servers(mcp_servers(start)))
        .block_task()
        .await?;
    Ok((r.session_id, r.config_options))
}

async fn converse(
    shared: &Arc<Shared>,
    cx: ConnectionTo<Agent>,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    start: &Start,
) -> Result<(), Error> {
    let caps = ClientCapabilities::new()
        .fs(FileSystemCapabilities::new()
            .read_text_file(false)
            .write_text_file(false))
        .terminal(false);
    let init = cx
        .send_request(
            InitializeRequest::new(ProtocolVersion::V1)
                .client_capabilities(caps)
                .client_info(Implementation::new("dh-studio", env!("CARGO_PKG_VERSION"))),
        )
        .block_task()
        .await?;
    if let Some(info) = &init.agent_info {
        log::info!("ai acp agent {} {}", info.name, info.version);
    }
    if !init.agent_capabilities.mcp_capabilities.http {
        (shared.sink)(ChatEvent::Notice(
            "This agent can't reach DH Studio's tools: it doesn't take MCP servers over HTTP."
                .into(),
        ));
        return Ok(());
    }
    let sign_in = |reason: &str| {
        (shared.sink)(ChatEvent::SignIn {
            reason: reason.to_string(),
            command: start
                .sign_in
                .clone()
                .unwrap_or_else(|| "the agent's own sign in command".into()),
        });
    };
    let (sid, options) = match open_session(shared, &cx, &init, start).await {
        Ok(s) => s,
        Err(e) if is_auth(&e) => {
            sign_in(&format!("{} is not signed in.", start.label));
            // Retry starts the chat again; until then nothing is sent.
            while rx.recv().await.is_some() {}
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    (shared.sink)(ChatEvent::SessionId(sid.to_string()));
    *lock(&shared.conn) = Some((cx.clone(), sid.clone()));

    let mut picker = model_option(options.as_deref());
    // Your last pick for this agent, when it still offers it (AC-23).
    if let (Some((config_id, models, current)), Some(want)) = (&mut picker, &start.model) {
        if want != current && models.iter().any(|m| &m.id == want) {
            match set_model(&cx, &sid, config_id, want).await {
                Ok(()) => current.clone_from(want),
                Err(e) => log::info!("ai acp saved model not applied: {}", e.message),
            }
        }
    }
    let (config_id, models, current) = match picker {
        Some((id, m, c)) => (Some(id), m, Some(c)),
        None => (None, Vec::new(), None),
    };
    let caps = &init.agent_capabilities;
    (shared.sink)(ChatEvent::Ready {
        models,
        current_model: current,
        supports: Supports {
            interrupt: true,
            history: caps.session_capabilities.list.is_some(),
            resume: caps.session_capabilities.resume.is_some() || caps.load_session,
            usage: true,
        },
    });

    while let Some(cmd) = rx.recv().await {
        match cmd {
            Cmd::SetModel(model) => {
                let Some(config_id) = &config_id else {
                    continue;
                };
                if let Err(e) = set_model(&cx, &sid, config_id, &model).await {
                    (shared.sink)(ChatEvent::Notice(format!(
                        "The model could not be changed: {}",
                        e.message
                    )));
                }
            }
            Cmd::Prompt(text) => {
                let out = cx
                    .send_request(PromptRequest::new(
                        sid.clone(),
                        vec![ContentBlock::Text(TextContent::new(text))],
                    ))
                    .block_task()
                    .await;
                let error = match out {
                    Ok(r) => match r.stop_reason {
                        StopReason::Refusal => Some("The agent declined this request.".into()),
                        StopReason::MaxTokens => {
                            Some("The answer was cut off at the length limit.".into())
                        }
                        StopReason::MaxTurnRequests => {
                            Some("The agent reached its limit of steps for one turn.".into())
                        }
                        _ => None,
                    },
                    Err(e) if is_auth(&e) => {
                        sign_in(&format!("{} rejected its credentials.", start.label));
                        None
                    }
                    Err(e) => Some(e.message),
                };
                let events = lock(&shared.mapper).turn_end(error);
                shared.emit_all(events);
            }
        }
    }
    Ok(())
}

async fn set_model(
    cx: &ConnectionTo<Agent>,
    sid: &SessionId,
    config_id: &str,
    model: &str,
) -> Result<(), Error> {
    cx.send_request(SetSessionConfigOptionRequest::new(
        sid.clone(),
        config_id.to_string(),
        SessionConfigOptionValue::value_id(model.to_string()),
    ))
    .block_task()
    .await
    .map(|_| ())
}

impl AgentDriver for AcpDriver {
    fn send(&self, text: &str) -> Result<(), String> {
        if self.shared.closing.load(Ordering::SeqCst) {
            return Err("session_ended".into());
        }
        self.tx
            .send(Cmd::Prompt(text.to_string()))
            .map_err(|_| "session_ended".to_string())
    }

    fn interrupt(&self) {
        if let Some((cx, sid)) = lock(&self.shared.conn).clone() {
            let _ = cx.send_notification(CancelNotification::new(sid));
        }
    }

    fn set_model(&self, model: &str) -> Result<(), String> {
        if self.shared.closing.load(Ordering::SeqCst) {
            return Err("session_ended".into());
        }
        self.tx
            .send(Cmd::SetModel(model.to_string()))
            .map_err(|_| "session_ended".to_string())
    }

    fn shutdown(&self) {
        self.shared.closing.store(true, Ordering::SeqCst);
        *lock(&self.shared.conn) = None;
        if let Some(pid) = self.pid {
            kill_tree(pid);
        }
        for t in lock(&self.tasks).drain(..) {
            t.abort();
        }
    }
}

#[cfg(test)]
mod tests;
