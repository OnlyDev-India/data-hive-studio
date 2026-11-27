//! One read for a caller that is not the user's own editor (the desktop
//! assistant, spec 0026): always read only whatever the connection's flag,
//! always exactly one statement, logged under the caller's origin.

use crate::api::{DbKind, QueryChunk, QueryResult};
use super::read_only::{refused, statement_count, Dialect, ReadOnlyGuard};
use super::registry::{connection_info, with_connection};
use super::runs;
use super::types::{DbError, DbResult};

/// SQL engines check the text against the read allowlist first (spec 0007),
/// so a write never reaches the database, then run it under the database's
/// own read only lock, which refuses what the check cannot see (a data
/// changing CTE, a writing function). MongoDB runs one console command
/// through the console read allowlist. A script of several statements is
/// refused before anything runs.
///
/// `database`: the Mongo database, or the SQL database as in `run_sql`.
/// `time_ms` caps it (a time limit error past it). `run_id` makes it
/// stoppable through `cancel_run`; a stopped read resolves as `Ok` with
/// `cancelled: true`. Refusals, timeouts and stops are logged as failed
/// entries under `origin`.
#[allow(clippy::too_many_arguments)]
pub async fn run_read_one(
    conn_id: &str,
    database: Option<&str>,
    schema: Option<&str>,
    statement: &str,
    time_ms: Option<u64>,
    run_id: Option<&str>,
    origin: &str,
    on_batch: impl FnMut(QueryChunk) -> DbResult<()> + Send,
) -> DbResult<QueryResult> {
    let t = std::time::Instant::now();
    let kind = connection_info(conn_id).map(|i| i.kind);
    let log_kind = if is_mongo(kind) { "mongo" } else { "sql" };
    let streamed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = streamed.clone();
    let mut inner = on_batch;
    let mut sink = move |chunk: QueryChunk| {
        counter.fetch_add(chunk.rows.len(), std::sync::atomic::Ordering::Relaxed);
        inner(chunk)
    };
    let res = match check(kind, statement) {
        Err(e) => Err(e),
        Ok(()) => {
            let id = conn_id.to_string();
            let run_id = run_id.map(str::to_string);
            with_connection(conn_id, move |a| async move {
                let run = run_id.as_deref().map(|r| runs::register(&id, r));
                let run_ref = run.as_ref();
                let call = a.run_read_only(database, schema, statement, time_ms, run_ref, &mut sink);
                let res = runs::until_abandoned(run_ref, call).await;
                if let Some(r) = &run {
                    r.finish().await;
                }
                match res {
                    Err(DbError::Cancelled) => Ok(QueryResult {
                        cancelled: true,
                        elapsed_ms: t.elapsed().as_millis(),
                        ..Default::default()
                    }),
                    // The database's own lock refused a write the check let
                    // through: say so as a refusal, not a raw engine error.
                    Err(e) => Err(ReadOnlyGuard::new(true).refine(e)),
                    ok => ok,
                }
            })
            .await
        }
    };
    match &res {
        Ok(r) if r.cancelled => {
            crate::activity::log_stmt_err_origin(conn_id, log_kind, statement, t, &DbError::Cancelled, origin)
        }
        Ok(_) => {
            let rows = streamed.load(std::sync::atomic::Ordering::Relaxed) as i64;
            crate::activity::log_stmt_ok_origin(conn_id, log_kind, statement, t, rows, origin)
        }
        Err(e) => crate::activity::log_stmt_err_origin(conn_id, log_kind, statement, t, e, origin),
    }
    res
}

fn is_mongo(kind: Option<DbKind>) -> bool {
    matches!(kind, Some(DbKind::Mongodb | DbKind::DocumentDb))
}

/// Whether `statement` would pass `run_read_one`'s checks on `conn_id`,
/// without running it: the read allowlist and one statement (MongoDB: one
/// console command on its allowlist). For a caller that must refuse before
/// it touches anything you see (the assistant's agent tab, spec 0029).
pub fn check_read_one(conn_id: &str, statement: &str) -> DbResult<()> {
    let kind = connection_info(conn_id).map(|i| i.kind);
    if is_mongo(kind) {
        return super::mongodb::check_console_read(statement);
    }
    check(kind, statement)
}

/// The SQL side's checks before anything runs: on the read allowlist, and
/// one statement. Mongo's allowlist runs inside its adapter.
fn check(kind: Option<DbKind>, statement: &str) -> DbResult<()> {
    let dialect = match kind {
        None => return Err(DbError::NotFound("connection".into())),
        Some(DbKind::Mongodb | DbKind::DocumentDb) => return Ok(()),
        Some(DbKind::Sqlite) => Dialect::Sqlite,
        Some(DbKind::Mysql | DbKind::Mariadb) => Dialect::Mysql,
        Some(DbKind::Postgres) => Dialect::Postgres,
    };
    ReadOnlyGuard::new(true).check_sql(dialect, statement)?;
    match statement_count(dialect, statement) {
        Ok(1) => Ok(()),
        Ok(0) => Err(DbError::InvalidOperation("there is no statement to run".into())),
        Ok(_) => Err(refused("a script of several statements is not allowed")),
        Err(e) => Err(refused(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused_sql(kind: DbKind, sql: &str) -> bool {
        matches!(check(Some(kind), sql), Err(DbError::ReadOnly(_)))
    }

    #[test]
    fn writes_and_scripts_are_refused_before_anything_runs() {
        for kind in [DbKind::Postgres, DbKind::Sqlite, DbKind::Mysql] {
            assert!(refused_sql(kind, "DELETE FROM t"), "{kind:?}");
            assert!(refused_sql(kind, "UPDATE t SET a = 1"), "{kind:?}");
            assert!(refused_sql(kind, "DROP TABLE t"), "{kind:?}");
            assert!(refused_sql(kind, "SELECT 1; DROP TABLE t"), "{kind:?}");
            assert!(refused_sql(kind, "SELECT 1; SELECT 2"), "{kind:?}");
            assert!(check(Some(kind), "SELECT * FROM t WHERE a = 'x;y'").is_ok(), "{kind:?}");
        }
        // The lock underneath catches what the check lets through.
        assert!(check(Some(DbKind::Postgres), "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d").is_ok());
        assert!(check(Some(DbKind::Mongodb), "db.c.deleteMany({})").is_ok());
        assert!(check(None, "SELECT 1").is_err());
    }
}
