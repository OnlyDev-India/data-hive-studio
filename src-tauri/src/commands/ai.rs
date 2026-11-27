//! The AI assistant's commands (spec 0026). Every command but the settings,
//! access, detection and key ones fails with `disabled` while the assistant is off. Errors are
//! short codes the webview maps to messages.

use crate::ai::settings::{AgentKind, AgentView, AiAccess, AiSettings, ProviderKind};
use crate::ai::{self, AiEvent, AiState, SendRequest, Session, ToolCtx, WriteDecision};
use crate::local_connections::{self, LocalConnMeta};
use crate::secret_store;
use base64::Engine;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::ipc::Channel;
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
    // Only Rust records workspace folders, so a save from a panel opened
    // before one was made never drops it.
    next.shared_workspaces = state.settings().shared_workspaces;
    // Views too (`ai_view_set`); a deleted provider takes its view along.
    next.agent_views = state.settings().agent_views;
    let kept: BTreeSet<&str> = next.providers.iter().map(|p| p.id.as_str()).collect();
    next.agent_views.retain(|id, _| kept.contains(id.as_str()));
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

/// The connection's agent workspace folder (spec 0027 AC-2), created as a
/// uuid on its first agent session: on the saved connection, else in the
/// settings by stable connection key.
fn agent_workspace(
    app: &AppHandle,
    state: &AiState,
    meta: Option<&LocalConnMeta>,
    conn_id: &str,
) -> Result<PathBuf, String> {
    use ai::agent::workspace;
    let id = match meta {
        Some(m) => match m.ai_workspace.clone().filter(|id| workspace::valid_id(id)) {
            Some(id) => id,
            None => {
                let id = workspace::new_id();
                local_connections::set_ai_workspace(app, &m.name, &id)?;
                id
            }
        },
        None => {
            let key = crate::db::connection_stable_key(conn_id).ok_or("connection_lost")?;
            let mut settings = state.settings();
            match settings
                .shared_workspaces
                .get(&key)
                .filter(|id| workspace::valid_id(id))
            {
                Some(id) => id.clone(),
                None => {
                    let id = workspace::new_id();
                    settings.shared_workspaces.insert(key, id.clone());
                    ai::settings::save(&state.dir, &settings)?;
                    state.set_settings(settings);
                    id
                }
            }
        }
    };
    Ok(workspace::dir(&state.dir, &id))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn ai_session_start(
    app: AppHandle,
    state: State<'_, AiState>,
    conn_id: String,
    database: Option<String>,
    schema: Option<String>,
    provider_id: Option<String>,
    source_tab_id: String,
    cols: Option<u16>,
    rows: Option<u16>,
    on_event: Channel<AiEvent>,
) -> Result<String, String> {
    let settings = state.settings();
    if !settings.enabled {
        return Err("disabled".into());
    }
    let provider = provider_id
        .or(settings.default_provider_id.clone())
        .and_then(|id| settings.provider(&id).cloned())
        .ok_or("provider_not_ready")?;
    if provider.kind == ProviderKind::Api {
        let has_key = secret_store::store(&app)
            .map(|s| ai::secrets::ids_with_key(&s).contains(&provider.id))
            .unwrap_or(false);
        if !ai::provider_supported(&provider) || (!has_key && ai::providers::needs_key(&provider)) {
            return Err("provider_not_ready".into());
        }
    }
    let info = crate::db::connection_info(&conn_id).ok_or("connection_lost")?;
    // The level and the session's saved entry come from Rust's own record
    // of the connection, never from the webview (spec 0030 AC-1).
    let saved = local_connections::saved_all(&app);
    let resolved = ai::link::resolve(&conn_id, &saved).ok_or("connection_lost")?;
    let level = resolved.level;
    let meta = resolved
        .saved_name
        .as_deref()
        .and_then(|n| saved.iter().find(|m| m.name == n))
        .cloned();
    if level == AiAccess::Off {
        return Err("access_off".into());
    }
    let workspace = match provider.kind {
        ProviderKind::Agent => Some(agent_workspace(&app, &state, meta.as_ref(), &conn_id)?),
        ProviderKind::Api => None,
    };
    let ctx = ToolCtx {
        conn_id,
        database,
        schema,
        kind: info.kind,
        access: level,
        read_only: info.guard.read_only,
    };
    // Read from the local database, never sent until the first question.
    let summary = ai::schema_summary(&ctx).await;
    let system = ai::system_prompt(
        &info,
        ctx.database.as_deref(),
        ctx.schema.as_deref(),
        level,
        summary.as_deref(),
    );
    let saved_name = meta.map(|m| m.name);
    let limits = ai::TaskLimits {
        max_tool_calls: settings.max_tool_calls,
        read_timeout_secs: settings.read_timeout_secs,
    };
    let session = Arc::new(Session::new(
        saved_name, provider, ctx, system, on_event, limits,
    ));
    log::info!(
        "ai session {} start: tab {source_tab_id}, {:?}{:?} provider, model {}, access {level:?}",
        session.id,
        session.provider.api,
        session.provider.agent,
        session.provider.model.as_deref().unwrap_or("")
    );
    // An installed agent runs as its real CLI in a terminal (spec 0027).
    if let Some(dir) = workspace {
        let term =
            ai::agent::start(session.clone(), dir, cols.unwrap_or(80), rows.unwrap_or(24)).await?;
        session.set_agent(term);
    }
    let id = session.id.clone();
    state.insert(session);
    Ok(id)
}

#[tauri::command]
pub fn ai_send(
    app: AppHandle,
    state: State<'_, AiState>,
    session_id: String,
    request: SendRequest,
) -> Result<(), String> {
    let settings = state.settings();
    if !settings.enabled {
        return Err("disabled".into());
    }
    let session = state.get(&session_id).ok_or("session_ended")?;
    let limits = ai::TaskLimits {
        max_tool_calls: settings.max_tool_calls,
        read_timeout_secs: settings.read_timeout_secs,
    };
    if let Some(agent) = session.agent().filter(|a| a.is_terminal()) {
        // Pasted into the CLI. Without its log DH Studio can't see a turn
        // end, so a terminal agent is never held as busy.
        session.set_limits(limits);
        session.new_turn();
        return agent.send(&request);
    }
    if let Some(agent) = session.agent() {
        if session.try_begin().is_none() {
            return Err("busy".into());
        }
        session.set_limits(limits);
        return agent.send(&request).inspect_err(|_| session.fail());
    }
    let key = ai::secrets::get(&*secret_store::store(&app)?, &session.provider.id)?;
    let Some(stop) = session.try_begin() else {
        return Err("busy".into());
    };
    let handle =
        tauri::async_runtime::spawn(ai::run_task(session.clone(), request, key, limits, stop));
    session.set_task(handle);
    Ok(())
}

/// Signs an installed agent in with one of its methods (AC-17), or, with
/// no method, tries again after you signed in from a terminal.
#[tauri::command]
pub fn ai_authenticate(
    state: State<'_, AiState>,
    session_id: String,
    method_id: Option<String>,
) -> Result<(), String> {
    let session = state.get(&session_id).ok_or("session_ended")?;
    let agent = session.agent().ok_or("not_an_agent")?;
    agent.authenticate(method_id.filter(|m| !m.is_empty()))
}

fn terminal(state: &AiState, session_id: &str) -> Result<Arc<dyn ai::AgentHandle>, String> {
    let session = state.get(session_id).ok_or("session_ended")?;
    session
        .agent()
        .filter(|a| a.is_terminal())
        .ok_or_else(|| "not_a_terminal".into())
}

/// Keys you typed in the terminal view (spec 0027 AC-5). Enter starts a
/// new request, so the tool call limit counts afresh.
#[tauri::command]
pub fn ai_pty_input(
    state: State<'_, AiState>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    let agent = terminal(&state, &session_id)?;
    if data.contains('\r') {
        if let Some(s) = state.get(&session_id) {
            s.new_turn();
        }
    }
    agent.input(data.as_bytes())
}

#[tauri::command]
pub fn ai_pty_resize(
    state: State<'_, AiState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    terminal(&state, &session_id)?.resize(cols, rows)
}

/// The kept output (up to 2 MB), base64, for a terminal view that mounts.
#[tauri::command]
pub fn ai_pty_snapshot(state: State<'_, AiState>, session_id: String) -> Result<String, String> {
    let bytes = terminal(&state, &session_id)?.snapshot()?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// A header or waiting card action on an installed agent (spec 0027 AC-8,
/// AC-9). Interrupt is Stop: it also cancels a pending write card.
/// Returns whether the action opened one of the CLI's own screens.
#[derive(Serialize)]
pub struct AgentActionResult {
    opens_screen: bool,
}

#[tauri::command]
pub fn ai_agent_action(
    state: State<'_, AiState>,
    session_id: String,
    action: ai::agent::AgentAction,
) -> Result<AgentActionResult, String> {
    let agent = terminal(&state, &session_id)?;
    if matches!(action, ai::agent::AgentAction::Interrupt) {
        if let Some(s) = state.get(&session_id) {
            s.stop();
        }
        return Ok(AgentActionResult {
            opens_screen: false,
        });
    }
    let opens_screen = agent.action(&action)?;
    Ok(AgentActionResult { opens_screen })
}

/// The slash menu's commands: built ins plus yours found on disk (AC-7).
#[tauri::command]
pub fn ai_agent_commands(
    state: State<'_, AiState>,
    session_id: String,
) -> Result<Vec<ai::agent::AgentCommand>, String> {
    terminal(&state, &session_id)?.commands()
}

/// Remembers the view an installed agent opens in (AC-10).
#[tauri::command]
pub fn ai_view_set(
    state: State<'_, AiState>,
    provider_id: String,
    view: AgentView,
) -> Result<(), String> {
    let mut settings = state.settings();
    if settings.provider(&provider_id).is_none() {
        return Err("unknown_provider".into());
    }
    settings.agent_views.insert(provider_id, view);
    ai::settings::save(&state.dir, &settings)?;
    state.set_settings(settings);
    Ok(())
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
#[tauri::command]
pub fn ai_write_resolve(
    state: State<'_, AiState>,
    session_id: String,
    call_id: String,
    decision: String,
    text: Option<String>,
) -> Result<(), String> {
    // The app wide chat: `propose_write` already refused a read only
    // connection, and the run path refuses it again.
    if let Some(chat) = state.chat(&session_id) {
        let decision = match decision.as_str() {
            "run" => WriteDecision::Run(text.filter(|t| !t.trim().is_empty()).ok_or("no_text")?),
            "reject" => WriteDecision::Reject,
            _ => return Err("invalid_decision".into()),
        };
        return chat.resolve_write(&call_id, decision);
    }
    let session = state.get(&session_id).ok_or("session_ended")?;
    let decision = match decision.as_str() {
        "run" if session.ctx.read_only => return Err("read_only".into()),
        "run" => WriteDecision::Run(text.filter(|t| !t.trim().is_empty()).ok_or("no_text")?),
        "reject" => WriteDecision::Reject,
        _ => return Err("invalid_decision".into()),
    };
    session.resolve_write(&call_id, decision)
}

#[tauri::command]
pub fn ai_stop(state: State<'_, AiState>, session_id: String) {
    if let Some(chat) = state.chat(&session_id) {
        return chat.stop();
    }
    if let Some(session) = state.get(&session_id) {
        session.stop();
    }
}

#[tauri::command]
pub fn ai_session_end(state: State<'_, AiState>, session_id: String) {
    if state.end_chat(&session_id) {
        return;
    }
    state.end(&session_id);
}

/// Quitting stops every session (AC-21).
pub fn ai_end_all(app: &AppHandle) {
    if let Some(state) = app.try_state::<AiState>() {
        state.end_all();
    }
}
