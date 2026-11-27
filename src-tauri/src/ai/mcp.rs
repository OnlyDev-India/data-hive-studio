//! DH Studio's tools served to an installed agent as an MCP server (AC-14):
//! loopback only, on a random port, behind a random bearer token, scoped to
//! one session's connection and database, and stopped with the session.
//! Every call goes through the same `tools::run` the API key path uses, so
//! the read only hold, the write card and the steps are the same. The app
//! wide chat (spec 0029) serves its own tool set through `serve`.

use super::session::Session;
use super::tools;
use axum::extract::{Request, State};
use axum::http::{header::AUTHORIZATION, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use rand::RngCore;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{json, Value};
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

#[derive(Clone)]
struct DhTools {
    session: Arc<Session>,
}

pub(super) fn text_result(content: String, is_error: bool) -> CallToolResponse {
    let blocks = vec![ContentBlock::text(content)];
    if is_error {
        CallToolResult::error(blocks).into()
    } else {
        CallToolResult::success(blocks).into()
    }
}

pub(super) fn refusal(message: &str) -> CallToolResponse {
    text_result(json!({ "error": message }).to_string(), true)
}

impl ServerHandler for DhTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let list = tools::defs(&self.session.ctx)
            .into_iter()
            .map(|d| {
                let schema = match d.schema {
                    Value::Object(m) => m,
                    _ => Default::default(),
                };
                Tool::new(d.name, d.description, Arc::new(schema))
            })
            .collect();
        Ok(ListToolsResult::with_all_items(list))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let session = &self.session;
        // Only while a task you sent is running (or on a live terminal
        // agent): a stopped or finished task gets nothing more.
        if !session.accepts_tool_calls() {
            return Ok(refusal(
                "No task is running: the user stopped it or it ended.",
            ));
        }
        if !session.count_tool_call() {
            session.hit_limit();
            return Ok(refusal("Tool call limit reached for this task."));
        }
        let input = Value::Object(request.arguments.unwrap_or_default());
        let call_id = uuid::Uuid::new_v4().to_string();
        let r = tools::run(
            &**session,
            &session.ctx,
            session.limits(),
            &call_id,
            &request.name,
            &input,
        )
        .await;
        Ok(text_result(r.content, r.is_error))
    }
}

/// Starts the server for `session` on 127.0.0.1 and a random port.
pub async fn start(session: Arc<Session>) -> Result<McpServer, String> {
    let label = session.id.clone();
    serve(DhTools { session }, &label).await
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

    #[test]
    fn tokens_are_fresh_and_compared_whole() {
        let a = new_token();
        assert_ne!(a, new_token());
        assert!(a.len() >= 43);
        assert!(same(a.as_bytes(), a.as_bytes()));
        assert!(!same(a.as_bytes(), &a.as_bytes()[..10]));
        assert!(!same(b"abc", b"abd"));
    }

    fn session() -> Arc<Session> {
        use crate::ai::settings::{AgentKind, AiAccess, ProviderConfig, ProviderKind};
        let ctx = tools::ToolCtx {
            conn_id: "c".into(),
            database: None,
            schema: None,
            kind: crate::api::DbKind::Postgres,
            access: AiAccess::Schema,
            read_only: true,
        };
        let provider = ProviderConfig {
            id: "p".into(),
            kind: ProviderKind::Agent,
            label: "Fake".into(),
            agent: Some(AgentKind::Custom),
            command: Some("fake".into()),
            args: vec![],
            api: None,
            base_url: None,
            model: None,
        };
        let channel = tauri::ipc::Channel::new(|_| Ok(()));
        let limits = tools::TaskLimits {
            max_tool_calls: 25,
            read_timeout_secs: 30,
        };
        Arc::new(Session::new(
            None,
            provider,
            ctx,
            String::new(),
            channel,
            limits,
        ))
    }

    #[tokio::test]
    async fn requests_without_the_token_get_401() {
        let server = start(session()).await.unwrap();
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
