//! Database layer for the Tauri backend.
//!
//! Every connection works against a temporary file so the file can always be
//! serialized back for download. Connections are held in a process-wide
//! registry keyed by a connection id.

/// Runs a single-name, no-result operation through `with_connection` and logs
/// success/failure to the activity log — the shape shared by every simple
/// server-catalog DDL op below (only the adapter method, activity kind, and
/// target label text differ per call), logged with the given origin.
macro_rules! named_ddl_op {
    ($fn_name:ident, $adapter_method:ident, $kind:literal, $target_fmt:literal, $origin:literal) => {
        pub async fn $fn_name(conn_id: &str, name: &str) -> DbResult<()> {
            let t = std::time::Instant::now();
            let target = format!($target_fmt, name);
            let name = name.to_string();
            let res = with_connection(conn_id, move |a| async move {
                a.$adapter_method(&name).await
            })
            .await;
            match &res {
                Ok(()) => crate::activity::log_ok_origin(conn_id, $kind, &target, t, 0, $origin),
                Err(e) => crate::activity::log_err_origin(conn_id, $kind, &target, t, e, $origin),
            }
            res
        }
    };
}

mod mongo_json;
mod mongo_sql;
mod mongodb;
mod mysql;
mod explain;
mod postgres;
mod read_only;
mod stmt_class;
mod runs;
mod stream;
mod sqlite;
mod types;
mod adapter;
mod registry;
mod conn_target;
mod activity_log;
mod catalog;
mod documents;
mod query;
mod read_one;
mod ddl;
mod import;
mod import_rows;
mod compare;
mod pipeline;
mod sql_builder;
mod monitor;

pub use types::*;
pub use adapter::*;
pub use registry::*;
pub use conn_target::ConnTarget;
pub(crate) use activity_log::*;
pub use catalog::*;
pub use documents::*;
pub use query::*;
pub use read_one::{check_read_one, run_read_one};
pub use ddl::*;
pub use explain::{explain_mongo, explain_sql, MAX_PLAN_NODES};
pub use import_rows::*;
pub use monitor::{
    app_name, instance_tag, monitor_kill, monitor_kill_on, monitor_snapshot, monitor_snapshot_on, set_app_label,
    KillCtx, MAX_MONITOR_ROWS, MONITOR_UNAVAILABLE_PREFIX,
};
pub use pipeline::*;
pub use sql_builder::{sql_builder_preview, sql_builder_preview_on, SqlPreviewSink, TIME_LIMIT_ERROR};
pub use compare::{
    compare_data, compare_data_on, compare_data_to_file, compare_to_writer_on, CompareSink, ScanOut, ScanRow,
    ScanSpec, ScriptSyntax, DIFF_PAGE_SIZE,
};

use crate::api::QueryChunk;
pub use mongo_json::{parse as parse_mongo_json, render as render_mongo_json};
pub use mongodb::{mongo_script_class, MongoAdapter, MongoParams};
pub use postgres::{PgAdapter, PgParams};
pub use mysql::{Flavor, MySqlAdapter, MySqlParams, ServerInfo};
pub use read_only::{Dialect, ReadOnlyGuard, READ_ONLY_PREFIX};
pub use stmt_class::{sql_class, StmtClass};
pub use runs::{cancel as cancel_run, CancelOutcome, CancelState, RunHandle};
pub use self::sqlite::SqliteAdapter;
