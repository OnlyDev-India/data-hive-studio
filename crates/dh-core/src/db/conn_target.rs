//! What a live connection points at (spec 0030 AC-2): its server and
//! database, or its SQLite file. Recorded inside the connect functions, so a
//! registered connection never exists without it, and matched by the desktop
//! against saved entries to decide the AI access level. In memory only:
//! never serialized, never sent to the webview or a model provider.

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
