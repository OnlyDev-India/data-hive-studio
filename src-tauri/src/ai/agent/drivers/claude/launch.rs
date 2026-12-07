//! How Claude Code starts behind the app wide chat (spec 0029 AC-3, AC-4).
//!
//! Pinned against Claude Code 2.1.308 on 2026-11-17, by a real run in an
//! empty folder with the flags below:
//! - `--tools ""` removes every built in tool: the `init` message listed
//!   `tools: []` (no Bash, Edit, Read, WebFetch, Task, AskUserQuestion or
//!   plan mode tools).
//! - `--strict-mcp-config` with `--mcp-config` loads only DH Studio's
//!   server, never one from your own config.
//! - `--disable-slash-commands` leaves `slash_commands: []` and
//!   `skills: []`.
//! - `--setting-sources ""` skips your user, project and local settings
//!   files, so their hooks, permission rules and plugins never load. Sign
//!   in still works: it comes from the keychain or the environment.
//! - `--permission-prompts none` denies anything that would ask, so a tool
//!   that is not allowed up front never runs and nothing waits on a prompt.
//! - `initialize` (a control request on stdin) answers with the model list;
//!   `interrupt` ends a turn.

use crate::ai::detect::MCP_SERVER_NAME;
use std::path::Path;

/// The arguments for one start. `resume` continues an earlier session.
pub fn args(mcp_config: &Path, model: Option<&str>, resume: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--tools",
        "",
        "--strict-mcp-config",
        "--mcp-config",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    out.push(mcp_config.display().to_string());
    out.extend(
        [
            "--setting-sources",
            "",
            "--disable-slash-commands",
            "--permission-prompts",
            "none",
            // A server name rule covers every tool on that server.
            "--allowedTools",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    out.push(format!("mcp__{MCP_SERVER_NAME}"));
    if let Some(m) = model.filter(|m| !m.trim().is_empty()) {
        out.push("--model".into());
        out.push(m.to_string());
    }
    if let Some(id) = resume.filter(|id| !id.trim().is_empty()) {
        out.push("--resume".into());
        out.push(id.to_string());
    }
    out
}

/// Whether a tool name Claude Code reports is one of DH Studio's.
pub fn is_ours(name: &str) -> bool {
    name.strip_prefix("mcp__")
        .and_then(|rest| rest.strip_prefix(MCP_SERVER_NAME))
        .is_some_and(|rest| rest.starts_with("__"))
}

/// What you run in your own terminal to sign Claude Code in.
pub const SIGN_IN_COMMAND: &str = "claude, then /login";

/// Why Claude Code can't answer, when `text` (a turn's error or its last
/// stderr lines) says it is not signed in or its credentials were refused.
pub fn sign_in_reason(text: &str) -> Option<&'static str> {
    let t = text.to_lowercase();
    const SIGNED_OUT: [&str; 4] = [
        "not logged in",
        "please run /login",
        "login required",
        "not authenticated",
    ];
    const REFUSED: [&str; 5] = [
        "invalid api key",
        "authentication_error",
        "oauth token has expired",
        "oauth token revoked",
        "invalid bearer token",
    ];
    if REFUSED.iter().any(|p| t.contains(p)) {
        Some("Claude Code rejected its credentials.")
    } else if SIGNED_OUT.iter().any(|p| t.contains(p)) {
        Some("Claude Code is not signed in.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_errors_are_told_apart_from_other_errors() {
        assert_eq!(
            sign_in_reason("Invalid API key · Please run /login"),
            Some("Claude Code rejected its credentials.")
        );
        assert_eq!(
            sign_in_reason("Not logged in · Please run /login"),
            Some("Claude Code is not signed in.")
        );
        assert_eq!(sign_in_reason("Prompt is too long"), None);
    }

    #[test]
    fn every_start_switches_the_agents_own_tools_off() {
        let a = args(
            Path::new("/w/.dhstudio/mcp.json"),
            Some("sonnet"),
            Some("abc"),
        );
        let pair = |flag: &str| a.iter().position(|x| x == flag).map(|i| a[i + 1].as_str());
        assert_eq!(pair("--tools"), Some(""));
        assert_eq!(pair("--setting-sources"), Some(""));
        assert_eq!(pair("--permission-prompts"), Some("none"));
        assert_eq!(pair("--mcp-config"), Some("/w/.dhstudio/mcp.json"));
        assert_eq!(pair("--allowedTools"), Some("mcp__dhstudio"));
        assert_eq!(pair("--model"), Some("sonnet"));
        assert_eq!(pair("--resume"), Some("abc"));
        for flag in [
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--include-partial-messages",
        ] {
            assert!(a.iter().any(|x| x == flag), "{flag}");
        }
        let plain = args(Path::new("m.json"), None, None);
        assert!(!plain.iter().any(|x| x == "--model" || x == "--resume"));
    }

    #[test]
    fn only_dh_studio_tools_count_as_ours() {
        assert!(is_ours("mcp__dhstudio__open_object"));
        assert!(!is_ours("mcp__dhstudiox__open_object"));
        assert!(!is_ours("mcp__other__run"));
        assert!(!is_ours("Bash"));
    }
}
