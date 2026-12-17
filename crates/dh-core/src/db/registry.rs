use crate::db::MongoAdapter;
use crate::db::MongoParams;
use crate::db::PgAdapter;
use crate::db::PgParams;
use crate::db::{MySqlAdapter, MySqlParams};
use crate::db::SqliteAdapter;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use crate::api::{ConnGuard, ConnectionInfo, DbKind};
use super::adapter::DbAdapter;
use super::conn_target::ConnTarget;
use super::types::{DbError, DbResult};

/// All live connections, keyed by connection id. Adapters are `Arc`-shared so
/// they can be cloned out of the registry before awaiting sqlx operations.
pub(super) struct Registry {
    connections: HashMap<String, Entry>,
}

/// One live connection. `target` is what it points at (spec 0030), set at
/// connect for every server connection and every SQLite file; `None` for a
/// database opened from bytes or newly created until it gets a file.
/// `saved_hint` is the `id` of the saved entry the connection was opened
/// from, kept only once its target matches (spec 0032 AC-7): it names the
/// entry, it never decides an access level. `info.conn_key` is the one key
/// its state is filed under (spec 0032 AC-2).
struct Entry {
    info: ConnectionInfo,
    adapter: Arc<dyn DbAdapter>,
    target: Option<ConnTarget>,
    saved_hint: Option<String>,
}

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

fn registry() -> &'static Mutex<Registry> {
    REGISTRY.get_or_init(|| Mutex::new(Registry {
        connections: HashMap::new(),
    }))
}

/// The key state was filed under before spec 0032: `sqlite:<path>` for a
/// SQLite file, else `<kind>:<name>`. Only ever a claim key (AC-8), never
/// written: it can't tell two servers with a same named database apart.
pub fn legacy_key(info: &ConnectionInfo) -> String {
    if info.kind == DbKind::Sqlite {
        if let Some(p) = &info.source_path {
            return format!("sqlite:{p}");
        }
    }
    format!("{}:{}", super::conn_target::kind_name(info.kind), info.name)
}

/// Resolve a live `conn_id` to its stable key, the `conn_key` stored at
/// connect — registered with `activity::set_conn_key_resolver` at host
/// startup so every logged entry can be matched across reconnects. `None`
/// once the connection's gone, or for a connection with no target.
pub fn connection_stable_key(conn_id: &str) -> Option<String> {
    registry()
        .lock()
        .unwrap()
        .connections
        .get(conn_id)
        .and_then(|e| e.info.conn_key.clone())
}

/// Replace a live connection's `conn_key` (the desktop links it to a saved
/// entry after connect, spec 0032 AC-7). A no op once it's closed.
pub fn set_conn_key(conn_id: &str, key: Option<String>) {
    if let Some(e) = registry().lock().unwrap().connections.get_mut(conn_id) {
        e.info.conn_key = key;
    }
}

/// A live connection's info (kind, name, guard), `None` once it's closed.
/// The desktop assistant reads the engine and read only flag from here.
pub fn connection_info(conn_id: &str) -> Option<ConnectionInfo> {
    registry()
        .lock()
        .unwrap()
        .connections
        .get(conn_id)
        .map(|e| e.info.clone())
}

/// What Rust recorded about a live connection's origin (spec 0030): its
/// target and the saved entry `id` hint. `None` once it's closed.
pub fn connection_link(conn_id: &str) -> Option<(Option<ConnTarget>, Option<String>)> {
    registry()
        .lock()
        .unwrap()
        .connections
        .get(conn_id)
        .map(|e| (e.target.clone(), e.saved_hint.clone()))
}

/// The ids of every live connection.
pub fn open_connection_ids() -> Vec<String> {
    registry().lock().unwrap().connections.keys().cloned().collect()
}

/// Records the `id` of the saved entry a connection was opened from (a
/// naming hint, spec 0030 AC-8, by id since spec 0032). A no op once the
/// connection is closed.
pub fn set_saved_hint(conn_id: &str, id: Option<String>) {
    if let Some(e) = registry().lock().unwrap().connections.get_mut(conn_id) {
        e.saved_hint = id.filter(|n| !n.trim().is_empty());
    }
}

/// Open (or create) a database and register a connection in the registry.
pub async fn open_database(
    kind: &DbKind,
    name: &str,
    bytes: Option<&[u8]>,
    guard: ConnGuard,
) -> DbResult<ConnectionInfo> {
    let t = std::time::Instant::now();
    let adapter: Arc<dyn DbAdapter> = match kind {
        DbKind::Sqlite => Arc::new(SqliteAdapter::open(name, bytes, &guard).await?),
        DbKind::Postgres => return Err(DbError::Unsupported(*kind)),
        DbKind::Mysql | DbKind::Mariadb => return Err(DbError::Unsupported(*kind)),
        DbKind::Mongodb => return Err(DbError::Unsupported(*kind)),
        DbKind::DocumentDb => return Err(DbError::Unsupported(*kind)),
    };
    let info = ConnectionInfo {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_string(),
        kind: *kind,
        source_path: None,
        server: None,
        guard,
        conn_key: None,
        claim_keys: Vec::new(),
    };
    // Register BEFORE logging, so the resolver can already find it and this
    // very first entry gets a `conn_key` too.
    let info = insert_connection(info, adapter, None);
    crate::activity::log_ok_origin(&info.id, "connect", &format!("sqlite:{name}"), t, 0, "app");
    Ok(info)
}

/// Open a database directly at `path` and register a connection. The file on
/// disk becomes the database, so all changes persist in place automatically.
pub async fn open_database_path(path: &str, guard: ConnGuard) -> DbResult<ConnectionInfo> {
    let t = std::time::Instant::now();
    let p = std::path::Path::new(path);
    let adapter: Arc<dyn DbAdapter> = Arc::new(SqliteAdapter::open_at(p, &guard).await?);
    let name = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("database")
        .to_string();
    let info = ConnectionInfo {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        kind: DbKind::Sqlite,
        source_path: Some(path.to_string()),
        server: None,
        guard,
        conn_key: None,
        claim_keys: Vec::new(),
    };
    let info = insert_connection(info, adapter, Some(ConnTarget::file(path)));
    crate::activity::log_ok_origin(&info.id, "connect", &format!("sqlite:{}", path), t, 0, "app");
    Ok(info)
}

/// Remember the real file a connection should save to (set after the user
/// exports a newly-created database for the first time). Subsequent saves then
/// write to that path without asking again. Returns the updated info: an
/// unsaved connection's `conn_key` follows the new file, a saved one keeps
/// its `saved:<id>` (spec 0032 AC-11).
pub fn set_database_path(conn_id: &str, path: &str) -> DbResult<ConnectionInfo> {
    let mut reg = registry().lock().unwrap();
    let e = reg
        .connections
        .get_mut(conn_id)
        .ok_or_else(|| DbError::NotFound(conn_id.to_string()))?;
    e.info.source_path = Some(path.to_string());
    // Its file is now its target (spec 0030 AC-10).
    let target = ConnTarget::file(path);
    let saved = e.info.conn_key.as_deref().is_some_and(|k| k.starts_with("saved:"));
    if !saved {
        e.info.conn_key = Some(target.key());
    }
    e.target = Some(target);
    Ok(e.info.clone())
}

/// Registers a connection with its target key as `conn_key` (spec 0032
/// AC-2, AC-14; the desktop may relink it to a saved entry afterwards) and
/// returns the info as stored.
fn insert_connection(
    mut info: ConnectionInfo,
    adapter: Arc<dyn DbAdapter>,
    target: Option<ConnTarget>,
) -> ConnectionInfo {
    info.conn_key = target.as_ref().map(ConnTarget::key);
    info.claim_keys = Vec::new();
    registry().lock().unwrap().connections.insert(
        info.id.clone(),
        Entry { info: info.clone(), adapter, target, saved_hint: None },
    );
    info
}

/// Close a connection, merge any pending WAL changes into the database file,
/// and clean up the WAL/shared-memory side files. Real user files are never
/// deleted — only temp copies for freshly-created databases.
pub async fn close_connection(conn_id: &str) -> DbResult<()> {
    let t = std::time::Instant::now();
    // Logged BEFORE removing from the registry — the conn_key resolver
    // looks the connection up by id, and can't find one that's already
    // gone, so this would otherwise be the one entry per session that never
    // gets a `conn_key`.
    crate::activity::log_ok_origin(conn_id, "disconnect", "connection closed", t, 0, "app");
    let adapter = registry()
        .lock()
        .unwrap()
        .connections
        .remove(conn_id)
        .map(|e| e.adapter);
    if let Some(adapter) = adapter {
        // Adapter-specific teardown: WAL merge + file cleanup for SQLite,
        // plain pool close for network databases.
        adapter.close().await;
    }
    Ok(())
}

/// Close every live connection — called on desktop app shutdown so PG pools
/// are dropped cleanly instead of relying on process exit.
pub async fn close_all() {
    let adapters: Vec<Arc<dyn DbAdapter>> = registry()
        .lock()
        .unwrap()
        .connections
        .drain()
        .map(|(_, e)| e.adapter)
        .collect();
    for a in adapters {
        a.close().await;
    }
}

/// The adapter behind a live connection, for callers that hold two at once.
pub(super) fn adapter_of(conn_id: &str) -> DbResult<Arc<dyn DbAdapter>> {
    registry()
        .lock()
        .unwrap()
        .connections
        .get(conn_id)
        .map(|e| e.adapter.clone())
        .ok_or_else(|| DbError::NotFound(conn_id.to_string()))
}

pub(super) async fn with_connection<T, F, Fut>(conn_id: &str, f: F) -> DbResult<T>
where
    F: FnOnce(Arc<dyn DbAdapter>) -> Fut,
    Fut: std::future::Future<Output = DbResult<T>>,
{
    let adapter = registry()
        .lock()
        .unwrap()
        .connections
        .get(conn_id)
        .map(|e| e.adapter.clone())
        .ok_or_else(|| DbError::NotFound(conn_id.to_string()))?;
    f(adapter).await
}

/// Connect to a PostgreSQL server and register the connection.
pub async fn connect_postgres(params: PgParams) -> DbResult<ConnectionInfo> {
    let t = std::time::Instant::now();
    let conn_id = uuid::Uuid::new_v4().to_string();
    let label = format!("{}@{}", params.user, params.database);
    let target = ConnTarget::server(
        DbKind::Postgres,
        &params.host,
        params.port,
        &params.user,
        Some(&params.database),
        false,
    );
    match PgAdapter::connect(&params).await {
        Ok(adapter) => {
            let info = ConnectionInfo {
                id: conn_id,
                name: params.database.clone(),
                kind: DbKind::Postgres,
                source_path: None,
                server: None,
                guard: params.guard.clone(),
                conn_key: None,
                claim_keys: Vec::new(),
            };
            // Register BEFORE logging, so the resolver can already find it
            // and this very first entry gets a `conn_key` too.
            let info = insert_connection(info, Arc::new(adapter) as Arc<dyn DbAdapter>, Some(target));
            crate::activity::log_ok_origin(&info.id, "connect", &label, t, 0, "app");
            Ok(info)
        }
        Err(e) => {
            crate::activity::log_err_origin(&conn_id, "connect", &label, t, &e, "app");
            Err(e)
        }
    }
}

/// Connect to a MySQL or MariaDB server and register the connection (spec
/// 0025). `kind` is the picker entry (`Mysql` or `Mariadb`), kept for the
/// label and icon; the adapter follows the server it detects.
pub async fn connect_mysql(params: MySqlParams, kind: DbKind) -> DbResult<ConnectionInfo> {
    if !matches!(kind, DbKind::Mysql | DbKind::Mariadb) {
        return Err(DbError::InvalidOperation(format!("{} is not a MySQL connection kind", kind.pretty())));
    }
    let t = std::time::Instant::now();
    let conn_id = uuid::Uuid::new_v4().to_string();
    // The tab and sidebar name: the database when set, else `user@host`, so
    // a server level connection never shows an empty name.
    let name = params
        .database
        .clone()
        .unwrap_or_else(|| format!("{}@{}", params.user, params.host));
    let label = format!("{}@{}:{}/{}", params.user, params.host, params.port, params.database.as_deref().unwrap_or(""));
    let target = ConnTarget::server(kind, &params.host, params.port, &params.user, params.database.as_deref(), false);
    match MySqlAdapter::connect(&params).await {
        Ok(adapter) => {
            let info = ConnectionInfo {
                id: conn_id,
                name,
                kind,
                source_path: None,
                server: Some(adapter.server().descriptor()),
                guard: params.guard.clone(),
                conn_key: None,
                claim_keys: Vec::new(),
            };
            let info = insert_connection(info, Arc::new(adapter) as Arc<dyn DbAdapter>, Some(target));
            crate::activity::log_ok_origin(&info.id, "connect", &label, t, 0, "app");
            Ok(info)
        }
        Err(e) => {
            crate::activity::log_err_origin(&conn_id, "connect", &label, t, &e, "app");
            Err(e)
        }
    }
}

/// Connect to a MongoDB server and register the connection.
pub async fn connect_mongodb(params: MongoParams) -> DbResult<ConnectionInfo> {
    let t = std::time::Instant::now();
    let conn_id = uuid::Uuid::new_v4().to_string();
    let label = format!("{}@{}/{}", params.user, params.host, params.database);
    let target = ConnTarget::server(
        DbKind::Mongodb,
        &params.host,
        params.port,
        &params.user,
        Some(&params.database),
        params.srv,
    );
    match MongoAdapter::connect(&params).await {
        Ok(adapter) => {
            let info = ConnectionInfo {
                id: conn_id,
                name: params.database.clone(),
                kind: DbKind::Mongodb,
                source_path: None,
                server: None,
                guard: params.guard.clone(),
                conn_key: None,
                claim_keys: Vec::new(),
            };
            // Register BEFORE logging, so the resolver can already find it
            // and this very first entry gets a `conn_key` too.
            let info = insert_connection(info, Arc::new(adapter) as Arc<dyn DbAdapter>, Some(target));
            crate::activity::log_ok_origin(&info.id, "connect", &label, t, 0, "app");
            Ok(info)
        }
        Err(e) => {
            crate::activity::log_err_origin(&conn_id, "connect", &label, t, &e, "app");
            Err(e)
        }
    }
}
