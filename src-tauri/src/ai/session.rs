//! The assistant's app wide state (spec 0029): the settings and the one
//! live chat, in memory only. A chat's write card waits in a `WriteSlot`.

use super::settings::AiSettings;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

/// Your answer to a write card.
#[derive(Debug)]
pub enum WriteDecision {
    /// Run this text: the proposal after bind values, past the gate.
    Run(String),
    Reject,
}

/// The one write card a session may hold (AC-11): `propose_write` waits on
/// the receiving end until you decide or the task stops.
#[derive(Default)]
pub struct WriteSlot(Option<(String, oneshot::Sender<WriteDecision>)>);

impl WriteSlot {
    pub fn hold(&mut self, call_id: &str) -> Result<oneshot::Receiver<WriteDecision>, String> {
        if self.0.is_some() {
            return Err("another write is already waiting for the user".into());
        }
        let (tx, rx) = oneshot::channel();
        self.0 = Some((call_id.to_string(), tx));
        Ok(rx)
    }

    pub fn resolve(&mut self, call_id: &str, decision: WriteDecision) -> Result<(), String> {
        match self.0.take() {
            Some((id, tx)) if id == call_id => tx
                .send(decision)
                .map_err(|_| "no_pending_write".to_string()),
            other => {
                self.0 = other;
                Err("no_pending_write".into())
            }
        }
    }

    /// Drops the card, if one waits, and returns its call id.
    pub fn take(&mut self) -> Option<String> {
        self.0.take().map(|(id, _)| id)
    }
}

/// App wide assistant state: the settings (loaded at startup, no network)
/// and the one app wide chat.
pub struct AiState {
    pub dir: PathBuf,
    settings: Mutex<AiSettings>,
    /// The one app wide chat (spec 0029).
    chat: Mutex<Option<Arc<super::chat::ChatSession>>>,
}

impl AiState {
    pub fn new(dir: PathBuf) -> Self {
        let settings = super::settings::load(&dir);
        Self {
            dir,
            settings: Mutex::new(settings),
            chat: Mutex::new(None),
        }
    }

    /// Makes `chat` the app wide chat, ending the one before it.
    pub fn set_chat(&self, chat: Arc<super::chat::ChatSession>) {
        if let Some(old) = lock(&self.chat).replace(chat) {
            old.end();
        }
    }

    /// The app wide chat with this id, while it lives.
    pub fn chat(&self, id: &str) -> Option<Arc<super::chat::ChatSession>> {
        lock(&self.chat)
            .clone()
            .filter(|c| c.id == id && !c.is_ended())
    }

    pub fn end_chat(&self, id: &str) -> bool {
        let mut slot = lock(&self.chat);
        if slot.as_ref().is_some_and(|c| c.id == id) {
            if let Some(c) = slot.take() {
                c.end();
            }
            return true;
        }
        false
    }

    pub fn settings(&self) -> AiSettings {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_settings(&self, next: AiSettings) {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = next;
    }

    /// Turning the assistant off, or quitting, ends the chat at once.
    pub fn end_all(&self) {
        if let Some(c) = lock(&self.chat).take() {
            c.end();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
