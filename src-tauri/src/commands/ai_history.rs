//! History for the app wide chat (spec 0029 AC-29 to AC-31). Installed
//! agents: their own sessions for the assistant workspace folder, read
//! from Claude Code's files or asked of Codex or an ACP agent. API key: DH Studio's
//! saved chats. Nothing here turns on the assistant, so these work while
//! it is off too (Clear history sits in Settings → AI).

use crate::ai::agent::drivers::acp::history as acp_history;
use crate::ai::agent::drivers::codex::{history as codex_history, rpc::Program as CodexProgram};
use crate::ai::agent::workspace;
use crate::ai::chat::{self, history, keychats, now_ms};
use crate::ai::settings::{AgentKind, ProviderConfig, ProviderKind};
use crate::ai::AiState;
use crate::ai::HistoryEntry;
use serde::Serialize;
use tauri::State;

/// Where a provider's history lives.
pub(crate) enum Source {
    Claude(history::Place),
    Acp(acp_history::Program),
    Codex(CodexProgram),
    Keys,
}

pub(crate) fn source(state: &AiState, provider: &ProviderConfig) -> Result<Source, String> {
    let dir = workspace::app_dir(&state.dir);
    match (provider.kind, provider.agent) {
        (ProviderKind::Api, _) => Ok(Source::Keys),
        (ProviderKind::Agent, Some(AgentKind::Claude)) => history::Place::claude(&dir)
            .map(Source::Claude)
            .ok_or_else(|| "unsupported".into()),
        (ProviderKind::Agent, Some(AgentKind::Codex)) => {
            chat::codex_history_program(provider, &dir).map(Source::Codex)
        }
        (ProviderKind::Agent, _) => chat::history_program(provider, &dir).map(Source::Acp),
    }
}

fn provider(state: &AiState, provider_id: &str) -> Result<ProviderConfig, String> {
    state
        .settings()
        .provider(provider_id)
        .cloned()
        .ok_or_else(|| "unknown_provider".into())
}

/// Past chats for `provider_id`, newest first, up to 50.
#[tauri::command]
pub async fn ai_sessions_list(
    state: State<'_, AiState>,
    provider_id: String,
) -> Result<Vec<HistoryEntry>, String> {
    let p = provider(&state, &provider_id)?;
    let cleared_at = state.settings().history_cleared_at.get(&p.id).copied();
    match source(&state, &p)? {
        Source::Claude(place) => Ok(history::list(&place, cleared_at)),
        Source::Acp(program) => acp_history::list(&program, cleared_at).await,
        Source::Codex(program) => codex_history::list(&program, cleared_at).await,
        Source::Keys => Ok(keychats::list(&state.dir, &p.id)),
    }
}

/// Delete on one History item.
#[tauri::command]
pub async fn ai_session_delete(
    state: State<'_, AiState>,
    provider_id: String,
    id: String,
) -> Result<(), String> {
    let p = provider(&state, &provider_id)?;
    match source(&state, &p)? {
        Source::Claude(place) => history::delete(&place, &id),
        Source::Acp(program) => acp_history::delete(&program, vec![id]).await.map(|_| ()),
        Source::Codex(program) => codex_history::delete(&program, vec![id]).await.map(|_| ()),
        Source::Keys => keychats::delete(&state.dir, &id),
    }
}

#[derive(Serialize)]
pub struct Cleared {
    deleted: usize,
    hidden: usize,
}

/// Clear history: deletes every saved key chat, the assistant workspace's
/// Claude Code sessions, and each Codex or ACP agent's sessions for the workspace
/// through its own delete. An agent DH Studio can't delete from has its
/// older sessions hidden from History from now on.
#[tauri::command]
pub async fn ai_history_clear(state: State<'_, AiState>) -> Result<Cleared, String> {
    let mut deleted = keychats::clear(&state.dir);
    if let Some(place) = history::Place::claude(&workspace::app_dir(&state.dir)) {
        deleted += history::clear(&place);
    }
    let agents: Vec<ProviderConfig> = state
        .settings()
        .providers
        .iter()
        .filter(|p| p.kind == ProviderKind::Agent && p.agent != Some(AgentKind::Claude))
        .cloned()
        .collect();
    let mut hide = Vec::new();
    for p in agents {
        let gone = match source(&state, &p) {
            Ok(Source::Acp(program)) => match acp_history::all(&program).await {
                Ok(list) => {
                    let ids = list.into_iter().map(|e| e.id).collect();
                    acp_history::delete(&program, ids).await
                }
                Err(e) => Err(e),
            },
            Ok(Source::Codex(program)) => match codex_history::all(&program).await {
                Ok(list) => {
                    let ids = list.into_iter().map(|e| e.id).collect();
                    codex_history::delete(&program, ids).await
                }
                Err(e) => Err(e),
            },
            _ => Err("unsupported".into()),
        };
        match gone {
            Ok(n) => deleted += n,
            Err(_) => hide.push(p.id),
        }
    }
    if !hide.is_empty() {
        let mut settings = state.settings();
        let now = now_ms();
        for id in &hide {
            settings.history_cleared_at.insert(id.clone(), now);
        }
        crate::ai::settings::save(&state.dir, &settings)?;
        state.set_settings(settings);
    }
    log::info!(
        "ai history cleared: {deleted} deleted, {} agents hidden",
        hide.len()
    );
    Ok(Cleared {
        deleted,
        hidden: hide.len(),
    })
}
