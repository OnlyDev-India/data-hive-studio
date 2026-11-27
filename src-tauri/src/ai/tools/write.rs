//! `propose_write` (AC-11): the agent never writes on its own. It shows you
//! a card and waits; the webview runs your Run through the same gate as the
//! editor and hands back the text to run, which then runs on the normal
//! path, where a read only connection still refuses it. Every write asks
//! separately.

use super::read::ORIGIN;
use super::{db_err, error, ToolCtx, ToolDef, ToolHost, ToolResult};
use crate::ai::events::{AiEvent, WriteStatus};
use crate::ai::session::WriteDecision;
use crate::db;
use serde_json::{json, Value};

pub(super) fn def(mongo: bool) -> ToolDef {
    ToolDef {
        name: "propose_write",
        description: if mongo {
            "Ask the user to run ONE MongoDB shell command that changes data or schema \
             (insertOne, updateMany, deleteOne, createIndex, ...). The user sees the exact \
             command and your reason, and runs or rejects it; this call waits for that. You \
             get rows affected, the error, or rejected. Never retry a rejected write unasked."
        } else {
            "Ask the user to run ONE SQL statement that changes data or schema (INSERT, \
             UPDATE, DELETE, DDL). The user sees the exact statement and your reason, and \
             runs or rejects it; this call waits for that. You get rows affected, the error, \
             or rejected. Never retry a rejected write unasked."
        },
        schema: json!({
            "type": "object",
            "properties": {
                "statement": { "type": "string", "description": "The exact statement to run." },
                "reason": { "type": "string", "description": "One short line on why it is needed." }
            },
            "required": ["statement", "reason"],
            "additionalProperties": false
        }),
    }
}

fn resolved(
    session: &dyn ToolHost,
    call_id: &str,
    status: WriteStatus,
    rows: Option<u64>,
    err: Option<String>,
) {
    session.emit(AiEvent::WriteResolved {
        call_id: call_id.to_string(),
        status,
        rows_affected: rows,
        error: err,
    });
}

pub(super) async fn propose(
    session: &dyn ToolHost,
    ctx: &ToolCtx,
    call_id: &str,
    input: &Value,
) -> ToolResult {
    let Some(statement) = input["statement"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return error("`statement` is required.");
    };
    let answer = match session.hold_write(call_id) {
        Ok(rx) => rx,
        Err(e) => return error(&e),
    };
    session.emit(AiEvent::WriteProposed {
        call_id: call_id.to_string(),
        statement: statement.to_string(),
        reason: input["reason"].as_str().unwrap_or_default().to_string(),
        conn_id: Some(ctx.conn_id.clone()),
        database: ctx.database.clone(),
    });
    log::info!("ai tool propose_write waiting");
    let text = match answer.await {
        Ok(WriteDecision::Run(text)) => text,
        Ok(WriteDecision::Reject) => {
            log::info!("ai tool propose_write rejected");
            resolved(session, call_id, WriteStatus::Rejected, None, None);
            return ToolResult {
                content: json!({ "status": "rejected" }).to_string(),
                is_error: false,
            };
        }
        // The card was cancelled (Stop, or the session ended).
        Err(_) => return error("stopped"),
    };

    let outcome = if ctx.is_mongo() {
        let database = ctx
            .database
            .clone()
            .or_else(|| db::connection_info(&ctx.conn_id).map(|c| c.name))
            .unwrap_or_default();
        db::run_mongo_as(&ctx.conn_id, &database, None, &text, None, ORIGIN)
            .await
            .and_then(|r| match r.error {
                Some(e) => Err(db::DbError::InvalidOperation(e)),
                None => Ok(r.rows_affected),
            })
    } else {
        db::run_sql(
            &ctx.conn_id,
            ctx.database.as_deref(),
            ctx.schema.as_deref(),
            &text,
            ORIGIN,
        )
        .await
        .and_then(|r| match r.error {
            Some(e) => Err(db::DbError::InvalidOperation(e)),
            None => Ok(r.rows_affected),
        })
    };
    match outcome {
        Ok(rows) => {
            log::info!("ai tool propose_write ran");
            resolved(session, call_id, WriteStatus::Ran, Some(rows), None);
            ToolResult {
                content: json!({ "status": "ran", "rows_affected": rows }).to_string(),
                is_error: false,
            }
        }
        Err(e) => {
            log::info!("ai tool propose_write failed");
            let message = db_err(ctx, e);
            resolved(
                session,
                call_id,
                WriteStatus::Failed,
                None,
                Some(message.clone()),
            );
            ToolResult {
                content: json!({ "status": "failed", "error": message }).to_string(),
                is_error: true,
            }
        }
    }
}
