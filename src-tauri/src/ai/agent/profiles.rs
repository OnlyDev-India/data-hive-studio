//! How each installed agent runs in the terminal (spec 0027): the command
//! line that starts it in its workspace with DH Studio's MCP server, and
//! the keys DH Studio sends it. One row per agent; flags are checked
//! against each CLI's current release.
//!
//! No profile ever passes a flag that skips the agent's own permission
//! prompts (AC-4): the CLI runs with its normal prompts and your settings.

use super::super::detect::{self, MCP_SERVER_NAME};
use super::super::events::ProfileView;
use super::super::settings::{AgentKind, ProviderConfig};
use std::path::{Path, PathBuf};

/// Keys DH Studio sends a CLI.
const ESC: &[u8] = b"\x1b";
const CTRL_C: &[u8] = b"\x03";
const ENTER: &[u8] = b"\r";
const SHIFT_TAB: &[u8] = b"\x1b[Z";

/// Which session log reader an agent has (AC-6). None means the terminal
/// view only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Claude,
}

/// One built in slash command. `opens_screen`: it draws an interactive
/// screen, so the panel switches to the terminal view (AC-7).
pub struct Builtin {
    pub name: &'static str,
    pub description: &'static str,
    pub opens_screen: bool,
}

const fn cmd(name: &'static str, description: &'static str, opens_screen: bool) -> Builtin {
    Builtin {
        name,
        description,
        opens_screen,
    }
}

pub struct Profile {
    pub kind: AgentKind,
    /// The binary name searched for when no path is set.
    pub bin: &'static str,
    pub interrupt: &'static [u8],
    /// The answers to a yes or no permission prompt (AC-9). Claude Code and
    /// Gemini CLI highlight Yes first, so Enter allows; Esc declines.
    pub allow: Option<&'static [u8]>,
    pub deny: Option<&'static [u8]>,
    /// The model picker's names (AC-8).
    pub models: &'static [&'static str],
    /// Takes `/model <name>`. Otherwise `/model` opens its own picker.
    pub model_arg: bool,
    pub model_command: Option<&'static str>,
    /// A key that cycles the modes (Claude Code: Shift+Tab) ...
    pub mode_key: Option<&'static [u8]>,
    /// ... or a command that opens the mode screen.
    pub mode_command: Option<&'static str>,
    /// The modes in the order the key cycles them, as the log names them.
    pub modes: &'static [&'static str],
    pub log: Option<LogKind>,
    pub builtins: &'static [Builtin],
}

const CLAUDE_COMMANDS: &[Builtin] = &[
    cmd("/add-dir", "Add a working folder", false),
    cmd("/agents", "Manage subagents", true),
    cmd("/clear", "Start a new conversation", false),
    cmd(
        "/compact",
        "Summarize the conversation to free context",
        false,
    ),
    cmd("/config", "Open settings", true),
    cmd("/context", "Show context usage", false),
    cmd("/cost", "Show the session cost", false),
    cmd("/doctor", "Check the installation", true),
    cmd("/export", "Export the conversation", true),
    cmd("/help", "Show help", true),
    cmd("/hooks", "Manage hooks", true),
    cmd("/init", "Write a CLAUDE.md for this folder", false),
    cmd("/login", "Sign in", true),
    cmd("/logout", "Sign out", false),
    cmd("/mcp", "Manage MCP servers", true),
    cmd("/memory", "Edit memory files", true),
    cmd("/model", "Pick a model", true),
    cmd("/permissions", "Manage permission rules", true),
    cmd("/resume", "Resume an earlier conversation", true),
    cmd("/rewind", "Go back to an earlier point", true),
    cmd("/status", "Show status", true),
    cmd("/usage", "Show plan usage", true),
];

const CODEX_COMMANDS: &[Builtin] = &[
    cmd("/approvals", "Pick what Codex may do without asking", true),
    cmd(
        "/compact",
        "Summarize the conversation to free context",
        false,
    ),
    cmd("/diff", "Show the git diff", false),
    cmd("/init", "Write an AGENTS.md for this folder", false),
    cmd("/mcp", "List MCP tools", false),
    cmd("/model", "Pick a model", true),
    cmd("/new", "Start a new conversation", false),
    cmd("/status", "Show status", false),
];

const GEMINI_COMMANDS: &[Builtin] = &[
    cmd("/clear", "Clear the screen and conversation", false),
    cmd(
        "/compress",
        "Summarize the conversation to free context",
        false,
    ),
    cmd("/help", "Show help", false),
    cmd("/mcp", "List MCP servers and tools", false),
    cmd("/memory", "Show or change memory", false),
    cmd("/model", "Pick a model", true),
    cmd("/settings", "Open settings", true),
    cmd("/stats", "Show session stats", false),
];

const PROFILES: [Profile; 4] = [
    Profile {
        kind: AgentKind::Claude,
        bin: "claude",
        interrupt: ESC,
        allow: Some(ENTER),
        deny: Some(ESC),
        models: &["opus", "sonnet", "haiku", "default"],
        model_arg: true,
        model_command: Some("/model"),
        mode_key: Some(SHIFT_TAB),
        mode_command: None,
        modes: &["default", "acceptEdits", "plan"],
        log: Some(LogKind::Claude),
        builtins: CLAUDE_COMMANDS,
    },
    Profile {
        kind: AgentKind::Codex,
        bin: "codex",
        interrupt: ESC,
        allow: Some(b"y"),
        deny: Some(ESC),
        models: &[],
        model_arg: false,
        model_command: Some("/model"),
        mode_key: None,
        mode_command: Some("/approvals"),
        modes: &[],
        // Its log reader comes with build step 6.
        log: None,
        builtins: CODEX_COMMANDS,
    },
    Profile {
        kind: AgentKind::Gemini,
        bin: "gemini",
        interrupt: ESC,
        allow: Some(ENTER),
        deny: Some(ESC),
        models: &[],
        model_arg: false,
        model_command: Some("/model"),
        mode_key: None,
        mode_command: None,
        modes: &[],
        log: None,
        builtins: GEMINI_COMMANDS,
    },
    Profile {
        kind: AgentKind::Custom,
        bin: "",
        interrupt: CTRL_C,
        allow: None,
        deny: None,
        models: &[],
        model_arg: false,
        model_command: None,
        mode_key: None,
        mode_command: None,
        modes: &[],
        log: None,
        builtins: &[],
    },
];

pub fn profile(kind: AgentKind) -> &'static Profile {
    PROFILES
        .iter()
        .find(|p| p.kind == kind)
        .unwrap_or(&PROFILES[3])
}

impl Profile {
    pub fn view(&self) -> ProfileView {
        ProfileView {
            chat: self.log.is_some(),
            models: self.models.iter().map(|m| m.to_string()).collect(),
            model_arg: self.model_arg,
            model_picker: self.model_command.is_some(),
            modes: self.modes.iter().map(|m| m.to_string()).collect(),
            mode_opens_screen: self.mode_key.is_none() && self.mode_command.is_some(),
            has_mode: self.mode_key.is_some() || self.mode_command.is_some(),
            answers: self.allow.is_some() && self.deny.is_some(),
        }
    }

    /// Whether `/name ...` draws an interactive screen. `/model` with a
    /// name doesn't, where the agent takes one.
    pub fn opens_screen(&self, command: &str) -> bool {
        let mut words = command.split_whitespace();
        let name = words.next().unwrap_or_default();
        let has_arg = words.next().is_some();
        if name == "/model" {
            return !(self.model_arg && has_arg);
        }
        self.builtins
            .iter()
            .any(|b| b.name == name && b.opens_screen)
    }
}

/// What one session's launch is built from.
pub struct LaunchInput<'a> {
    pub mcp_url: &'a str,
    pub mcp_token: &'a str,
    pub mcp_config: &'a Path,
    /// Claude Code's per session settings: hooks and deny rules.
    pub claude_settings: &'a Path,
    /// The id DH Studio picks for this agent session, where the agent takes
    /// one (Claude Code), so its log can be found.
    pub agent_session_id: &'a str,
}

#[derive(Debug, Clone)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// The launch for a saved agent provider; `agent_not_found` when its
/// binary isn't there.
pub fn launch(p: &ProviderConfig, input: &LaunchInput) -> Result<Launch, String> {
    let kind = p.agent.ok_or("agent_not_found")?;
    let own = p
        .command
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    let program = match kind {
        AgentKind::Custom => own.and_then(detect::find),
        _ => own.map_or_else(|| detect::find(profile(kind).bin), detect::find),
    }
    .ok_or("agent_not_found")?;
    let config = input.mcp_config.display().to_string();
    let env = vec![
        ("PATH".to_string(), detect::child_path()),
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
        // Any agent can find DH Studio's server through these (custom ones
        // must: *Configuration required* in the spec).
        ("DHSTUDIO_MCP_URL".to_string(), input.mcp_url.to_string()),
        (
            "DHSTUDIO_MCP_TOKEN".to_string(),
            input.mcp_token.to_string(),
        ),
        ("DHSTUDIO_MCP_CONFIG".to_string(), config.clone()),
    ];
    let args = match kind {
        AgentKind::Claude => vec![
            "--settings".into(),
            input.claude_settings.display().to_string(),
            "--session-id".into(),
            input.agent_session_id.into(),
            "--mcp-config".into(),
            config,
            // DH Studio's tools ask in its own write card, not again in the
            // CLI. A server name rule covers every tool on that server.
            "--allowedTools".into(),
            format!("mcp__{MCP_SERVER_NAME}"),
        ],
        AgentKind::Custom => p.args.clone(),
        // Codex and Gemini CLI get their MCP wiring with their own profiles
        // (build step 6); until then they start plain, with the variables.
        AgentKind::Codex | AgentKind::Gemini | AgentKind::Opencode => Vec::new(),
    };
    Ok(Launch { program, args, env })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::settings::ProviderKind;

    fn provider(agent: AgentKind, command: &str, args: Vec<String>) -> ProviderConfig {
        ProviderConfig {
            id: "p".into(),
            kind: ProviderKind::Agent,
            label: "Agent".into(),
            agent: Some(agent),
            command: Some(command.into()),
            args,
            api: None,
            base_url: None,
            model: None,
        }
    }

    fn input(config: &Path) -> LaunchInput<'_> {
        LaunchInput {
            mcp_url: "http://127.0.0.1:9/mcp",
            mcp_token: "tok",
            mcp_config: config,
            claude_settings: config,
            agent_session_id: "11111111-2222-3333-4444-555555555555",
        }
    }

    /// The flags each CLI uses to skip its own permission prompts.
    const SKIP_FLAGS: [&str; 5] = [
        "--dangerously-skip-permissions",
        "--permission-mode",
        "--dangerously-bypass-approvals-and-sandbox",
        "--yolo",
        "--full-auto",
    ];

    #[cfg(unix)]
    #[test]
    fn claude_gets_the_mcp_config_its_session_id_and_no_skip_flag() {
        let sh = "/bin/sh";
        let config = PathBuf::from("/tmp/ws/.dhstudio/mcp.json");
        let l = launch(&provider(AgentKind::Claude, sh, vec![]), &input(&config)).unwrap();
        assert_eq!(l.program, PathBuf::from(sh));
        let args = l.args.join(" ");
        assert!(args.contains("--session-id 11111111-2222-3333-4444-555555555555"));
        assert!(args.contains("--mcp-config /tmp/ws/.dhstudio/mcp.json"));
        assert!(args.contains("--allowedTools mcp__dhstudio"));
        assert!(
            args.starts_with("--settings "),
            "settings come before the variadic flags"
        );
        for kind in [AgentKind::Claude, AgentKind::Codex, AgentKind::Gemini] {
            let l = launch(&provider(kind, sh, vec![]), &input(&config)).unwrap();
            for flag in SKIP_FLAGS {
                assert!(
                    !l.args.iter().any(|a| a.starts_with(flag)),
                    "{kind:?} passes {flag}"
                );
            }
        }
        let env: std::collections::HashMap<_, _> = l.env.into_iter().collect();
        assert_eq!(env["DHSTUDIO_MCP_URL"], "http://127.0.0.1:9/mcp");
        assert_eq!(env["DHSTUDIO_MCP_TOKEN"], "tok");
        assert_eq!(env["DHSTUDIO_MCP_CONFIG"], "/tmp/ws/.dhstudio/mcp.json");
    }

    #[cfg(unix)]
    #[test]
    fn a_custom_agent_keeps_its_own_args() {
        let config = PathBuf::from("/tmp/c.json");
        let l = launch(
            &provider(AgentKind::Custom, "/bin/sh", vec!["-c".into(), "x".into()]),
            &input(&config),
        )
        .unwrap();
        assert_eq!(l.args, vec!["-c", "x"]);
        assert_eq!(profile(AgentKind::Custom).interrupt, CTRL_C);
        assert!(!profile(AgentKind::Custom).view().answers);
        let missing = provider(AgentKind::Custom, "/definitely/not/here", vec![]);
        assert_eq!(
            launch(&missing, &input(&config)).unwrap_err(),
            "agent_not_found"
        );
    }

    #[test]
    fn screens_are_known_per_agent() {
        let claude = profile(AgentKind::Claude);
        assert!(claude.opens_screen("/config"));
        assert!(claude.opens_screen("/model"));
        assert!(!claude.opens_screen("/model sonnet"));
        assert!(!claude.opens_screen("/clear"));
        assert!(!claude.opens_screen("/my-own-command"));
        let codex = profile(AgentKind::Codex);
        assert!(
            codex.opens_screen("/model gpt"),
            "codex takes no model name"
        );
        assert!(codex.view().mode_opens_screen);
        assert!(claude.view().chat && !codex.view().chat);
    }
}
