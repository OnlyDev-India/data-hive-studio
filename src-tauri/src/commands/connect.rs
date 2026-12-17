use super::to_err;
use crate::api::{ConnectionInfo, DbKind};
use tauri::AppHandle;

/// Links the opened connection to the saved entry the webview says it came
/// from (`saved_id`, a hint only: spec 0030 AC-2, spec 0032 AC-7, AC-9) and
/// sets the `conn_key` and `claim_keys` it returns. A hint that does not
/// match the opened target is dropped with a warning; the connect still
/// succeeds. Activity history it claims is saved before returning (AC-8).
fn link_saved(
    app: &AppHandle,
    res: Result<ConnectionInfo, String>,
    saved_id: Option<String>,
) -> Result<ConnectionInfo, String> {
    let info = res?;
    let saved = crate::local_connections::saved_all(app);
    let (info, moved) = crate::ai::link::link_saved(info, saved_id, &saved);
    if moved {
        crate::activity_store::persist(app);
    }
    Ok(info)
}

/// Open an existing database from raw bytes and register a connection.
#[tauri::command]
pub async fn connect_postgres(
    app: AppHandle,
    params: crate::db::PgParams,
    saved_id: Option<String>,
) -> Result<ConnectionInfo, String> {
    log::info!(
        "connecting to postgres {}:{}/{}",
        params.host,
        params.port,
        params.database
    );
    let res = crate::db::connect_postgres(params).await.map_err(to_err);
    link_saved(&app, res, saved_id)
}

/// Connect to a MySQL or MariaDB server and register the connection.
/// `kind` is the picker entry (`mysql` or `mariadb`).
#[tauri::command]
pub async fn connect_mysql(
    app: AppHandle,
    params: crate::db::MySqlParams,
    kind: DbKind,
    saved_id: Option<String>,
) -> Result<ConnectionInfo, String> {
    log::info!(
        "connecting to {} {}:{}/{}",
        kind.pretty(),
        params.host,
        params.port,
        params.database.as_deref().unwrap_or("")
    );
    let res = crate::db::connect_mysql(params, kind).await.map_err(to_err);
    link_saved(&app, res, saved_id)
}

/// Connect to a MongoDB server and register the connection.
#[tauri::command]
pub async fn connect_mongodb(
    app: AppHandle,
    params: crate::db::MongoParams,
    saved_id: Option<String>,
) -> Result<ConnectionInfo, String> {
    log::info!(
        "connecting to mongodb {}:{}/{}",
        params.host,
        params.port,
        params.database
    );
    let res = crate::db::connect_mongodb(params).await.map_err(to_err);
    link_saved(&app, res, saved_id)
}

#[tauri::command]
pub async fn open_database(name: String, bytes: Vec<u8>) -> Result<ConnectionInfo, String> {
    crate::db::open_database(&DbKind::Sqlite, &name, Some(&bytes), Default::default())
        .await
        .map_err(to_err)
}

/// Open an existing database directly from its file path. Changes persist to
/// that file automatically. `guard`: the read only flag and environment label
/// (spec 0007); omitted means not read only, no label.
#[tauri::command]
pub async fn open_database_path(
    app: AppHandle,
    path: String,
    guard: Option<crate::api::ConnGuard>,
    saved_id: Option<String>,
) -> Result<ConnectionInfo, String> {
    let res = crate::db::open_database_path(&path, guard.unwrap_or_default())
        .await
        .map_err(to_err);
    link_saved(&app, res, saved_id)
}

/// Remember the real file a connection should save to. Returns the updated
/// info, whose `conn_key` follows the new file (spec 0032 AC-11).
#[tauri::command]
pub fn set_database_path(conn_id: String, path: String) -> Result<ConnectionInfo, String> {
    crate::db::set_database_path(&conn_id, &path).map_err(to_err)
}

/// Create a new, empty database and register a connection.
#[tauri::command]
pub async fn create_database(name: String) -> Result<ConnectionInfo, String> {
    crate::db::open_database(&DbKind::Sqlite, &name, None, Default::default())
        .await
        .map_err(to_err)
}

forward_cmd! {
    /// Close a connection and clean up its temp file.
    close_connection(conn_id: String) -> () => close_connection
}

forward_cmd! {
    /// Serialize the database back to bytes for save.
    save_database(conn_id: String) -> Vec<u8> => save_database
}
