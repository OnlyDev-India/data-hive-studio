//! Installed agents as the real CLI in a terminal (spec 0027). Rust owns
//! the pseudo terminal, the workspace folder and every key sent to the CLI;
//! the webview draws the terminal from `pty_output` events and sends your
//! keys back. The agent reaches the database only through DH Studio's MCP
//! server, so every read stays read only and every write waits for the
//! write card, as in spec 0026.

mod commands;
pub mod driver;
pub mod drivers;
mod hooks;
pub(crate) mod process;
mod profiles;
mod pty;
pub(crate) mod session_log;
mod watch;
pub mod workspace;

pub use commands::AgentCommand;

use super::events::AiEvent;
use super::mcp::{self, McpServer};
use super::prompt::{Mode, SendRequest};
use super::session::{AgentHandle, Session};
use base64::Engine;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;

/// Marks text as pasted, so its newlines don't submit it early.
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// What the header and the waiting card ask of the CLI (AC-8, AC-9).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentAction {
    SetModel { name: String },
    CycleMode,
    Slash { command: String },
    Allow,
    Deny,
    Interrupt,
    Clear,
}

pub struct AgentTerminal {
    pty: Arc<pty::Pty>,
    mcp: McpServer,
    dir: PathBuf,
    live: Arc<watch::Live>,
    /// Read once at session start (AC-7).
    commands: Vec<AgentCommand>,
}

impl AgentTerminal {
    fn paste(&self, text: &str) -> Result<(), String> {
        let mut data = Vec::with_capacity(text.len() + 16);
        data.extend_from_slice(PASTE_START);
        data.extend_from_slice(text.as_bytes());
        data.extend_from_slice(PASTE_END);
        self.pty.write(&data)?;
        self.pty.write(b"\r")
    }

    fn keys(&self, data: &[u8]) -> Result<(), String> {
        if self.pty.is_closing() {
            return Err("session_ended".into());
        }
        self.live.on_input();
        self.pty.write(data)
    }

    /// Types a slash command and Enter. True when it opens a screen.
    fn slash(&self, command: &str) -> Result<bool, String> {
        let command = command.trim();
        if !command.starts_with('/') || command.contains(['\r', '\n']) {
            return Err("invalid_command".into());
        }
        if self.pty.is_closing() {
            return Err("session_ended".into());
        }
        self.live.on_input();
        self.paste(command)?;
        Ok(self.live.profile.opens_screen(command)
            || self
                .commands
                .iter()
                .any(|c| c.opens_screen && c.name == command))
    }
}

impl AgentHandle for AgentTerminal {
    /// Pastes the request into the CLI, followed by Enter: your text as is
    /// from the chat composer (AC-7), the prepared prompt for Cmd+K,
    /// Explain and Fix (AC-11), which is refused while a turn runs.
    fn send(&self, req: &SendRequest) -> Result<(), String> {
        if self.pty.is_closing() {
            return Err("session_ended".into());
        }
        let text = match req.mode {
            Mode::Chat => req.text.clone(),
            _ if self.live.is_busy() => return Err("busy".into()),
            _ => super::prompt::user_message(req),
        };
        self.live.on_input();
        self.paste(&text)?;
        self.live.set_busy(true);
        Ok(())
    }

    fn authenticate(&self, _method_id: Option<String>) -> Result<(), String> {
        // The CLI signs in on its own screens, in the terminal view.
        Err("unsupported".into())
    }

    fn cancel(&self) {
        self.live.on_input();
        let _ = self.pty.write(self.live.profile.interrupt);
        self.live.set_busy(false);
    }

    fn shutdown(&self) {
        self.pty.kill();
        self.mcp.stop();
        workspace::clear_session(&self.dir);
    }

    fn is_terminal(&self) -> bool {
        true
    }

    fn input(&self, data: &[u8]) -> Result<(), String> {
        self.keys(data)
    }

    fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        self.pty.resize(cols, rows)
    }

    fn snapshot(&self) -> Result<Vec<u8>, String> {
        Ok(self.pty.snapshot())
    }

    fn action(&self, action: &AgentAction) -> Result<bool, String> {
        let p = self.live.profile;
        match action {
            AgentAction::SetModel { name } => {
                let name = name.trim();
                let picker = p.model_command.ok_or("unsupported")?;
                if !p.model_arg || name.is_empty() {
                    return self.slash(picker);
                }
                if !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._[]".contains(c))
                {
                    return Err("invalid_command".into());
                }
                self.slash(&format!("{picker} {name}"))?;
                self.live.model_set(name);
                Ok(false)
            }
            AgentAction::CycleMode => match (p.mode_key, p.mode_command) {
                (Some(key), _) => {
                    self.keys(key)?;
                    self.live.mode_cycled();
                    Ok(false)
                }
                (None, Some(command)) => self.slash(command),
                (None, None) => Err("unsupported".into()),
            },
            AgentAction::Slash { command } => self.slash(command),
            AgentAction::Allow => self.keys(p.allow.ok_or("unsupported")?).map(|_| false),
            AgentAction::Deny => self.keys(p.deny.ok_or("unsupported")?).map(|_| false),
            AgentAction::Interrupt => {
                self.cancel();
                Ok(false)
            }
            AgentAction::Clear => self.slash("/clear"),
        }
    }

    fn commands(&self) -> Result<Vec<AgentCommand>, String> {
        Ok(self.commands.clone())
    }
}

/// Starts the agent for `session` in the workspace folder `dir`: the MCP
/// server, the context files and config, then the CLI in a terminal of
/// `cols` by `rows`.
pub async fn start(
    session: Arc<Session>,
    dir: PathBuf,
    cols: u16,
    rows: u16,
) -> Result<Arc<AgentTerminal>, String> {
    let kind = session.provider.agent.ok_or("agent_not_found")?;
    let profile = profiles::profile(kind);
    let server = mcp::start(session.clone()).await?;
    let files = workspace::prepare(&dir, &session.system, &server.url, &server.token)?;
    let agent_session_id = uuid::Uuid::new_v4().to_string();
    let input = profiles::LaunchInput {
        mcp_url: &server.url,
        mcp_token: &server.token,
        mcp_config: &files.mcp_config,
        claude_settings: &files.claude_settings,
        agent_session_id: &agent_session_id,
    };
    let launch = match profiles::launch(&session.provider, &input) {
        Ok(l) => l,
        Err(e) => {
            workspace::clear_session(&dir);
            return Err(e);
        }
    };
    log::info!(
        "ai session {} agent {kind:?} start: {} {}",
        session.id,
        launch.program.display(),
        launch
            .args
            .iter()
            .filter(|a| !a.contains("/.dhstudio/"))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    );
    // Only Claude Code takes the id DH Studio picked.
    let known_id = (kind == super::settings::AgentKind::Claude).then(|| agent_session_id.clone());
    let live = Arc::new(watch::Live::new(&session, profile, known_id));
    let spec = pty::Spawn {
        program: launch.program,
        args: launch.args,
        env: launch.env,
        cwd: dir.clone(),
        cols,
        rows,
    };
    let on_output = {
        let session = Arc::downgrade(&session);
        let live = live.clone();
        move |bytes: Vec<u8>| {
            live.on_output();
            if let Some(s) = session.upgrade() {
                s.emit(AiEvent::PtyOutput {
                    data: base64::engine::general_purpose::STANDARD.encode(bytes),
                });
            }
        }
    };
    let on_exit = {
        let session = Arc::downgrade(&session);
        let live = live.clone();
        move |code: Option<u32>, tail: String| {
            let Some(s) = session.upgrade() else { return };
            log::info!("ai session {} agent exited with {code:?}", s.id);
            live.exited();
            s.emit(AiEvent::Exited {
                code,
                tail,
                can_resume: false,
            });
            // Cancels a pending write card.
            s.fail();
        }
    };
    let pty = match pty::spawn(spec, on_output, on_exit) {
        Ok(p) => p,
        Err(e) => {
            workspace::clear_session(&dir);
            log::info!("ai session {} agent failed to start: {e}", session.id);
            return Err("pty_failed".into());
        }
    };
    session.emit(AiEvent::AgentProfile {
        profile: profile.view(),
    });
    watch::spawn(live.clone(), dir.clone(), files.hooks, pty.closing_flag());
    Ok(Arc::new(AgentTerminal {
        pty,
        mcp: server,
        commands: commands::discover(profile, &dir),
        dir,
        live,
    }))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::ai::prompt::Mode;
    use crate::ai::settings::{AgentKind, AiAccess, ProviderConfig, ProviderKind};
    use crate::ai::tools::{TaskLimits, ToolCtx};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// A fake CLI: prints its folder and the MCP config it was handed, then
    /// echoes one line back.
    const FAKE_CLI: &str =
        r#"pwd; cat "$DHSTUDIO_MCP_CONFIG"; read line; echo "got $line"; sleep 60"#;

    #[tokio::test]
    async fn a_session_runs_the_cli_in_its_workspace_and_cleans_up() {
        let events: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
        let sink = events.clone();
        let channel = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(s) = body {
                sink.lock().unwrap().push(serde_json::from_str(&s).unwrap());
            }
            Ok(())
        });
        let ctx = ToolCtx {
            conn_id: "c".into(),
            database: None,
            schema: None,
            kind: crate::api::DbKind::Postgres,
            access: AiAccess::Schema,
            read_only: true,
        };
        let provider = ProviderConfig {
            id: "p".into(),
            kind: ProviderKind::Agent,
            label: "Fake".into(),
            agent: Some(AgentKind::Custom),
            command: Some("/bin/sh".into()),
            args: vec!["-c".into(), FAKE_CLI.into()],
            api: None,
            base_url: None,
            model: None,
        };
        let limits = TaskLimits {
            max_tool_calls: 25,
            read_timeout_secs: 30,
        };
        let session = Arc::new(Session::new(
            None,
            provider,
            ctx,
            "Engine: test.".into(),
            channel,
            limits,
        ));
        let app_data = std::env::temp_dir().join(format!("ai-agent-{}", uuid::Uuid::new_v4()));
        let dir = workspace::dir(&app_data, &workspace::new_id());
        let term = start(session.clone(), dir.clone(), 100, 30).await.unwrap();
        session.set_agent(term.clone());
        assert!(
            session.accepts_tool_calls(),
            "a live terminal agent may call tools"
        );

        let screen = || -> String {
            events
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e["type"] == "pty_output")
                .map(|e| {
                    let b = base64::engine::general_purpose::STANDARD
                        .decode(e["data"].as_str().unwrap())
                        .unwrap();
                    String::from_utf8_lossy(&b).into_owned()
                })
                .collect()
        };
        let wait_for = |needle: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !screen().contains(needle) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(
                screen().contains(needle),
                "{needle:?} not in {:?}",
                screen()
            );
        };
        wait_for("Bearer ");
        let id = dir.file_name().unwrap().to_string_lossy().to_string();
        assert!(screen().contains(&id), "the CLI runs in its workspace");
        assert!(dir.join("CLAUDE.md").exists() && dir.join("AGENTS.md").exists());
        assert!(std::fs::read_to_string(dir.join("AGENTS.md"))
            .unwrap()
            .contains("Engine: test."));

        term.input(b"hello\r").unwrap();
        wait_for("got hello");
        let snap = String::from_utf8_lossy(&term.snapshot().unwrap()).into_owned();
        assert!(
            snap.contains("got hello"),
            "the scrollback holds the screen"
        );

        session.end();
        assert!(
            !dir.join(".dhstudio").join("mcp.json").exists(),
            "the token is gone"
        );
        assert!(dir.join("CLAUDE.md").exists(), "the workspace stays");
        assert!(!session.accepts_tool_calls());
        assert!(term.input(b"x").is_err());
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !events.lock().unwrap().iter().any(|e| e["type"] == "exited"),
            "a requested end is not an exit"
        );
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// A fake Claude Code: takes the real flags, names its log in a
    /// SessionStart hook, then plays one turn with a permission prompt.
    const FAKE_CLAUDE: &str = r#"#!/bin/sh
sid=""
while [ $# -gt 0 ]; do case "$1" in --session-id) sid="$2"; shift;; esac; shift; done
log="$PWD/fake-$sid.jsonl"; hooks="$PWD/.dhstudio/hooks.jsonl"
echo "{\"hook_event_name\":\"SessionStart\",\"session_id\":\"$sid\",\"transcript_path\":\"$log\"}" >> "$hooks"
echo ready
read line
echo '{"type":"user","message":{"role":"user","content":"hello"}}' >> "$log"
echo '{"type":"assistant","message":{"model":"claude-test","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}],"stop_reason":"tool_use"}}' >> "$log"
echo '{"hook_event_name":"Notification","message":"Claude needs your permission to use Bash","notification_type":"permission_prompt"}' >> "$hooks"
read answer
echo answered
echo '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}' >> "$log"
echo '{"type":"assistant","message":{"model":"claude-test","content":[{"type":"text","text":"Hi there"}],"stop_reason":"end_turn"}}' >> "$log"
echo '{"hook_event_name":"Stop"}' >> "$hooks"
sleep 60
"#;

    #[tokio::test]
    async fn the_chat_follows_the_log_and_hooks() {
        use std::os::unix::fs::PermissionsExt;
        let events: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
        let sink = events.clone();
        let channel = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(s) = body {
                sink.lock().unwrap().push(serde_json::from_str(&s).unwrap());
            }
            Ok(())
        });
        let app_data = std::env::temp_dir().join(format!("ai-agent-chat-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&app_data).unwrap();
        let script = app_data.join("fake-claude");
        std::fs::write(&script, FAKE_CLAUDE).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ctx = ToolCtx {
            conn_id: "c".into(),
            database: None,
            schema: None,
            kind: crate::api::DbKind::Postgres,
            access: AiAccess::Schema,
            read_only: true,
        };
        let provider = ProviderConfig {
            id: "p".into(),
            kind: ProviderKind::Agent,
            label: "Claude Code".into(),
            agent: Some(AgentKind::Claude),
            command: Some(script.display().to_string()),
            args: vec![],
            api: None,
            base_url: None,
            model: None,
        };
        let limits = TaskLimits {
            max_tool_calls: 25,
            read_timeout_secs: 30,
        };
        let session = Arc::new(Session::new(
            None,
            provider,
            ctx,
            "Engine: test.".into(),
            channel,
            limits,
        ));
        let dir = workspace::dir(&app_data, &workspace::new_id());
        let term = start(session.clone(), dir.clone(), 100, 30).await.unwrap();
        session.set_agent(term.clone());

        let has =
            |pred: &dyn Fn(&serde_json::Value) -> bool| events.lock().unwrap().iter().any(pred);
        let wait_for = |what: &str, pred: &dyn Fn(&serde_json::Value) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !has(pred) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(has(pred), "no {what} in {:#?}", events.lock().unwrap());
        };
        assert!(has(
            &|e| e["type"] == "agent_profile" && e["profile"]["chat"] == true
        ));
        wait_for("log_attached", &|e| {
            e["type"] == "log_attached"
                && e["agent_session_id"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
        });
        let settings = std::fs::read_to_string(dir.join(".dhstudio/claude-settings.json")).unwrap();
        assert!(
            settings.contains("Read(/"),
            "the app data deny rules are in place"
        );

        let chat = |text: &str| SendRequest {
            mode: Mode::Chat,
            text: text.into(),
            editor_text: Some("select 1".into()),
            selection: None,
            last_error: None,
        };
        term.send(&chat("hello")).unwrap();
        wait_for("busy", &|e| {
            e["type"] == "agent_status" && e["busy"] == true
        });
        wait_for("the user item", &|e| {
            e["type"] == "chat_item" && e["item"]["kind"] == "user" && e["item"]["text"] == "hello"
        });
        wait_for("the tool", &|e| {
            e["item"]["kind"] == "agent_tool"
                && e["item"]["status"] == "running"
                && e["item"]["summary"] == "ls"
        });
        wait_for("the waiting card", &|e| {
            e["type"] == "waiting" && e["kind"] == "permission"
        });
        let explain = SendRequest {
            mode: Mode::Explain,
            ..chat("")
        };
        assert_eq!(
            term.send(&explain).unwrap_err(),
            "busy",
            "an editor action waits for the turn"
        );

        assert!(!term.action(&AgentAction::Allow).unwrap());
        wait_for("the card cleared", &|e| e["type"] == "waiting_cleared");
        wait_for("the tool result", &|e| {
            e["item"]["kind"] == "agent_tool" && e["item"]["status"] == "ok"
        });
        wait_for("the reply", &|e| {
            e["item"]["kind"] == "reply" && e["item"]["text"] == "Hi there"
        });
        wait_for("idle", &|e| {
            e["type"] == "agent_status" && e["busy"] == false && e["model"] == "claude-test"
        });
        let screen = String::from_utf8_lossy(&term.snapshot().unwrap()).into_owned();
        assert!(screen.contains("answered"), "Allow reached the CLI");
        assert!(
            !screen.contains("select 1"),
            "the composer sends your text alone"
        );

        assert!(!term
            .action(&AgentAction::SetModel {
                name: "sonnet".into()
            })
            .unwrap());
        assert!(
            term.action(&AgentAction::Slash {
                command: "/config".into()
            })
            .unwrap(),
            "/config opens a screen"
        );
        assert!(term
            .action(&AgentAction::Slash {
                command: "nope".into()
            })
            .is_err());
        wait_for("the picked model", &|e| {
            e["type"] == "agent_status" && e["model"] == "sonnet"
        });
        assert!(term.commands().unwrap().iter().any(|c| c.name == "/clear"));

        session.end();
        let _ = std::fs::remove_dir_all(&app_data);
    }
}
