//! `ai_list_models` (spec 0026 AC-4): an API key provider's own model list.
//! Like every provider call it fails with `disabled` while the assistant is
//! off, so nothing reaches a provider before you turn it on (AC-1).

use crate::ai::providers::{self, ModelList};
use crate::ai::settings::ProviderKind;
use crate::ai::AiState;
use crate::secret_store;
use serde::Serialize;
use tauri::{AppHandle, State};

#[derive(Serialize)]
pub struct AiModelsView {
    models: Vec<crate::ai::ModelView>,
    default: String,
}

/// Errors are `disabled`, `unknown_provider`, or the provider error kind
/// (`key_rejected`, `unreachable`, …) followed by its message.
#[tauri::command]
pub async fn ai_list_models(
    app: AppHandle,
    state: State<'_, AiState>,
    provider_id: String,
) -> Result<AiModelsView, String> {
    let settings = state.settings();
    if !settings.enabled {
        return Err("disabled".into());
    }
    let provider = settings
        .provider(&provider_id)
        .filter(|p| p.kind == ProviderKind::Api)
        .cloned()
        .ok_or("unknown_provider")?;
    let key = crate::ai::secrets::get(&*secret_store::store(&app)?, &provider.id)?;
    let ModelList { models, default } = providers::list_models(&provider, key.as_deref())
        .await
        .map_err(|e| format!("{}: {}", e.kind(), e.message()))?;
    Ok(AiModelsView { models, default })
}
