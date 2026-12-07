//! How Codex starts behind the app wide chat (spec 0029 AC-3, AC-4), and
//! how its own tools are held off.
//!
//! Pinned on 2026-11-20 against the app server protocol schema and config
//! schema on the `openai/codex` main branch, not by a real run: Codex is
//! not installed where this was written, so `locked` stays false and Codex
//! is not offered until a real run proves the lockdown.
//! - `codex app-server` speaks JSON-RPC 2.0 over stdio, one JSON object a
//!   line, with the `jsonrpc` field left out.
//! - `-c key=value` (TOML values) overrides the config for the whole
//!   process, so the chat and History start with the same switches.
//! - `features.shell_tool=false` removes the shell tool,
//!   `features.view_image=false` the image viewer, `web_search="disabled"`
//!   web search.
//! - No switch removes the patch tool. `sandbox_mode="read-only"` with
//!   `approval_policy="on-request"` keeps it from writing on its own: any
//!   write needs an approval, and every approval that is not for DH
//!   Studio's server is declined.
//! - No switch ignores your own `config.toml`, and `mcp_servers` can't be
//!   replaced as a whole. Each server named there is switched off one by
//!   one with `mcp_servers.<name>.enabled=false`; only the names are read,
//!   never their settings.
//! - DH Studio's server goes in as `mcp_servers.dhstudio.url` with its
//!   token read from `DHSTUDIO_MCP_TOKEN` (`bearer_token_env_var`), so the
//!   token never shows in the process list.
//! - A tool item that is not DH Studio's (`commandExecution`,
//!   `fileChange`, `webSearch`, another server's `mcpToolCall` …) reaches
//!   the chat as a foreign tool, so one that completes trips the tripwire.

use crate::ai::agent::drivers::acp::launch::DH_TOOLS;
use crate::ai::detect::{self, MCP_SERVER_NAME};
use std::path::{Path, PathBuf};

/// The env var the MCP token is read from.
pub const TOKEN_ENV: &str = "DHSTUDIO_MCP_TOKEN";

/// What you run in your own terminal to sign Codex in.
pub const SIGN_IN_COMMAND: &str = "codex login";

/// The sandbox and approval policy every thread starts with.
pub const SANDBOX: &str = "read-only";
pub const APPROVAL_POLICY: &str = "on-request";

/// Whether a real run showed Codex's own tools stay off. Until then it is
/// found but not offered.
pub fn locked() -> bool {
    false
}

/// Codex's own folder (`CODEX_HOME`, else `~/.codex`).
pub fn codex_home() -> Option<PathBuf> {
    match std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
        Some(d) => Some(PathBuf::from(d)),
        None => detect::home().map(|h| h.join(".codex")),
    }
}

/// The MCP server names in your own Codex config, other than DH Studio's.
pub fn user_mcp_servers(codex_home: Option<&Path>) -> Vec<String> {
    codex_home
        .and_then(|h| std::fs::read_to_string(h.join("config.toml")).ok())
        .map(|text| mcp_server_names(&text))
        .unwrap_or_default()
}

/// The `<name>` of every `[mcp_servers.<name>]` table (and its sub tables)
/// in a config file's text, each once.
pub fn mcp_server_names(toml: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in toml.lines() {
        let Some(rest) = line
            .trim()
            .strip_prefix('[')
            .map(|r| r.trim_start_matches('['))
            .map(str::trim_start)
            .and_then(|r| r.strip_prefix("mcp_servers."))
        else {
            continue;
        };
        let name = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().unwrap_or_default(),
            None => rest.split(['.', ']']).next().unwrap_or_default().trim(),
        };
        if !name.is_empty() && name != MCP_SERVER_NAME && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// A TOML string value.
fn quoted(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}

/// A dotted key part, quoted when it is not a bare key.
fn key(s: &str) -> String {
    let bare = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        s.to_string()
    } else {
        quoted(s)
    }
}

/// The arguments for one start: every override, then `app-server`.
/// History starts with no `mcp_url`: no chat runs, so no server is added.
pub fn args(mcp_url: Option<&str>, user_servers: &[String]) -> Vec<String> {
    let mut sets = vec![
        "features.shell_tool=false".to_string(),
        "features.view_image=false".to_string(),
        "web_search=\"disabled\"".to_string(),
        format!("sandbox_mode={}", quoted(SANDBOX)),
        format!("approval_policy={}", quoted(APPROVAL_POLICY)),
    ];
    for name in user_servers {
        sets.push(format!("mcp_servers.{}.enabled=false", key(name)));
    }
    if let Some(url) = mcp_url {
        sets.push(format!("mcp_servers.{MCP_SERVER_NAME}.url={}", quoted(url)));
        sets.push(format!(
            "mcp_servers.{MCP_SERVER_NAME}.bearer_token_env_var={}",
            quoted(TOKEN_ENV)
        ));
    }
    let mut out = Vec::new();
    for s in sets {
        out.push("-c".to_string());
        out.push(s);
    }
    out.push("app-server".into());
    out
}

/// Whether an MCP call Codex reports is one of DH Studio's tools.
pub fn is_ours(server: &str, tool: &str) -> bool {
    server == MCP_SERVER_NAME && DH_TOOLS.contains(&tool)
}

/// Why Codex can't answer, when a turn's error says it is not signed in
/// or its credentials were refused.
pub fn sign_in_reason(error_info: Option<&str>, message: &str) -> Option<&'static str> {
    let m = message.to_lowercase();
    if error_info == Some("unauthorized")
        || [
            "401 unauthorized",
            "invalid api key",
            "token expired",
            "refresh token",
        ]
        .iter()
        .any(|p| m.contains(p))
    {
        Some("Codex rejected its credentials.")
    } else if ["not logged in", "codex login", "not signed in"]
        .iter()
        .any(|p| m.contains(p))
    {
        Some("Codex is not signed in.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_start_switches_codex_tools_off_and_adds_only_dh_studio() {
        let a = args(
            Some("http://127.0.0.1:4000/mcp"),
            &["github".into(), "my server".into()],
        );
        assert_eq!(a.last().map(String::as_str), Some("app-server"));
        let sets: Vec<&str> = a
            .chunks(2)
            .filter(|p| p[0] == "-c")
            .map(|p| p[1].as_str())
            .collect();
        for want in [
            "features.shell_tool=false",
            "features.view_image=false",
            "web_search=\"disabled\"",
            "sandbox_mode=\"read-only\"",
            "approval_policy=\"on-request\"",
            "mcp_servers.github.enabled=false",
            "mcp_servers.\"my server\".enabled=false",
            "mcp_servers.dhstudio.url=\"http://127.0.0.1:4000/mcp\"",
            "mcp_servers.dhstudio.bearer_token_env_var=\"DHSTUDIO_MCP_TOKEN\"",
        ] {
            assert!(sets.contains(&want), "{want} in {sets:?}");
        }
        assert!(!a.iter().any(|x| x.contains("Bearer")), "no token in args");
        let history = args(None, &[]);
        assert!(!history.iter().any(|x| x.contains("dhstudio")));
        assert!(history.iter().any(|x| x == "features.shell_tool=false"));
    }

    #[test]
    fn your_own_mcp_servers_are_read_by_name_only() {
        let text = r#"
model = "gpt-5"
[mcp_servers.github]
command = "npx"
[mcp_servers.github.env]
TOKEN = "secret"
[ mcp_servers."docs site" ]
url = "https://x"
[mcp_servers.dhstudio]
url = "old"
[profiles.fast]
"#;
        assert_eq!(mcp_server_names(text), vec!["github", "docs site"]);
        assert!(user_mcp_servers(Some(Path::new("/no/such/dir"))).is_empty());
    }

    #[test]
    fn only_dh_studio_server_tools_count_as_ours() {
        assert!(is_ours("dhstudio", "run_read_query"));
        assert!(!is_ours("dhstudio", "shell"));
        assert!(!is_ours("github", "run_read_query"));
    }

    #[test]
    fn sign_in_errors_are_told_apart() {
        assert_eq!(
            sign_in_reason(Some("unauthorized"), "x"),
            Some("Codex rejected its credentials.")
        );
        assert_eq!(
            sign_in_reason(None, "Not logged in. Run codex login"),
            Some("Codex is not signed in.")
        );
        assert_eq!(
            sign_in_reason(Some("contextWindowExceeded"), "too long"),
            None
        );
    }

    #[test]
    fn codex_is_not_offered_before_a_real_run() {
        assert!(!locked());
    }
}
