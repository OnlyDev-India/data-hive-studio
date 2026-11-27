//! A connection's AI access level (0026 AC-12, spec 0030). An open
//! connection's level is resolved by Rust from the target it recorded at
//! connect; a saved name from the webview is used only for a closed saved
//! entry, which is Rust's own record.

use crate::ai::link::{self, Resolved};
use crate::ai::settings::AiAccess;
use crate::ai::{access, AiState};
use crate::local_connections::{self, LocalConnMeta};
use serde::Serialize;
use tauri::{AppHandle, State};

/// Another saved entry that matches the same open connection (AC-9).
#[derive(Serialize)]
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

/// The open connections whose matches include the entry `name` (AC-9).
pub(crate) fn open_conns_matching(name: &str, saved: &[LocalConnMeta]) -> Vec<String> {
    crate::db::open_connection_ids()
        .into_iter()
        .filter(|id| link::resolve(id, saved).is_some_and(|r| r.matches_entry(name)))
        .collect()
}

/// Sets a saved connection's level. Raising a Production connection to
/// Schema and results fails with `needs_production_ack` until the panel has
/// asked. Live sessions on every open connection that matches the entry
/// end, so the next question starts under the new level.
#[tauri::command]
pub fn ai_access_set(
    app: AppHandle,
    state: State<'_, AiState>,
    saved_name: String,
    level: AiAccess,
    production_ack: bool,
) -> Result<AiAccess, String> {
    let meta = local_connections::saved_meta(&app, &saved_name)
        .ok()
        .flatten()
        .ok_or("unknown_connection")?;
    let label = meta.guard.env_label.as_deref();
    let current = access::effective(meta.ai_access, label);
    if !production_ack && access::needs_production_ack(current, level, label) {
        return Err("needs_production_ack".into());
    }
    // Matched before the change, so an entry moving to Off still ends them.
    let conns = open_conns_matching(&saved_name, &local_connections::saved_all(&app));
    local_connections::set_ai_access(&app, &saved_name, level)?;
    state.end_for_saved(&saved_name);
    state.end_for_conns(&conns);
    log::info!("ai access for a saved connection set to {level:?}");
    Ok(level)
}
