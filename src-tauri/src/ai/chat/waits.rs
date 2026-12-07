//! What the app wide chat waits on you for (spec 0029): the write card
//! (0026 AC-11), connect cards (AC-17) and the Undo of a setting change
//! (AC-16). Stop, the session's end and the agent's exit cancel them all.

use super::{lock, ChatSession, YOU_WAIT};
use crate::ai::events::{AiEvent, WriteStatus};
use crate::ai::session::WriteDecision;
use crate::ai::tools::ToolHost;
use serde_json::Value;
use tokio::sync::oneshot;

impl ChatSession {
    /// Hands your answer to the waiting `propose_write`.
    pub fn resolve_write(&self, call_id: &str, decision: WriteDecision) -> Result<(), String> {
        lock(&self.pending_write).resolve(call_id, decision)
    }

    /// Cancels the write card, if one waits.
    pub(super) fn drop_write(&self) {
        if let Some(call_id) = lock(&self.pending_write).take() {
            self.emit(AiEvent::WriteResolved {
                call_id,
                status: WriteStatus::Stopped,
                rows_affected: None,
                error: None,
            });
        }
    }

    /// Shows a card and waits for your answer: `connect` or `cancel`. Stop,
    /// the session's end or 5 minutes without an answer read as cancel.
    pub async fn ask_card(&self, kind: &str, payload: Value) -> String {
        let request_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        lock(&self.cards).insert(request_id.clone(), tx);
        self.emit(AiEvent::Card {
            request_id: request_id.clone(),
            kind: kind.to_string(),
            payload,
        });
        let answer = tokio::time::timeout(YOU_WAIT, rx).await;
        if lock(&self.cards).remove(&request_id).is_some() {
            // Timed out: the card goes away.
            self.emit(AiEvent::CardCleared { request_id });
        }
        match answer {
            Ok(Ok(decision)) => decision,
            _ => "cancel".into(),
        }
    }

    /// Your answer to a card.
    pub fn answer_card(&self, request_id: &str, decision: &str) -> Result<(), String> {
        let tx = lock(&self.cards).remove(request_id).ok_or("not_found")?;
        self.emit(AiEvent::CardCleared {
            request_id: request_id.to_string(),
        });
        tx.send(decision.to_string())
            .map_err(|_| "not_found".to_string())
    }

    pub(super) fn cancel_cards(&self) {
        let open: Vec<String> = lock(&self.cards).drain().map(|(id, _)| id).collect();
        for request_id in open {
            self.emit(AiEvent::CardCleared { request_id });
        }
    }

    /// Keeps the value Undo puts back for the setting changed in `step_id`.
    pub fn keep_undo(&self, step_id: &str, key: &str, old: Value) {
        lock(&self.undo).insert(step_id.to_string(), (key.to_string(), old));
    }

    /// Puts back the value a setting step changed (AC-16).
    pub async fn undo_setting(&self, step_id: &str) -> Result<Value, String> {
        let (key, old) = lock(&self.undo).remove(step_id).ok_or("not_found")?;
        let answer = self
            .app_action(
                "set_setting",
                serde_json::json!({ "key": key, "value": old }),
            )
            .await;
        if answer.is_err() {
            lock(&self.undo).insert(step_id.to_string(), (key, old.clone()));
        }
        answer.map(|_| old)
    }
}

impl ToolHost for ChatSession {
    fn emit(&self, event: AiEvent) {
        ChatSession::emit(self, event);
    }

    fn set_read_run(&self, conn_id: &str, run_id: Option<String>) {
        *lock(&self.read_run) = run_id.map(|r| (conn_id.to_string(), r));
    }

    fn hold_write(&self, call_id: &str) -> Result<oneshot::Receiver<WriteDecision>, String> {
        lock(&self.pending_write).hold(call_id)
    }
}
