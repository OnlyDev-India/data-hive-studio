//! The Codex driver against a fake app server: a shell script that
//! answers the handshake, the sign in check, the model list and the
//! thread, then plays one turn per `turn/start`.

use super::*;
use std::time::Instant;

/// The fake: records its arguments, answers by request id, and on a turn
/// whose text says `shell` runs its own shell tool (the tripwire case).
const FAKE: &str = r#"#!/bin/sh
echo "$@" > args.txt
id() { echo "$1" | sed -n 's/.*"id":\([0-9]*\).*/\1/p'; }
while read -r line; do
  n=$(id "$line")
  case "$line" in
    *'"method":"initialize"'*) echo "{\"id\":$n,\"result\":{}}" ;;
    *'"method":"account/read"'*) echo "{\"id\":$n,\"result\":{\"account\":{\"type\":\"apiKey\"},\"requiresOpenaiAuth\":true}}" ;;
    *'"method":"model/list"'*) echo "{\"id\":$n,\"result\":{\"data\":[{\"id\":\"m1\",\"model\":\"gpt-5\",\"displayName\":\"GPT-5\",\"hidden\":false},{\"id\":\"m2\",\"model\":\"old\",\"displayName\":\"Old\",\"hidden\":true}],\"nextCursor\":null}}" ;;
    *'"method":"thread/start"'*) echo "{\"id\":$n,\"result\":{\"thread\":{\"id\":\"th-1\"},\"model\":\"gpt-5\"}}" ;;
    *'"method":"turn/start"'*shell*)
      echo "{\"id\":$n,\"result\":{\"turn\":{\"id\":\"u2\",\"status\":\"inProgress\"}}}"
      echo '{"method":"item/started","params":{"item":{"type":"commandExecution","id":"c1","command":"ls","status":"inProgress"}}}'
      echo '{"method":"item/completed","params":{"item":{"type":"commandExecution","id":"c1","command":"ls","status":"completed"}}}'
      echo '{"method":"turn/completed","params":{"turn":{"id":"u2","status":"completed","error":null}}}' ;;
    *'"method":"turn/start"'*)
      echo "{\"id\":$n,\"result\":{\"turn\":{\"id\":\"u1\",\"status\":\"inProgress\"}}}"
      echo '{"method":"turn/started","params":{"turn":{"id":"u1"}}}'
      echo '{"id":"r9","method":"item/fileChange/requestApproval","params":{}}'
      echo '{"method":"item/agentMessage/delta","params":{"itemId":"a1","delta":"hi"}}'
      echo '{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"a1","text":"hi"}}}'
      echo '{"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"last":{"totalTokens":42},"modelContextWindow":1000}}}'
      echo '{"method":"turn/completed","params":{"turn":{"id":"u1","status":"completed","error":null}}}' ;;
    *'"id":"r9"'*) echo "$line" > answer.txt ;;
  esac
done
"#;

fn wait_for(got: &Arc<Mutex<Vec<ChatEvent>>>, pred: &dyn Fn(&ChatEvent) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !got.lock().unwrap().iter().any(pred) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        got.lock().unwrap().iter().any(pred),
        "{:#?}",
        got.lock().unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_driver_opens_a_thread_plays_turns_and_reports_foreign_tools() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("ai-codex-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("fake-codex");
    std::fs::write(&program, FAKE).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let got: Arc<Mutex<Vec<ChatEvent>>> = Arc::default();
    let sink: Sink = {
        let got = got.clone();
        Arc::new(move |e| got.lock().unwrap().push(e))
    };
    let driver = CodexDriver::start(
        Start {
            program,
            dir: dir.clone(),
            env: vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("CODEX_HOME".into(), dir.join("home").display().to_string()),
            ],
            mcp_url: "http://127.0.0.1:1/mcp".into(),
            model: None,
            resume: None,
        },
        sink,
    )
    .unwrap();
    wait_for(&got, &|e| {
        matches!(e, ChatEvent::Ready { models, current_model, supports }
            if models.len() == 1 && models[0].id == "gpt-5"
                && current_model.as_deref() == Some("gpt-5") && supports.history)
    });
    assert!(got
        .lock()
        .unwrap()
        .contains(&ChatEvent::SessionId("th-1".into())));

    driver.send("hello").unwrap();
    wait_for(&got, &|e| matches!(e, ChatEvent::TurnEnd { .. }));
    {
        let events = got.lock().unwrap().clone();
        assert!(events.contains(&ChatEvent::ReplyDelta("hi".into())));
        assert!(events.contains(&ChatEvent::Denied {
            name: "apply_patch".into()
        }));
        assert!(events.contains(&ChatEvent::TurnEnd {
            usage: Some(crate::ai::events::ChatUsage {
                used: 42,
                window: Some(1000),
                cost: None
            }),
            error: None,
        }));
    }
    let answer = std::fs::read_to_string(dir.join("answer.txt")).unwrap();
    assert!(answer.contains(r#""decision":"decline""#), "{answer}");

    got.lock().unwrap().clear();
    driver.send("run shell please").unwrap();
    wait_for(&got, &|e| matches!(e, ChatEvent::TurnEnd { .. }));
    let events = got.lock().unwrap().clone();
    assert!(events.contains(&ChatEvent::ToolUse {
        id: "c1".into(),
        name: "shell".into(),
        ours: false
    }));
    assert!(events.contains(&ChatEvent::ToolResult {
        id: "c1".into(),
        is_error: false
    }));

    let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
    assert!(args.contains("-c features.shell_tool=false") && args.ends_with("app-server\n"));
    assert!(!args.contains("Bearer"));
    driver.shutdown();
    assert!(driver.send("again").is_err());
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !got.lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, ChatEvent::Exited { .. })),
        "a requested end is not an exit"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
