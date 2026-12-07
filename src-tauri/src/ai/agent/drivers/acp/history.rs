//! History for ACP agents (spec 0029 AC-29, AC-31): the agent's own
//! sessions for the assistant workspace, listed, replayed and deleted
//! through a short lived ACP connection, so no chat needs to be running.

use super::launch;
use crate::ai::agent::process::kill_tree;
use crate::ai::chat::history::parse_time;
use crate::ai::chat::message::unwrap_sent;
use crate::ai::events::{HistoryEntry, HistoryItem};
use agent_client_protocol::schema::v1::{
    ClientCapabilities, ContentBlock, DeleteSessionRequest, Error, FileSystemCapabilities,
    Implementation, InitializeRequest, InitializeResponse, ListSessionsRequest, LoadSessionRequest,
    SessionId, SessionNotification, SessionUpdate,
};
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::{Agent, ByteStreams, ConnectionTo};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

/// How long one history call may take, start up included.
const WAIT: Duration = Duration::from_secs(30);
/// History lists at most this many chats.
const LIMIT: usize = 50;
/// How many sessions are read at most, across pages.
const READ_AT_MOST: usize = 1000;
/// A title is cut to this many characters.
const TITLE_CHARS: usize = 60;

/// The agent to ask, started the same way the chat starts it.
#[derive(Debug, Clone)]
pub struct Program {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub env: Vec<(String, String)>,
}

type Replay = Arc<Mutex<Vec<SessionUpdate>>>;

/// Starts the agent, does the handshake, runs `f`, then ends the agent and
/// everything it started.
async fn with_agent<R>(
    p: &Program,
    replay: Replay,
    f: impl AsyncFnOnce(&ConnectionTo<Agent>, InitializeResponse) -> Result<R, Error>,
) -> Result<R, String> {
    let mut cmd = tokio::process::Command::new(&p.program);
    cmd.args(&p.args)
        .envs(p.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&p.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(|_| "agent_not_found".to_string())?;
    let pid = child.id();
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("agent_not_found".into());
    };
    let transport = ByteStreams::new(stdin.compat_write(), stdout.compat());
    let talk = agent_client_protocol::Client
        .builder()
        .name("dh-studio")
        .on_receive_notification(
            async move |n: SessionNotification, _cx| {
                replay
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(n.update);
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_with(transport, async |cx: ConnectionTo<Agent>| {
            let caps = ClientCapabilities::new()
                .fs(FileSystemCapabilities::new()
                    .read_text_file(false)
                    .write_text_file(false))
                .terminal(false);
            let init = cx
                .send_request(
                    InitializeRequest::new(ProtocolVersion::V1)
                        .client_capabilities(caps)
                        .client_info(Implementation::new("dh-studio", env!("CARGO_PKG_VERSION"))),
                )
                .block_task()
                .await?;
            f(&cx, init).await
        });
    let out = tokio::time::timeout(WAIT, talk).await;
    if let Some(pid) = pid {
        kill_tree(pid);
    }
    match out {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => {
            log::info!("ai acp history call failed: {}", e.message);
            Err(e.message)
        }
        Err(_) => Err("The agent did not answer in time.".into()),
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// A title for History: the agent's, cut to size, else a fixed one. An
/// agent may title a chat with the start of the message as sent, so the
/// app state block is taken off first.
fn title(raw: Option<&str>) -> String {
    let (label, text) = unwrap_sent(raw.unwrap_or_default());
    let t = match (label, text.trim()) {
        (_, t) if !t.is_empty() => t.to_string(),
        (Some(l), _) => l.to_string(),
        _ => "Untitled chat".into(),
    };
    t.chars().take(TITLE_CHARS).collect()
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

/// Every session the agent keeps for the workspace, for Clear history.
pub async fn all(p: &Program) -> Result<Vec<HistoryEntry>, String> {
    let dir = p.dir.clone();
    with_agent(p, Replay::default(), async |cx, init| {
        if init.agent_capabilities.session_capabilities.list.is_none() {
            return Ok(None);
        }
        let mut found = Vec::new();
        let mut cursor = None;
        loop {
            let r = cx
                .send_request(ListSessionsRequest::new().cwd(dir.clone()).cursor(cursor))
                .block_task()
                .await?;
            for s in r.sessions {
                if !same_dir(&s.cwd, &dir) {
                    continue;
                }
                let updated_at = s.updated_at.as_deref().and_then(parse_time).unwrap_or(0);
                found.push(HistoryEntry {
                    id: s.session_id.to_string(),
                    title: title(s.title.as_deref()),
                    updated_at,
                });
            }
            match r.next_cursor {
                Some(c) if found.len() < READ_AT_MOST => cursor = Some(c),
                _ => break,
            }
        }
        Ok(Some(found))
    })
    .await?
    .ok_or_else(|| "unsupported".into())
}

/// Joins a replay into the reopened chat's rows: your messages, the
/// replies, and one line per DH Studio tool call. Thinking and the agent's
/// own tools are left out.
pub fn transcript_of(updates: Vec<SessionUpdate>) -> Vec<HistoryItem> {
    let mut items: Vec<HistoryItem> = Vec::new();
    let mut user = String::new();
    let mut reply = String::new();
    let flush = |items: &mut Vec<HistoryItem>, user: &mut String, reply: &mut String| {
        if !user.trim().is_empty() {
            let (label, text) = unwrap_sent(user);
            items.push(HistoryItem::User {
                text,
                label: label.map(str::to_string),
                at: 0,
            });
        }
        if !reply.trim().is_empty() {
            items.push(HistoryItem::Reply {
                text: reply.trim().to_string(),
                at: 0,
            });
        }
        user.clear();
        reply.clear();
    };
    for u in updates {
        match u {
            SessionUpdate::UserMessageChunk(c) => {
                if let ContentBlock::Text(t) = c.content {
                    if !reply.is_empty() {
                        flush(&mut items, &mut user, &mut reply);
                    }
                    user.push_str(&t.text);
                }
            }
            SessionUpdate::AgentMessageChunk(c) => {
                if let ContentBlock::Text(t) = c.content {
                    if !user.is_empty() {
                        flush(&mut items, &mut user, &mut String::new());
                    }
                    reply.push_str(&t.text);
                }
            }
            SessionUpdate::ToolCall(call) => {
                flush(&mut items, &mut user, &mut reply);
                let name = super::updates::tool_name(call.name.as_deref(), Some(&call.title));
                if let Some(tool) = launch::dh_tool(&name) {
                    items.push(HistoryItem::Step {
                        tool: tool.to_string(),
                        at: 0,
                    });
                }
            }
            _ => {}
        }
    }
    flush(&mut items, &mut user, &mut reply);
    items
}

/// Session `id` replayed as the reopened chat's rows (AC-29).
pub async fn transcript(p: &Program, id: &str) -> Result<Vec<HistoryItem>, String> {
    let replay = Replay::default();
    let dir = p.dir.clone();
    let id = SessionId::new(id);
    let loaded = with_agent(p, replay.clone(), async |cx, init| {
        if !init.agent_capabilities.load_session {
            return Ok(false);
        }
        cx.send_request(LoadSessionRequest::new(id, dir))
            .block_task()
            .await?;
        Ok(true)
    })
    .await?;
    if !loaded {
        return Err("unsupported".into());
    }
    let updates = std::mem::take(&mut *replay.lock().unwrap_or_else(|e| e.into_inner()));
    Ok(transcript_of(updates))
}

/// Deletes sessions `ids` with the agent's own delete; `unsupported` when
/// it has none. Returns how many went.
pub async fn delete(p: &Program, ids: Vec<String>) -> Result<usize, String> {
    with_agent(p, Replay::default(), async |cx, init| {
        if init
            .agent_capabilities
            .session_capabilities
            .delete
            .is_none()
        {
            return Ok(None);
        }
        let mut n = 0;
        for id in ids {
            cx.send_request(DeleteSessionRequest::new(id))
                .block_task()
                .await?;
            n += 1;
        }
        Ok(Some(n))
    })
    .await?
    .ok_or_else(|| "unsupported".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn u(v: serde_json::Value) -> SessionUpdate {
        serde_json::from_value(v).unwrap()
    }

    fn chunk(kind: &str, t: &str) -> SessionUpdate {
        u(json!({ "sessionUpdate": kind, "content": { "type": "text", "text": t } }))
    }

    #[test]
    fn a_replay_becomes_messages_replies_and_dh_studio_steps() {
        let items = transcript_of(vec![
            chunk("user_message_chunk", "how many "),
            chunk("user_message_chunk", "orders?"),
            u(
                json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "title": "dhstudio_run_read_query", "kind": "other", "status": "completed" }),
            ),
            u(
                json!({ "sessionUpdate": "tool_call", "toolCallId": "b", "title": "execute", "kind": "other", "status": "failed" }),
            ),
            chunk("agent_thought_chunk", "counting"),
            chunk("agent_message_chunk", "There are "),
            chunk("agent_message_chunk", "42."),
            chunk("user_message_chunk", "thanks"),
        ]);
        assert_eq!(
            items,
            vec![
                HistoryItem::User {
                    text: "how many orders?".into(),
                    label: None,
                    at: 0
                },
                HistoryItem::Step {
                    tool: "run_read_query".into(),
                    at: 0
                },
                HistoryItem::Reply {
                    text: "There are 42.".into(),
                    at: 0
                },
                HistoryItem::User {
                    text: "thanks".into(),
                    label: None,
                    at: 0
                },
            ]
        );
    }

    /// Two sessions in the workspace, one in another project; `session/load`
    /// replays one exchange; deletes are logged.
    const FAKE: &str = r#"
import json, sys, os
ws = os.getcwd()
def send(m): sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()
for line in sys.stdin:
    m = json.loads(line); mid = m.get("id"); method = m.get("method")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1, "agentCapabilities": {
            "loadSession": True, "mcpCapabilities": {"http": True},
            "sessionCapabilities": {"list": {}, "delete": {}}}, "authMethods": []}})
    elif method == "session/list":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessions": [
            {"sessionId": "old", "cwd": ws, "title": "first", "updatedAt": "2026-11-01T10:00:00Z"},
            {"sessionId": "new", "cwd": ws, "title": "second", "updatedAt": "2026-11-18T10:00:00Z"},
            {"sessionId": "elsewhere", "cwd": "/somewhere/else", "title": "x", "updatedAt": "2026-11-19T10:00:00Z"}]}})
    elif method == "session/load":
        for u in [{"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "hi"}},
                  {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hello"}}]:
            send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": m["params"]["sessionId"], "update": u}})
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
    elif method == "session/delete":
        open("deleted.txt", "a").write(m["params"]["sessionId"] + "\n")
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
"#;

    #[tokio::test(flavor = "multi_thread")]
    async fn history_lists_the_workspace_replays_and_deletes() {
        let Some(python) = crate::ai::detect::find("python3") else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("ai-acp-hist-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agent.py"), FAKE).unwrap();
        let p = Program {
            program: python,
            args: vec!["-I".into(), "agent.py".into()],
            dir: dir.clone(),
            env: vec![],
        };
        let listed = list(&p, None).await.unwrap();
        let ids: Vec<_> = listed.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["new", "old"], "newest first, other projects left out");
        let cutoff = listed[1].updated_at;
        let after: Vec<_> = list(&p, Some(cutoff)).await.unwrap();
        assert_eq!(after.len(), 1, "older than Clear history is hidden");
        assert_eq!(
            transcript(&p, "new").await.unwrap(),
            vec![
                HistoryItem::User {
                    text: "hi".into(),
                    label: None,
                    at: 0
                },
                HistoryItem::Reply {
                    text: "hello".into(),
                    at: 0
                },
            ]
        );
        let ids = all(&p).await.unwrap().into_iter().map(|e| e.id).collect();
        assert_eq!(delete(&p, ids).await.unwrap(), 2);
        let gone = std::fs::read_to_string(dir.join("deleted.txt")).unwrap();
        assert!(gone.contains("new") && gone.contains("old") && !gone.contains("elsewhere"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Lists OpenCode's sessions for a folder through the real CLI. Run with
    /// `DH_REAL_ACP_DIR=<folder> cargo test real_opencode -- --ignored`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn real_opencode_lists_its_sessions_for_the_folder() {
        let dir = PathBuf::from(std::env::var("DH_REAL_ACP_DIR").unwrap());
        let p = Program {
            program: crate::ai::detect::find("opencode").unwrap(),
            args: vec!["acp".into()],
            dir,
            env: vec![("PATH".into(), crate::ai::detect::child_path())],
        };
        let listed = list(&p, None).await.unwrap();
        eprintln!("{listed:#?}");
        assert!(!listed.is_empty());
        let items = transcript(&p, &listed[0].id).await.unwrap();
        eprintln!("{items:#?}");
        assert!(items.iter().any(|i| matches!(i, HistoryItem::User { .. })));
    }

    #[test]
    fn titles_are_cut_and_never_empty() {
        assert_eq!(title(Some(&"x".repeat(80))).chars().count(), 60);
        assert_eq!(title(None), "Untitled chat");
        assert_eq!(title(Some("  ")), "Untitled chat");
    }
}
