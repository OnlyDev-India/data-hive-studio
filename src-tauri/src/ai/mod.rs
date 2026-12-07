//! The AI query assistant (specs 0026 and 0029), desktop only: one app wide
//! chat. Rust owns everything that touches a key, a provider or the
//! database; the webview only renders the events a session sends. Off
//! until you turn it on: nothing here makes a network call while
//! `AiSettings.enabled` is false.

pub mod access;
pub mod agent;
pub mod chat;
pub mod detect;
mod events;
pub mod link;
pub(crate) mod mcp;
pub(crate) mod providers;
pub mod secrets;
mod session;
pub mod settings;
mod tools;

pub use events::{AiEvent, HistoryEntry, ModelView};
pub use session::{AiState, WriteDecision};
pub(crate) use tools::{TaskLimits, ORIGIN};

/// The default model for a new Anthropic provider.
pub const ANTHROPIC_DEFAULT_MODEL: &str = "claude-opus-5-5";
