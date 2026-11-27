//! A fake provider server on loopback: it answers `/chat/completions` with
//! a scripted list of statuses, so the retry and rejected key paths run
//! against real HTTP (0026 AC-18).

use super::*;
use crate::ai::settings::ProviderKind;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const REPLY: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

struct FakeServer {
    base_url: String,
    hits: Arc<AtomicUsize>,
}

/// Serves each status in `script` once, in order, then the streamed reply.
async fn serve(script: Vec<u16>) -> FakeServer {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let app = axum::Router::new().route(
        "/chat/completions",
        axum::routing::post(move || {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            let status = script.get(n).copied();
            async move {
                match status {
                    Some(code) => (
                        StatusCode::from_u16(code).unwrap(),
                        format!(r#"{{"error":{{"message":"fake {code}"}}}}"#),
                    )
                        .into_response(),
                    None => ([("content-type", "text/event-stream")], REPLY).into_response(),
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    FakeServer {
        base_url: format!("http://{addr}"),
        hits,
    }
}

fn cfg(base_url: &str) -> ProviderConfig {
    ProviderConfig {
        id: "p".into(),
        kind: ProviderKind::Api,
        label: "p".into(),
        agent: None,
        command: None,
        args: Vec::new(),
        api: Some(ApiKind::OpenaiCompat),
        base_url: Some(base_url.into()),
        model: Some("m".into()),
    }
}

async fn turn(server: &FakeServer) -> (Result<TurnOut, ProviderError>, String) {
    let messages = [Msg {
        role: Role::User,
        blocks: vec![Block::Text("hello".into())],
    }];
    let req = TurnRequest {
        system: "",
        tools: &[],
        messages: &messages,
    };
    let mut text = String::new();
    let out = stream_turn(&cfg(&server.base_url), Some("k"), req, &mut |t: &str| {
        text.push_str(t)
    })
    .await;
    (out, text)
}

#[tokio::test]
async fn a_rate_limit_is_retried_twice_then_the_reply_streams() {
    let server = serve(vec![429, 429]).await;
    let (out, text) = turn(&server).await;
    let out = out.unwrap();
    assert_eq!(text, "hi");
    assert_eq!(out.stop, Stop::EndTurn);
    assert_eq!(server.hits.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_third_server_error_becomes_the_error_step() {
    let server = serve(vec![429, 503, 500]).await;
    let (out, text) = turn(&server).await;
    assert_eq!(out.unwrap_err(), ProviderError::Server("fake 500".into()));
    assert!(text.is_empty());
    assert_eq!(server.hits.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_rejected_key_is_not_retried() {
    let server = serve(vec![401]).await;
    let (out, _) = turn(&server).await;
    let err = out.unwrap_err();
    assert_eq!(err, ProviderError::KeyRejected("fake 401".into()));
    assert_eq!(err.kind(), "key_rejected");
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}
