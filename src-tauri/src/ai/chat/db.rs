//! The 0026 database tools on the app wide chat (spec 0029 AC-6, AC-8):
//! each call names its connection, which is resolved against the visible
//! connections and checked at that moment. The tools refuse per call
//! instead of being left out, since one chat spans connections with
//! different access levels. Past the checks they run the same `tools::exec`
//! as the per tab assistant, so the read only hold, the caps, the write card
//! and the steps are unchanged.

use super::app_state::Visible;
use super::tools::{check_access, str_arg};
use super::ChatSession;
use crate::ai::settings::AiAccess;
use crate::ai::tools::{self, ToolCtx, ToolResult};
use serde_json::Value;

/// Where a call on `v` runs: its connection, the database and schema it
/// names (else the connection's current ones), and its read only flag now.
fn ctx_for(v: &Visible, access: AiAccess, input: &Value) -> Result<ToolCtx, String> {
    let conn_id = v.conn_id.clone().ok_or_else(|| {
        format!(
            "{} is not open. Ask the user to connect, or use open_connection.",
            v.label
        )
    })?;
    let read_only = crate::db::connection_info(&conn_id).map_or(v.read_only, |i| i.guard.read_only);
    Ok(ToolCtx {
        database: str_arg(input, "database")
            .or(v.database.as_deref())
            .map(str::to_string),
        schema: str_arg(input, "schema").map(str::to_string),
        kind: v
            .kind
            .ok_or("DH Studio does not know this connection's engine.")?,
        conn_id,
        access,
        read_only,
    })
}

/// Runs `list_objects`, `describe_object`, `run_read_query` or
/// `propose_write` on the connection the call names.
pub(super) async fn call(
    session: &ChatSession,
    name: &str,
    input: &Value,
) -> Result<ToolResult, String> {
    let picture = session.picture();
    let v = super::app_state::resolve(&picture, str_arg(input, "connection"))?;
    let access = check_access(session, v)?;
    let ctx = ctx_for(v, access, input)?;
    match name {
        "run_read_query" if access != AiAccess::SchemaResults => {
            return Err(format!(
                "This connection allows schema only: {} sends no row values to you. Use \
                 list_objects and describe_object, or give the user the query to run.",
                v.label
            ));
        }
        "propose_write" if ctx.read_only => {
            return Err(format!("{} is read only, so it takes no writes.", v.label));
        }
        _ => {}
    }
    let call_id = uuid::Uuid::new_v4().to_string();
    Ok(tools::exec(session, &ctx, session.limits(), &call_id, name, input).await)
}
