//! `run_read_query` (AC-9, AC-10, AC-13): one statement, always read only
//! whatever the connection's flag, at most 50 rows with clipped cells sent
//! on, logged in the Activity log as the assistant's.

use super::{db_err, Failure, Success, TaskLimits, ToolCtx, ToolDef, ToolHost};
use crate::ai::events::StepStatus;
use crate::api::QueryChunk;
use crate::db::{self, DbError, TIME_LIMIT_ERROR};
use serde_json::{json, Value};
use std::time::Instant;

/// Rows a read sends on (AC-13).
pub(super) const MAX_ROWS: usize = 50;
/// Characters a cell keeps (AC-13).
pub(super) const MAX_CELL_CHARS: usize = 500;
/// The Activity log origin of every agent call site.
pub(crate) const ORIGIN: &str = "assistant";

pub(super) fn def(mongo: bool) -> ToolDef {
    ToolDef {
        name: "run_read_query",
        description: if mongo {
            "Run ONE read command in the MongoDB shell syntax (find, findOne, aggregate \
             without $out or $merge, countDocuments, distinct) on the current database and \
             get the first 50 rows back, with cells clipped at 500 characters and the total \
             row count. It always runs read only: a write is refused and nothing runs. Use \
             propose_write for writes."
        } else {
            "Run ONE read only SQL statement (SELECT, WITH, VALUES, SHOW, EXPLAIN) on the \
             current database and get the first 50 rows back, with cells clipped at 500 \
             characters and the total row count. It always runs read only: a write or a \
             script of several statements is refused and nothing runs. Use propose_write \
             for writes."
        },
        schema: json!({
            "type": "object",
            "properties": {
                "statement": { "type": "string", "description": "Exactly one read statement." }
            },
            "required": ["statement"],
            "additionalProperties": false
        }),
    }
}

/// The first rows of a read and its total, collected as it streams so a
/// large result is never held whole.
#[derive(Default)]
pub(crate) struct Capped {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub total: usize,
}

impl Capped {
    pub fn push(&mut self, chunk: QueryChunk) {
        if let Some(columns) = chunk.columns {
            self.columns = columns;
        }
        self.total += chunk.rows.len();
        let room = MAX_ROWS.saturating_sub(self.rows.len());
        self.rows.extend(
            chunk
                .rows
                .into_iter()
                .take(room)
                .map(|row| row.into_iter().map(|c| c.map(clip)).collect()),
        );
    }

    /// What the model gets, and what the step's grid shows: the same.
    pub fn to_json(&self, elapsed_ms: u64) -> Value {
        // Mongo rows padded before a late column arrived are shorter.
        let width = self.columns.len();
        let rows: Vec<Vec<Option<String>>> = self
            .rows
            .iter()
            .map(|r| {
                let mut r = r.clone();
                r.resize(width.max(r.len()), None);
                r
            })
            .collect();
        json!({
            "columns": self.columns,
            "rows": rows,
            "total_rows": self.total,
            "truncated": self.total > self.rows.len(),
            "elapsed_ms": elapsed_ms,
        })
    }
}

fn clip(cell: String) -> String {
    match cell.char_indices().nth(MAX_CELL_CHARS) {
        Some((at, _)) => format!("{}…", &cell[..at]),
        None => cell,
    }
}

pub(super) async fn run_read_query(
    host: &dyn ToolHost,
    ctx: &ToolCtx,
    limits: TaskLimits,
    call_id: &str,
    input: &Value,
) -> Result<Success, Failure> {
    let Some(statement) = input["statement"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Err(Failure::failed("`statement` is required.".into()));
    };
    let run_id = format!("ai-{call_id}");
    let mut capped = Capped::default();
    let t = Instant::now();
    host.set_read_run(&ctx.conn_id, Some(run_id.clone()));
    let res = db::run_read_one(
        &ctx.conn_id,
        ctx.database.as_deref(),
        if ctx.is_mongo() {
            None
        } else {
            ctx.schema.as_deref()
        },
        statement,
        Some(u64::from(limits.read_timeout_secs) * 1000),
        Some(&run_id),
        ORIGIN,
        |chunk| {
            capped.push(chunk);
            Ok(())
        },
    )
    .await;
    host.set_read_run(&ctx.conn_id, None);
    let elapsed_ms = t.elapsed().as_millis() as u64;
    match res {
        Ok(r) if r.cancelled => Err(Failure::failed("stopped".into())),
        Ok(_) => {
            let value = capped.to_json(elapsed_ms);
            Ok((value.clone(), Some(value)))
        }
        Err(DbError::ReadOnly(m)) => Err(Failure {
            status: StepStatus::Refused,
            message: format!("refused: {m} Nothing was run."),
        }),
        Err(DbError::InvalidOperation(m)) if m == TIME_LIMIT_ERROR => Err(Failure {
            status: StepStatus::Timeout,
            message: format!(
                "timeout: the read passed the {} second limit and was cancelled.",
                limits.read_timeout_secs
            ),
        }),
        Err(e) => Err(Failure::failed(match db_err(ctx, e) {
            lost if lost == "connection_lost" => lost,
            other => format!("db_error: {other}"),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(columns: Option<&[&str]>, rows: usize, cell: &str) -> QueryChunk {
        QueryChunk {
            columns: columns.map(|c| c.iter().map(|s| s.to_string()).collect()),
            rows: (0..rows).map(|_| vec![Some(cell.to_string())]).collect(),
            documents: None,
        }
    }

    #[test]
    fn a_large_read_sends_fifty_rows_and_the_total() {
        let mut c = Capped::default();
        c.push(chunk(Some(&["a"]), 4_000, "x"));
        c.push(chunk(None, 6_000, "x"));
        let v = c.to_json(5);
        assert_eq!(v["rows"].as_array().unwrap().len(), MAX_ROWS);
        assert_eq!(v["total_rows"], 10_000);
        assert_eq!(v["truncated"], true);
        assert_eq!(v["columns"], json!(["a"]));
    }

    #[test]
    fn long_cells_are_clipped_at_500_characters() {
        let mut c = Capped::default();
        c.push(chunk(Some(&["a"]), 1, &"é".repeat(800)));
        let cell = c.rows[0][0].clone().unwrap();
        assert_eq!(cell.chars().count(), MAX_CELL_CHARS + 1);
        assert!(cell.ends_with('…'));
        let mut short = Capped::default();
        short.push(chunk(Some(&["a"]), 1, "ok"));
        assert_eq!(short.rows[0][0].as_deref(), Some("ok"));
        assert_eq!(short.to_json(1)["truncated"], false);
    }
}
