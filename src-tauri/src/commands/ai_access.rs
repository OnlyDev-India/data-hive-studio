//! A connection's AI access level (0026 AC-12, spec 0030). An open
//! connection's level is resolved by Rust from the target it recorded at
//! connect; a saved name from the webview is used only for a closed saved
//! entry, which is Rust's own record.

use crate::ai::link::{self, Resolved};
use crate::ai::settings::AiAccess;
use crate::ai::{access, AiState};
use crate::api::DbKind;
use crate::local_connections::{self, LocalConnMeta};
use serde::Serialize;
use tauri::{AppHandle, State};

/// Another saved entry that matches the same open connection (AC-9).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct AlsoSaved {
    name: String,
    level: AiAccess,
}

/// A connection's AI access level and what the panel needs to show it.
#[derive(Serialize)]
pub struct AiAccessView {
    level: AiAccess,
    /// False when the level follows the label.
    explicit: bool,
    /// A saved local connection; only those can change their level.
    saved: bool,
    production: bool,
    /// The default provider's label, named in the Production confirm.
    provider_label: Option<String>,
    /// The saved entry Rust reports for this connection (AC-8): the one the
    /// picker changes.
    saved_name: Option<String>,
    /// Every other matching entry and its level, for the picker note.
    also: Vec<AlsoSaved>,
}

/// The saved entry Rust reports for an open connection, with its view.
fn open_view(
    resolved: Resolved,
    saved: &[LocalConnMeta],
) -> (AiAccess, Option<LocalConnMeta>, Vec<AlsoSaved>) {
    let meta = resolved
        .saved_name
        .as_deref()
        .and_then(|n| saved.iter().find(|m| m.name == n))
        .cloned();
    let also = resolved
        .matches
        .into_iter()
        .filter(|(n, _)| Some(n) != resolved.saved_name.as_ref())
        .map(|(name, level)| AlsoSaved { name, level })
        .collect();
    (resolved.level, meta, also)
}

#[tauri::command]
pub fn ai_access_get(
    app: AppHandle,
    state: State<'_, AiState>,
    conn_id: Option<String>,
    saved_name: Option<String>,
) -> AiAccessView {
    let saved = local_connections::saved_all(&app);
    let (level, meta, also, label) = match conn_id.as_deref() {
        // An open connection: never the webview's name (AC-1).
        Some(id) => {
            let label = crate::db::connection_info(id).and_then(|i| i.guard.env_label);
            match link::resolve(id, &saved) {
                Some(r) => {
                    let (level, meta, also) = open_view(r, &saved);
                    (level, meta, also, label)
                }
                None => (access::label_default(None), None, Vec::new(), None),
            }
        }
        None => {
            let meta = saved_name
                .as_deref()
                .and_then(|n| saved.iter().find(|m| m.name == n))
                .cloned();
            let label = meta.as_ref().and_then(|m| m.guard.env_label.clone());
            let level =
                access::effective(meta.as_ref().and_then(|m| m.ai_access), label.as_deref());
            (level, meta, Vec::new(), label)
        }
    };
    let settings = state.settings();
    AiAccessView {
        level,
        explicit: meta.as_ref().is_some_and(|m| m.ai_access.is_some()),
        saved: meta.is_some(),
        production: access::is_production(label.as_deref()),
        provider_label: settings
            .default_provider_id
            .as_deref()
            .and_then(|id| settings.provider(id))
            .map(|p| p.label.clone()),
        saved_name: meta.map(|m| m.name),
        also,
    }
}

/// Sets a saved connection's level, or clears it with `None` so the entry
/// follows its label again (spec 0031 AC-2). Raising a Production connection
/// to Schema and results fails with `needs_production_ack` until Settings has
/// asked; Follow label never does, since it gives Production Schema only.
/// No session ends: the next tool call resolves the new level (0031 AC-7).
#[tauri::command]
pub fn ai_access_set(
    app: AppHandle,
    saved_name: String,
    level: Option<AiAccess>,
    production_ack: bool,
) -> Result<AiAccess, String> {
    let meta = local_connections::saved_meta(&app, &saved_name)
        .ok()
        .flatten()
        .ok_or("unknown_connection")?;
    let label = meta.guard.env_label.as_deref();
    let current = access::effective(meta.ai_access, label);
    let next = access::effective(level, label);
    if !production_ack && access::needs_production_ack(current, next, label) {
        return Err("needs_production_ack".into());
    }
    local_connections::set_ai_access(&app, &saved_name, level)?;
    log::info!("ai access for a saved connection set to {level:?}");
    Ok(next)
}

/// One saved connection in Settings → AI (spec 0031 AC-1).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct AccessRow {
    name: String,
    kind: String,
    label: Option<String>,
    /// The entry's own effective level.
    level: AiAccess,
    /// False when the level follows the label.
    explicit: bool,
    production: bool,
    /// Other saved entries on the same target and their levels (AC-4).
    siblings: Vec<AlsoSaved>,
}

/// An open connection that matches no saved entry (AC-5), read only.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct UnsavedRow {
    conn_id: String,
    name: String,
    kind: DbKind,
    label: Option<String>,
    level: AiAccess,
}

#[derive(Serialize)]
pub struct AiAccessList {
    saved: Vec<AccessRow>,
    unsaved: Vec<UnsavedRow>,
    /// The default provider's label, named in the Production confirm.
    provider_label: Option<String>,
}

fn own_level(m: &LocalConnMeta) -> AiAccess {
    access::effective(m.ai_access, m.guard.env_label.as_deref())
}

/// Saved rows by name, each with its siblings by `link::target_of`.
fn saved_rows(saved: &[LocalConnMeta]) -> Vec<AccessRow> {
    let targets: Vec<_> = saved.iter().map(link::target_of).collect();
    let mut rows: Vec<AccessRow> = saved
        .iter()
        .zip(&targets)
        .map(|(m, t)| {
            let mut siblings: Vec<AlsoSaved> = saved
                .iter()
                .zip(&targets)
                .filter(|(o, ot)| o.name != m.name && t.is_some() && *ot == t)
                .map(|(o, _)| AlsoSaved {
                    name: o.name.clone(),
                    level: own_level(o),
                })
                .collect();
            siblings.sort_by(|a, b| a.name.cmp(&b.name));
            let label = m.guard.env_label.clone();
            AccessRow {
                name: m.name.clone(),
                kind: m.kind.clone(),
                production: access::is_production(label.as_deref()),
                label,
                level: own_level(m),
                explicit: m.ai_access.is_some(),
                siblings,
            }
        })
        .collect();
    rows.sort_by_key(|r| r.name.to_lowercase());
    rows
}

/// Open connections whose resolution names no saved entry, by name.
fn unsaved_rows(open: &[link::LiveConn], saved: &[LocalConnMeta]) -> Vec<UnsavedRow> {
    let mut rows: Vec<UnsavedRow> = open
        .iter()
        .filter(|c| c.resolve(saved).saved_name.is_none())
        .map(|c| {
            let label = c.info.guard.env_label.clone();
            UnsavedRow {
                conn_id: c.info.id.clone(),
                name: c.info.name.clone(),
                kind: c.info.kind,
                level: access::label_default(label.as_deref()),
                label,
            }
        })
        .collect();
    rows.sort_by_key(|r| r.name.to_lowercase());
    rows
}

/// Every saved connection's level plus the open ones that aren't saved
/// (spec 0031 AC-1, AC-4, AC-5). Reads local files only: it starts no agent
/// and makes no provider call, so it works with the assistant off (AC-8).
#[tauri::command]
pub fn ai_access_list(app: AppHandle, state: State<'_, AiState>) -> AiAccessList {
    let saved = local_connections::saved_all(&app);
    let open: Vec<_> = crate::db::open_connection_ids()
        .iter()
        .filter_map(|id| link::live_conn(id))
        .collect();
    let settings = state.settings();
    AiAccessList {
        saved: saved_rows(&saved),
        unsaved: unsaved_rows(&open, &saved),
        provider_label: settings
            .default_provider_id
            .as_deref()
            .and_then(|id| settings.provider(id))
            .map(|p| p.label.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(
        name: &str,
        host: &str,
        label: Option<&str>,
        level: Option<AiAccess>,
    ) -> LocalConnMeta {
        let mut m: LocalConnMeta = serde_json::from_value(serde_json::json!({
            "name": name, "kind": "postgres", "host": host, "port": 5432,
            "user": "u", "database": "shop", "env_label": label
        }))
        .unwrap();
        m.ai_access = level;
        m
    }

    /// AC-1: name order, the label rule for unset entries, explicit flags.
    #[test]
    fn rows_show_the_label_rule_or_the_explicit_level() {
        let saved = [
            entry("staging", "s", Some("Staging"), None),
            entry("Prod", "p", Some("Production"), None),
            entry("archive", "a", None, Some(AiAccess::Off)),
        ];
        let rows = saved_rows(&saved);
        let got: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.level, r.explicit, r.production))
            .collect();
        assert_eq!(
            got,
            vec![
                ("archive", AiAccess::Off, true, false),
                ("Prod", AiAccess::Schema, false, true),
                ("staging", AiAccess::SchemaResults, false, false),
            ]
        );
        assert!(rows.iter().all(|r| r.siblings.is_empty()));
    }

    /// AC-4: entries on the same target name each other with their own
    /// levels; one on another host has no note.
    #[test]
    fn siblings_share_a_target() {
        let saved = [
            entry("Orders", "h", None, None),
            entry("Orders prod", "h", Some("Production"), None),
            entry("Other", "elsewhere", None, Some(AiAccess::Off)),
        ];
        let rows = saved_rows(&saved);
        assert_eq!(
            rows[0].siblings,
            vec![AlsoSaved {
                name: "Orders prod".into(),
                level: AiAccess::Schema
            }]
        );
        assert_eq!(
            rows[1].siblings,
            vec![AlsoSaved {
                name: "Orders".into(),
                level: AiAccess::SchemaResults
            }]
        );
        assert!(rows[2].siblings.is_empty());
    }

    /// Entries with no target (a SQLite entry without a file) never pair.
    #[test]
    fn entries_without_a_target_have_no_siblings() {
        let mut a = entry("a", "", None, None);
        a.kind = "sqlite".into();
        let mut b = a.clone();
        b.name = "b".into();
        assert!(saved_rows(&[a, b]).iter().all(|r| r.siblings.is_empty()));
    }

    /// AC-5: an open connection that matches no saved entry shows with its
    /// label rule, and goes once closed; a matching one never shows.
    #[tokio::test]
    async fn unsaved_open_connections_show_until_closed() {
        let dir = std::env::temp_dir().join(format!("dh-access-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let kept = dir.join("kept.db").to_str().unwrap().to_string();
        let loose = dir.join("loose.db").to_str().unwrap().to_string();
        let mut saved_entry = entry("kept", "", None, Some(AiAccess::Off));
        saved_entry.kind = "sqlite".into();
        saved_entry.source_path = Some(kept.clone());
        let saved = [saved_entry];

        let a = crate::db::open_database_path(&kept, Default::default())
            .await
            .unwrap();
        let b = crate::db::open_database_path(&loose, Default::default())
            .await
            .unwrap();
        let open: Vec<_> = [&a.id, &b.id]
            .iter()
            .filter_map(|id| link::live_conn(id))
            .collect();
        let rows = unsaved_rows(&open, &saved);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].conn_id, b.id);
        assert_eq!(rows[0].level, AiAccess::SchemaResults);

        crate::db::close_connection(&b.id).await.unwrap();
        let open: Vec<_> = [&a.id, &b.id]
            .iter()
            .filter_map(|id| link::live_conn(id))
            .collect();
        assert!(unsaved_rows(&open, &saved).is_empty());
        crate::db::close_connection(&a.id).await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AC-2, AC-3: Follow label gives the label rule and never needs the
    /// Production confirm; raising Production to results does.
    #[test]
    fn follow_label_never_needs_the_production_confirm() {
        let prod = Some("Production");
        for current in [AiAccess::Off, AiAccess::Schema, AiAccess::SchemaResults] {
            let next = access::effective(None, prod);
            assert_eq!(next, AiAccess::Schema);
            assert!(!access::needs_production_ack(current, next, prod));
        }
        let next = access::effective(Some(AiAccess::SchemaResults), prod);
        assert!(access::needs_production_ack(AiAccess::Schema, next, prod));
    }
}
