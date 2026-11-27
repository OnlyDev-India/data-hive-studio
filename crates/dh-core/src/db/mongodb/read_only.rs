//! A console read run read only whatever the connection's own flag (spec
//! 0026): the console read allowlist (spec 0007) is applied first, then the
//! one command runs. Mongo has no session lock, so the allowlist is the
//! whole guard here.

use std::time::Duration;
use crate::api::QueryResult;
use crate::db::read_only::refused;
use crate::db::runs::{self, until_abandoned};
use crate::db::sql_builder::TIME_LIMIT_ERROR;
use crate::db::{BatchSink, DbError, DbResult, RunHandle};
use super::console_guard::console_refusal;
use super::console_parse::{parse_db_call, validate_chain};
use super::MongoAdapter;

/// The console read allowlist, and one command only: a second one glued on
/// is a refusal here, not the console's parse hint.
pub(crate) fn check_read(script: &str) -> DbResult<()> {
    if let Some(reason) = console_refusal(script) {
        return Err(refused(reason));
    }
    let s = script.trim();
    if let Some(call) = s.starts_with("db.").then(|| parse_db_call(s)).flatten() {
        if validate_chain(&call.chain).is_err() {
            return Err(refused("a script of several commands is not allowed"));
        }
    }
    Ok(())
}

impl MongoAdapter {
    pub(super) async fn run_read_only(
        &self,
        database: Option<&str>,
        script: &str,
        time_ms: Option<u64>,
        run: Option<&RunHandle>,
        sink: BatchSink<'_>,
    ) -> DbResult<QueryResult> {
        // Before anything runs or a canceller is armed.
        check_read(script)?;
        let db = database.map(str::to_string).unwrap_or_else(|| self.cur_database());
        let call = self.run_mongo_with(&db, None, script, run, Some(sink));
        let res = match time_ms {
            None => call.await,
            Some(ms) => {
                let mut call = std::pin::pin!(call);
                tokio::select! {
                    res = &mut call => res,
                    _ = tokio::time::sleep(Duration::from_millis(ms)) => {
                        // Past the limit: stop it the way Stop does (killOp on
                        // the run's operations) and wait for the call to end,
                        // up to the confirm cap.
                        if let Some(r) = run {
                            let _ = tokio::join!(
                                runs::cancel(r.conn_id(), r.run_id()),
                                until_abandoned(Some(r), &mut call),
                            );
                        }
                        return Err(DbError::InvalidOperation(TIME_LIMIT_ERROR.into()));
                    }
                }
            }
        }?;
        if let Some(error) = res.error {
            return Err(DbError::InvalidOperation(error));
        }
        Ok(QueryResult {
            columns: res.columns,
            rows: res.rows,
            rows_affected: 0,
            is_select: true,
            error: None,
            elapsed_ms: res.elapsed_ms,
            cancelled: res.cancelled,
            cancel_source: res.cancel_source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::read_only::ReadOnlyGuard;
    use mongodb::Client;

    /// A connection that is NOT read only, on a client that never connects
    /// (the driver connects lazily), so a write that slipped past the
    /// allowlist would fail on the missing server instead of passing.
    async fn adapter() -> MongoAdapter {
        let client = Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=200")
            .await
            .unwrap();
        MongoAdapter {
            client,
            database: std::sync::RwLock::new("app".into()),
            guard: ReadOnlyGuard::new(false),
            monitor_cache: std::sync::Mutex::new(None),
            _ssh_tunnel: None,
        }
    }

    #[tokio::test]
    async fn writes_are_refused_on_a_connection_that_is_not_read_only() {
        let a = adapter().await;
        for script in [
            "db.c.deleteMany({})",
            "db.c.insertOne({ a: 1 })",
            "db.c.aggregate([{ $out: \"x\" }])",
            "db.runCommand({ drop: \"c\" })",
            "db.c.find({}); db.c.drop()",
        ] {
            let res = a.run_read_only(Some("test"), script, None, None, &mut |_| Ok(())).await;
            assert!(matches!(res, Err(DbError::ReadOnly(_))), "{script}: {res:?}");
        }
    }
}
