//! Which saved entries set an open connection's AI access (spec 0030). Rust
//! records each connection's target at connect; every check matches it
//! against the saved entries and the strictest level wins. The webview's
//! saved name is only a hint for which entry to report, it never decides a
//! level. Every path that decides a level for an open connection comes here.

use super::access;
use super::settings::AiAccess;
use crate::api::DbKind;
use crate::db::ConnTarget;
use crate::local_connections::LocalConnMeta;

/// The one answer every caller uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub level: AiAccess,
    /// The entry Rust reports for this connection (AC-8).
    pub saved_name: Option<String>,
    /// Every matching entry and its own effective level, name ordered.
    pub matches: Vec<(String, AiAccess)>,
}

impl Resolved {
    pub fn matches_entry(&self, name: &str) -> bool {
        self.matches.iter().any(|(n, _)| n == name)
    }
}

/// Lower is stricter: Off, then Schema only, then Schema and results.
pub fn rank(a: AiAccess) -> u8 {
    match a {
        AiAccess::Off => 0,
        AiAccess::Schema => 1,
        AiAccess::SchemaResults => 2,
    }
}

fn kind_of(raw: &str) -> Option<DbKind> {
    serde_json::from_value(serde_json::Value::String(raw.to_lowercase())).ok()
}

/// The saved entry's target, normalized the same way as the live one.
pub fn target_of(meta: &LocalConnMeta) -> Option<ConnTarget> {
    let kind = kind_of(&meta.kind)?;
    if kind == DbKind::Sqlite {
        return meta
            .source_path
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(ConnTarget::file);
    }
    Some(ConnTarget::server(
        kind,
        &meta.host,
        meta.port,
        &meta.user,
        Some(&meta.database),
        meta.srv,
    ))
}

/// The resolution rule, pure: matches by target, strictest level, else the
/// live label's default; the hint names the entry only when it matches.
pub fn resolve_with(
    target: Option<&ConnTarget>,
    hint: Option<&str>,
    live_label: Option<&str>,
    saved: &[LocalConnMeta],
) -> Resolved {
    let mut matches: Vec<(String, AiAccess)> = match target {
        Some(t) => saved
            .iter()
            .filter(|m| target_of(m).as_ref() == Some(t))
            .map(|m| (m.name.clone(), access::effective(m.ai_access, live_label)))
            .collect(),
        None => Vec::new(),
    };
    matches.sort_by(|a, b| a.0.cmp(&b.0));
    let strictest = matches.iter().min_by_key(|(n, l)| (rank(*l), n.clone()));
    let level = strictest.map_or_else(|| access::label_default(live_label), |(_, l)| *l);
    let saved_name = match hint {
        Some(h) if matches.iter().any(|(n, _)| n == h) => Some(h.to_string()),
        _ => strictest.map(|(n, _)| n.clone()),
    };
    Resolved {
        level,
        saved_name,
        matches,
    }
}

/// A live connection with what Rust recorded at connect.
#[derive(Debug, Clone)]
pub struct LiveConn {
    pub info: crate::api::ConnectionInfo,
    pub target: Option<ConnTarget>,
    pub hint: Option<String>,
}

impl LiveConn {
    pub fn resolve(&self, saved: &[LocalConnMeta]) -> Resolved {
        resolve_with(
            self.target.as_ref(),
            self.hint.as_deref(),
            self.info.guard.env_label.as_deref(),
            saved,
        )
    }
}

/// The registry's record of a live connection, `None` once it's closed.
pub fn live_conn(conn_id: &str) -> Option<LiveConn> {
    let info = crate::db::connection_info(conn_id)?;
    let (target, hint) = crate::db::connection_link(conn_id)?;
    Some(LiveConn { info, target, hint })
}

/// Resolves a live connection from what the registry recorded. `None` once
/// the connection is closed.
pub fn resolve(conn_id: &str, saved: &[LocalConnMeta]) -> Option<Resolved> {
    live_conn(conn_id).map(|c| c.resolve(saved))
}

/// Whether a hint names an entry this connection matches. A hint that does
/// not is dropped with one warning that names neither host nor user (AC-5).
pub fn accept_hint(conn_id: &str, hint: Option<String>, saved: &[LocalConnMeta]) {
    let Some(hint) = hint.filter(|h| !h.trim().is_empty()) else {
        return;
    };
    let target = crate::db::connection_link(conn_id).and_then(|(t, _)| t);
    let ok = target.is_some_and(|t| {
        saved
            .iter()
            .any(|m| m.name == hint && target_of(m).as_ref() == Some(&t))
    });
    if ok {
        crate::db::set_saved_hint(conn_id, Some(hint));
    } else {
        log::warn!("dropped saved name hint {hint:?}: it does not match the opened connection");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(
        name: &str,
        kind: &str,
        host: &str,
        db: &str,
        level: Option<AiAccess>,
    ) -> LocalConnMeta {
        let mut m: LocalConnMeta = serde_json::from_value(serde_json::json!({
            "name": name, "kind": kind, "host": host, "port": 5432, "user": "u", "database": db
        }))
        .unwrap();
        m.ai_access = level;
        m
    }

    fn pg(host: &str, db: &str) -> ConnTarget {
        ConnTarget::server(DbKind::Postgres, host, 5432, "u", Some(db), false)
    }

    #[test]
    fn strictest_match_wins_and_the_matching_hint_names_it() {
        let saved = [
            entry(
                "Orders",
                "postgres",
                "h",
                "shop",
                Some(AiAccess::SchemaResults),
            ),
            entry(
                "Orders prod",
                "postgres",
                "h",
                "shop",
                Some(AiAccess::Schema),
            ),
            entry(
                "Other",
                "postgres",
                "elsewhere",
                "shop",
                Some(AiAccess::Off),
            ),
        ];
        let r = resolve_with(Some(&pg("h", "shop")), Some("Orders"), None, &saved);
        assert_eq!(r.level, AiAccess::Schema);
        assert_eq!(r.saved_name.as_deref(), Some("Orders"));
        assert_eq!(
            r.matches,
            vec![
                ("Orders".to_string(), AiAccess::SchemaResults),
                ("Orders prod".to_string(), AiAccess::Schema)
            ]
        );
    }

    #[test]
    fn without_a_matching_hint_the_strictest_entry_is_reported() {
        let saved = [
            entry("b", "postgres", "h", "shop", Some(AiAccess::Schema)),
            entry("a", "postgres", "h", "shop", Some(AiAccess::Schema)),
            entry("c", "postgres", "h", "shop", None),
        ];
        let r = resolve_with(Some(&pg("h", "shop")), Some("nope"), None, &saved);
        assert_eq!(r.saved_name.as_deref(), Some("a"));
        assert_eq!(r.level, AiAccess::Schema);
    }

    #[test]
    fn unset_entries_use_the_live_label() {
        let saved = [entry("x", "postgres", "h", "shop", None)];
        let r = resolve_with(Some(&pg("h", "shop")), None, Some("Production"), &saved);
        assert_eq!(r.level, AiAccess::Schema);
    }

    #[test]
    fn no_match_follows_the_label() {
        let r = resolve_with(Some(&pg("h", "shop")), None, Some("Production"), &[]);
        assert_eq!(r.level, AiAccess::Schema);
        assert_eq!(r.saved_name, None);
        let r = resolve_with(Some(&pg("h", "shop")), None, None, &[]);
        assert_eq!(r.level, AiAccess::SchemaResults);
    }

    #[test]
    fn no_target_matches_nothing() {
        let saved = [entry("x", "postgres", "h", "shop", Some(AiAccess::Off))];
        let r = resolve_with(None, Some("x"), None, &saved);
        assert_eq!(r.level, AiAccess::SchemaResults);
        assert!(r.matches.is_empty());
        assert_eq!(r.saved_name, None);
    }

    #[test]
    fn saved_targets_normalize_like_live_ones() {
        let mut doc = entry("doc", "documentdb", "Cluster.AWS", "d", Some(AiAccess::Off));
        doc.port = 27017;
        let live = ConnTarget::server(DbKind::Mongodb, "cluster.aws", 27017, "u", Some("d"), false);
        assert_eq!(
            resolve_with(Some(&live), None, None, &[doc]).level,
            AiAccess::Off
        );

        let mut my = entry("my", "mysql", "h", "", Some(AiAccess::Off));
        my.port = 3306;
        let live = ConnTarget::server(DbKind::Mysql, "h", 3306, "u", None, false);
        assert_eq!(
            resolve_with(Some(&live), None, None, &[my.clone()]).level,
            AiAccess::Off
        );
        let maria = ConnTarget::server(DbKind::Mariadb, "h", 3306, "u", None, false);
        assert!(resolve_with(Some(&maria), None, None, &[my])
            .matches
            .is_empty());
    }

    fn file_entry(name: &str, path: &str, level: AiAccess) -> LocalConnMeta {
        let mut m = entry(name, "sqlite", "", "", Some(level));
        m.source_path = Some(path.into());
        m
    }

    /// AC-5: a hint for an entry on another target is dropped and matching
    /// decides; a hint that matches is kept as the reported name (AC-8).
    #[tokio::test]
    async fn a_hint_only_names_and_a_wrong_one_is_dropped() {
        let dir = std::env::temp_dir().join(format!("dh-link-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.db").to_str().unwrap().to_string();
        let saved = [
            file_entry("mine", &path, AiAccess::Schema),
            file_entry("twin", &path, AiAccess::Schema),
            file_entry("loose", "/elsewhere.db", AiAccess::SchemaResults),
        ];
        let info = crate::db::open_database_path(&path, Default::default())
            .await
            .unwrap();

        accept_hint(&info.id, Some("loose".into()), &saved);
        let r = resolve(&info.id, &saved).unwrap();
        assert_eq!(r.level, AiAccess::Schema, "a wrong hint can't loosen it");
        assert_eq!(
            r.saved_name.as_deref(),
            Some("mine"),
            "strictest, then name order"
        );

        accept_hint(&info.id, Some("twin".into()), &saved);
        let r = resolve(&info.id, &saved).unwrap();
        assert_eq!(r.saved_name.as_deref(), Some("twin"));
        assert!(r.matches_entry("mine") && !r.matches_entry("loose"));

        crate::db::close_connection(&info.id).await.unwrap();
        assert!(resolve(&info.id, &saved).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AC-10: a database opened without a file matches nothing until it is
    /// given one, then that file's entry applies on the next check.
    #[tokio::test]
    async fn a_new_database_matches_once_it_has_a_file() {
        let saved = [file_entry("kept", "/dh-link-test/kept.db", AiAccess::Off)];
        let info = crate::db::open_database(&DbKind::Sqlite, "fresh", None, Default::default())
            .await
            .unwrap();
        let r = resolve(&info.id, &saved).unwrap();
        assert_eq!(r.level, AiAccess::SchemaResults);
        assert!(r.matches.is_empty());
        crate::db::set_database_path(&info.id, "/dh-link-test/kept.db").unwrap();
        assert_eq!(resolve(&info.id, &saved).unwrap().level, AiAccess::Off);
        crate::db::close_connection(&info.id).await.unwrap();
    }

    #[test]
    fn sqlite_entries_match_by_file() {
        let mut f = entry("local", "sqlite", "", "", Some(AiAccess::Off));
        f.source_path = Some("/tmp/a.db".into());
        let r = resolve_with(Some(&ConnTarget::file("/tmp/a.db")), None, None, &[f]);
        assert_eq!(r.level, AiAccess::Off);
        assert_eq!(r.saved_name.as_deref(), Some("local"));
    }
}
