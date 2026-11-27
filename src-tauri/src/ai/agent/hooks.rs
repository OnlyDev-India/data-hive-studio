//! Claude Code's per session settings file (spec 0027), passed with
//! `--settings`: hooks that append their JSON input to
//! `.dhstudio/hooks.jsonl`, which the watcher tails, and deny rules that
//! keep the agent's own tools out of DH Studio's app data folder (AC-4).
//!
//! The hooks only copy what Claude Code hands them into the file. Nothing
//! in it reaches the app log.

use super::super::events::WaitingKind;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The hook events DH Studio listens to.
const EVENTS: [&str; 3] = ["SessionStart", "Notification", "Stop"];

/// A path the way Claude Code's shell and its permission rules take it:
/// forward slashes, on Windows too (it runs hooks in Git Bash).
fn slashed(p: &Path) -> String {
    p.display().to_string().replace('\\', "/")
}

/// Appends the hook's JSON input as one line. Claude Code runs hooks with
/// `sh` on macOS and Linux and with Git Bash on Windows, so one command
/// serves every platform.
pub fn command(hooks_file: &Path) -> String {
    let path = slashed(hooks_file).replace('\'', r"'\''");
    format!("{{ tr -d '\\r\\n'; echo; }} >> '{path}'")
}

/// A permission rule for an absolute path: Claude Code marks one with a
/// leading `//`.
fn rule(tool: &str, p: &Path, is_dir: bool) -> String {
    let s = slashed(p);
    let abs = if s.starts_with('/') {
        format!("/{s}")
    } else {
        format!("//{s}")
    };
    if is_dir {
        format!("{tool}({abs}/**)")
    } else {
        format!("{tool}({abs})")
    }
}

/// Deny rules for everything in the app data folder except this
/// workspace. Claude Code lets a deny rule win over any allow, so instead
/// of denying the folder and allowing the workspace, each entry beside the
/// path down to the workspace is denied: the sealed secrets and their key,
/// the settings, and every other connection's workspace.
pub fn deny_rules(workspace: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut keep = workspace.to_path_buf();
    // workspace → workspaces → ai → app data
    for _ in 0..3 {
        let Some(parent) = keep.parent().map(Path::to_path_buf) else {
            break;
        };
        if let Ok(entries) = std::fs::read_dir(&parent) {
            let mut paths: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| *p != keep)
                .collect();
            paths.sort();
            for p in paths {
                let is_dir = p.is_dir();
                for tool in ["Read", "Edit", "Write"] {
                    out.push(rule(tool, &p, is_dir));
                }
            }
        }
        keep = parent;
    }
    out
}

/// The settings file's contents.
pub fn claude_settings(workspace: &Path, hooks_file: &Path) -> Value {
    let hook = json!([{ "hooks": [{ "type": "command", "command": command(hooks_file) }] }]);
    let hooks: serde_json::Map<String, Value> = EVENTS
        .iter()
        .map(|e| (e.to_string(), hook.clone()))
        .collect();
    json!({
        "hooks": hooks,
        "permissions": { "deny": deny_rules(workspace) },
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum HookEvent {
    /// A conversation started: at launch, after `/clear`, or on `/resume`.
    SessionStart {
        session_id: Option<String>,
        transcript_path: Option<PathBuf>,
    },
    /// The CLI waits for you. `None` for the idle reminder, which asks
    /// nothing.
    Notification {
        kind: Option<WaitingKind>,
        message: String,
    },
    /// The turn finished.
    Stop,
}

pub fn parse(line: &str) -> Option<HookEvent> {
    let v: Value = serde_json::from_str(line).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    match v.get("hook_event_name")?.as_str()? {
        "SessionStart" => Some(HookEvent::SessionStart {
            session_id: s("session_id"),
            transcript_path: s("transcript_path")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
        }),
        "Notification" => {
            let message = s("message").unwrap_or_default();
            let kind = match s("notification_type").as_deref() {
                Some("permission_prompt") => Some(WaitingKind::Permission),
                Some("idle_prompt") => None,
                Some(_) => Some(WaitingKind::Question),
                // Older releases send only the message.
                None if message.contains("waiting for your input") => None,
                None if message.contains("permission") => Some(WaitingKind::Permission),
                None => Some(WaitingKind::Question),
            };
            Some(HookEvent::Notification { kind, message })
        }
        "Stop" => Some(HookEvent::Stop),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_lines_parse() {
        let start = r#"{"hook_event_name":"SessionStart","session_id":"abc","transcript_path":"/h/.claude/projects/x/abc.jsonl","source":"startup"}"#;
        assert_eq!(
            parse(start),
            Some(HookEvent::SessionStart {
                session_id: Some("abc".into()),
                transcript_path: Some("/h/.claude/projects/x/abc.jsonl".into()),
            })
        );
        let perm = r#"{"hook_event_name":"Notification","message":"Claude needs your permission to use Bash"}"#;
        assert!(matches!(
            parse(perm),
            Some(HookEvent::Notification {
                kind: Some(WaitingKind::Permission),
                ..
            })
        ));
        let idle = r#"{"hook_event_name":"Notification","message":"Claude is waiting for your input","notification_type":"idle_prompt"}"#;
        assert!(matches!(
            parse(idle),
            Some(HookEvent::Notification { kind: None, .. })
        ));
        assert_eq!(
            parse(r#"{"hook_event_name":"Stop"}"#),
            Some(HookEvent::Stop)
        );
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn deny_rules_cover_app_data_but_the_workspace() {
        let app = std::env::temp_dir().join(format!("ai-hooks-{}", uuid::Uuid::new_v4()));
        let ws = app.join("ai").join("workspaces").join("me");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(app.join("ai").join("workspaces").join("other")).unwrap();
        std::fs::write(app.join("ai-secrets.bin"), b"x").unwrap();
        std::fs::write(app.join("ai").join("notes"), b"x").unwrap();
        let rules = deny_rules(&ws).join("\n");
        let slash = |p: &Path| format!("/{}", slashed(p));
        assert!(rules.contains(&format!("Read({})", slash(&app.join("ai-secrets.bin")))));
        assert!(rules.contains(&format!(
            "Edit({}/**)",
            slash(&app.join("ai/workspaces/other"))
        )));
        assert!(rules.contains(&format!("Write({})", slash(&app.join("ai/notes")))));
        assert!(!rules.contains("/me"), "the workspace stays open: {rules}");
        assert!(
            !rules.contains(&format!("({}/**)", slash(&app.join("ai")))),
            "ai itself isn't denied whole"
        );

        let settings = claude_settings(&ws, &ws.join(".dhstudio/hooks.jsonl"));
        for e in EVENTS {
            let cmd = settings["hooks"][e][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            assert!(cmd.ends_with("/.dhstudio/hooks.jsonl'"), "{cmd}");
        }
        let _ = std::fs::remove_dir_all(&app);
    }

    #[cfg(unix)]
    #[test]
    fn the_hook_command_appends_one_line() {
        let dir = std::env::temp_dir().join(format!("ai-hook-cmd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("it's hooks.jsonl");
        for input in ["{\"a\":1}", "{\"b\":2}\n"] {
            let mut child = std::process::Command::new("sh")
                .args(["-c", &command(&file)])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            use std::io::Write;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            child.wait().unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\"a\":1}\n{\"b\":2}\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
