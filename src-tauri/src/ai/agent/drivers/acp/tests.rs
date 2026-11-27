use super::*;
use std::time::Instant;

/// A scripted ACP agent, in the shapes OpenCode 2.2.2 sends. It logs what
/// it receives to `log.jsonl`, reports one model option, and plays one
/// turn per prompt: `hello` streams a reply and asks permission for its
/// own `Bash`; `tripwire` reports a tool of its own as completed; `wait`
/// holds the turn until `session/cancel`.
const FAKE_AGENT: &str = r#"
import json, sys
log = open("log.jsonl", "a")
def send(m):
    sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()
def read():
    line = sys.stdin.readline()
    if not line: sys.exit(0)
    m = json.loads(line); log.write(line); log.flush()
    return m
def upd(u): send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1", "update": u}})
models = {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "a/one",
          "options": [{"value": "a/one", "name": "One"}, {"value": "a/two", "name": "Two"}]}
prompt_id = None
while True:
    m = read()
    method, mid = m.get("method"), m.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1,
              "agentCapabilities": {"loadSession": True, "mcpCapabilities": {"http": True},
                                    "sessionCapabilities": {"resume": {}, "list": {}}}, "authMethods": []}})
    elif method in ("session/new", "session/resume"):
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "s1", "configOptions": [models]}})
    elif method == "session/set_config_option":
        models["currentValue"] = m["params"]["value"]
        send({"jsonrpc": "2.0", "id": mid, "result": {"configOptions": [models]}})
    elif method == "session/cancel":
        if prompt_id is not None:
            send({"jsonrpc": "2.0", "id": prompt_id, "result": {"stopReason": "cancelled"}})
            prompt_id = None
    elif method == "session/prompt":
        text = m["params"]["prompt"][-1]["text"]
        if text == "wait":
            prompt_id = mid
            continue
        if text == "tripwire":
            upd({"sessionUpdate": "tool_call", "toolCallId": "t9", "title": "bash", "kind": "execute", "status": "pending"})
            upd({"sessionUpdate": "tool_call_update", "toolCallId": "t9", "status": "completed"})
            send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
            continue
        upd({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hello"}})
        send({"jsonrpc": "2.0", "id": 900, "method": "session/request_permission", "params": {
              "sessionId": "s1", "toolCall": {"toolCallId": "t1", "title": "Bash"},
              "options": [{"optionId": "yes", "name": "Allow", "kind": "allow_once"},
                          {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}})
        while True:
            r = read()
            if r.get("id") == 900: break
        upd({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "title": "Bash", "status": "failed"})
        upd({"sessionUpdate": "usage_update", "used": 10, "size": 100})
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
"#;

struct Fake {
    dir: PathBuf,
    got: Arc<Mutex<Vec<ChatEvent>>>,
    driver: AcpDriver,
}

impl Fake {
    fn start(model: Option<&str>, resume: Option<&str>) -> Option<Self> {
        let python = crate::ai::detect::find("python3")?;
        let dir = std::env::temp_dir().join(format!("ai-acp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agent.py"), FAKE_AGENT).unwrap();
        let got: Arc<Mutex<Vec<ChatEvent>>> = Arc::default();
        let sink: Sink = {
            let got = got.clone();
            Arc::new(move |e| got.lock().unwrap().push(e))
        };
        let start = Start {
            program: python,
            args: vec!["-I".into(), "agent.py".into()],
            dir: dir.clone(),
            env: vec![],
            mcp_url: "http://127.0.0.1:9/mcp".into(),
            mcp_token: "tok".into(),
            model: model.map(str::to_string),
            resume: resume.map(str::to_string),
            sign_in: Some("fake login".into()),
            label: "Fake".into(),
        };
        let driver = AcpDriver::start(start, sink).unwrap();
        Some(Self { dir, got, driver })
    }

    fn wait_for(&self, pred: impl Fn(&ChatEvent) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !self.got.lock().unwrap().iter().any(&pred) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            self.got.lock().unwrap().iter().any(&pred),
            "{:#?}",
            self.got.lock().unwrap()
        );
    }

    fn count(&self, pred: impl Fn(&ChatEvent) -> bool) -> usize {
        self.got.lock().unwrap().iter().filter(|e| pred(e)).count()
    }

    fn log(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.dir.join("log.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn sent(&self, method: &str) -> Option<serde_json::Value> {
        self.log().into_iter().find(|m| m["method"] == method)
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

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_answers_its_own_tools_are_denied_and_it_has_no_fs_or_terminal() {
    let Some(f) = Fake::start(None, None) else {
        return;
    };
    f.wait_for(|e| {
        matches!(e, ChatEvent::Ready { models, current_model, supports }
        if models.len() == 2 && current_model.as_deref() == Some("a/one") && supports.resume)
    });
    let init = f.sent("initialize").unwrap();
    let caps = &init["params"]["clientCapabilities"];
    assert_eq!(caps["terminal"], false);
    assert_eq!(caps["fs"]["readTextFile"], false);
    assert_eq!(caps["fs"]["writeTextFile"], false);
    let new = f.sent("session/new").unwrap();
    let server = &new["params"]["mcpServers"][0];
    assert_eq!(server["name"], "dhstudio");
    assert_eq!(server["headers"][0]["value"], "Bearer tok");
    assert!(f
        .got
        .lock()
        .unwrap()
        .contains(&ChatEvent::SessionId("s1".into())));

    f.driver.send("hello").unwrap();
    f.wait_for(turn_end);
    let got = f.got.lock().unwrap().clone();
    assert!(got.contains(&ChatEvent::ReplyDelta("hello".into())));
    assert!(got.contains(&ChatEvent::Denied {
        name: "Bash".into()
    }));
    assert!(got.contains(&ChatEvent::ToolResult {
        id: "t1".into(),
        is_error: true
    }));
    assert!(got.iter().any(|e| matches!(e,
        ChatEvent::TurnEnd { usage: Some(u), error: None } if u.used == 10 && u.window == Some(100))));
    let answer = f
        .log()
        .into_iter()
        .find(|m| m["id"] == 900 && m.get("result").is_some())
        .unwrap();
    assert_eq!(answer["result"]["outcome"]["optionId"], "no");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_tool_that_runs_is_reported_for_the_tripwire() {
    let Some(f) = Fake::start(None, None) else {
        return;
    };
    f.wait_for(|e| matches!(e, ChatEvent::Ready { .. }));
    f.driver.send("tripwire").unwrap();
    f.wait_for(turn_end);
    let got = f.got.lock().unwrap().clone();
    assert!(got.contains(&ChatEvent::ToolUse {
        id: "t9".into(),
        name: "bash".into(),
        ours: false
    }));
    assert!(got.contains(&ChatEvent::ToolResult {
        id: "t9".into(),
        is_error: false
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_saved_model_applies_a_pick_changes_it_and_stop_cancels_the_turn() {
    let Some(f) = Fake::start(Some("a/two"), None) else {
        return;
    };
    f.wait_for(|e| matches!(e, ChatEvent::Ready { current_model, .. } if current_model.as_deref() == Some("a/two")));
    f.driver.set_model("a/one").unwrap();
    f.driver.send("wait").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while f.sent("session/prompt").is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let picks: Vec<_> = f
        .log()
        .into_iter()
        .filter(|m| m["method"] == "session/set_config_option")
        .map(|m| {
            m["params"]["value"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(picks, ["a/two", "a/one"]);
    f.driver.interrupt();
    f.wait_for(turn_end);
    assert!(f.sent("session/cancel").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_continues_the_session_and_shutdown_is_not_an_exit() {
    let Some(f) = Fake::start(None, Some("s1")) else {
        return;
    };
    f.wait_for(|e| matches!(e, ChatEvent::Ready { .. }));
    let resume = f.sent("session/resume").unwrap();
    assert_eq!(resume["params"]["sessionId"], "s1");
    assert!(f.sent("session/new").is_none());
    f.driver.shutdown();
    assert!(f.driver.send("again").is_err());
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        f.count(|e| matches!(e, ChatEvent::Exited { .. })),
        0,
        "a requested end is not an exit"
    );
}

#[test]
fn the_model_picker_reads_grouped_and_plain_options() {
    let opts: Vec<SessionConfigOption> = serde_json::from_value(serde_json::json!([
        { "id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "x",
          "options": [{ "value": "x", "name": "X" }] },
        { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "b",
          "options": [{ "group": "g", "name": "G", "options": [{ "value": "a", "name": "A" }, { "value": "b", "name": "B" }] }] }
    ]))
    .unwrap();
    let (id, models, current) = model_option(Some(&opts)).unwrap();
    assert_eq!((id.as_str(), current.as_str()), ("model", "b"));
    assert_eq!(models.len(), 2);
    assert!(model_option(None).is_none());
}
