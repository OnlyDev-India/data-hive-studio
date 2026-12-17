//! The app state block (spec 0029 AC-7): what the agent may know about the
//! app, sent with every message. The webview reports its open connections
//! and tabs; Rust adds the saved connections, applies each one's access
//! level (an Off connection is left out entirely, AC-8) and renders the
//! block. Tools resolve a `connection` name against the same picture.
//!
//! Never in here: editor text, grid values, hosts, users or credentials.

use crate::ai::access;
use crate::ai::link::LiveConn;
use crate::ai::settings::AiAccess;
use crate::api::DbKind;
use crate::local_connections::LocalConnMeta;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// About 1,000 tokens: past this, tabs are listed as counts.
const MAX_CHARS: usize = 4000;

/// What the webview reports with each message.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AppStateIn {
    #[serde(default)]
    pub active_conn_id: Option<String>,
    #[serde(default)]
    pub open: Vec<OpenConnIn>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OpenConnIn {
    pub conn_id: String,
    /// The database of its active tab, else its own.
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub tabs: Vec<TabIn>,
    #[serde(default)]
    pub active_tab: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TabIn {
    pub id: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub object: Option<String>,
    #[serde(default)]
    pub agent: bool,
}

/// One connection the assistant may see.
#[derive(Debug, Clone, PartialEq)]
pub struct Visible {
    /// The name the agent uses: the app's name, or `name (engine, n)`
    /// when two visible connections share it.
    pub label: String,
    pub name: String,
    pub conn_id: Option<String>,
    pub saved_name: Option<String>,
    pub kind: Option<DbKind>,
    pub engine: String,
    pub env_label: Option<String>,
    pub access: AiAccess,
    pub read_only: bool,
    pub database: Option<String>,
    pub tabs: Vec<TabIn>,
    pub active_tab: Option<String>,
}

impl Visible {
    pub fn is_open(&self) -> bool {
        self.conn_id.is_some()
    }

    pub fn is_mongo(&self) -> bool {
        matches!(self.kind, Some(DbKind::Mongodb | DbKind::DocumentDb))
    }
}

/// The app as the agent may see it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picture {
    pub conns: Vec<Visible>,
    /// Index into `conns` of the active connection.
    pub active: Option<usize>,
}

fn kind_of(raw: &str) -> Option<DbKind> {
    serde_json::from_value(serde_json::Value::String(raw.to_lowercase())).ok()
}

/// Builds the picture from the webview's report, the saved connections
/// and Rust's record of each live connection, dropping every connection at
/// Off. An open connection's level and saved name come from matching its
/// recorded target (spec 0030), never from anything the webview sends.
pub fn build(
    input: &AppStateIn,
    saved: &[LocalConnMeta],
    live: impl Fn(&str) -> Option<LiveConn>,
) -> Picture {
    let mut conns: Vec<Visible> = Vec::new();
    let mut active = None;
    // Saved entries an open connection matches, listed once as open (AC-7),
    // whether or not that connection is visible.
    let mut open_entries: Vec<String> = Vec::new();
    for o in &input.open {
        let Some(conn) = live(&o.conn_id) else {
            continue;
        };
        let info = &conn.info;
        let resolved = conn.resolve(saved);
        open_entries.extend(resolved.matches.iter().map(|(n, _)| n.clone()));
        let level = resolved.level;
        if level == AiAccess::Off {
            continue;
        }
        if input.active_conn_id.as_deref() == Some(o.conn_id.as_str()) {
            active = Some(conns.len());
        }
        conns.push(Visible {
            label: info.name.clone(),
            name: info.name.clone(),
            conn_id: Some(o.conn_id.clone()),
            saved_name: resolved.saved_name.clone(),
            kind: Some(info.kind),
            engine: info.kind.pretty().to_string(),
            env_label: info.guard.env_label.clone(),
            access: level,
            read_only: info.guard.read_only,
            database: o.database.clone(),
            tabs: o.tabs.clone(),
            active_tab: o.active_tab.clone(),
        });
    }
    for m in saved {
        if open_entries.contains(&m.name) {
            continue;
        }
        let level = access::effective(m.ai_access, m.guard.env_label.as_deref());
        if level == AiAccess::Off {
            continue;
        }
        let kind = kind_of(&m.kind);
        conns.push(Visible {
            label: m.name.clone(),
            name: m.name.clone(),
            conn_id: None,
            saved_name: Some(m.name.clone()),
            kind,
            engine: kind.map_or_else(|| m.kind.clone(), |k| k.pretty().to_string()),
            env_label: m.guard.env_label.clone(),
            access: level,
            read_only: m.guard.read_only,
            database: None,
            tabs: Vec::new(),
            active_tab: None,
        });
    }
    // Two visible connections with one name: tell them apart.
    let names: Vec<String> = conns.iter().map(|c| c.name.clone()).collect();
    let mut seen: std::collections::HashMap<String, usize> = Default::default();
    for c in conns.iter_mut() {
        if names.iter().filter(|n| **n == c.name).count() > 1 {
            let n = seen.entry(c.name.clone()).or_insert(0);
            *n += 1;
            c.label = format!("{} ({}, {n})", c.name, c.engine);
        }
    }
    Picture { conns, active }
}

fn access_text(a: AiAccess) -> &'static str {
    match a {
        AiAccess::SchemaResults => "schema and results",
        _ => "schema only",
    }
}

/// The fenced block prepended to each message.
pub fn render(p: &Picture) -> String {
    let full = render_with(p, true);
    let body = if full.len() > MAX_CHARS {
        render_with(p, false)
    } else {
        full
    };
    format!("```app-state\n{body}```")
}

fn render_with(p: &Picture, tabs: bool) -> String {
    let mut s = String::new();
    if p.conns.is_empty() {
        s.push_str("No connections are visible to you.\n");
        return s;
    }
    match p.active.and_then(|i| p.conns.get(i)) {
        Some(c) => {
            let _ = write!(s, "Active connection: {}", c.label);
            if let Some(db) = &c.database {
                let _ = write!(s, ", database {db}");
            }
            s.push('\n');
        }
        None => s.push_str("Active connection: none (home screen)\n"),
    }
    s.push_str("Connections:\n");
    for c in &p.conns {
        let _ = write!(
            s,
            "- {} · {} · {}",
            c.label,
            c.engine,
            access_text(c.access)
        );
        if let Some(l) = &c.env_label {
            let _ = write!(s, " · label {l}");
        }
        if c.read_only {
            s.push_str(" · read only");
        }
        s.push_str(if c.is_open() {
            " · open\n"
        } else {
            " · not open\n"
        });
        if !c.is_open() || c.tabs.is_empty() {
            continue;
        }
        if !tabs {
            let _ = writeln!(s, "  {} open tabs", c.tabs.len());
            continue;
        }
        for t in &c.tabs {
            let _ = write!(s, "  - tab {} · {} · {}", t.id, t.kind, t.title);
            if let Some(o) = t.object.as_deref().filter(|o| *o != t.title) {
                let _ = write!(s, " · {o}");
            }
            if t.agent {
                s.push_str(" · agent tab");
            }
            if c.active_tab.as_deref() == Some(t.id.as_str()) {
                s.push_str(" · active");
            }
            s.push('\n');
        }
    }
    s
}

/// The connection a tool call names, else the active one.
pub fn resolve<'a>(p: &'a Picture, connection: Option<&str>) -> Result<&'a Visible, String> {
    match connection.map(str::trim).filter(|c| !c.is_empty()) {
        Some(name) => p
            .conns
            .iter()
            .find(|c| c.label == name)
            .or_else(|| {
                let mut same = p.conns.iter().filter(|c| c.name == name);
                match (same.next(), same.next()) {
                    (Some(c), None) => Some(c),
                    _ => None,
                }
            })
            .ok_or_else(|| format!("No connection named {name}")),
        None => p
            .active
            .and_then(|i| p.conns.get(i))
            .ok_or_else(|| "No connection is active. Name one from the app state.".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ConnGuard, ConnectionInfo};
    use crate::db::ConnTarget;

    /// A live Postgres connection to database `name` on the saved host.
    fn info(id: &str, name: &str, label: Option<&str>) -> LiveConn {
        LiveConn {
            info: conn_info(id, name, label),
            target: Some(ConnTarget::server(
                DbKind::Postgres,
                "secret-host",
                5432,
                "secret-user",
                Some(name),
                false,
            )),
            hint: None,
        }
    }

    fn conn_info(id: &str, name: &str, label: Option<&str>) -> ConnectionInfo {
        ConnectionInfo {
            id: id.into(),
            name: name.into(),
            kind: DbKind::Postgres,
            source_path: None,
            server: None,
            conn_key: None,
            claim_keys: Vec::new(),
            guard: ConnGuard {
                env_label: label.map(str::to_string),
                ..Default::default()
            },
        }
    }

    fn meta(name: &str, kind: &str, access: Option<AiAccess>) -> LocalConnMeta {
        let mut m: LocalConnMeta = serde_json::from_value(serde_json::json!({
            "name": name, "kind": kind, "host": "secret-host", "port": 5432, "user": "secret-user", "database": name
        }))
        .unwrap();
        m.ai_access = access;
        m
    }

    fn open(id: &str) -> OpenConnIn {
        OpenConnIn {
            conn_id: id.into(),
            database: Some("shop".into()),
            tabs: vec![TabIn {
                id: "table:orders".into(),
                kind: "table".into(),
                title: "orders".into(),
                object: Some("orders".into()),
                agent: false,
            }],
            active_tab: Some("table:orders".into()),
        }
    }

    #[test]
    fn off_connections_vanish_and_the_rest_resolve_by_name() {
        let input = AppStateIn {
            active_conn_id: Some("c1".into()),
            open: vec![open("c1"), open("c2")],
        };
        let saved = vec![
            meta("local", "postgres", None),
            meta("hidden", "postgres", Some(AiAccess::Off)),
            meta("prod", "mongodb", None),
        ];
        let live = |id: &str| match id {
            "c1" => Some(info("c1", "local", None)),
            "c2" => Some(info("c2", "hidden", None)),
            _ => None,
        };
        let p = build(&input, &saved, live);
        let labels: Vec<&str> = p.conns.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["local", "prod"]);
        assert_eq!(resolve(&p, None).unwrap().conn_id.as_deref(), Some("c1"));
        assert_eq!(
            resolve(&p, Some("hidden")).unwrap_err(),
            "No connection named hidden"
        );
        assert!(!resolve(&p, Some("prod")).unwrap().is_open());
        assert!(resolve(&p, Some("prod")).unwrap().is_mongo());

        let block = render(&p);
        assert!(block.starts_with("```app-state\n") && block.ends_with("```"));
        assert!(block.contains("Active connection: local, database shop"));
        assert!(block.contains("tab table:orders · table · orders · active"));
        assert!(block.contains("prod · MongoDB · schema and results · not open"));
        assert!(
            !block.contains("hidden")
                && !block.contains("secret-host")
                && !block.contains("secret-user")
        );
    }

    /// Spec 0032 AC-13: a connection's `conn_key` and `claim_keys` (which
    /// hold the user and host) never reach the app state the model reads.
    #[test]
    fn connection_keys_stay_out_of_the_app_state() {
        let input = AppStateIn {
            active_conn_id: Some("k".into()),
            open: vec![open("k")],
        };
        let live = |id: &str| {
            let mut c = info(id, "shop", None);
            c.info.conn_key = Some("saved:6f1c2a5e-key".into());
            c.info.claim_keys = vec![
                "postgres:secret-user@secret-host:5432/shop".into(),
                "postgres:shop".into(),
            ];
            Some(c)
        };
        let p = build(&input, &[], live);
        let block = render(&p);
        let debug = format!("{:?}", p.conns);
        for text in [&block, &debug] {
            assert!(!text.contains("saved:") && !text.contains("6f1c2a5e"));
            assert!(!text.contains("secret-host") && !text.contains("secret-user"));
            assert!(!text.contains("postgres:shop"));
        }
    }

    #[test]
    fn shared_names_get_labels_and_a_big_picture_counts_tabs() {
        let input = AppStateIn {
            active_conn_id: None,
            open: vec![open("a"), open("b")],
        };
        let mut p = build(&input, &[], |id| Some(info(id, "db", Some("Production"))));
        assert_eq!(p.conns[0].label, "db (PostgreSQL, 1)");
        assert_eq!(
            p.conns[1].access,
            AiAccess::Schema,
            "Production defaults to schema only"
        );
        assert!(
            resolve(&p, Some("db")).is_err(),
            "an ambiguous name needs its label"
        );
        assert!(resolve(&p, Some("db (PostgreSQL, 2)")).is_ok());
        assert!(render(&p).contains("Active connection: none"));
        let tab = p.conns[0].tabs[0].clone();
        p.conns[0].tabs = vec![tab; 200];
        let block = render(&p);
        assert!(block.contains("200 open tabs") && block.len() < MAX_CHARS);
    }
}
