//! History for Codex (spec 0029 AC-29, AC-31): its threads for the
//! assistant workspace, listed with `thread/list` filtered to that folder,
//! read back with `thread/read` and deleted with `thread/delete`, through
//! a short lived app server, so no chat needs to be running.

use super::launch;
use super::rpc::{Program, Rpc, RpcError};
use crate::ai::agent::process::kill_tree;
use crate::ai::chat::message::unwrap_sent;
use crate::ai::events::{HistoryEntry, HistoryItem};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// How long one history call may take, start up included.
const WAIT: Duration = Duration::from_secs(30);
/// History lists at most this many chats.
const LIMIT: usize = 50;
/// How many threads are read at most, across pages.
const READ_AT_MOST: usize = 1000;
/// A title is cut to this many characters.
const TITLE_CHARS: usize = 60;

/// Starts Codex, does the handshake, runs `f`, then ends Codex and
/// everything it started.
async fn with_codex<R>(
    p: &Program,
    f: impl AsyncFnOnce(&Rpc) -> Result<R, RpcError>,
) -> Result<R, String> {
    let rpc = Rpc::spawn(p, Arc::new(|_| {}))?;
    let out = tokio::time::timeout(WAIT, async {
        rpc.initialize().await?;
        f(&rpc).await
    })
    .await;
    if let Some(pid) = rpc.pid {
        kill_tree(pid);
    }
    match out {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => {
            log::info!("ai codex history call failed: {}", e.message);
            Err(e.message)
        }
        Err(_) => Err("The agent did not answer in time.".into()),
    }
}

/// A title for History: Codex's name for the thread, else its first
/// message without the app state block, cut to size.
fn title(t: &Value) -> String {
    let raw = t["name"]
        .as_str()
        .filter(|n| !n.trim().is_empty())
        .or(t["preview"].as_str())
        .unwrap_or_default();
    let (label, text) = unwrap_sent(raw);
    let line = match (label, text.trim()) {
        (_, t) if !t.is_empty() => t.split_whitespace().collect::<Vec<_>>().join(" "),
        (Some(l), _) => l.to_string(),
        _ => "Untitled chat".into(),
    };
    line.chars().take(TITLE_CHARS).collect()
}

/// One page of `thread/list` as History entries.
pub fn entries(r: &Value) -> Vec<HistoryEntry> {
    r["data"]
        .as_array()
        .into_iter()
        .flatten()
        // A subagent's thread is part of its parent's chat.
        .filter(|t| t["parentThreadId"].is_null())
        .filter_map(|t| {
            Some(HistoryEntry {
                id: t["id"].as_str()?.to_string(),
                title: title(t),
                updated_at: t["updatedAt"].as_u64().unwrap_or(0) * 1000,
            })
        })
        .collect()
}

/// The workspace's chats, newest first, up to 50, leaving out those
/// older than `cleared_at` (AC-29, AC-31).
pub async fn list(p: &Program, cleared_at: Option<u64>) -> Result<Vec<HistoryEntry>, String> {
    let mut out = all(p).await?;
    out.retain(|e| cleared_at.is_none_or(|c| e.updated_at > c));
    out.sort_by_key(|e| std::cmp::Reverse(e.updated_at));
    out.truncate(LIMIT);
    Ok(out)
}

/// Every thread Codex keeps for the workspace, for Clear history.
pub async fn all(p: &Program) -> Result<Vec<HistoryEntry>, String> {
    let dir = p.dir.display().to_string();
    with_codex(p, async |rpc| {
        let mut found = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let r = rpc
                .request(
                    "thread/list",
                    json!({ "cwd": dir, "limit": 100, "cursor": cursor }),
                )
                .await?;
            found.extend(entries(&r));
            match r["nextCursor"].as_str() {
                Some(c) if found.len() < READ_AT_MOST => cursor = Some(c.to_string()),
                _ => break,
            }
        }
        Ok(found)
    })
    .await
}

/// A thread's turns as the reopened chat's rows: your messages, the
/// replies, and one line per DH Studio tool call. Thinking and Codex's
/// own tools are left out.
pub fn transcript_of(thread: &Value) -> Vec<HistoryItem> {
    let mut items = Vec::new();
    for turn in thread["turns"].as_array().into_iter().flatten() {
        let at = turn["startedAt"].as_u64().unwrap_or(0) * 1000;
        for item in turn["items"].as_array().into_iter().flatten() {
            match item["type"].as_str().unwrap_or_default() {
                "userMessage" => {
                    let raw: Vec<&str> = item["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| c["type"] == "text")
                        .filter_map(|c| c["text"].as_str())
                        .collect();
                    let (label, text) = unwrap_sent(&raw.join("\n"));
                    if !text.is_empty() || label.is_some() {
                        items.push(HistoryItem::User {
                            text,
                            label: label.map(str::to_string),
                            at,
                        });
                    }
                }
                "agentMessage" => {
                    let text = item["text"].as_str().unwrap_or_default().trim();
                    if !text.is_empty() {
                        items.push(HistoryItem::Reply {
                            text: text.to_string(),
                            at,
                        });
                    }
                }
                "mcpToolCall" => {
                    let tool = item["tool"].as_str().unwrap_or_default();
                    if launch::is_ours(item["server"].as_str().unwrap_or_default(), tool) {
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
    items
}

/// Thread `id` read back as the reopened chat's rows (AC-29).
pub async fn transcript(p: &Program, id: &str) -> Result<Vec<HistoryItem>, String> {
    let r = with_codex(p, async |rpc| {
        rpc.request(
            "thread/read",
            json!({ "threadId": id, "includeTurns": true }),
        )
        .await
    })
    .await?;
    Ok(transcript_of(&r["thread"]))
}

/// Deletes threads `ids` with Codex's own delete. Returns how many went.
pub async fn delete(p: &Program, ids: Vec<String>) -> Result<usize, String> {
    with_codex(p, async |rpc| {
        let mut gone = 0;
        for id in ids {
            rpc.request("thread/delete", json!({ "threadId": id }))
                .await?;
            gone += 1;
        }
        Ok(gone)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_list_with_codex_names_else_the_first_message() {
        let r = json!({ "data": [
            { "id": "t1", "name": "Orders by month", "preview": "x", "updatedAt": 1700000000, "parentThreadId": null },
            { "id": "t2", "name": null, "preview": "```app-state\n{}\n```\n\nhow many  users?", "updatedAt": 1700000100, "parentThreadId": null },
            { "id": "t3", "name": null, "preview": "sub", "updatedAt": 1, "parentThreadId": "t1" },
        ], "nextCursor": null });
        let e = entries(&r);
        assert_eq!(e.len(), 2, "subagent threads are left out");
        assert_eq!(e[0].title, "Orders by month");
        assert_eq!(e[0].updated_at, 1_700_000_000_000);
        assert_eq!(e[1].title, "how many users?");
    }

    #[test]
    fn a_transcript_keeps_messages_replies_and_dh_studio_steps() {
        let thread = json!({ "turns": [{ "startedAt": 10, "items": [
            { "type": "userMessage", "id": "u", "content": [{ "type": "text", "text": "```app-state\n{}\n```\n\ncount users" }] },
            { "type": "reasoning", "id": "r", "summary": ["hmm"], "content": [] },
            { "type": "mcpToolCall", "id": "m", "server": "dhstudio", "tool": "run_read_query", "status": "completed" },
            { "type": "commandExecution", "id": "c", "command": "ls", "status": "declined" },
            { "type": "agentMessage", "id": "a", "text": "There are 3." },
        ]}]});
        assert_eq!(
            transcript_of(&thread),
            vec![
                HistoryItem::User {
                    text: "count users".into(),
                    label: None,
                    at: 10_000
                },
                HistoryItem::Step {
                    tool: "run_read_query".into(),
                    at: 10_000
                },
                HistoryItem::Reply {
                    text: "There are 3.".into(),
                    at: 10_000
                },
            ]
        );
    }
}
