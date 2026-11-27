//! History for Claude Code (spec 0029 AC-29, AC-31): its own session files
//! for the assistant workspace folder, `<config>/projects/<encoded
//! folder>/<id>.jsonl`. Only that folder is read or deleted, so sessions
//! from your other projects are never touched. The log format is not a
//! stable contract: anything unknown is skipped.

use super::message::unwrap_sent;
use crate::ai::agent::session_log::claude::{config_dir, encode};
use crate::ai::detect::MCP_SERVER_NAME;
use crate::ai::events::{HistoryEntry, HistoryItem};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// History lists at most this many chats.
pub const MAX_ITEMS: usize = 50;
/// Titles are cut to this many characters.
const TITLE_CHARS: usize = 60;

/// Where Claude Code keeps its projects, and the assistant workspace folder.
#[derive(Debug, Clone)]
pub struct Place {
    pub projects: PathBuf,
    pub workspace: PathBuf,
}

impl Place {
    /// Claude Code's own folder (`CLAUDE_CONFIG_DIR`, else `~/.claude`).
    pub fn claude(workspace: &Path) -> Option<Self> {
        Some(Self {
            projects: config_dir()?.join("projects"),
            workspace: workspace.to_path_buf(),
        })
    }
}

/// Claude Code's project folders for the workspace: as given, and with
/// links resolved (macOS reports `/private/var` for `/var`).
fn project_dirs(place: &Place) -> Vec<PathBuf> {
    let (projects, workspace) = (&place.projects, place.workspace.as_path());
    let mut out = vec![projects.join(encode(workspace))];
    if let Ok(real) = std::fs::canonicalize(workspace) {
        let alt = projects.join(encode(&real));
        if !out.contains(&alt) {
            out.push(alt);
        }
    }
    out
}

/// A session id is a file stem Claude Code made: letters, digits and `-`.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn session_files(place: &Place) -> Vec<(PathBuf, String, u64)> {
    let mut out = Vec::new();
    for dir in project_dirs(place) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| valid_id(s))
            else {
                continue;
            };
            let modified = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            out.push((path.clone(), id.to_string(), modified));
        }
    }
    out
}

fn cut(text: &str, chars: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(chars) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line,
    }
}

/// The text of a user entry you typed, without tool results or the tags
/// the CLI adds.
fn user_text(v: &Value) -> Option<String> {
    if v["isMeta"].as_bool() == Some(true) || v["isSidechain"].as_bool() == Some(true) {
        return None;
    }
    let text = match &v["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty() && !text.starts_with('<') && !text.starts_with("[Request interrupted"))
        .then(|| text.to_string())
}

/// What a sent message shows as: the label of an editor action, then your
/// own words.
fn shown(raw: &str) -> String {
    let (label, text) = unwrap_sent(raw);
    match (label, text.is_empty()) {
        (Some(l), true) => l.to_string(),
        (Some(l), false) => format!("{l}: {text}"),
        (None, _) => text,
    }
}

/// The agent's title for a session, else your first message.
fn title_of(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut first = None;
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let named = match v["type"].as_str() {
            Some("summary") => v["summary"].as_str(),
            Some("custom-title") => v["customTitle"].as_str(),
            Some("ai-title") => v["aiTitle"].as_str().or(v["title"].as_str()),
            _ => None,
        };
        if let Some(t) = named.filter(|t| !t.trim().is_empty()) {
            return Some(cut(t, TITLE_CHARS));
        }
        if first.is_none() && v["type"] == "user" {
            first = user_text(&v).map(|t| shown(&t)).filter(|t| !t.is_empty());
        }
    }
    first.map(|t| cut(&t, TITLE_CHARS))
}

/// The assistant's past Claude Code chats, newest first, up to 50. A
/// session that never got a message you sent is left out.
pub fn list(place: &Place, cleared_at: Option<u64>) -> Vec<HistoryEntry> {
    let mut files = session_files(place);
    files.retain(|(_, _, m)| cleared_at.map_or(true, |c| *m > c));
    files.sort_by_key(|f| std::cmp::Reverse(f.2));
    files
        .into_iter()
        .filter_map(|(path, id, updated_at)| {
            Some(HistoryEntry {
                title: title_of(&path)?,
                id,
                updated_at,
            })
        })
        .take(MAX_ITEMS)
        .collect()
}

/// `2026-11-19T10:00:00.123Z` in ms since 1970, UTC only.
pub(crate) fn parse_time(s: &str) -> Option<u64> {
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let time = time.trim_end_matches('Z');
    let mut t = time.split(':');
    let (h, min) = (
        t.next()?.parse::<i64>().ok()?,
        t.next()?.parse::<i64>().ok()?,
    );
    let secs: f64 = t.next().unwrap_or("0").parse().ok()?;
    // Days from 1970-01-01 to the date (Howard Hinnant's civil algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let ms = (days * 86_400 + h * 3600 + min * 60) * 1000 + (secs * 1000.0) as i64;
    u64::try_from(ms).ok()
}

/// The transcript of session `id`: your messages, the replies, and one line
/// per DH Studio tool call. Thinking and result rows are left out.
pub fn load(place: &Place, id: &str) -> Result<Vec<HistoryItem>, String> {
    if !valid_id(id) {
        return Err("not_found".into());
    }
    let path = session_files(place)
        .into_iter()
        .find(|(_, sid, _)| sid == id)
        .map(|(p, _, _)| p)
        .ok_or("not_found")?;
    let file = std::fs::File::open(path).map_err(|_| "not_found".to_string())?;
    let prefix = format!("mcp__{MCP_SERVER_NAME}__");
    let mut items = Vec::new();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        let at = v["timestamp"].as_str().and_then(parse_time).unwrap_or(0);
        match v["type"].as_str() {
            Some("user") => {
                if let Some(text) = user_text(&v) {
                    let (label, text) = unwrap_sent(&text);
                    items.push(HistoryItem::User {
                        text,
                        label: label.map(str::to_string),
                        at,
                    });
                }
            }
            Some("assistant") => {
                for block in v["message"]["content"].as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("text") => {
                            let text = block["text"].as_str().unwrap_or_default().trim();
                            if !text.is_empty() {
                                items.push(HistoryItem::Reply {
                                    text: text.to_string(),
                                    at,
                                });
                            }
                        }
                        Some("tool_use") => {
                            if let Some(tool) =
                                block["name"].as_str().and_then(|n| n.strip_prefix(&prefix))
                            {
                                items.push(HistoryItem::Step {
                                    tool: tool.to_string(),
                                    at,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(items)
}

/// Deletes one session's file, and the folder Claude Code keeps beside it.
pub fn delete(place: &Place, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("not_found".into());
    }
    let mut found = false;
    for (path, sid, _) in session_files(place) {
        if sid == id {
            found |= std::fs::remove_file(&path).is_ok();
            let _ = std::fs::remove_dir_all(path.with_extension(""));
        }
    }
    if found {
        Ok(())
    } else {
        Err("not_found".into())
    }
}

/// Deletes every session of the assistant workspace; returns how many.
pub fn clear(place: &Place) -> usize {
    session_files(place)
        .into_iter()
        .filter(|(path, _, _)| {
            let gone = std::fs::remove_file(path).is_ok();
            let _ = std::fs::remove_dir_all(path.with_extension(""));
            gone
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_parse_as_utc_milliseconds() {
        assert_eq!(parse_time("1970-01-01T00:00:01.500Z"), Some(1500));
        assert_eq!(
            parse_time("2026-11-19T10:00:00.000Z"),
            Some(1_795_082_400_000)
        );
        assert_eq!(parse_time("nope"), None);
    }

    fn place() -> Place {
        let root = std::env::temp_dir().join(format!("ai-history-{}", uuid::Uuid::new_v4()));
        let workspace = root.join("app data/ai/workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        Place {
            projects: root.join("projects"),
            workspace,
        }
    }

    fn write(dir: &Path, id: &str, lines: &[&str]) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(format!("{id}.jsonl")), lines.join("\n")).unwrap();
    }

    const SENT: &str = "```app-state\\nActive connection: shop\\n```\\n\\nwhich tables are big?";

    #[test]
    fn history_lists_loads_and_deletes_only_the_workspace_sessions() {
        let p = place();
        let mine = p.projects.join(encode(&p.workspace));
        let other = p.projects.join("-Users-me-code-project");
        let user = format!(
            r#"{{"type":"user","timestamp":"2026-11-19T10:00:00.000Z","message":{{"role":"user","content":"{SENT}"}}}}"#
        );
        let reply = r#"{"type":"assistant","timestamp":"2026-11-19T10:00:02.000Z","message":{"content":[{"type":"thinking","thinking":"x"},{"type":"tool_use","id":"t1","name":"mcp__dhstudio__list_objects","input":{}},{"type":"text","text":"orders is big."}]}}"#;
        write(&mine, "a1", &[&user, reply]);
        write(
            &mine,
            "b2",
            &[r#"{"type":"summary","summary":"Big tables"}"#, &user],
        );
        write(
            &mine,
            "empty",
            &[r#"{"type":"permission-mode","permissionMode":"default"}"#],
        );
        write(&other, "c3", &[&user]);

        let listed = list(&p, None);
        let ids: Vec<&str> = listed.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            listed.len(),
            2,
            "{ids:?}: no other project, no session without a message"
        );
        let title = |id: &str| listed.iter().find(|e| e.id == id).unwrap().title.clone();
        assert_eq!(
            title("a1"),
            "which tables are big?",
            "the app state block is not the title"
        );
        assert_eq!(title("b2"), "Big tables", "the agent's title wins");
        assert!(
            list(&p, Some(u64::MAX)).is_empty(),
            "sessions older than Clear history are hidden"
        );

        let items = load(&p, "a1").unwrap();
        assert_eq!(
            items,
            vec![
                HistoryItem::User {
                    text: "which tables are big?".into(),
                    label: None,
                    at: 1_795_082_400_000
                },
                HistoryItem::Step {
                    tool: "list_objects".into(),
                    at: 1_795_082_402_000
                },
                HistoryItem::Reply {
                    text: "orders is big.".into(),
                    at: 1_795_082_402_000
                },
            ]
        );
        assert_eq!(load(&p, "c3").unwrap_err(), "not_found");

        delete(&p, "a1").unwrap();
        assert_eq!(delete(&p, "a1").unwrap_err(), "not_found");
        assert_eq!(clear(&p), 2);
        assert!(
            other.join("c3.jsonl").is_file(),
            "another project's session stays"
        );
        let _ = std::fs::remove_dir_all(p.projects.parent().unwrap());
    }

    #[test]
    fn only_plain_ids_name_a_session() {
        assert!(valid_id("3f2a-9b"));
        assert!(!valid_id("../x"));
        assert!(!valid_id(""));
    }
}
