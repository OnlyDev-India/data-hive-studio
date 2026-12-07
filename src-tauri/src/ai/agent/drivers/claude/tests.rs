use super::*;
use std::time::Instant;

/// A fake Claude Code in the stream JSON shapes of 2.1.308. It records its
/// arguments, answers `initialize`, and plays one turn per user message:
/// `tripwire` reports its own `Bash` as run, `garbage` writes a line that
/// is not JSON, `signin` fails the turn as signed out, `crash` writes to
/// stderr and exits 3, `tree` starts a child that outlives the turn, and
/// anything else streams `hi`. With `FAKE_MODE=signed_out` it exits at
/// once, as a signed out CLI does.
const FAKE: &str = r#"#!/bin/sh
echo "$@" > args.txt
if [ "$FAKE_MODE" = signed_out ]; then
  echo "Not logged in · Please run /login" >&2
  exit 1
fi
reply() {
  echo '{"type":"stream_event","event":{"type":"message_start","message":{"id":"m1"}}}'
  echo '{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}'
  echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}}'
  echo '{"type":"stream_event","event":{"type":"content_block_stop","index":0}}'
}
done_ok='{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":1,"output_tokens":1}}'
while read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*)
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"dh-init","response":{"models":[{"value":"sonnet","displayName":"Sonnet"}]}}}' ;;
    *'"content":"tripwire"'*)
      echo '{"type":"stream_event","event":{"type":"message_start","message":{"id":"m2"}}}'
      echo '{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t9","name":"Bash"}}}'
      echo '{"type":"stream_event","event":{"type":"content_block_stop","index":0}}'
      echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t9","is_error":false}]}}'
      echo "$done_ok" ;;
    *'"content":"garbage"'*)
      echo 'this is not json'
      reply
      echo "$done_ok" ;;
    *'"content":"signin"'*)
      echo '{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key · Please run /login"}' ;;
    *'"content":"crash"'*)
      echo "boom: lost the tool server" >&2
      exit 3 ;;
    *'"content":"tree"'*)
      sleep 60 </dev/null >/dev/null 2>&1 &
      echo $! > child.pid
      reply
      echo "$done_ok" ;;
    *'"type":"user"'*)
      echo '{"type":"system","subtype":"init","session_id":"s-1","tools":[]}'
      reply
      echo "$done_ok" ;;
  esac
done
"#;

struct Fake {
    dir: PathBuf,
    got: Arc<Mutex<Vec<ChatEvent>>>,
    driver: ClaudeDriver,
}

impl Fake {
    fn start(mode: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ai-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("fake-claude");
        std::fs::write(&program, FAKE).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let got: Arc<Mutex<Vec<ChatEvent>>> = Arc::default();
        let sink: Sink = {
            let got = got.clone();
            Arc::new(move |e| got.lock().unwrap().push(e))
        };
        let start = Start {
            program,
            dir: dir.clone(),
            mcp_config: dir.join("mcp.json"),
            model: Some("sonnet".into()),
            resume: None,
            env: vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("FAKE_MODE".into(), mode.into()),
            ],
        };
        let driver = ClaudeDriver::start(start, sink).unwrap();
        Self { dir, got, driver }
    }

    fn wait_for(&self, pred: impl Fn(&ChatEvent) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.got.lock().unwrap().iter().any(&pred) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            self.got.lock().unwrap().iter().any(&pred),
            "{:#?}",
            self.got.lock().unwrap()
        );
    }

    fn ready(&self) {
        self.wait_for(|e| matches!(e, ChatEvent::Ready { .. }));
    }

    fn events(&self) -> Vec<ChatEvent> {
        self.got.lock().unwrap().clone()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.driver.shutdown();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn turn_end(e: &ChatEvent) -> bool {
    matches!(e, ChatEvent::TurnEnd { .. })
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_driver_starts_reads_a_turn_and_ends_the_process() {
    let f = Fake::start("");
    f.wait_for(|e| {
        matches!(e, ChatEvent::Ready { models, supports, current_model }
        if models.len() == 1 && supports.interrupt && current_model.as_deref() == Some("sonnet"))
    });
    f.driver.send("hello").unwrap();
    f.wait_for(|e| matches!(e, ChatEvent::TurnEnd { error: None, .. }));
    let events = f.events();
    assert!(events.contains(&ChatEvent::SessionId("s-1".into())));
    assert!(events.contains(&ChatEvent::ReplyDelta("hi".into())));
    let args = std::fs::read_to_string(f.dir.join("args.txt")).unwrap();
    assert!(args.contains("--tools  --strict-mcp-config") && args.contains("--model sonnet"));
    f.driver.shutdown();
    assert!(f.driver.send("again").is_err());
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !f.events()
            .iter()
            .any(|e| matches!(e, ChatEvent::Exited { .. })),
        "a requested end is not an exit"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_tool_that_ran_is_reported_for_the_tripwire() {
    let f = Fake::start("");
    f.ready();
    f.driver.send("tripwire").unwrap();
    f.wait_for(turn_end);
    let events = f.events();
    assert!(events.contains(&ChatEvent::ToolUse {
        id: "t9".into(),
        name: "Bash".into(),
        ours: false
    }));
    assert!(events.contains(&ChatEvent::ToolResult {
        id: "t9".into(),
        is_error: false
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_that_is_not_json_is_skipped_and_the_turn_goes_on() {
    let f = Fake::start("");
    f.ready();
    f.driver.send("garbage").unwrap();
    f.wait_for(|e| matches!(e, ChatEvent::TurnEnd { error: None, .. }));
    let events = f.events();
    assert!(events.contains(&ChatEvent::Unparsed {
        kind: "not_json".into()
    }));
    assert!(events.contains(&ChatEvent::ReplyDelta("hi".into())));
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_credentials_show_the_sign_in_card_not_an_error() {
    let f = Fake::start("");
    f.ready();
    f.driver.send("signin").unwrap();
    f.wait_for(turn_end);
    let events = f.events();
    assert!(events.contains(&ChatEvent::SignIn {
        reason: "Claude Code rejected its credentials.".into(),
        command: launch::SIGN_IN_COMMAND.into(),
    }));
    assert!(
        events.contains(&ChatEvent::TurnEnd {
            usage: None,
            error: None
        }),
        "the sign in card replaces the error"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_cli_that_ends_at_once_shows_the_sign_in_card() {
    let f = Fake::start("signed_out");
    f.wait_for(|e| matches!(e, ChatEvent::Exited { .. }));
    let events = f.events();
    let sign_in = events
        .iter()
        .position(|e| matches!(e, ChatEvent::SignIn { reason, .. } if reason == "Claude Code is not signed in."))
        .expect("sign in card");
    let exited = events
        .iter()
        .position(|e| matches!(e, ChatEvent::Exited { code: Some(1), .. }))
        .unwrap();
    assert!(sign_in < exited);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_reports_its_code_and_the_end_of_its_errors() {
    let f = Fake::start("");
    f.ready();
    f.driver.send("crash").unwrap();
    f.wait_for(|e| matches!(e, ChatEvent::Exited { .. }));
    let tail = f
        .events()
        .into_iter()
        .find_map(|e| match e {
            ChatEvent::Exited { code, tail } => Some((code, tail)),
            _ => None,
        })
        .unwrap();
    assert_eq!(tail.0, Some(3));
    assert!(tail.1.contains("boom: lost the tool server"), "{}", tail.1);
    assert!(
        f.driver.send("again").is_err(),
        "an ended process takes no message"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_ends_every_process_the_agent_started() {
    let f = Fake::start("");
    f.ready();
    f.driver.send("tree").unwrap();
    f.wait_for(turn_end);
    let pid: i32 = std::fs::read_to_string(f.dir.join("child.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(alive(pid), "the child runs before the end");
    f.driver.shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(pid), "the agent's child outlived the session");
}
