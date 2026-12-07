//! `run_in_tab` (spec 0029 AC-12, AC-13): one read statement in the
//! connection's agent tab, where you see its result in the tab's own grid.
//! Rust refuses a write or a script before the tab changes; the webview
//! then writes the text into the agent tab (a new one once you have typed
//! in the old one) and runs it through `ai_tab_run`, the same read only
//! path as `run_read_query`. What the agent gets back is capped here by the
//! connection's access level, whatever the webview reports.

use super::app::{log, step};
use super::drive::open_conn;
use super::tools::{check_access, str_arg};
use super::ChatSession;
use crate::ai::settings::AiAccess;
use crate::ai::tools::Capped;
use crate::api::QueryChunk;
use crate::db::{self, DbError};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Slack past the read's own time limit for the webview to answer.
const ANSWER_SLACK: Duration = Duration::from_secs(10);

const USE_PROPOSE_WRITE: &str = "Use propose_write for a write, and send one statement per call.";

struct Checked {
    label: String,
    conn_id: String,
    mongo: bool,
    database: Option<String>,
    access: AiAccess,
}

/// The connection, its access and the statement, refused before anything
/// you see changes. The error carries the connection id when it is known,
/// for the Activity entry.
fn check(session: &ChatSession, input: &Value) -> Result<Checked, (Option<String>, String)> {
    let (v, conn_id) = open_conn(session, input).map_err(|e| (None, e))?;
    let access = check_access(session, &v).map_err(|e| (None, e))?;
    let statement = str_arg(input, "statement")
        .ok_or((Some(conn_id.clone()), "`statement` is required.".into()))?;
    match db::check_read_one(&conn_id, statement) {
        Ok(()) => {}
        Err(DbError::ReadOnly(m)) => {
            return Err((
                Some(conn_id),
                format!("refused: {m} Nothing was run. {USE_PROPOSE_WRITE}"),
            ));
        }
        Err(e) => return Err((Some(conn_id), e.to_string())),
    }
    Ok(Checked {
        label: v.label.clone(),
        mongo: v.is_mongo(),
        database: str_arg(input, "database")
            .or(v.database.as_deref())
            .map(str::to_string),
        conn_id,
        access,
    })
}

/// What the agent gets from the tab's run: at schema and results the first
/// rows clipped as `run_read_query` clips them, with the total; at schema
/// only the column names and success.
fn shape(access: AiAccess, tab: &Value, r: &Value) -> Value {
    let columns: Vec<String> = serde_json::from_value(r["columns"].clone()).unwrap_or_default();
    if access != AiAccess::SchemaResults {
        return json!({ "tab": tab, "status": "success", "columns": columns });
    }
    let rows: Vec<Vec<Option<String>>> =
        serde_json::from_value(r["rows"].clone()).unwrap_or_default();
    let mut capped = Capped::default();
    capped.push(QueryChunk {
        columns: Some(columns),
        rows,
        documents: None,
    });
    let reported = r["total"].as_u64().unwrap_or(0) as usize;
    capped.total = capped.total.max(reported);
    let mut out = capped.to_json(r["elapsed_ms"].as_u64().unwrap_or(0));
    out["tab"] = tab.clone();
    out
}

/// `run_in_tab`: the run itself is logged in Activity by `ai_tab_run`; a
/// call refused before it runs is logged here as failed (AC-18).
pub(super) async fn run_in_tab(session: &ChatSession, input: &Value) -> Result<String, String> {
    let started = Instant::now();
    let c = match check(session, input) {
        Ok(c) => c,
        Err((conn_id, e)) => {
            let target = str_arg(input, "statement").unwrap_or("run_in_tab");
            log(
                conn_id.as_deref(),
                "run_in_tab",
                target,
                started,
                &Err(e.clone()),
            );
            return Err(e);
        }
    };
    let args = json!({
        "conn_id": c.conn_id,
        "mongo": c.mongo,
        "database": c.database,
        "schema": str_arg(input, "schema"),
        "statement": str_arg(input, "statement"),
    });
    let wait = Duration::from_secs(u64::from(session.limits().read_timeout_secs)) + ANSWER_SLACK;
    let answer = session.app_action_within("run_in_tab", args, wait).await;
    let r = match answer {
        Ok(r) => r,
        Err(e) => {
            step(
                session,
                "run_in_tab",
                format!("Could not run a query on {}", c.label),
                None,
                false,
            );
            return Err(e);
        }
    };
    let tab = r["tab"].clone();
    let title = r["title"].as_str().unwrap_or("the agent tab").to_string();
    let target = Some(json!({ "conn_id": c.conn_id, "tab": tab }));
    let background = if r["background"].as_bool().unwrap_or(false) {
        " in the background"
    } else {
        ""
    };
    if r["cancelled"].as_bool().unwrap_or(false) {
        step(
            session,
            "run_in_tab",
            format!("Query in {title} stopped"),
            target,
            false,
        );
        return Err("stopped".into());
    }
    if let Some(error) = r["error"].as_str() {
        step(
            session,
            "run_in_tab",
            format!("Query in {title} failed{background}"),
            target,
            false,
        );
        return Err(format!("db_error: {error}"));
    }
    let label = match c.access {
        AiAccess::SchemaResults => {
            let total = r["total"].as_u64().unwrap_or(0);
            format!(
                "Ran a query in {title}{background}: {total} row{}",
                if total == 1 { "" } else { "s" }
            )
        }
        _ => format!("Ran a query in {title}{background}"),
    };
    step(session, "run_in_tab", label, target, true);
    Ok(shape(c.access, &tab, &r).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(rows: usize) -> Value {
        json!({
            "columns": ["id", "note"],
            "rows": (0..rows).map(|i| json!([i.to_string(), "x".repeat(900)])).collect::<Vec<_>>(),
            "total": 1_000,
            "elapsed_ms": 7,
        })
    }

    #[test]
    fn schema_only_sends_columns_and_success_but_no_rows() {
        let out = shape(AiAccess::Schema, &json!("sql:c1:3"), &report(5));
        assert_eq!(
            out,
            json!({ "tab": "sql:c1:3", "status": "success", "columns": ["id", "note"] })
        );
    }

    #[test]
    fn schema_and_results_caps_rows_and_cells_whatever_the_tab_reports() {
        let out = shape(AiAccess::SchemaResults, &json!("sql:c1:3"), &report(80));
        assert_eq!(out["rows"].as_array().unwrap().len(), 50);
        let cell = out["rows"][0][1].as_str().unwrap();
        assert_eq!(cell.chars().count(), 501);
        assert_eq!(out["total_rows"], 1_000);
        assert_eq!(out["truncated"], true);
        assert_eq!(out["tab"], "sql:c1:3");
    }
}
