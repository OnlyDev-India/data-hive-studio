//! DH Studio's tools for the model: one definition per tool, the same
//! contract on every path (spec 0026). A per tab session scopes each call to
//! its own connection and database; the app wide chat (spec 0029) builds a
//! `ToolCtx` per call from the connection the call names.

mod read;
mod schema;
mod write;

pub(crate) use read::{Capped, ORIGIN};

use super::events::{AiEvent, StepStatus};
use super::session::WriteDecision;
use super::settings::AiAccess;
use crate::api::DbKind;
use crate::db::{self, DbError};
use serde_json::{json, Value};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

/// Where a tool call runs: fixed when the session starts.
#[derive(Debug, Clone)]
pub struct ToolCtx {
    pub conn_id: String,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub kind: DbKind,
    /// The connection's effective AI access level (AC-12).
    pub access: AiAccess,
    /// The connection's own read only flag: no `propose_write` (AC-11).
    pub read_only: bool,
}

impl ToolCtx {
    pub(crate) fn is_mongo(&self) -> bool {
        matches!(self.kind, DbKind::Mongodb | DbKind::DocumentDb)
    }
}

/// What a tool call reports to and asks of the session it runs in: the per
/// tab `Session` or the app wide chat.
pub trait ToolHost: Send + Sync {
    fn emit(&self, event: AiEvent);
    /// Marks a read as in flight on `conn_id` under `run_id`, so Stop can
    /// cancel it in the database; `None` when it ends.
    fn set_read_run(&self, conn_id: &str, run_id: Option<String>);
    /// Holds a write card and returns where your answer arrives. Fails
    /// while another card is pending.
    fn hold_write(
        &self,
        call_id: &str,
    ) -> Result<tokio::sync::oneshot::Receiver<WriteDecision>, String>;
    fn mark_suggested(&self) {}
}

/// Limits read from the settings when a task starts (AC-15).
#[derive(Debug, Clone, Copy)]
pub struct TaskLimits {
    pub max_tool_calls: u32,
    pub read_timeout_secs: u32,
}

/// What a call hands back to the model, plus what the panel shows.
pub struct ToolResult {
    pub content: String,
    pub is_error: bool,
}

/// The tools offered on this session: `run_read_query` only at Schema and
/// results (no row data leaves at Schema only), `propose_write` only on a
/// connection that is not read only.
pub fn defs(ctx: &ToolCtx) -> Vec<ToolDef> {
    let mut out = vec![
        ToolDef {
            name: "list_objects",
            description: "List the tables and views (or MongoDB collections) in a schema of the \
                          current database. Omit `schema` for the current one.",
            schema: json!({
                "type": "object",
                "properties": {
                    "schema": { "type": "string", "description": "Schema name; omit for the current schema." }
                },
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "describe_object",
            description: "Describe one table, view or collection: columns with types, \
                          nullability and keys, foreign keys and indexes. For MongoDB, the \
                          fields inferred from sampled documents.",
            schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Table, view or collection name." },
                    "schema": { "type": "string", "description": "Schema name; omit for the current schema." }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        },
    ];
    if ctx.access == AiAccess::SchemaResults {
        out.push(read::def(ctx.is_mongo()));
    }
    if !ctx.read_only {
        out.push(write::def(ctx.is_mongo()));
    }
    out.push(ToolDef {
        name: "suggest_editor_text",
        description: "Propose new text for the user's query editor. Send the COMPLETE new \
                      editor text, not a fragment: the user sees it as a diff against what \
                      is there now and accepts or rejects each change. Use this whenever \
                      you write or change a query for the user.",
        schema: json!({
            "type": "object",
            "properties": {
                "text": { "type": "string", "description": "The full new editor text." },
                "note": { "type": "string", "description": "One short line on what changed." }
            },
            "required": ["text", "note"],
            "additionalProperties": false
        }),
    });
    out
}

/// Runs one call and reports it to the panel as a step (the editor
/// suggestion shows as a diff, a write as a card). A tool that isn't on
/// this session's list is refused, whatever the model sends.
pub async fn run(
    host: &dyn ToolHost,
    ctx: &ToolCtx,
    limits: TaskLimits,
    call_id: &str,
    name: &str,
    input: &Value,
) -> ToolResult {
    if !defs(ctx).iter().any(|d| d.name == name) {
        return error(&format!("Unknown tool `{name}`."));
    }
    exec(host, ctx, limits, call_id, name, input).await
}

/// Runs one call the caller has already checked against `ctx`'s access
/// level and read only flag.
pub(crate) async fn exec(
    host: &dyn ToolHost,
    ctx: &ToolCtx,
    limits: TaskLimits,
    call_id: &str,
    name: &str,
    input: &Value,
) -> ToolResult {
    let session = host;
    match name {
        "suggest_editor_text" => {
            let Some(text) = input["text"].as_str() else {
                return error("`text` is required.");
            };
            session.mark_suggested();
            session.emit(AiEvent::EditorSuggestion {
                text: text.to_string(),
                note: input["note"].as_str().unwrap_or_default().to_string(),
            });
            return ToolResult {
                content: json!({ "status": "shown" }).to_string(),
                is_error: false,
            };
        }
        "propose_write" => return write::propose(host, ctx, call_id, input).await,
        _ => {}
    }

    let statement = match name {
        "list_objects" => format!("list objects{}", in_schema(input)),
        "describe_object" => format!(
            "describe {}{}",
            input["name"].as_str().unwrap_or("?"),
            in_schema(input)
        ),
        _ => input["statement"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
    };
    session.emit(AiEvent::StepStarted {
        call_id: call_id.to_string(),
        tool: name.to_string(),
        statement,
        conn_id: Some(ctx.conn_id.clone()),
        database: ctx.database.clone(),
    });
    let t = Instant::now();
    let out = match name {
        "list_objects" => schema::list_objects(ctx, input)
            .await
            .map(|v| (v, None))
            .map_err(Failure::failed),
        "describe_object" => schema::describe_object(ctx, input)
            .await
            .map(|v| (v, None))
            .map_err(Failure::failed),
        _ => read::run_read_query(host, ctx, limits, call_id, input).await,
    };
    let elapsed_ms = t.elapsed().as_millis() as u64;
    log::info!(
        "ai tool {name} {} in {elapsed_ms} ms",
        match &out {
            Ok(_) => "ok",
            Err(f) => f.label(),
        }
    );
    match out {
        Ok((value, preview)) => {
            session.emit(AiEvent::StepFinished {
                call_id: call_id.to_string(),
                status: StepStatus::Ok,
                elapsed_ms,
                preview,
            });
            ToolResult {
                content: value.to_string(),
                is_error: false,
            }
        }
        Err(f) => {
            session.emit(AiEvent::StepFinished {
                call_id: call_id.to_string(),
                status: f.status,
                elapsed_ms,
                preview: Some(json!({ "error": f.message })),
            });
            error(&f.message)
        }
    }
}

/// A call that did not succeed, and how the panel shows it.
pub(crate) struct Failure {
    status: StepStatus,
    message: String,
}

impl Failure {
    fn failed(message: String) -> Self {
        Self {
            status: StepStatus::Failed,
            message,
        }
    }

    fn label(&self) -> &'static str {
        match self.status {
            StepStatus::Refused => "refused",
            StepStatus::Timeout => "timeout",
            _ => "failed",
        }
    }
}

/// A tool's success: what the model gets, and what the step shows.
type Success = (Value, Option<Value>);

fn in_schema(input: &Value) -> String {
    input["schema"]
        .as_str()
        .map(|s| format!(" in {s}"))
        .unwrap_or_default()
}

fn error(message: &str) -> ToolResult {
    ToolResult {
        content: json!({ "error": message }).to_string(),
        is_error: true,
    }
}

/// `connection_lost` once the connection is gone, else the database's
/// own message.
fn db_err(ctx: &ToolCtx, e: DbError) -> String {
    if db::connection_info(&ctx.conn_id).is_none() {
        "connection_lost".into()
    } else {
        e.to_string()
    }
}

/// The schema a call targets: the one it names, else the tab's, else the
/// connection's current one (MySQL has no separate schema: its database).
pub(crate) async fn target_schema(ctx: &ToolCtx, input: &Value) -> String {
    if let Some(s) = input["schema"].as_str().filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    if let Some(s) = &ctx.schema {
        return s.clone();
    }
    match db::active_schema(&ctx.conn_id).await {
        Ok(s) => s,
        Err(_) => ctx
            .database
            .clone()
            .or_else(|| db::connection_info(&ctx.conn_id).map(|c| c.name))
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(access: AiAccess, read_only: bool) -> Vec<&'static str> {
        let ctx = ToolCtx {
            conn_id: "c".into(),
            database: None,
            schema: None,
            kind: DbKind::Postgres,
            access,
            read_only,
        };
        defs(&ctx).into_iter().map(|d| d.name).collect()
    }

    #[test]
    fn schema_only_offers_no_reads_and_read_only_offers_no_writes() {
        let all = names(AiAccess::SchemaResults, false);
        assert!(all.contains(&"run_read_query") && all.contains(&"propose_write"));
        assert!(!names(AiAccess::Schema, false).contains(&"run_read_query"));
        assert!(!names(AiAccess::SchemaResults, true).contains(&"propose_write"));
        assert!(names(AiAccess::Schema, true).contains(&"suggest_editor_text"));
    }
}
