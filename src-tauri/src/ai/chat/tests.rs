use super::*;
mod waits;
use crate::ai::session::WriteDecision;
use crate::ai::settings::{AgentKind, AiAccess, ProviderKind};
use serde_json::json;
use std::time::Instant;

fn session() -> (Arc<ChatSession>, Arc<Mutex<Vec<Value>>>) {
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = events.clone();
    let channel = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(s) = body {
            sink.lock().unwrap().push(serde_json::from_str(&s).unwrap());
        }
        Ok(())
    });
    let provider = ProviderConfig {
        id: "p".into(),
        kind: ProviderKind::Agent,
        label: "Claude Code".into(),
        agent: Some(AgentKind::Claude),
        command: None,
        args: vec![],
        api: None,
        base_url: None,
        model: None,
    };
    let dir = std::env::temp_dir().join(format!("ai-chat-{}", uuid::Uuid::new_v4()));
    let s = ChatSession::new(provider, dir, channel, Arc::new(Vec::new));
    (Arc::new(s), events)
}

const LIMITS: TaskLimits = TaskLimits {
    max_tool_calls: 25,
    read_timeout_secs: 30,
};

fn types(events: &Arc<Mutex<Vec<Value>>>) -> Vec<String> {
    events
        .lock()
        .unwrap()
        .iter()
        .map(|e| e["type"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_reply_streams_as_one_message_and_the_turn_ends() {
    let (s, events) = session();
    s.busy.store(true, Ordering::SeqCst);
    s.handle(ChatEvent::ReplyStart);
    for t in ["Hel", "lo", " there"] {
        s.handle(ChatEvent::ReplyDelta(t.into()));
    }
    s.handle(ChatEvent::ReplyEnd);
    s.handle(ChatEvent::TurnEnd {
        usage: None,
        error: None,
    });
    let ev = events.lock().unwrap().clone();
    let id = ev[0]["id"].as_str().unwrap();
    let text: String = ev
        .iter()
        .filter(|e| e["type"] == "text_delta")
        .inspect(|e| assert_eq!(e["id"], id))
        .map(|e| e["text"].as_str().unwrap())
        .collect();
    assert_eq!(text, "Hello there");
    assert_eq!(ev.first().unwrap()["type"], "message_start");
    assert_eq!(
        types(&events).iter().rev().take(2).collect::<Vec<_>>(),
        ["turn_end", "message_end"]
    );
    assert!(
        !s.accepts_tool_calls(),
        "a finished turn takes no tool calls"
    );
}

#[test]
fn a_denied_foreign_tool_is_blocked_and_one_that_ran_trips_the_wire() {
    let (s, events) = session();
    s.busy.store(true, Ordering::SeqCst);
    s.handle(ChatEvent::ToolUse {
        id: "t0".into(),
        name: "mcp__dhstudio__open_object".into(),
        ours: true,
    });
    s.handle(ChatEvent::ToolResult {
        id: "t0".into(),
        is_error: false,
    });
    s.handle(ChatEvent::ToolUse {
        id: "t1".into(),
        name: "Bash".into(),
        ours: false,
    });
    s.handle(ChatEvent::ToolResult {
        id: "t1".into(),
        is_error: true,
    });
    assert_eq!(
        types(&events),
        ["blocked"],
        "our own tool shows nothing here"
    );
    s.handle(ChatEvent::ToolUse {
        id: "t2".into(),
        name: "Edit".into(),
        ours: false,
    });
    s.handle(ChatEvent::ToolResult {
        id: "t2".into(),
        is_error: false,
    });
    let ev = events.lock().unwrap().clone();
    assert_eq!(ev[1], json!({ "type": "tripwire", "tool": "Edit" }));
    assert!(ev[2]["text"]
        .as_str()
        .unwrap()
        .contains("so DH Studio stopped it"));
    assert!(!s.accepts_tool_calls());
}

#[test]
fn stop_shows_stopped_instead_of_the_agents_error_and_garbage_shows_once() {
    let (s, events) = session();
    s.busy.store(true, Ordering::SeqCst);
    s.handle(ChatEvent::Unparsed { kind: "x".into() });
    s.handle(ChatEvent::Unparsed { kind: "y".into() });
    s.stop();
    s.handle(ChatEvent::TurnEnd {
        usage: None,
        error: Some("error_during_execution".into()),
    });
    let notices: Vec<Value> = events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "notice")
        .cloned()
        .collect();
    assert_eq!(notices.len(), 2);
    assert_eq!(notices[1]["text"], "Stopped.");
}

#[tokio::test]
async fn an_app_action_waits_for_the_webview_and_stop_cancels_it() {
    let (s, events) = session();
    let answer = {
        let s = s.clone();
        tokio::spawn(async move {
            s.app_action("open_object", json!({ "name": "orders" }))
                .await
        })
    };
    let request_id = loop {
        if let Some(e) = events
            .lock()
            .unwrap()
            .iter()
            .find(|e| e["type"] == "app_action")
        {
            break e["request_id"].as_str().unwrap().to_string();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    s.answer_action(&request_id, Ok(json!({ "tab": "table:orders" })))
        .unwrap();
    assert_eq!(answer.await.unwrap().unwrap()["tab"], "table:orders");
    assert_eq!(
        s.answer_action(&request_id, Ok(Value::Null)).unwrap_err(),
        "not_found",
        "late answers are refused"
    );

    let pending = {
        let s = s.clone();
        tokio::spawn(async move { s.app_action("open_object", json!({})).await })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    s.stop();
    assert!(pending.await.unwrap().unwrap_err().contains("stopped"));
}

fn say(text: &str) -> message::Outgoing {
    message::Outgoing {
        text: text.into(),
        ..Default::default()
    }
}

#[test]
fn sending_needs_a_running_agent() {
    let (s, _) = session();
    assert_eq!(
        s.submit(say("hi"), Picture::default(), LIMITS).unwrap_err(),
        "not_ready"
    );
    s.end();
    assert_eq!(
        s.submit(say("hi"), Picture::default(), LIMITS).unwrap_err(),
        "session_ended"
    );
}

/// A driver that only records what it was handed.
#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);

impl AgentDriver for Recorder {
    fn send(&self, text: &str) -> Result<(), String> {
        self.0.lock().unwrap().push(text.to_string());
        Ok(())
    }
    fn interrupt(&self) {}
    fn set_model(&self, model: &str) -> Result<(), String> {
        self.0.lock().unwrap().push(format!("model {model}"));
        Ok(())
    }
    fn shutdown(&self) {}
}

fn with_recorder() -> (Arc<ChatSession>, Arc<Mutex<Vec<Value>>>, Arc<Recorder>) {
    let (s, events) = session();
    let r = Arc::new(Recorder::default());
    *s.driver.lock().unwrap() = Some(r.clone());
    (s, events, r)
}

async fn sent_count(r: &Recorder, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while r.0.lock().unwrap().len() < n && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(r.0.lock().unwrap().len(), n, "{:?}", r.0.lock().unwrap());
}

fn last_queue(events: &Arc<Mutex<Vec<Value>>>) -> Value {
    events
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|e| e["type"] == "queue")
        .cloned()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_sent_while_working_queue_and_go_in_order() {
    let (s, events, r) = with_recorder();
    let (_, queued) = s.submit(say("one"), Picture::default(), LIMITS).unwrap();
    assert!(!queued);
    sent_count(&r, 1).await;
    let (two, queued) = s.submit(say("two"), Picture::default(), LIMITS).unwrap();
    assert!(queued);
    s.submit(say("three"), Picture::default(), LIMITS).unwrap();
    assert_eq!(last_queue(&events)["items"].as_array().unwrap().len(), 2);
    s.queue_update(&two, Some("two, edited".into()), false, false)
        .unwrap();
    s.handle(ChatEvent::TurnEnd {
        usage: None,
        error: None,
    });
    sent_count(&r, 2).await;
    assert!(r.0.lock().unwrap()[1].ends_with("two, edited"));
    s.handle(ChatEvent::TurnEnd {
        usage: None,
        error: None,
    });
    sent_count(&r, 3).await;
    assert!(r.0.lock().unwrap()[2].ends_with("three"));
    let users: Vec<String> = events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "user_message")
        .map(|e| e["text"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(users, ["one", "two, edited", "three"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_pauses_the_queue_until_send_now() {
    let (s, events, r) = with_recorder();
    s.submit(say("one"), Picture::default(), LIMITS).unwrap();
    sent_count(&r, 1).await;
    let (two, _) = s.submit(say("two"), Picture::default(), LIMITS).unwrap();
    let (three, _) = s.submit(say("three"), Picture::default(), LIMITS).unwrap();
    s.stop();
    assert_eq!(last_queue(&events)["paused"], true);
    s.handle(ChatEvent::TurnEnd {
        usage: None,
        error: None,
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(r.0.lock().unwrap().len(), 1, "a paused queue waits");
    s.queue_update(&three, None, true, false).unwrap();
    s.queue_update(&two, None, false, true).unwrap();
    sent_count(&r, 2).await;
    assert!(r.0.lock().unwrap()[1].ends_with("two"));
    assert!(last_queue(&events)["items"].as_array().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn retry_sends_the_message_again_and_a_model_must_be_reported() {
    let (s, _, r) = with_recorder();
    let (one, _) = s.submit(say("one"), Picture::default(), LIMITS).unwrap();
    sent_count(&r, 1).await;
    s.handle(ChatEvent::TurnEnd {
        usage: None,
        error: None,
    });
    s.retry(&one).unwrap();
    sent_count(&r, 2).await;
    assert_eq!(s.set_model("opus").unwrap_err(), "unsupported");
    s.handle(ChatEvent::Ready {
        models: vec![ModelView {
            id: "opus".into(),
            label: "Opus".into(),
        }],
        current_model: None,
        supports: Default::default(),
    });
    s.set_model("opus").unwrap();
    assert_eq!(r.0.lock().unwrap()[2], "model opus");
}

#[test]
fn thinking_shows_as_one_row_with_its_time() {
    let (s, events) = session();
    s.handle(ChatEvent::ThinkingStart);
    s.handle(ChatEvent::ThinkingDelta("hmm".into()));
    s.handle(ChatEvent::ThinkingEnd);
    let ev = events.lock().unwrap().clone();
    assert_eq!(ev.len(), 2);
    assert_eq!(ev[0]["id"], ev[1]["id"]);
    assert_eq!(
        (ev[0]["done"].clone(), ev[1]["done"].clone()),
        (json!(false), json!(true))
    );
    assert_eq!(ev[1]["text"], "hmm");
    assert!(ev[1]["duration_ms"].is_u64());
}

/// A SQLite database named `name`, as the connection the assistant sees.
/// A writable one gets an `orders` table holding two rows; a read only one
/// is empty, since its live connection refuses every write.
async fn sqlite(name: &str, read_only: bool) -> (String, app_state::Visible) {
    use crate::api::{ConnGuard, DbKind};
    let guard = ConnGuard {
        read_only,
        ..Default::default()
    };
    let info = crate::db::open_database(&DbKind::Sqlite, name, None, guard)
        .await
        .unwrap();
    if !read_only {
        for sql in [
            "create table orders (id integer primary key)",
            "insert into orders values (1), (2)",
        ] {
            crate::db::execute_params(&info.id, None, sql, &[])
                .await
                .unwrap();
        }
    }
    let v = app_state::Visible {
        label: name.into(),
        name: name.into(),
        conn_id: Some(info.id.clone()),
        saved_name: None,
        kind: Some(DbKind::Sqlite),
        engine: "SQLite".into(),
        env_label: None,
        access: crate::ai::settings::AiAccess::SchemaResults,
        read_only,
        database: None,
        tabs: vec![],
        active_tab: None,
    };
    (info.id, v)
}

/// `shop` as the active connection of a picture.
async fn shop() -> (String, Picture) {
    let (id, v) = sqlite("shop", false).await;
    (
        id,
        Picture {
            conns: vec![v],
            active: Some(0),
        },
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn open_object_refuses_a_name_that_is_not_there_and_opens_one_that_is() {
    let (s, events) = session();
    let (conn_id, picture) = shop().await;
    *lock(&s.picture) = picture;
    let err = app::open_object(&s, &json!({ "name": "ordrs" }))
        .await
        .unwrap_err();
    assert!(err.starts_with("No object named ordrs on shop"), "{err}");
    assert!(
        events.lock().unwrap().is_empty(),
        "nothing reached the webview"
    );
    assert_eq!(
        app::open_object(&s, &json!({ "connection": "elsewhere", "name": "orders" }))
            .await
            .unwrap_err(),
        "No connection named elsewhere"
    );

    let opened = {
        let s = s.clone();
        tokio::spawn(async move {
            app::open_object(&s, &json!({ "name": "orders", "view": "structure" })).await
        })
    };
    let action = loop {
        if let Some(e) = events
            .lock()
            .unwrap()
            .iter()
            .find(|e| e["type"] == "app_action")
            .cloned()
        {
            break e;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert_eq!(action["args"]["conn_id"], conn_id.as_str());
    assert_eq!(action["args"]["view"], "structure");
    s.answer_action(
        action["request_id"].as_str().unwrap(),
        Ok(json!({ "tab": "structure:orders" })),
    )
    .unwrap();
    assert!(opened.await.unwrap().unwrap().contains("structure:orders"));
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e["type"] == "app_step" && e["label"] == "Opened orders"));
}

/// The file a test's saved SQLite entry `name` points at.
fn file_of(name: &str) -> String {
    format!("/dh-chat-test/{name}.db")
}

/// A saved SQLite connection `name` at access `level`, on `file_of(name)`.
fn saved(name: &str, level: AiAccess) -> LocalConnMeta {
    let mut m: LocalConnMeta = serde_json::from_value(json!({
        "name": name, "kind": "sqlite", "host": "", "port": 0, "user": "", "database": name,
        "source_path": file_of(name)
    }))
    .unwrap();
    m.ai_access = Some(level);
    m
}

/// Gives a live SQLite connection the file target of saved entry `name`,
/// so Rust matches it to that entry (spec 0030 AC-10).
fn point_at(conn_id: &str, name: &str) {
    crate::db::set_database_path(conn_id, &file_of(name)).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn each_call_uses_the_named_connections_own_access_and_read_only_flag() {
    let (s, events) = session();
    let s = {
        let mut inner = Arc::try_unwrap(s).ok().unwrap();
        inner.saved = Arc::new(|| {
            vec![
                saved("audit", AiAccess::Schema),
                saved("gone", AiAccess::Off),
            ]
        });
        Arc::new(inner)
    };
    let (_, shop) = sqlite("shop", false).await;
    let (audit_id, audit) = sqlite("audit", false).await;
    point_at(&audit_id, "audit");
    let (_, ledger) = sqlite("ledger", true).await;
    let (gone_id, gone) = sqlite("gone", false).await;
    point_at(&gone_id, "gone");
    s.set_picture(Picture {
        conns: vec![shop, audit, ledger, gone],
        active: Some(0),
    });
    s.busy.store(true, Ordering::SeqCst);

    let read = json!({ "statement": "select id from orders" });
    let r = db::call(&s, "run_read_query", &read).await.unwrap();
    assert!(!r.is_error, "{}", r.content);
    let v: Value = serde_json::from_str(&r.content).unwrap();
    assert_eq!(v["total_rows"], 2);
    let started = events
        .lock()
        .unwrap()
        .iter()
        .find(|e| e["type"] == "step_started")
        .cloned()
        .unwrap();
    assert!(
        started["conn_id"].is_string(),
        "the step names its connection"
    );

    let on_audit = json!({ "connection": "audit", "statement": "select id from orders" });
    let err = db::call(&s, "run_read_query", &on_audit)
        .await
        .err()
        .unwrap();
    assert!(
        err.starts_with("This connection allows schema only"),
        "{err}"
    );
    let listed = db::call(
        &s,
        "describe_object",
        &json!({ "connection": "audit", "name": "orders" }),
    )
    .await
    .unwrap();
    assert!(
        listed.content.contains("orders"),
        "schema tools still work at schema only: {}",
        listed.content
    );
    let write = json!({ "connection": "ledger", "statement": "delete from orders", "reason": "x" });
    assert_eq!(
        db::call(&s, "propose_write", &write).await.err().unwrap(),
        "ledger is read only, so it takes no writes."
    );
    let hidden = json!({ "connection": "gone" });
    assert_eq!(
        db::call(&s, "list_objects", &hidden).await.err().unwrap(),
        "No connection named gone"
    );
}

/// spec 0030 AC-12, the original miss: a saved SQLite file opened with no
/// recorded name and an app state that names nothing still gets the saved
/// entry's level, because Rust matches the file it recorded at connect.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_file_keeps_its_level_when_the_webview_names_nothing() {
    use crate::api::ConnGuard;
    let dir = std::env::temp_dir().join(format!("dh-ac12-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("vault.db");
    let path = path.to_str().unwrap().to_string();
    let entry = |level: AiAccess| {
        let mut m = saved("vault", level);
        m.source_path = Some(path.clone());
        m
    };
    let with_saved = |level: AiAccess| {
        let (s, _) = session();
        let mut inner = Arc::try_unwrap(s).ok().unwrap();
        let m = entry(level);
        inner.saved = Arc::new(move || vec![m.clone()]);
        let s = Arc::new(inner);
        s.busy.store(true, Ordering::SeqCst);
        s
    };
    let info = crate::db::open_database_path(&path, ConnGuard::default())
        .await
        .unwrap();
    crate::db::execute_params(
        &info.id,
        None,
        "create table orders (id integer primary key)",
        &[],
    )
    .await
    .unwrap();
    let input: app_state::AppStateIn = serde_json::from_value(json!({
        "active_conn_id": info.id,
        "open": [{ "conn_id": info.id, "saved_name": "not-vault" }]
    }))
    .unwrap();

    // Off: gone from the app state, closed listing included, and unnamable.
    let s = with_saved(AiAccess::Off);
    let picture = app_state::build(&input, &s.saved(), crate::ai::link::live_conn);
    assert!(picture.conns.is_empty(), "{picture:?}");
    s.set_picture(picture);
    assert_eq!(
        db::call(&s, "list_objects", &json!({ "connection": "vault" }))
            .await
            .err()
            .unwrap(),
        "No connection named vault"
    );

    // Schema only: listed once, as open, and reads refuse.
    let s = with_saved(AiAccess::Schema);
    let picture = app_state::build(&input, &s.saved(), crate::ai::link::live_conn);
    assert_eq!(picture.conns.len(), 1, "listed once (AC-7)");
    assert!(picture.conns[0].is_open());
    assert_eq!(picture.conns[0].saved_name.as_deref(), Some("vault"));
    assert_eq!(picture.conns[0].access, AiAccess::Schema);
    s.set_picture(picture);
    let err = db::call(
        &s,
        "run_read_query",
        &json!({ "statement": "select id from orders" }),
    )
    .await
    .err()
    .unwrap();
    assert!(
        err.starts_with("This connection allows schema only"),
        "{err}"
    );

    // A level tightened while open applies on the very next call (AC-6).
    let s = with_saved(AiAccess::SchemaResults);
    s.set_picture(app_state::build(
        &input,
        &s.saved(),
        crate::ai::link::live_conn,
    ));
    assert!(db::call(
        &s,
        "run_read_query",
        &json!({ "statement": "select id from orders" })
    )
    .await
    .is_ok());
    let mut inner = Arc::try_unwrap(s).ok().unwrap();
    let off = entry(AiAccess::Off);
    inner.saved = Arc::new(move || vec![off.clone()]);
    let s = Arc::new(inner);
    s.busy.store(true, Ordering::SeqCst);
    assert_eq!(
        db::call(
            &s,
            "run_read_query",
            &json!({ "statement": "select id from orders" })
        )
        .await
        .err()
        .unwrap(),
        "No connection named vault"
    );

    crate::db::close_connection(&info.id).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_waits_for_your_answer_and_stop_cancels_the_card() {
    let (s, events) = session();
    let (_, picture) = shop().await;
    s.set_picture(picture);
    s.busy.store(true, Ordering::SeqCst);
    let call = |s: Arc<ChatSession>| {
        tokio::spawn(async move {
            let input =
                json!({ "statement": "delete from orders where id = 1", "reason": "clean up" });
            db::call(&s, "propose_write", &input).await.unwrap()
        })
    };
    let card = |events: &Arc<Mutex<Vec<Value>>>, n: usize| loop {
        let ev = events.lock().unwrap().clone();
        let cards: Vec<Value> = ev
            .into_iter()
            .filter(|e| e["type"] == "write_proposed")
            .collect();
        if cards.len() > n {
            return cards[n].clone();
        }
        std::thread::sleep(Duration::from_millis(5));
    };

    let ran = call(s.clone());
    let c = card(&events, 0);
    assert!(c["conn_id"].is_string());
    let id = c["call_id"].as_str().unwrap();
    s.resolve_write(
        id,
        WriteDecision::Run("delete from orders where id = 1".into()),
    )
    .unwrap();
    let r = ran.await.unwrap();
    assert!(r.content.contains("\"rows_affected\":1"), "{}", r.content);

    let stopped = call(s.clone());
    let id = card(&events, 1)["call_id"].as_str().unwrap().to_string();
    s.stop();
    assert!(stopped.await.unwrap().is_error);
    assert_eq!(
        s.resolve_write(&id, WriteDecision::Reject).unwrap_err(),
        "no_pending_write"
    );
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e["type"] == "write_resolved" && e["status"] == "stopped"));
}

#[test]
fn a_tab_resolves_on_the_named_connection_then_the_active_one_then_anywhere_unique() {
    let tab = |id: &str, kind: &str| app_state::TabIn {
        id: id.into(),
        kind: kind.into(),
        title: id.into(),
        object: None,
        agent: false,
    };
    let conn = |name: &str, tabs: Vec<app_state::TabIn>, active: Option<&str>| app_state::Visible {
        label: name.into(),
        name: name.into(),
        conn_id: Some(name.into()),
        saved_name: None,
        kind: None,
        engine: "SQLite".into(),
        env_label: None,
        access: AiAccess::SchemaResults,
        read_only: false,
        database: None,
        tabs,
        active_tab: active.map(str::to_string),
    };
    let p = Picture {
        conns: vec![
            conn(
                "a",
                vec![tab("sql:1", "sql"), tab("table:t", "table")],
                Some("table:t"),
            ),
            conn(
                "b",
                vec![tab("sql:2", "sql"), tab("table:t", "table")],
                Some("sql:2"),
            ),
        ],
        active: Some(0),
    };
    assert_eq!(
        app::find_tab(&p, None, None).unwrap().1.id,
        "table:t",
        "no tab: the active connection's active tab"
    );
    assert_eq!(app::find_tab(&p, Some("b"), None).unwrap().1.id, "sql:2");
    assert_eq!(
        app::find_tab(&p, None, Some("sql:2")).unwrap().0.name,
        "b",
        "found elsewhere when unique"
    );
    assert_eq!(
        app::find_tab(&p, None, Some("table:t")).unwrap().0.name,
        "a",
        "the active connection wins"
    );
    assert_eq!(
        app::find_tab(&p, Some("b"), Some("table:t"))
            .unwrap()
            .0
            .name,
        "b"
    );
    assert!(app::find_tab(&p, None, Some("sql:9")).is_err());
    assert_eq!(
        app::find_tab(&p, Some("zz"), None).unwrap_err(),
        "No connection named zz"
    );
}

/// The whole thread against the real Claude Code on this machine: run with
/// `cargo test --lib real_claude -- --ignored`. Never in CI.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn real_claude_opens_a_table_through_the_app_action() {
    let (s, events) = session();
    start(s.clone(), Some("haiku".into()), None).await.unwrap();
    let wait = |what: &str, pred: &dyn Fn(&Value) -> bool, secs: u64| {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(e) = events.lock().unwrap().iter().find(|e| pred(e)) {
                return e.clone();
            }
            assert!(
                Instant::now() < deadline,
                "no {what} in {:#?}",
                events.lock().unwrap()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait("ready", &|e| e["type"] == "ready", 30);
    let (conn_id, picture) = shop().await;
    s.submit(say("Open the orders table for me with your open_object tool, then reply with one short sentence."), picture, LIMITS)
        .unwrap();
    let action = wait("app_action", &|e| e["type"] == "app_action", 120);
    assert_eq!(action["action"], "open_object");
    assert_eq!(action["args"]["name"], "orders");
    assert_eq!(action["args"]["conn_id"], conn_id.as_str());
    s.answer_action(
        action["request_id"].as_str().unwrap(),
        Ok(json!({ "tab": "table:orders" })),
    )
    .unwrap();
    wait("turn_end", &|e| e["type"] == "turn_end", 120);
    let ev = events.lock().unwrap().clone();
    assert!(ev
        .iter()
        .any(|e| e["type"] == "app_step" && e["label"] == "Opened orders"));
    assert!(ev
        .iter()
        .any(|e| e["type"] == "text_delta" && e["id"].is_string()));
    assert!(!ev
        .iter()
        .any(|e| e["type"] == "tripwire" || e["type"] == "blocked"));
    s.end();
}
