//! How each ACP agent starts behind the app wide chat (spec 0029 AC-3,
//! AC-4), and the workspace files that switch its own tools off.
//!
//! OpenCode, pinned against OpenCode 2.2.2 on 2026-11-19 by a real ACP run
//! in an empty folder with the `opencode.json` below:
//! - `opencode acp` always goes through OpenCode's shared background
//!   service; it takes no `--standalone`. The service still loads the
//!   folder's `opencode.json`, but your own global config loads too, so
//!   the lockdown is a permission rule, not an isolated config.
//! - The `permissions` list (last match wins) denies every action, then
//!   allows `dhstudio_*`. Denied tools are left out of the model's tool
//!   list: asked to run `echo hi` and read a file, the model called
//!   `execute` and `read_file`, and both failed with "No tool named …
//!   is currently available". No permission request was raised, and the
//!   turn's input was too small to hold the built in tool definitions.
//!   MCP servers and plugin tools from your own config fall under the
//!   same deny.
//! - A refused call is reported `in_progress`, then `failed`: only
//!   `completed` counts as a tool that ran (the tripwire).
//! - Models come as the `model` config option of `session/new`; history
//!   through `session/list`, `session/resume` and `session/delete`.
//!
//! Gemini CLI is not installed where this was pinned, so its settings file
//! is written but the agent is not offered (`locked` is false) until a
//! real run proves it.

use crate::ai::detect::MCP_SERVER_NAME;
use crate::ai::settings::{AgentKind, ProviderConfig};
use agent_client_protocol::schema::v1::{
    PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SelectedPermissionOutcome,
};
use serde_json::json;
use std::path::PathBuf;

/// DH Studio's MCP tools, the only ones an ACP agent gets permission for.
pub const DH_TOOLS: [&str; 17] = [
    "get_app_state",
    "list_objects",
    "describe_object",
    "run_read_query",
    "propose_write",
    "read_tab",
    "suggest_editor_text",
    "open_object",
    "open_editor",
    "focus_tab",
    "switch_connection",
    "open_connection",
    "run_in_tab",
    "open_tool",
    "start_export",
    "get_settings",
    "set_setting",
];

/// Whether a real run showed this agent's own tools stay off. Only these
/// are offered in the picker. A custom agent rests on the deny and the
/// tripwire alone (AC-4).
pub fn locked(kind: AgentKind) -> bool {
    matches!(kind, AgentKind::Opencode | AgentKind::Custom)
}

/// The arguments for one start.
pub fn args(p: &ProviderConfig) -> Vec<String> {
    match p.agent {
        Some(AgentKind::Opencode) => vec!["acp".into()],
        Some(AgentKind::Gemini) => vec![
            "--acp".into(),
            "--allowed-mcp-server-names".into(),
            MCP_SERVER_NAME.into(),
        ],
        _ => p.args.clone(),
    }
}

/// The lockdown files written into the workspace at each start, as
/// (path inside the workspace, text).
pub fn files(kind: AgentKind) -> Vec<(PathBuf, String)> {
    let pretty = |v: serde_json::Value| serde_json::to_string_pretty(&v).unwrap_or_default();
    match kind {
        AgentKind::Opencode => vec![(
            PathBuf::from("opencode.json"),
            pretty(json!({
                "$schema": "https://opencode.ai/config.json",
                "permissions": [
                    { "action": "*", "resource": "*", "effect": "deny" },
                    { "action": format!("{MCP_SERVER_NAME}_*"), "resource": "*", "effect": "allow" },
                ],
            })),
        )],
        AgentKind::Gemini => vec![(
            PathBuf::from(".gemini").join("settings.json"),
            pretty(json!({
                "tools": { "core": [] },
                "mcp": { "allowed": [MCP_SERVER_NAME] },
            })),
        )],
        _ => Vec::new(),
    }
}

/// The binary to look for when no path is set.
pub fn bin(kind: AgentKind) -> Option<&'static str> {
    match kind {
        AgentKind::Opencode => Some("opencode"),
        AgentKind::Gemini => Some("gemini"),
        _ => None,
    }
}

/// What you run in your own terminal to sign the agent in.
pub fn sign_in_command(kind: AgentKind) -> Option<&'static str> {
    match kind {
        AgentKind::Opencode => Some("opencode auth login"),
        AgentKind::Gemini => Some("gemini"),
        _ => None,
    }
}

/// Whether a tool name or title an agent reports is one of DH Studio's.
/// Agents name MCP tools their own way (`dhstudio_run_read_query`,
/// `mcp__dhstudio__run_read_query`, `run_read_query (dhstudio MCP Server)`),
/// so the server part is taken off and the rest must be exactly ours.
pub fn is_ours(name: &str) -> bool {
    dh_tool(name).is_some()
}

/// The DH Studio tool an agent's tool name stands for, without the server
/// part.
pub fn dh_tool(name: &str) -> Option<&'static str> {
    let n = name.trim();
    let n = n
        .strip_suffix(&format!("({MCP_SERVER_NAME} MCP Server)"))
        .map_or(n, str::trim);
    let n = [
        format!("mcp__{MCP_SERVER_NAME}__"),
        format!("{MCP_SERVER_NAME}__"),
        format!("{MCP_SERVER_NAME}_"),
        format!("{MCP_SERVER_NAME}/"),
        format!("{MCP_SERVER_NAME}."),
    ]
    .iter()
    .find_map(|p| n.strip_prefix(p.as_str()))
    .unwrap_or(n);
    DH_TOOLS.iter().copied().find(|t| *t == n)
}

/// Allows DH Studio's tools (they hold their own gates) and rejects every
/// other tool, preferring the one time answer either way. Returns the
/// denied tool's name.
pub fn decide(req: &RequestPermissionRequest) -> (Option<String>, RequestPermissionResponse) {
    let f = &req.tool_call.fields;
    let ours = [f.name.as_deref(), f.title.as_deref()]
        .into_iter()
        .flatten()
        .any(is_ours);
    let kinds = if ours {
        [
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::AllowAlways,
        ]
    } else {
        [
            PermissionOptionKind::RejectOnce,
            PermissionOptionKind::RejectAlways,
        ]
    };
    let picked = kinds
        .iter()
        .find_map(|k| req.options.iter().find(|o| o.kind == *k))
        .map(|o| o.option_id.clone());
    let outcome = match picked {
        Some(id) => RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(id)),
        None => RequestPermissionOutcome::Cancelled,
    };
    let denied = (!ours).then(|| super::updates::tool_name(f.name.as_deref(), f.title.as_deref()));
    (denied, RequestPermissionResponse::new(outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dh_studio_tools_count_as_ours_in_every_naming() {
        for n in [
            "dhstudio_run_read_query",
            "mcp__dhstudio__open_object",
            "dhstudio__set_setting",
            "run_in_tab (dhstudio MCP Server)",
            "get_app_state",
        ] {
            assert!(is_ours(n), "{n}");
        }
        for n in [
            "execute",
            "read_file",
            "Bash",
            "dhstudiox_run_read_query",
            "other_run_read_query",
            "run_read_query_and_more",
        ] {
            assert!(!is_ours(n), "{n}");
        }
    }

    #[test]
    fn opencode_denies_everything_but_dh_studio_last_rule_winning() {
        let (path, text) = files(AgentKind::Opencode).remove(0);
        assert_eq!(path, PathBuf::from("opencode.json"));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let rules = v["permissions"].as_array().unwrap();
        assert_eq!(rules[0]["action"], "*");
        assert_eq!(rules[0]["effect"], "deny");
        let last = rules.last().unwrap();
        assert_eq!(last["action"], "dhstudio_*");
        assert_eq!(last["effect"], "allow");
        assert!(v.get("tools").is_none() && v.get("permission").is_none());
    }

    fn request(title: &str, kinds: &[PermissionOptionKind]) -> RequestPermissionRequest {
        use agent_client_protocol::schema::v1::{
            PermissionOption, ToolCallUpdate, ToolCallUpdateFields,
        };
        let options = kinds
            .iter()
            .enumerate()
            .map(|(i, k)| PermissionOption::new(format!("o{i}"), "x", *k))
            .collect();
        let fields = ToolCallUpdateFields::new().title(title.to_string());
        RequestPermissionRequest::new("s", ToolCallUpdate::new("t1", fields), options)
    }

    fn picked(r: &RequestPermissionResponse) -> Option<String> {
        match &r.outcome {
            RequestPermissionOutcome::Selected(s) => Some(s.option_id.to_string()),
            _ => None,
        }
    }

    #[test]
    fn only_dh_studio_tools_get_permission() {
        use PermissionOptionKind::*;
        let all = [AllowOnce, AllowAlways, RejectOnce];
        let (denied, r) = decide(&request("dhstudio_run_read_query", &all));
        assert_eq!((denied, picked(&r).as_deref()), (None, Some("o0")));
        for other in ["Bash", "Write /etc/hosts", "read_file"] {
            let (denied, r) = decide(&request(other, &all));
            assert_eq!(denied.as_deref(), Some(other));
            assert_eq!(picked(&r).as_deref(), Some("o2"), "{other}");
        }
        let (_, r) = decide(&request("Bash", &[AllowOnce]));
        assert_eq!(picked(&r), None, "no reject option cancels");
    }

    #[test]
    fn only_proven_agents_are_offered() {
        assert!(locked(AgentKind::Opencode) && locked(AgentKind::Custom));
        assert!(!locked(AgentKind::Gemini) && !locked(AgentKind::Codex));
        assert!(!locked(AgentKind::Claude), "Claude has its own driver");
    }
}
