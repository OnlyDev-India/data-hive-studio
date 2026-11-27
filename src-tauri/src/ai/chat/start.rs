//! Starting the app wide chat's agent through its driver: Claude Code over
//! stream JSON, Codex over its app server, OpenCode and your own agent
//! over ACP. Gemini CLI and Codex are not offered until a real run proves
//! their own tools stay off (spec 0029 AC-4).

use super::{lock, tools, ChatSession};
use crate::ai::agent::driver::{AgentDriver, ChatEvent, Sink};
use crate::ai::agent::drivers::{acp, claude, codex};
use crate::ai::agent::workspace;
use crate::ai::detect;
use crate::ai::settings::{AgentKind, ProviderConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Whether the chat can start on this installed agent: `Err` is the start
/// error code (`unsupported_provider`, `agent_not_locked`).
pub fn offered(p: &ProviderConfig) -> Result<(), &'static str> {
    match p.agent {
        Some(AgentKind::Claude) => Ok(()),
        Some(AgentKind::Codex) if codex::launch::locked() => Ok(()),
        Some(kind) if acp::launch::locked(kind) => Ok(()),
        Some(AgentKind::Gemini | AgentKind::Codex) => Err("agent_not_locked"),
        _ => Err("unsupported_provider"),
    }
}

/// The program to start: the path you set, else the agent's binary on the
/// search path.
fn program(p: &ProviderConfig, bin: Option<&str>) -> Result<PathBuf, String> {
    let own = p
        .command
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    own.or(bin)
        .and_then(detect::find)
        .ok_or_else(|| "agent_not_found".into())
}

/// Codex as History starts it: the same program, switches and folder as
/// the chat, without DH Studio's server (AC-29).
pub fn codex_history_program(
    p: &ProviderConfig,
    dir: &Path,
) -> Result<codex::rpc::Program, String> {
    if p.agent != Some(AgentKind::Codex) || !codex::launch::locked() {
        return Err("unsupported".into());
    }
    Ok(codex::program(
        program(p, Some("codex"))?,
        dir.to_path_buf(),
        vec![("PATH".to_string(), detect::child_path())],
        None,
    ))
}

/// An ACP agent as History starts it: the same program, arguments and
/// folder as the chat (AC-29). `unsupported` for any other provider.
pub fn history_program(p: &ProviderConfig, dir: &Path) -> Result<acp::history::Program, String> {
    match p.agent {
        Some(kind) if kind != AgentKind::Claude && acp::launch::locked(kind) => {
            Ok(acp::history::Program {
                program: program(p, acp::launch::bin(kind))?,
                args: acp::launch::args(p),
                dir: dir.to_path_buf(),
                env: vec![("PATH".to_string(), detect::child_path())],
            })
        }
        _ => Err("unsupported".into()),
    }
}

/// Writes the agent's lockdown files into the workspace, fresh each start.
fn write_lockdown(dir: &Path, kind: AgentKind) -> Result<(), String> {
    for (rel, text) in acp::launch::files(kind) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("workspace: {e}"))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("workspace: {e}"))?;
    }
    Ok(())
}

/// Starts `session`'s agent: the MCP server with DH Studio's tools, the
/// workspace files, then the agent through its driver.
pub async fn start(
    session: Arc<ChatSession>,
    model: Option<String>,
    resume: Option<String>,
) -> Result<(), String> {
    let p = &session.provider;
    offered(p)?;
    let kind = p.agent.ok_or("unsupported_provider")?;
    let program = match kind {
        AgentKind::Claude => program(p, Some("claude"))?,
        AgentKind::Codex => program(p, Some("codex"))?,
        _ => program(p, acp::launch::bin(kind))?,
    };
    let server = crate::ai::mcp::serve(tools::ChatTools::new(session.clone()), &session.id).await?;
    let files = workspace::prepare_app(&session.dir, &server.url, &server.token)?;
    write_lockdown(&session.dir, kind)?;
    let env = vec![
        ("PATH".to_string(), detect::child_path()),
        ("DHSTUDIO_MCP_URL".to_string(), server.url.clone()),
        ("DHSTUDIO_MCP_TOKEN".to_string(), server.token.clone()),
        (
            "DHSTUDIO_MCP_CONFIG".to_string(),
            files.mcp_config.display().to_string(),
        ),
    ];
    let (url, token) = (server.url.clone(), server.token.clone());
    *lock(&session.mcp) = Some(server);
    let sink: Sink = {
        let weak = Arc::downgrade(&session);
        Arc::new(move |e: ChatEvent| {
            if let Some(s) = weak.upgrade() {
                s.handle(e);
            }
        })
    };
    let driver: Result<Arc<dyn AgentDriver>, String> = match kind {
        AgentKind::Claude => claude::ClaudeDriver::start(
            claude::Start {
                program,
                dir: session.dir.clone(),
                mcp_config: files.mcp_config,
                model,
                resume,
                env,
            },
            sink,
        )
        .map(|d| Arc::new(d) as Arc<dyn AgentDriver>),
        AgentKind::Codex => codex::CodexDriver::start(
            codex::Start {
                program,
                dir: session.dir.clone(),
                env,
                mcp_url: url,
                model,
                resume,
            },
            sink,
        )
        .map(|d| Arc::new(d) as Arc<dyn AgentDriver>),
        _ => acp::AcpDriver::start(
            acp::Start {
                program,
                args: acp::launch::args(p),
                dir: session.dir.clone(),
                env,
                mcp_url: url,
                mcp_token: token,
                model,
                resume,
                sign_in: acp::launch::sign_in_command(kind).map(str::to_string),
                label: p.label.clone(),
            },
            sink,
        )
        .map(|d| Arc::new(d) as Arc<dyn AgentDriver>),
    };
    match driver {
        Ok(d) => {
            *lock(&session.driver) = Some(d);
            log::info!("ai chat {} start: {kind:?}", session.id);
            Ok(())
        }
        Err(e) => {
            session.end();
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::settings::ProviderKind;

    fn agent(kind: AgentKind) -> ProviderConfig {
        ProviderConfig {
            id: "p".into(),
            kind: ProviderKind::Agent,
            label: "A".into(),
            agent: Some(kind),
            command: Some("x".into()),
            args: vec![],
            api: None,
            base_url: None,
            model: None,
        }
    }

    #[test]
    fn only_agents_with_a_proven_lockdown_start() {
        for kind in [AgentKind::Claude, AgentKind::Opencode, AgentKind::Custom] {
            assert_eq!(offered(&agent(kind)), Ok(()), "{kind:?}");
        }
        assert_eq!(offered(&agent(AgentKind::Gemini)), Err("agent_not_locked"));
        assert_eq!(offered(&agent(AgentKind::Codex)), Err("agent_not_locked"));
        assert_eq!(
            codex_history_program(&agent(AgentKind::Codex), Path::new("/w")).err(),
            Some("unsupported".into())
        );
    }

    #[test]
    fn the_opencode_lockdown_file_is_written_fresh_each_start() {
        let dir = std::env::temp_dir().join(format!("ai-lockdown-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("opencode.json"), "{\"permissions\":[]}").unwrap();
        write_lockdown(&dir, AgentKind::Opencode).unwrap();
        let text = std::fs::read_to_string(dir.join("opencode.json")).unwrap();
        assert!(text.contains("dhstudio_*"));
        write_lockdown(&dir, AgentKind::Gemini).unwrap();
        assert!(dir.join(".gemini").join("settings.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
