//! The app wide chat's commands (spec 0029). Desktop only, and like every
//! assistant command they refuse while the assistant is off (AC-2).
//! `ai_stop` and `ai_session_end` in `ai.rs` serve both kinds of session.

use crate::ai::chat::message::Outgoing;
use crate::ai::chat::{self, app_state, ChatSession};
use crate::ai::settings::ProviderKind;
use crate::ai::{AiEvent, AiState};
use crate::local_connections;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

/// Starts the app wide chat on `provider_id` (else the default provider),
/// ending the chat before it. Claude Code, OpenCode, your own ACP agent and
/// API keys have drivers so far (AC-34).
/// `resume_id` continues one of the agent's sessions (Resume, or a chat
/// picked from History); with `show_history` its transcript is sent first
/// as `history_loaded` (AC-29).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn ai_chat_start(
    app: AppHandle,
    state: State<'_, AiState>,
    provider_id: Option<String>,
    resume_id: Option<String>,
    show_history: Option<bool>,
    on_event: Channel<AiEvent>,
) -> Result<String, String> {
    let settings = state.settings();
    if !settings.enabled {
        return Err("assistant_off".into());
    }
    let provider = provider_id
        .or(settings.default_provider_id.clone())
        .and_then(|id| settings.provider(&id).cloned())
        .ok_or("provider_not_ready")?;
    let keys = provider.kind == ProviderKind::Api;
    if keys && !crate::ai::providers::supported(&provider) {
        return Err("unsupported_provider".into());
    }
    if !keys {
        chat::offered(&provider)?;
    }
    use crate::ai::agent::workspace;
    // Spec 0027's per connection folders, unless a terminal agent still
    // runs in one.
    if !state.has_agent_sessions() {
        workspace::remove_per_connection(&state.dir);
    }
    let model = settings
        .agent_prefs
        .get(&provider.id)
        .and_then(|p| p.model.clone());
    let saved: chat::SavedLookup = {
        let app = app.clone();
        Arc::new(move || local_connections::list_local_connections(app.clone()).unwrap_or_default())
    };
    let mut provider = provider;
    if keys && model.is_some() {
        provider.model.clone_from(&model);
    }
    let session = Arc::new(ChatSession::new(
        provider,
        workspace::app_dir(&state.dir),
        on_event,
        saved,
    ));
    let id = session.id.clone();
    if keys {
        // A saved chat reopens with its steps but no result grids (AC-29).
        let past = match &resume_id {
            Some(resume) => {
                let chat = chat::keychats::load(&state.dir, resume)?;
                if show_history == Some(true) {
                    session.emit(AiEvent::HistoryLoaded {
                        items: chat.items(),
                    });
                    session.emit(AiEvent::Notice {
                        text: "Result rows are not kept".into(),
                    });
                }
                Some(chat)
            }
            None => None,
        };
        let key =
            crate::ai::secrets::get(&*crate::secret_store::store(&app)?, &session.provider.id)?;
        state.set_chat(session.clone());
        chat::keys::start(&session, key, state.dir.clone(), past);
        return Ok(id);
    }
    if let (Some(resume), Some(true)) = (&resume_id, show_history) {
        use super::ai_history::Source;
        let items = match super::ai_history::source(&state, &session.provider)? {
            Source::Claude(place) => chat::history::load(&place, resume)?,
            Source::Acp(program) => {
                crate::ai::agent::drivers::acp::history::transcript(&program, resume).await?
            }
            Source::Codex(program) => {
                crate::ai::agent::drivers::codex::history::transcript(&program, resume).await?
            }
            Source::Keys => return Err("unsupported".into()),
        };
        session.emit(AiEvent::HistoryLoaded { items });
    }
    state.set_chat(session.clone());
    if let Err(e) = chat::start(session, model, resume_id).await {
        state.end_chat(&id);
        return Err(e);
    }
    Ok(id)
}

#[derive(Serialize)]
pub struct ChatSent {
    message_id: String,
    queued: bool,
}

/// Sends one message with the app state the webview reported, or queues it
/// while a turn runs (AC-26). Rust builds the block itself from that report,
/// the saved connections and the live connections, leaving out every
/// connection at Off; an editor action on a tab of such a connection is
/// refused, so its text never leaves.
#[tauri::command]
pub fn ai_chat_send(
    app: AppHandle,
    state: State<'_, AiState>,
    session_id: String,
    message: Outgoing,
    app_state: app_state::AppStateIn,
) -> Result<ChatSent, String> {
    let settings = state.settings();
    if !settings.enabled {
        return Err("assistant_off".into());
    }
    let session = state.chat(&session_id).ok_or("session_ended")?;
    let saved = local_connections::list_local_connections(app).unwrap_or_default();
    let picture = app_state::build(&app_state, &saved, crate::ai::link::live_conn);
    let limits = crate::ai::TaskLimits {
        max_tool_calls: settings.max_tool_calls,
        read_timeout_secs: settings.read_timeout_secs,
    };
    let (message_id, queued) = session.submit(message, picture, limits)?;
    Ok(ChatSent { message_id, queued })
}

/// Retry on a reply: the message before it goes again.
#[tauri::command]
pub fn ai_retry(
    state: State<'_, AiState>,
    session_id: String,
    message_id: String,
) -> Result<ChatSent, String> {
    let session = state.chat(&session_id).ok_or("session_ended")?;
    let (message_id, queued) = session.retry(&message_id)?;
    Ok(ChatSent { message_id, queued })
}

/// Edit, Remove or Send now on a queued message (AC-26).
#[tauri::command]
pub fn ai_queue_update(
    state: State<'_, AiState>,
    session_id: String,
    message_id: String,
    text: Option<String>,
    remove: Option<bool>,
    send_now: Option<bool>,
) -> Result<(), String> {
    let session = state.chat(&session_id).ok_or("session_ended")?;
    session.queue_update(
        &message_id,
        text,
        remove.unwrap_or(false),
        send_now.unwrap_or(false),
    )
}

/// Picks the model for the next turn and remembers it for this provider
/// (AC-23).
#[tauri::command]
pub fn ai_model_set(
    state: State<'_, AiState>,
    session_id: String,
    model: String,
) -> Result<String, String> {
    let session = state.chat(&session_id).ok_or("session_ended")?;
    session.set_model(&model)?;
    let mut settings = state.settings();
    if settings.provider(&session.provider.id).is_some() {
        settings
            .agent_prefs
            .entry(session.provider.id.clone())
            .or_default()
            .model = Some(model.clone());
        crate::ai::settings::save(&state.dir, &settings)?;
        state.set_settings(settings);
    }
    Ok(model)
}

/// The webview's answer to an `app_action` event.
#[tauri::command]
pub fn ai_app_action_result(
    state: State<'_, AiState>,
    session_id: String,
    request_id: String,
    ok: bool,
    result: Option<Value>,
    error: Option<String>,
) -> Result<(), String> {
    let session = state.chat(&session_id).ok_or("not_found")?;
    let answer = if ok {
        Ok(result.unwrap_or(Value::Null))
    } else {
        Err(error.unwrap_or_else(|| "The app could not do that.".into()))
    };
    session.answer_action(&request_id, answer)
}

/// Your answer to a card in the chat: `connect` or `cancel` (AC-17).
#[tauri::command]
pub fn ai_card_answer(
    state: State<'_, AiState>,
    session_id: String,
    request_id: String,
    decision: String,
) -> Result<(), String> {
    let session = state.chat(&session_id).ok_or("not_found")?;
    match decision.as_str() {
        "connect" | "cancel" => session.answer_card(&request_id, &decision),
        _ => Err("invalid_decision".into()),
    }
}

/// Undo on a setting step: puts the old value back (AC-16).
#[tauri::command]
pub async fn ai_setting_undo(
    state: State<'_, AiState>,
    session_id: String,
    step_id: String,
) -> Result<Value, String> {
    let session = state.chat(&session_id).ok_or("not_found")?;
    session.undo_setting(&step_id).await
}

/// The agent tab's run (spec 0029 AC-12): the tab's own grid streams the
/// rows, while the read takes exactly `run_read_query`'s path, so it is one
/// statement, read only whatever the connection's flag, capped by the
/// task's time limit and logged with origin `assistant`. Only a pending
/// `run_in_tab` request may start one.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn ai_tab_run(
    state: State<'_, AiState>,
    session_id: String,
    request_id: String,
    conn_id: String,
    database: Option<String>,
    schema: Option<String>,
    statement: String,
    run_id: Option<String>,
    channel: Channel<crate::api::QueryChunk>,
) -> Result<crate::api::QueryResult, String> {
    let session = state.chat(&session_id).ok_or("not_found")?;
    if !session.awaits_action(&request_id) {
        return Err("not_found".into());
    }
    let limit_ms = u64::from(session.limits().read_timeout_secs) * 1000;
    crate::db::run_read_one(
        &conn_id,
        database.as_deref(),
        schema.as_deref(),
        &statement,
        Some(limit_ms),
        run_id.as_deref(),
        crate::ai::ORIGIN,
        move |chunk| {
            channel
                .send(chunk)
                .map_err(|e| crate::db::DbError::InvalidOperation(format!("ipc send failed: {e}")))
        },
    )
    .await
    .map_err(super::to_err)
}
