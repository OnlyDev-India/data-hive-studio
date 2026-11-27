//! What a session tells the webview, over the `Channel` handed to
//! `ai_session_start`. The panel renders the conversation from these alone.

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiEvent {
    /// Reply text as it streams. On the app wide chat (spec 0029) `id`
    /// names the reply message it belongs to.
    TextDelta {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        text: String,
    },
    StepStarted {
        call_id: String,
        tool: String,
        statement: String,
        /// The connection and database the call ran on: the app wide chat
        /// (spec 0029) names one per call.
        #[serde(skip_serializing_if = "Option::is_none")]
        conn_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        database: Option<String>,
    },
    StepFinished {
        call_id: String,
        status: StepStatus,
        elapsed_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        preview: Option<Value>,
    },
    /// `propose_write` is waiting for you: one card per session at a time.
    WriteProposed {
        call_id: String,
        statement: String,
        reason: String,
        /// The connection and database it runs on (spec 0029).
        #[serde(skip_serializing_if = "Option::is_none")]
        conn_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        database: Option<String>,
    },
    /// How the card ended, as the agent was told.
    WriteResolved {
        call_id: String,
        status: WriteStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        rows_affected: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    EditorSuggestion {
        text: String,
        note: String,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
    },
    Error {
        kind: String,
        message: String,
        /// The last lines an agent process wrote to stderr (AC-18).
        #[serde(skip_serializing_if = "Option::is_none")]
        stderr_tail: Option<String>,
    },
    /// Where an installed agent is: `starting` (the first start also
    /// downloads its adapter), `ready`, or `needs_auth`.
    AgentState {
        state: AgentState,
    },
    /// The agent isn't signed in (AC-17): a button per method it offers,
    /// else the terminal command that signs it in.
    /// On the app wide chat (spec 0029 AC-28) `methods` is empty and
    /// `agent` and `reason` say who and why: the card shows the command to
    /// run in your own terminal, with Copy and Retry.
    AuthRequired {
        methods: Vec<AuthMethodView>,
        #[serde(skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Terminal output from an installed agent (spec 0027), base64, batched
    /// every 16 ms or 32 KB.
    PtyOutput {
        data: String,
    },
    /// The agent's CLI exited on its own: its code and last lines.
    Exited {
        code: Option<u32>,
        tail: String,
        can_resume: bool,
    },
    /// The agent's own id for the chat, which Resume and the sign in
    /// card's Retry continue (spec 0029 AC-28, AC-35).
    AgentSession {
        id: String,
    },
    /// A chat picked from History, before it resumes (spec 0029 AC-29).
    HistoryLoaded {
        items: Vec<HistoryItem>,
    },
    /// What the header and chat can offer for this agent (spec 0027
    /// AC-8), from its row in `profiles.rs`. Sent once at session start.
    AgentProfile {
        profile: ProfileView,
    },
    /// The agent's session log was found (AC-10). A new id on the same
    /// session means the agent started another conversation (`/clear`).
    LogAttached {
        agent_session_id: String,
    },
    /// One item for the chat view, parsed from the agent's own log (AC-6).
    ChatItem {
        item: ChatItem,
    },
    /// The header's model and mode, and whether a turn is running.
    AgentStatus {
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        busy: bool,
    },
    /// The CLI waits for an answer (AC-9).
    Waiting {
        kind: WaitingKind,
        text: String,
    },
    WaitingCleared,
    Done {
        reason: DoneReason,
    },
    /// The app wide chat (spec 0029): the agent takes messages now.
    Ready {
        models: Vec<ModelView>,
        #[serde(skip_serializing_if = "Option::is_none")]
        current_model: Option<String>,
        supports: Supports,
    },
    /// A reply starts; its text follows in `text_delta` with the same id.
    MessageStart {
        id: String,
        at: u64,
    },
    MessageEnd {
        id: String,
    },
    /// The webview runs one app action and answers with
    /// `ai_app_action_result`.
    AppAction {
        request_id: String,
        action: String,
        args: Value,
    },
    /// One line in the chat for an app action that ran ("Opened orders").
    AppStep {
        id: String,
        action: String,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<Value>,
        ok: bool,
        at: u64,
        /// A setting change you can undo with `ai_setting_undo` (AC-16).
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        undo: bool,
    },
    /// A card waits for your answer (`ai_card_answer`): `connect` for now.
    Card {
        request_id: String,
        kind: String,
        payload: Value,
    },
    CardCleared {
        request_id: String,
    },
    /// A tool of the agent's own was denied (AC-4).
    Blocked {
        tool: String,
    },
    /// The agent ran a tool of its own: the session is stopped (AC-4).
    Tripwire {
        tool: String,
    },
    TurnEnd {
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<ChatUsage>,
    },
    /// Your message, as it goes to the agent: sent now, or out of the
    /// queue. `label` and `detail` show an editor action folded (AC-32).
    UserMessage {
        id: String,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        chips: Vec<String>,
        at: u64,
    },
    /// The agent's thinking: a row that opens, then closes with how long
    /// it took (AC-21).
    Thinking {
        id: String,
        done: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        at: u64,
    },
    /// The messages waiting for the turn to end (AC-26).
    Queue {
        items: Vec<QueuedView>,
        paused: bool,
    },
    Notice {
        text: String,
    },
}

/// One past chat in History (spec 0029 AC-29).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub id: String,
    pub title: String,
    pub updated_at: u64,
}

/// One row of a reopened chat. Steps keep the tool only; result rows are
/// never kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistoryItem {
    User {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        at: u64,
    },
    Reply {
        text: String,
        at: u64,
    },
    Step {
        tool: String,
        at: u64,
    },
}

/// One queued message as the queue strip shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueuedView {
    pub id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A model the agent offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelView {
    pub id: String,
    pub label: String,
}

/// What the agent can do beyond a plain turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Supports {
    pub interrupt: bool,
    /// History can list this agent's past chats (AC-29).
    pub history: bool,
    pub resume: bool,
    pub usage: bool,
}

/// How full the context window is after a turn, as the agent reports it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ChatUsage {
    pub used: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
}

/// What the webview needs from an agent's profile row.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileView {
    /// A log reader exists, so the chat view can show.
    pub chat: bool,
    pub models: Vec<String>,
    /// `/model <name>` works; otherwise a pick opens the agent's own
    /// picker in terminal view.
    pub model_arg: bool,
    /// The agent has its own model picker (`/model`).
    pub model_picker: bool,
    pub modes: Vec<String>,
    /// The mode toggle opens the agent's mode screen instead of cycling.
    pub mode_opens_screen: bool,
    pub has_mode: bool,
    /// Allow and Deny can answer a permission prompt.
    pub answers: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingKind {
    Permission,
    Question,
    /// No hook said so: a tool call has no result and the screen went
    /// quiet for 3 seconds.
    Maybe,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatItem {
    User {
        text: String,
    },
    Reply {
        text: String,
    },
    /// One of the agent's own tool calls; sent again with the same `id`
    /// when its result arrives.
    AgentTool {
        id: String,
        name: String,
        summary: String,
        status: AgentToolStatus,
    },
    Notice {
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentToolStatus {
    Running,
    Ok,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Starting,
    Ready,
    NeedsAuth,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthMethodView {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Ok,
    Refused,
    Failed,
    Timeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteStatus {
    Ran,
    Rejected,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DoneReason {
    Finished,
    Stopped,
    Limit,
    Error,
}
