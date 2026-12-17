//! What a live connection points at (spec 0030 AC-2): its server and
//! database, or its SQLite file. Recorded inside the connect functions, so a
//! registered connection never exists without it, and matched by the desktop
//! against saved entries to decide the AI access level. The target itself is
//! in memory only; its [`ConnTarget::key`] is the `conn_key` an unsaved
//! connection files its state under (spec 0032 AC-2), which stays on this
//! machine and never reaches a model provider.

use crate::api::DbKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnTarget {
    Server {
        kind: DbKind,
        host: String,
        port: u16,
        user: String,
        database: Option<String>,
        srv: bool,
    },
    File {
        path: String,
    },
}

impl ConnTarget {
    /// A server target, normalized so a saved entry and a live connection to
    /// the same database compare equal: DocumentDB counts as MongoDB, the host
    /// is trimmed and lowercased, an empty database is none, and an SRV
    /// connection's port is ignored (the seedlist decides it).
    pub fn server(
        kind: DbKind,
        host: &str,
        port: u16,
        user: &str,
        database: Option<&str>,
        srv: bool,
    ) -> Self {
        let kind = match kind {
            DbKind::DocumentDb => DbKind::Mongodb,
            k => k,
        };
        let srv = srv && kind == DbKind::Mongodb;
        let database = database
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_string);
        ConnTarget::Server {
            kind,
            host: host.trim().to_lowercase(),
            port: if srv { 0 } else { port },
            user: user.to_string(),
            database,
            srv,
        }
    }

    pub fn file(path: &str) -> Self {
        ConnTarget::File {
            path: path.to_string(),
        }
    }

    /// The target key (spec 0032): `<kind>:<user>@<host>:<port>/<database>`
    /// for a server, `mongodb+srv:<user>@<host>/<database>` for an SRV
    /// connection (the port is not part of its target), `sqlite:<path>` for
    /// a file. Built from the normalized fields, so two connections that
    /// compare equal always get the same key.
    pub fn key(&self) -> String {
        match self {
            ConnTarget::File { path } => format!("sqlite:{path}"),
            ConnTarget::Server {
                kind,
                host,
                port,
                user,
                database,
                srv,
            } => {
                let db = database.as_deref().unwrap_or("");
                if *srv {
                    format!("mongodb+srv:{user}@{host}/{db}")
                } else {
                    format!("{}:{user}@{host}:{port}/{db}", kind_name(*kind))
                }
            }
        }
    }
}

/// The wire name of a kind (`postgres`, `mysql`, …), as serde writes it.
pub(crate) fn kind_name(kind: DbKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documentdb_counts_as_mongodb() {
        assert_eq!(
            ConnTarget::server(DbKind::DocumentDb, "h", 27017, "u", Some("d"), false),
            ConnTarget::server(DbKind::Mongodb, "h", 27017, "u", Some("d"), false),
        );
    }

    #[test]
    fn host_case_and_empty_database_normalize() {
        assert_eq!(
            ConnTarget::server(
                DbKind::Mysql,
                " DB.Example.com ",
                3306,
                "u",
                Some(""),
                false
            ),
            ConnTarget::server(DbKind::Mysql, "db.example.com", 3306, "u", None, false),
        );
    }

    #[test]
    fn mysql_and_mariadb_stay_distinct() {
        assert_ne!(
            ConnTarget::server(DbKind::Mysql, "h", 3306, "u", None, false),
            ConnTarget::server(DbKind::Mariadb, "h", 3306, "u", None, false),
        );
    }

    #[test]
    fn keys_name_the_full_target() {
        let key = |k, host, port, db: Option<&str>, srv| {
            ConnTarget::server(k, host, port, "alice", db, srv).key()
        };
        assert_eq!(
            key(DbKind::Postgres, "DB.Example.com", 5432, Some("orders"), false),
            "postgres:alice@db.example.com:5432/orders"
        );
        assert_eq!(
            key(DbKind::Mysql, "localhost", 3306, None, false),
            "mysql:alice@localhost:3306/"
        );
        assert_eq!(
            key(DbKind::Mariadb, "localhost", 3306, Some(""), false),
            "mariadb:alice@localhost:3306/"
        );
        assert_eq!(
            key(DbKind::Mongodb, "h", 27017, Some("d"), false),
            "mongodb:alice@h:27017/d"
        );
        assert_eq!(
            key(DbKind::DocumentDb, "h", 27017, Some("d"), false),
            "mongodb:alice@h:27017/d"
        );
        assert_eq!(
            key(DbKind::Mongodb, "Cluster0.example.net", 27017, Some("orders"), true),
            "mongodb+srv:alice@cluster0.example.net/orders"
        );
        assert_eq!(
            ConnTarget::file("/Users/you/data/app.db").key(),
            "sqlite:/Users/you/data/app.db"
        );
    }

    #[test]
    fn srv_ignores_the_port_and_user_is_exact() {
        assert_eq!(
            ConnTarget::server(DbKind::Mongodb, "c.net", 27017, "u", Some("d"), true),
            ConnTarget::server(DbKind::Mongodb, "c.net", 1, "u", Some("d"), true),
        );
        assert_ne!(
            ConnTarget::server(DbKind::Postgres, "h", 5432, "U", Some("d"), false),
            ConnTarget::server(DbKind::Postgres, "h", 5432, "u", Some("d"), false),
        );
    }
}
