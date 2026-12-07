//! The AI assistant's settings, key, detection and write card commands
//! (spec 0026), shared by the app wide chat (spec 0029, `ai_chat.rs`).
//! Errors are short codes the webview maps to messages.

use crate::ai::settings::{AgentKind, AiSettings, ProviderKind};
use crate::ai::{self, AiState, WriteDecision};
use crate::secret_store;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use tauri::{AppHandle, Manager, State};

/// The settings plus which providers have a saved key. The key itself never
/// comes back.
#[derive(Serialize)]
pub struct AiSettingsView {
    #[serde(flatten)]
    settings: AiSettings,
    has_key: BTreeMap<String, bool>,
}

fn view(app: &AppHandle, settings: AiSettings) -> AiSettingsView {
    let with_key = secret_store::store(app)
        .map(|s| ai::secrets::ids_with_key(&s))
        .unwrap_or_default();
    let has_key = settings
        .providers
        .iter()
        .map(|p| (p.id.clone(), with_key.contains(&p.id)))
        .collect();
    AiSettingsView { settings, has_key }
}

#[tauri::command]
pub fn ai_settings_get(app: AppHandle, state: State<'_, AiState>) -> AiSettingsView {
    view(&app, state.settings())
}

#[tauri::command]
pub fn ai_settings_save(
    app: AppHandle,
    state: State<'_, AiState>,
    settings: AiSettings,
) -> Result<AiSettingsView, String> {
    let mut next = settings;
    next.version = AiSettings::default().version;
    // Only Rust records an agent's model and when its history was cleared;
    // a deleted provider takes them along.
    let kept: BTreeSet<&str> = next.providers.iter().map(|p| p.id.as_str()).collect();
    next.agent_prefs = state.settings().agent_prefs;
    next.agent_prefs.retain(|id, _| kept.contains(id.as_str()));
    next.history_cleared_at = state.settings().history_cleared_at;
    next.history_cleared_at
        .retain(|id, _| kept.contains(id.as_str()));
    // Deleting the default provider clears the default.
    if let Some(id) = &next.default_provider_id {
        if next.provider(id).is_none() && state.settings().provider(id).is_some() {
            next.default_provider_id = None;
        }
    }
    next.validate()?;
    ai::settings::save(&state.dir, &next)?;
    if !next.enabled {
        state.end_all();
    }
    let ids: BTreeSet<String> = next.providers.iter().map(|p| p.id.clone()).collect();
    if let Ok(store) = secret_store::store(&app) {
        let _ = ai::secrets::retain(&store, &ids);
    }
    state.set_settings(next.clone());
    Ok(view(&app, next))
}

fn api_provider(state: &AiState, provider_id: &str) -> Result<(), String> {
    match state.settings().provider(provider_id) {
        Some(p) if p.kind == ProviderKind::Api => Ok(()),
        _ => Err("unknown_provider".into()),
    }
}

#[tauri::command]
pub fn ai_key_set(
    app: AppHandle,
    state: State<'_, AiState>,
    provider_id: String,
    key: String,
) -> Result<(), String> {
    api_provider(&state, &provider_id)?;
    ai::secrets::set(&*secret_store::store(&app)?, &provider_id, &key)
}

#[tauri::command]
pub fn ai_key_delete(
    app: AppHandle,
    state: State<'_, AiState>,
    provider_id: String,
) -> Result<(), String> {
    api_provider(&state, &provider_id)?;
    ai::secrets::delete(&*secret_store::store(&app)?, &provider_id)
}

/// The installed agents found on this machine (AC-3). Runs only
/// `--version`; works while the assistant is off so setup can show them.
#[tauri::command]
pub async fn ai_detect_agents(
    state: State<'_, AiState>,
) -> Result<Vec<ai::detect::DetectedAgent>, String> {
    let overrides: BTreeMap<_, _> = state
        .settings()
        .providers
        .iter()
        .filter(|p| p.kind == ProviderKind::Agent)
        .filter_map(|p| Some((p.agent?, p.command.clone()?)))
        .filter(|(k, _)| *k != AgentKind::Custom)
        .collect();
    tauri::async_runtime::spawn_blocking(move || ai::detect::detect(&overrides))
        .await
        .map_err(|e| e.to_string())
}

/// Your answer to a write card (AC-11). `run` carries the text after bind
/// values, once the webview's gate passed; it runs on the normal path.
/// `propose_write` already refused a read only connection, and the run path
/// refuses it again.
#[tauri::command]
pub fn ai_write_resolve(
    state: State<'_, AiState>,
    session_id: String,
    call_id: String,
    decision: String,
    text: Option<String>,
) -> Result<(), String> {
    let chat = state.chat(&session_id).ok_or("session_ended")?;
    let decision = match decision.as_str() {
        "run" => WriteDecision::Run(text.filter(|t| !t.trim().is_empty()).ok_or("no_text")?),
        "reject" => WriteDecision::Reject,
        _ => return Err("invalid_decision".into()),
    };
    chat.resolve_write(&call_id, decision)
}

#[tauri::command]
pub fn ai_stop(state: State<'_, AiState>, session_id: String) {
    if let Some(chat) = state.chat(&session_id) {
        chat.stop();
    }
}

#[tauri::command]
pub fn ai_session_end(state: State<'_, AiState>, session_id: String) {
    state.end_chat(&session_id);
}

/// Quitting stops the chat (AC-21).
pub fn ai_end_all(app: &AppHandle) {
    if let Some(state) = app.try_state::<AiState>() {
        state.end_all();
    }
}
