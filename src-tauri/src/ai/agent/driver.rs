//! One driver per agent protocol (spec 0029). A driver owns the agent's
//! process, speaks its protocol and maps everything it reads to one
//! `ChatEvent` stream; the app wide chat session turns those into the
//! events the webview draws. The webview never sees a protocol.

use crate::ai::events::{ChatUsage, ModelView, Supports};

/// What a driver reports, in protocol neutral terms.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatEvent {
    /// The agent takes messages now.
    Ready {
        models: Vec<ModelView>,
        current_model: Option<String>,
        supports: Supports,
    },
    /// The agent's own id for this conversation, for Resume and History.
    SessionId(String),
    /// A block of reply text starts, streams and ends.
    ReplyStart,
    ReplyDelta(String),
    ReplyEnd,
    /// The agent thinks before it answers: shown as one collapsed row
    /// (AC-21).
    ThinkingStart,
    ThinkingDelta(String),
    ThinkingEnd,
    /// The agent called a tool. `ours` is true only for DH Studio's own
    /// MCP tools; anything else is held to the lockdown (AC-4).
    ToolUse {
        id: String,
        name: String,
        ours: bool,
    },
    /// A tool call's result came back to the agent.
    ToolResult {
        id: String,
        is_error: bool,
    },
    /// The agent asked to use a tool that is not DH Studio's and the
    /// driver denied it.
    Denied {
        name: String,
    },
    /// The turn is over. `error` is the agent's own message when it failed.
    TurnEnd {
        usage: Option<ChatUsage>,
        error: Option<String>,
    },
    /// The agent is not signed in or rejected its credentials (AC-28):
    /// `command` is what you run in your own terminal to sign in.
    SignIn {
        reason: String,
        command: String,
    },
    /// Something to tell you in the chat, such as an agent that can't
    /// reach DH Studio's tools.
    Notice(String),
    /// A line the driver could not read: only its type is kept (AC-35).
    Unparsed {
        kind: String,
    },
    /// The process ended on its own.
    Exited {
        code: Option<i32>,
        tail: String,
    },
}

/// Where a driver sends its events.
pub type Sink = std::sync::Arc<dyn Fn(ChatEvent) + Send + Sync>;

/// A running agent behind the app wide chat.
pub trait AgentDriver: Send + Sync {
    /// Hands one user message to the agent: the app state block and your
    /// text, already joined.
    fn send(&self, text: &str) -> Result<(), String>;
    /// Ends the running turn. The driver reports `TurnEnd` once it has.
    fn interrupt(&self);
    /// Uses `model` from the next turn on, keeping the conversation
    /// (AC-23).
    fn set_model(&self, model: &str) -> Result<(), String>;
    /// Ends the agent and every process it started.
    fn shutdown(&self);
}
