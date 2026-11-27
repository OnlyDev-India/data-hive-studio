//! Claude Code's session log: `<config>/projects/<encoded folder>/<id>.jsonl`,
//! one JSON entry per line (checked against Claude Code 2.1). Assistant
//! messages arrive one content block per line, tool results as user
//! entries, and the permission mode as its own entries.

use super::super::super::detect::{self, MCP_SERVER_NAME};
use super::super::super::events::{AgentToolStatus, ChatItem};
use super::{summary, LogEvent};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Claude Code's own folder: `CLAUDE_CONFIG_DIR`, else `~/.claude`.
pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Some(PathBuf::from(d)),
        None => detect::home().map(|h| h.join(".claude")),
    }
}

/// How Claude Code names a folder's project: every character that isn't a
/// letter or a digit becomes `-`.
pub fn encode(dir: &Path) -> String {
    dir.display()
        .to_string()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The log for session `id` started in `cwd`, once it exists: the project
/// folder for `cwd` (as given, then with links resolved), else any project
/// folder holding a file by that id.
pub fn find(cwd: &Path, id: &str) -> Option<PathBuf> {
    let projects = config_dir()?.join("projects");
    let file = format!("{id}.jsonl");
    let mut dirs = vec![cwd.to_path_buf()];
    if let Ok(real) = std::fs::canonicalize(cwd) {
        dirs.push(real);
    }
    let direct = dirs
        .iter()
        .map(|d| projects.join(encode(d)).join(&file))
        .find(|p| p.is_file());
    direct.or_else(|| {
        std::fs::read_dir(&projects)
            .ok()?
            .flatten()
            .map(|e| e.path().join(&file))
            .find(|p| p.is_file())
    })
}

/// Turns log lines into chat items. Keeps the tool calls it has seen, so a
/// result can name its tool, and DH Studio's own calls can be skipped.
#[derive(Default)]
pub struct Parser {
    tools: HashMap<String, (String, String)>,
    dh_calls: HashSet<String>,
}

const INTERRUPTED: &str = "[Request interrupted by user";

/// The text between `<tag>` and `</tag>`.
fn between<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = s.find(&open)? + open.len();
    let end = s[start..].find(&format!("</{tag}>"))? + start;
    Some(&s[start..end])
}

impl Parser {
    pub fn parse(&mut self, line: &str) -> Vec<LogEvent> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        // A subagent's own steps stay inside its tool call.
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return Vec::new();
        }
        match v.get("type").and_then(Value::as_str) {
            Some("assistant") => self.assistant(&v),
            Some("user") if v.get("isMeta").and_then(Value::as_bool) != Some(true) => self.user(&v),
            Some("permission-mode") => v
                .get("permissionMode")
                .and_then(Value::as_str)
                .map(|m| vec![LogEvent::Mode(m.to_string())])
                .unwrap_or_default(),
            Some("system") => match v.get("subtype").and_then(Value::as_str) {
                Some("turn_duration" | "stop_hook_summary") => vec![LogEvent::TurnEnded],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn assistant(&mut self, v: &Value) -> Vec<LogEvent> {
        let mut out = Vec::new();
        let msg = &v["message"];
        if let Some(model) = msg.get("model").and_then(Value::as_str) {
            if !model.starts_with('<') {
                out.push(LogEvent::Model(model.to_string()));
            }
        }
        let dh_prefix = format!("mcp__{MCP_SERVER_NAME}__");
        for block in msg
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let text = block
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim();
                    if !text.is_empty() {
                        out.push(LogEvent::Item(ChatItem::Reply {
                            text: text.to_string(),
                        }));
                    }
                }
                Some("tool_use") => {
                    let id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    // DH Studio's step events already show these, with grids.
                    if name.starts_with(&dh_prefix) {
                        self.dh_calls.insert(id);
                        continue;
                    }
                    let summary = summary(block.get("input").unwrap_or(&Value::Null));
                    self.tools
                        .insert(id.clone(), (name.clone(), summary.clone()));
                    out.push(LogEvent::ToolStarted(id.clone()));
                    out.push(LogEvent::Item(ChatItem::AgentTool {
                        id,
                        name,
                        summary,
                        status: AgentToolStatus::Running,
                    }));
                }
                // Thinking stays out of the chat (the terminal still shows it).
                _ => {}
            }
        }
        if msg.get("stop_reason").and_then(Value::as_str) == Some("end_turn") {
            out.push(LogEvent::TurnEnded);
        }
        out
    }

    fn user(&mut self, v: &Value) -> Vec<LogEvent> {
        match &v["message"]["content"] {
            Value::String(s) => self.user_text(s),
            Value::Array(blocks) => {
                let mut out = Vec::new();
                let mut texts = Vec::new();
                for b in blocks {
                    match b.get("type").and_then(Value::as_str) {
                        Some("tool_result") => {
                            let id = b
                                .get("tool_use_id")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            if self.dh_calls.remove(id) {
                                continue;
                            }
                            let Some((name, summary)) = self.tools.remove(id) else {
                                continue;
                            };
                            let failed = b.get("is_error").and_then(Value::as_bool) == Some(true);
                            out.push(LogEvent::ToolDone(id.to_string()));
                            out.push(LogEvent::Item(ChatItem::AgentTool {
                                id: id.to_string(),
                                name,
                                summary,
                                status: if failed {
                                    AgentToolStatus::Failed
                                } else {
                                    AgentToolStatus::Ok
                                },
                            }));
                        }
                        Some("text") => {
                            texts.push(b.get("text").and_then(Value::as_str).unwrap_or_default())
                        }
                        _ => {}
                    }
                }
                if !texts.is_empty() {
                    out.extend(self.user_text(&texts.join("\n")));
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn user_text(&mut self, s: &str) -> Vec<LogEvent> {
        let s = s.trim();
        if let Some(name) = between(s, "command-name") {
            let name = name.trim();
            let args = between(s, "command-args").unwrap_or_default().trim();
            let slash = if name.starts_with('/') { "" } else { "/" };
            let text = format!("{slash}{name} {args}").trim_end().to_string();
            return vec![LogEvent::Item(ChatItem::User { text })];
        }
        if let Some(out) = between(s, "local-command-stdout") {
            let text = super::super::process::strip_escapes(out).trim().to_string();
            if text.is_empty() {
                return Vec::new();
            }
            let text = match text.char_indices().nth(500) {
                Some((i, _)) => format!("{}…", &text[..i]),
                None => text,
            };
            return vec![LogEvent::Item(ChatItem::Notice { text })];
        }
        if s.starts_with(INTERRUPTED) {
            return vec![
                LogEvent::Item(ChatItem::Notice {
                    text: "Interrupted.".into(),
                }),
                LogEvent::TurnEnded,
            ];
        }
        // Caveats, shell input echoes and other tagged text the CLI adds.
        if s.is_empty() || s.starts_with('<') {
            return Vec::new();
        }
        vec![
            LogEvent::Item(ChatItem::User {
                text: s.to_string(),
            }),
            LogEvent::TurnStarted,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines in the shape Claude Code 2.1 writes, content made up.
    const FIXTURE: &str = r#"{"type":"permission-mode","permissionMode":"default","sessionId":"s"}
{"type":"user","message":{"role":"user","content":"<local-command-caveat>Caveat: ...</local-command-caveat>"},"isMeta":true}
{"type":"user","message":{"role":"user","content":"which tables are big?"},"isSidechain":false}
{"type":"assistant","message":{"model":"claude-opus-5-5","content":[{"type":"thinking","thinking":"hmm"}],"stop_reason":"tool_use"}}
{"type":"assistant","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"Let me look."}],"stop_reason":"tool_use"}}
{"type":"assistant","message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t1","name":"mcp__dhstudio__list_objects","input":{}}],"stop_reason":"tool_use"}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"[]"}]}}
{"type":"assistant","message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"ls\n-la","description":"List"}}],"stop_reason":"tool_use"}}
{"type":"assistant","message":{"model":"x","content":[{"type":"tool_use","id":"t9","name":"Read","input":{"file_path":"/a"}}]},"isSidechain":true}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","content":"denied","is_error":true}]}}
{"type":"assistant","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"Done."}],"stop_reason":"end_turn"}}
{"type":"user","message":{"role":"user","content":"<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>sonnet</command-args>"}}
{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to \u001b[1msonnet\u001b[22m</local-command-stdout>"}}
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}
{"type":"permission-mode","permissionMode":"plan","sessionId":"s"}
not json"#;

    #[test]
    fn the_fixture_maps_to_chat_items() {
        let mut p = Parser::default();
        let events: Vec<LogEvent> = FIXTURE.lines().flat_map(|l| p.parse(l)).collect();
        let items: Vec<&ChatItem> = events
            .iter()
            .filter_map(|e| match e {
                LogEvent::Item(i) => Some(i),
                _ => None,
            })
            .collect();
        let user = |t: &str| ChatItem::User { text: t.into() };
        let reply = |t: &str| ChatItem::Reply { text: t.into() };
        let bash = |status| ChatItem::AgentTool {
            id: "t2".into(),
            name: "Bash".into(),
            summary: "ls -la".into(),
            status,
        };
        assert_eq!(
            items,
            vec![
                &user("which tables are big?"),
                &reply("Let me look."),
                &bash(AgentToolStatus::Running),
                &bash(AgentToolStatus::Failed),
                &reply("Done."),
                &user("/model sonnet"),
                &ChatItem::Notice {
                    text: "Set model to sonnet".into()
                },
                &ChatItem::Notice {
                    text: "Interrupted.".into()
                },
            ],
            "DH Studio's own call, thinking, meta and subagent lines are skipped"
        );
        assert_eq!(events[0], LogEvent::Mode("default".into()));
        assert!(events.contains(&LogEvent::Model("claude-opus-5-5".into())));
        assert!(events.contains(&LogEvent::ToolStarted("t2".into())));
        assert!(events.contains(&LogEvent::ToolDone("t2".into())));
        assert!(!events.contains(&LogEvent::ToolStarted("t1".into())));
        assert_eq!(
            events
                .iter()
                .filter(|e| **e == LogEvent::TurnStarted)
                .count(),
            1
        );
        assert_eq!(
            events.iter().filter(|e| **e == LogEvent::TurnEnded).count(),
            2
        );
        assert_eq!(events.last(), Some(&LogEvent::Mode("plan".into())));
    }

    #[test]
    fn folders_encode_the_way_claude_code_names_them() {
        assert_eq!(
            encode(Path::new("/Users/me/Library/Application Support/x.y/ai")),
            "-Users-me-Library-Application-Support-x-y-ai"
        );
    }
}
