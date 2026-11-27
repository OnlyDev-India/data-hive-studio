//! The AI query assistant (spec 0026), desktop only. Rust owns everything
//! that touches a key, a provider or the database; the webview only renders
//! the events a session sends. Off until you turn it on: nothing here makes
//! a network call while `AiSettings.enabled` is false.

pub mod access;
pub mod agent;
mod api_loop;
pub mod chat;
pub mod detect;
pub mod link;
mod events;
pub(crate) mod mcp;
mod prompt;
pub(crate) mod providers;
pub mod secrets;
mod session;
pub mod settings;
mod summary;
mod tools;

pub use api_loop::run_task;
pub use events::{AiEvent, HistoryEntry, ModelView};
pub use prompt::{system as system_prompt, SendRequest};
pub use providers::supported as provider_supported;
pub use session::{AgentHandle, AiState, Session, WriteDecision};
pub use summary::schema_summary;
pub(crate) use tools::ORIGIN;
pub use tools::{TaskLimits, ToolCtx};

/// The default model for a new Anthropic provider.
pub const ANTHROPIC_DEFAULT_MODEL: &str = "claude-opus-5-5";
