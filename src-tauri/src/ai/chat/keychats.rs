//! Saved chats on the API key path (spec 0029 AC-30):
//! `<app data>/ai/chats/<id>.json`, one file per chat, with your messages,
//! the replies and a summary of each step. Result rows are never written.
//! At most 50 are kept: saving the 51st deletes the oldest.

use super::history::MAX_ITEMS;
use crate::ai::events::{HistoryEntry, HistoryItem};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One step as a saved chat keeps it: never its rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepSummary {
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statement: Option<String>,
    pub status: String,
    pub ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyMessage {
    pub role: Role,
    pub text: String,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<StepSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyChat {
    pub id: String,
    pub title: String,
    pub provider_id: String,
    pub model: String,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub messages: Vec<KeyMessage>,
}

impl KeyChat {
    /// The chat as History reopens it: steps show their tool only.
    pub fn items(&self) -> Vec<HistoryItem> {
        let mut out = Vec::new();
        for m in &self.messages {
            match m.role {
                Role::User => out.push(HistoryItem::User {
                    text: m.text.clone(),
                    label: None,
                    at: m.at,
                }),
                Role::Assistant => {
                    out.extend(m.steps.iter().map(|s| HistoryItem::Step {
                        tool: s.tool.clone(),
                        at: m.at,
                    }));
                    if !m.text.trim().is_empty() {
                        out.push(HistoryItem::Reply {
                            text: m.text.clone(),
                            at: m.at,
                        });
                    }
                }
            }
        }
        out
    }
}

pub fn dir(app_data: &Path) -> PathBuf {
    app_data.join("ai").join("chats")
}

fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

fn read_all(app_data: &Path) -> Vec<(PathBuf, KeyChat)> {
    let Ok(entries) = std::fs::read_dir(dir(app_data)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("json"))
        .filter_map(|p| {
            let chat = serde_json::from_slice::<KeyChat>(&std::fs::read(&p).ok()?).ok()?;
            Some((p, chat))
        })
        .collect()
}

/// Writes `chat` (to a temp file, then renamed), then deletes the oldest
/// chats past the 50 kept.
pub fn save(app_data: &Path, chat: &KeyChat) -> Result<(), String> {
    if !valid_id(&chat.id) {
        return Err("invalid_id".into());
    }
    let folder = dir(app_data);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let file = folder.join(format!("{}.json", chat.id));
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(chat).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    let mut all = read_all(app_data);
    all.sort_by_key(|c| std::cmp::Reverse(c.1.updated_at));
    for (path, _) in all.into_iter().skip(MAX_ITEMS) {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

/// The provider's saved chats, newest first.
pub fn list(app_data: &Path, provider_id: &str) -> Vec<HistoryEntry> {
    let mut chats: Vec<KeyChat> = read_all(app_data)
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| c.provider_id == provider_id)
        .collect();
    chats.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
    chats
        .into_iter()
        .take(MAX_ITEMS)
        .map(|c| HistoryEntry {
            id: c.id,
            title: c.title,
            updated_at: c.updated_at,
        })
        .collect()
}

pub fn load(app_data: &Path, id: &str) -> Result<KeyChat, String> {
    if !valid_id(id) {
        return Err("not_found".into());
    }
    let raw = std::fs::read(dir(app_data).join(format!("{id}.json")))
        .map_err(|_| "not_found".to_string())?;
    serde_json::from_slice(&raw).map_err(|_| "not_found".to_string())
}

pub fn delete(app_data: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("not_found".into());
    }
    std::fs::remove_file(dir(app_data).join(format!("{id}.json")))
        .map_err(|_| "not_found".to_string())
}

/// Deletes every saved chat; returns how many.
pub fn clear(app_data: &Path) -> usize {
    read_all(app_data)
        .into_iter()
        .filter(|(p, _)| std::fs::remove_file(p).is_ok())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(provider: &str, at: u64) -> KeyChat {
        KeyChat {
            id: uuid::Uuid::new_v4().to_string(),
            title: format!("chat {at}"),
            provider_id: provider.into(),
            model: "m".into(),
            created_at: at,
            updated_at: at,
            messages: vec![
                KeyMessage {
                    role: Role::User,
                    text: "how many orders?".into(),
                    at,
                    steps: vec![],
                },
                KeyMessage {
                    role: Role::Assistant,
                    text: "12.".into(),
                    at,
                    steps: vec![StepSummary {
                        tool: "run_read_query".into(),
                        connection: Some("shop".into()),
                        statement: Some("select count(*) from orders".into()),
                        status: "ok".into(),
                        ms: 4,
                    }],
                },
            ],
        }
    }

    #[test]
    fn the_51st_chat_deletes_the_oldest_and_no_rows_are_written() {
        let app = std::env::temp_dir().join(format!("ai-keychats-{}", uuid::Uuid::new_v4()));
        let first = chat("p1", 1);
        save(&app, &first).unwrap();
        for at in 2..=MAX_ITEMS as u64 {
            save(&app, &chat("p1", at)).unwrap();
        }
        save(&app, &chat("p2", 999)).unwrap();
        let listed = list(&app, "p1");
        assert_eq!(
            listed.len(),
            MAX_ITEMS - 1,
            "p1 lost its oldest; p2 holds the 50th place"
        );
        assert!(listed.iter().all(|e| e.id != first.id));
        assert_eq!(listed[0].updated_at, MAX_ITEMS as u64, "newest first");
        assert_eq!(load(&app, &first.id).unwrap_err(), "not_found");

        let kept = &list(&app, "p2")[0];
        let raw = std::fs::read_to_string(dir(&app).join(format!("{}.json", kept.id))).unwrap();
        assert!(!raw.contains("rows") && !raw.contains("preview"), "{raw}");
        let items = load(&app, &kept.id).unwrap().items();
        assert!(matches!(&items[1], HistoryItem::Step { tool, .. } if tool == "run_read_query"));

        delete(&app, &kept.id).unwrap();
        assert!(list(&app, "p2").is_empty());
        assert_eq!(delete(&app, "../x").unwrap_err(), "not_found");
        assert_eq!(clear(&app), MAX_ITEMS - 1);
        let _ = std::fs::remove_dir_all(&app);
    }
}
