//! DH Studio's tools served to an installed agent as an MCP server: loopback
//! only, on a random port, behind a random bearer token, and stopped with
//! the session. The app wide chat (spec 0029) serves its tool set, with the
//! per call connection and access checks, through `serve`.

use axum::extract::{Request, State};
use axum::http::{header::AUTHORIZATION, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use rand::RngCore;
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::ServerHandler;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// A running server. Dropping it stops it too.
pub struct McpServer {
    pub url: String,
    pub token: String,
    cancel: CancellationToken,
}

impl McpServer {
    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// 32 random bytes, base64: a fresh token per session.
fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Compares in constant time, so the token can't be guessed byte by byte.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn require_token(State(token): State<Arc<str>>, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| same(t.as_bytes(), token.as_bytes()));
    if ok {
        next.run(req).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

pub(super) fn text_result(content: String, is_error: bool) -> CallToolResponse {
    let blocks = vec![ContentBlock::text(content)];
    if is_error {
        CallToolResult::error(blocks).into()
    } else {
        CallToolResult::success(blocks).into()
    }
}

/// Serves `handler`'s tools on 127.0.0.1 and a random port, behind a fresh
/// token. `label` names the session in the log.
pub async fn serve<H>(handler: H, label: &str) -> Result<McpServer, String>
where
    H: ServerHandler + Clone + Send + Sync + 'static,
{
    let cancel = CancellationToken::new();
    let token = new_token();
    let service: StreamableHttpService<H, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(handler.clone()),
        Default::default(),
        StreamableHttpServerConfig::default().with_cancellation_token(cancel.child_token()),
    );
    let router =
        axum::Router::new()
            .nest_service("/mcp", service)
            .layer(middleware::from_fn_with_state(
                Arc::<str>::from(token.as_str()),
                require_token,
            ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("mcp_bind: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let stop = cancel.clone();
    tauri::async_runtime::spawn(async move {
        let served = axum::serve(listener, router)
            .with_graceful_shutdown(async move { stop.cancelled_owned().await })
            .await;
        if let Err(e) = served {
            log::warn!("ai mcp server ended: {e}");
        }
    });
    log::info!("ai mcp server listening on {addr} for session {label}");
    Ok(McpServer {
        url: format!("http://{addr}/mcp"),
        token,
        cancel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::{ServerCapabilities, ServerConfig};
    use serde_json::json;

    #[test]
    fn tokens_are_fresh_and_compared_whole() {
        let a = new_token();
        assert_ne!(a, new_token());
        assert!(a.len() >= 43);
        assert!(same(a.as_bytes(), a.as_bytes()));
        assert!(!same(a.as_bytes(), &a.as_bytes()[..10]));
        assert!(!same(b"abc", b"abd"));
    }

    /// A server with no tools: enough to test the token check.
    #[derive(Clone)]
    struct NoTools;

    impl ServerHandler for NoTools {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
        }
    }

    #[tokio::test]
    async fn requests_without_the_token_get_401() {
        let server = serve(NoTools, "test").await.unwrap();
        assert!(server.url.starts_with("http://127.0.0.1:"));
        let http = crate::ai::providers::http();
        let init = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {},
                        "clientInfo": { "name": "test", "version": "1" } }
        });
        let post = |auth: Option<String>| {
            let mut req = http
                .post(&server.url)
                .header("Accept", "application/json, text/event-stream")
                .json(&init);
            if let Some(a) = auth {
                req = req.header("Authorization", a);
            }
            req.send()
        };
        assert_eq!(post(None).await.unwrap().status(), 401);
        assert_eq!(
            post(Some("Bearer wrong".into())).await.unwrap().status(),
            401
        );
        let ok = post(Some(format!("Bearer {}", server.token)))
            .await
            .unwrap();
        assert_eq!(ok.status(), 200);
        server.stop();
    }
}
