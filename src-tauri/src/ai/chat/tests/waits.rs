//! What the chat waits on: the webview's answer to an app action (10 s),
//! your answer to a card (5 minutes) and the Undo of a setting (spec 0029
//! AC-16, AC-17, AC-35). The clock is paused, so the long waits run at once.

use super::*;

/// The first event of `kind`, once it shows.
async fn first(events: &Arc<Mutex<Vec<Value>>>, kind: &str) -> Value {
    loop {
        if let Some(e) = events.lock().unwrap().iter().find(|e| e["type"] == kind) {
            return e.clone();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn count(events: &Arc<Mutex<Vec<Value>>>, kind: &str) -> usize {
    events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == kind)
        .count()
}

#[tokio::test(start_paused = true)]
async fn an_app_action_with_no_answer_gives_up_after_ten_seconds() {
    let (s, events) = session();
    let pending = {
        let s = s.clone();
        tokio::spawn(async move { s.app_action("focus_tab", json!({ "tab": "t1" })).await })
    };
    let request_id = first(&events, "app_action").await["request_id"]
        .as_str()
        .unwrap()
        .to_string();
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert!(s.awaits_action(&request_id), "still waiting at 9 s");
    let answer = pending.await.unwrap();
    assert_eq!(answer.unwrap_err(), "DH Studio did not answer in time.");
    assert!(!s.awaits_action(&request_id));
    assert_eq!(
        s.answer_action(&request_id, Ok(Value::Null)).unwrap_err(),
        "not_found",
        "an answer after the timeout is refused"
    );
}

#[tokio::test(start_paused = true)]
async fn a_card_with_no_answer_for_five_minutes_reads_as_cancel() {
    let (s, events) = session();
    let pending = {
        let s = s.clone();
        tokio::spawn(async move { s.ask_card("connect", json!({ "name": "prod" })).await })
    };
    let card = first(&events, "card").await;
    assert_eq!(card["kind"], "connect");
    tokio::time::sleep(Duration::from_secs(4 * 60 + 59)).await;
    assert_eq!(
        count(&events, "card_cleared"),
        0,
        "still open before 5 minutes"
    );
    assert_eq!(pending.await.unwrap(), "cancel");
    let cleared = first(&events, "card_cleared").await;
    assert_eq!(cleared["request_id"], card["request_id"]);
}

#[tokio::test]
async fn a_card_takes_one_answer() {
    let (s, events) = session();
    let pending = {
        let s = s.clone();
        tokio::spawn(async move { s.ask_card("connect", json!({})).await })
    };
    let request_id = first(&events, "card").await["request_id"]
        .as_str()
        .unwrap()
        .to_string();
    s.answer_card(&request_id, "connect").unwrap();
    assert_eq!(pending.await.unwrap(), "connect");
    assert_eq!(count(&events, "card_cleared"), 1);
    assert_eq!(
        s.answer_card(&request_id, "cancel").unwrap_err(),
        "not_found"
    );
}

#[tokio::test]
async fn undo_puts_the_old_value_back_once_and_survives_a_failed_try() {
    let (s, events) = session();
    s.keep_undo("step-1", "theme", json!("light"));

    // The webview fails the first try: Undo stays available.
    let first_try = {
        let s = s.clone();
        tokio::spawn(async move { s.undo_setting("step-1").await })
    };
    let action = first(&events, "app_action").await;
    assert_eq!(action["action"], "set_setting");
    assert_eq!(action["args"], json!({ "key": "theme", "value": "light" }));
    s.answer_action(action["request_id"].as_str().unwrap(), Err("busy".into()))
        .unwrap();
    assert_eq!(first_try.await.unwrap().unwrap_err(), "busy");

    events.lock().unwrap().clear();
    let second_try = {
        let s = s.clone();
        tokio::spawn(async move { s.undo_setting("step-1").await })
    };
    let action = first(&events, "app_action").await;
    s.answer_action(action["request_id"].as_str().unwrap(), Ok(Value::Null))
        .unwrap();
    assert_eq!(second_try.await.unwrap().unwrap(), json!("light"));
    assert_eq!(s.undo_setting("step-1").await.unwrap_err(), "not_found");
}

#[tokio::test]
async fn an_exit_cancels_what_waits_and_offers_resume_only_with_a_session_id() {
    let (s, events) = session();
    s.busy.store(true, Ordering::SeqCst);
    let card = {
        let s = s.clone();
        tokio::spawn(async move { s.ask_card("connect", json!({})).await })
    };
    let action = {
        let s = s.clone();
        tokio::spawn(async move { s.app_action("open_object", json!({})).await })
    };
    first(&events, "card").await;
    first(&events, "app_action").await;
    s.handle(ChatEvent::Exited {
        code: Some(2),
        tail: "last words".into(),
    });
    assert_eq!(card.await.unwrap(), "cancel");
    assert_eq!(action.await.unwrap().unwrap_err(), "The agent exited.");
    let exited = first(&events, "exited").await;
    assert_eq!(
        exited,
        json!({ "type": "exited", "code": 2, "tail": "last words", "can_resume": false })
    );

    let (s, events) = session();
    s.handle(ChatEvent::SessionId("abc".into()));
    s.handle(ChatEvent::Exited {
        code: None,
        tail: String::new(),
    });
    assert_eq!(first(&events, "exited").await["can_resume"], true);
}
