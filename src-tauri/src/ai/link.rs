//! Which saved entries set an open connection's AI access (spec 0030). Rust
//! records each connection's target at connect; every check matches it
//! against the saved entries and the strictest level wins. The webview's
//! saved entry `id` is only a hint for which entry to report, it never
//! decides a level. Every path that decides a level for an open connection
//! comes here. The same verified link picks the `conn_key` a connection's
//! state is filed under (spec 0032).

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

/// The saved entries whose target is `target`, none without one.
fn matching<'a>(target: Option<&ConnTarget>, saved: &'a [LocalConnMeta]) -> Vec<&'a LocalConnMeta> {
    match target {
        Some(t) => saved
            .iter()
            .filter(|m| target_of(m).as_ref() == Some(t))
            .collect(),
        None => Vec::new(),
    }
}

/// The resolution rule, pure: matches by target, strictest level, else the
/// live label's default; the hint (a saved entry `id`) names the entry only
/// when it matches.
pub fn resolve_with(
    target: Option<&ConnTarget>,
    hint: Option<&str>,
    live_label: Option<&str>,
    saved: &[LocalConnMeta],
) -> Resolved {
    let found = matching(target, saved);
    let mut matches: Vec<(String, AiAccess)> = found
        .iter()
        .map(|m| (m.name.clone(), access::effective(m.ai_access, live_label)))
        .collect();
    matches.sort_by(|a, b| a.0.cmp(&b.0));
    let strictest = matches.iter().min_by_key(|(n, l)| (rank(*l), n.clone()));
    let level = strictest.map_or_else(|| access::label_default(live_label), |(_, l)| *l);
    let hinted = hint.and_then(|h| found.iter().find(|m| m.id == h));
    let saved_name = match hinted {
        Some(m) => Some(m.name.clone()),
        None => strictest.map(|(n, _)| n.clone()),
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

/// Keeps a hint (a saved entry `id`) only when that entry's target is the
/// one this connection opened. A hint that does not match, or names no
/// entry, is dropped with one warning that names neither host nor user
/// (spec 0030 AC-5, spec 0032 AC-9). Returns the kept id.
pub fn accept_hint(conn_id: &str, hint: Option<String>, saved: &[LocalConnMeta]) -> Option<String> {
    let hint = hint.filter(|h| !h.trim().is_empty())?;
    let target = crate::db::connection_link(conn_id).and_then(|(t, _)| t);
    let ok = matching(target.as_ref(), saved).iter().any(|m| m.id == hint);
    if ok {
        crate::db::set_saved_hint(conn_id, Some(hint.clone()));
        Some(hint)
    } else {
        log::warn!("dropped a saved connection hint: it does not match the opened connection");
        None
    }
}

/// The `conn_key` and ordered `claim_keys` for a connection (spec 0032 AC-2,
/// AC-7), pure. The entry is the hinted one when its target matches, else
/// the only saved entry on the target; none or several give the target key.
/// No target gives no key and no claims.
pub fn resolve_key(
    target: Option<&ConnTarget>,
    hint_id: Option<&str>,
    saved: &[LocalConnMeta],
    legacy: &str,
) -> (Option<String>, Vec<String>) {
    let Some(t) = target else {
        return (None, Vec::new());
    };
    let found = matching(Some(t), saved);
    let entry = hint_id
        .and_then(|h| found.iter().find(|m| m.id == h))
        .or(match found.as_slice() {
            [only] => Some(only),
            _ => None,
        })
        .filter(|m| !m.id.is_empty());
    let target_key = t.key();
    let (key, candidates) = match entry {
        Some(m) => (format!("saved:{}", m.id), vec![target_key, legacy.to_string()]),
        None => (target_key, vec![legacy.to_string()]),
    };
    let mut claims: Vec<String> = Vec::new();
    for c in candidates {
        if c != key && !claims.contains(&c) {
            claims.push(c);
        }
    }
    (Some(key), claims)
}

/// Links a just opened connection to its saved entry (spec 0032): keeps a
/// matching hint, works out its `conn_key` and `claim_keys`, stores the key
/// in the registry and moves activity history filed under a claim key to it
/// (AC-8). Returns the info to hand the webview, and whether the activity
/// log changed (the caller saves it).
pub fn link_saved(
    mut info: crate::api::ConnectionInfo,
    hint: Option<String>,
    saved: &[LocalConnMeta],
) -> (crate::api::ConnectionInfo, bool) {
    let kept = accept_hint(&info.id, hint, saved);
    let target = crate::db::connection_link(&info.id).and_then(|(t, _)| t);
    let legacy = crate::db::legacy_key(&info);
    let (key, claims) = resolve_key(target.as_ref(), kept.as_deref(), saved, &legacy);
    crate::db::set_conn_key(&info.id, key.clone());
    let moved = match &key {
        Some(k) => crate::activity::claim(k, &claims, &info.id),
        None => false,
    };
    info.conn_key = key;
    info.claim_keys = claims;
    (info, moved)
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
            "id": format!("id-{name}"),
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
        let r = resolve_with(Some(&pg("h", "shop")), Some("id-Orders"), None, &saved);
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
        let r = resolve_with(None, Some("id-x"), None, &saved);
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

        assert_eq!(accept_hint(&info.id, Some("id-loose".into()), &saved), None);
        assert_eq!(accept_hint(&info.id, Some("id-ghost".into()), &saved), None);
        let r = resolve(&info.id, &saved).unwrap();
        assert_eq!(r.level, AiAccess::Schema, "a wrong hint can't loosen it");
        assert_eq!(
            r.saved_name.as_deref(),
            Some("mine"),
            "strictest, then name order"
        );

        assert_eq!(
            accept_hint(&info.id, Some("id-twin".into()), &saved).as_deref(),
            Some("id-twin")
        );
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

    /// Spec 0032 AC-2, AC-7, AC-9: which key a connection is filed under.
    #[test]
    fn resolve_key_prefers_a_matching_hint_then_a_sole_match() {
        let t = pg("h", "shop");
        let tk = "postgres:u@h:5432/shop";
        let one = [entry("A", "postgres", "h", "shop", None), entry("Z", "postgres", "x", "shop", None)];
        let (k, c) = resolve_key(Some(&t), Some("id-A"), &one, "postgres:shop");
        assert_eq!(k.as_deref(), Some("saved:id-A"));
        assert_eq!(c, vec![tk.to_string(), "postgres:shop".to_string()]);

        // A hint for another target's entry falls back to the sole match.
        let (k, _) = resolve_key(Some(&t), Some("id-Z"), &one, "postgres:shop");
        assert_eq!(k.as_deref(), Some("saved:id-A"));

        // Two entries on the target and no hint: the target key.
        let two = [entry("A", "postgres", "h", "shop", None), entry("B", "postgres", "h", "shop", None)];
        let (k, c) = resolve_key(Some(&t), None, &two, "postgres:shop");
        assert_eq!(k.as_deref(), Some(tk));
        assert_eq!(c, vec!["postgres:shop".to_string()]);
        // ...and a hint picks between them.
        let (k, _) = resolve_key(Some(&t), Some("id-B"), &two, "postgres:shop");
        assert_eq!(k.as_deref(), Some("saved:id-B"));

        // No saved entry: the target key.
        let (k, _) = resolve_key(Some(&t), None, &[], "postgres:shop");
        assert_eq!(k.as_deref(), Some(tk));

        // No target: nothing.
        assert_eq!(resolve_key(None, Some("id-A"), &one, "x"), (None, Vec::new()));
    }

    #[test]
    fn claim_keys_drop_the_key_and_repeats() {
        // An unsaved SQLite file: its target key is its legacy key.
        let t = ConnTarget::file("/a.db");
        let (k, c) = resolve_key(Some(&t), None, &[], "sqlite:/a.db");
        assert_eq!(k.as_deref(), Some("sqlite:/a.db"));
        assert!(c.is_empty());
        // A saved one claims the shared key once.
        let f = file_entry("f", "/a.db", AiAccess::Schema);
        let (k, c) = resolve_key(Some(&t), None, &[f], "sqlite:/a.db");
        assert_eq!(k.as_deref(), Some("saved:id-f"));
        assert_eq!(c, vec!["sqlite:/a.db".to_string()]);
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
