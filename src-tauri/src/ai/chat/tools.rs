//! DH Studio's MCP tools for the app wide chat (spec 0029). Every call
//! resolves its `connection` against the visible connections and checks
//! that connection's access level at the moment of the call; an Off
//! connection is never named or touched (AC-8). Database tools run in
//! `db.rs`; app tools are validated in `app.rs`, then carried out by the
//! webview through `app_action`.

use super::app_state::Visible;
use super::{agent_tab, app, db, drive, ChatSession};
use crate::ai::access;
use crate::ai::mcp::text_result;
use crate::ai::settings::AiAccess;
use crate::ai::tools::{ToolDef, ToolResult};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ListToolsResult, PaginatedRequestParams,
    ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone)]
pub struct ChatTools {
    session: Arc<ChatSession>,
}

impl ChatTools {
    pub fn new(session: Arc<ChatSession>) -> Self {
        Self { session }
    }
}

struct Def {
    name: &'static str,
    description: &'static str,
    /// The tool's own inputs; `required` lists the ones it needs.
    props: Value,
    required: &'static [&'static str],
    /// Takes `connection`, `database` and `schema` (AC-6).
    on_connection: bool,
}

fn where_props() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(
        "connection".into(),
        json!({ "type": "string", "description": "Connection name from the app state; omit for the active one." }),
    );
    m.insert(
        "database".into(),
        json!({ "type": "string", "description": "Database; omit for the connection's current one." }),
    );
    m.insert(
        "schema".into(),
        json!({ "type": "string", "description": "Schema (SQL only); omit for the current one." }),
    );
    m
}

fn tab_props() -> Value {
    json!({
        "tab": { "type": "string", "description": "Tab id from the app state; omit for the active tab." },
        "connection": { "type": "string", "description": "The tab's connection, when its id is on several." }
    })
}

fn defs() -> Vec<Def> {
    vec![
        Def {
            name: "get_app_state",
            description: "Get the app state again: the connections you may see with their access level, \
                          the active connection and database, and the open tabs. Each user message \
                          already starts with it; call this after the app changed mid task.",
            props: json!({}),
            required: &[],
            on_connection: false,
        },
        Def {
            name: "list_objects",
            description: "List the tables and views (or MongoDB collections) in a schema of a connection's \
                          database.",
            props: json!({}),
            required: &[],
            on_connection: true,
        },
        Def {
            name: "describe_object",
            description: "Describe one table, view or collection: columns with types, nullability and keys, \
                          foreign keys and indexes. For MongoDB, the fields inferred from sampled documents.",
            props: json!({ "name": { "type": "string", "description": "Table, view or collection name." } }),
            required: &["name"],
            on_connection: true,
        },
        Def {
            name: "run_read_query",
            description: "Run ONE read statement (SQL: SELECT, WITH, VALUES, SHOW, EXPLAIN; MongoDB shell: \
                          find, findOne, aggregate without $out or $merge, countDocuments, distinct) and get \
                          the first 50 rows back, cells clipped at 500 characters, with the total row count. \
                          It always runs read only: a write or several statements are refused and nothing \
                          runs. Refused on a connection at schema only. Use propose_write for writes.",
            props: json!({ "statement": { "type": "string", "description": "Exactly one read statement." } }),
            required: &["statement"],
            on_connection: true,
        },
        Def {
            name: "propose_write",
            description: "Ask the user to run ONE statement that changes data or schema (SQL INSERT, UPDATE, \
                          DELETE, DDL; MongoDB insertOne, updateMany, deleteOne, createIndex, ...). The user \
                          sees the exact statement and your reason, and runs or rejects it; this call waits \
                          for that. You get rows affected, the error, or rejected. Never retry a rejected \
                          write unasked. Refused on a read only connection.",
            props: json!({
                "statement": { "type": "string", "description": "The exact statement to run." },
                "reason": { "type": "string", "description": "One short line on why it is needed." }
            }),
            required: &["statement", "reason"],
            on_connection: true,
        },
        Def {
            name: "read_tab",
            description: "Read the text and the current selection of a query editor tab.",
            props: tab_props(),
            required: &[],
            on_connection: false,
        },
        Def {
            name: "suggest_editor_text",
            description: "Propose new text for a query editor tab. Send the COMPLETE new editor text, not a \
                          fragment: the user sees it as a diff against what is there now and accepts or \
                          rejects each change. Use this whenever you write or change a query in an editor.",
            props: {
                let mut p = tab_props();
                p["text"] = json!({ "type": "string", "description": "The full new editor text." });
                p["note"] = json!({ "type": "string", "description": "One short line on what changed." });
                p
            },
            required: &["text", "note"],
            on_connection: false,
        },
        Def {
            name: "open_object",
            description: "Open a table, view or MongoDB collection in a tab the user can see, showing its \
                          data or its structure. Use it whenever you talk about a specific object.",
            props: json!({
                "name": { "type": "string", "description": "Table, view or collection name." },
                "view": { "type": "string", "enum": ["data", "structure"], "description": "What the tab shows; data by default." }
            }),
            required: &["name"],
            on_connection: true,
        },
        Def {
            name: "open_editor",
            description: "Open a new query editor tab with the given text, without running it.",
            props: json!({ "text": { "type": "string", "description": "The editor text." } }),
            required: &["text"],
            on_connection: true,
        },
        Def {
            name: "focus_tab",
            description: "Bring an open tab forward. Never moves the view while the user is typing.",
            props: tab_props(),
            required: &["tab"],
            on_connection: false,
        },
        Def {
            name: "switch_connection",
            description: "Make another OPEN connection the active one. For one that is not open, use \
                          open_connection.",
            props: json!({}),
            required: &["connection"],
            on_connection: true,
        },
        Def {
            name: "open_connection",
            description: "Ask the user to connect to a saved connection that is not open. The user sees \
                          a card with your reason and connects or cancels; this call waits for that. You \
                          never connect on your own.",
            props: json!({
                "connection": { "type": "string", "description": "Connection name from the app state." },
                "reason": { "type": "string", "description": "One short line on why you need it." }
            }),
            required: &["connection", "reason"],
            on_connection: false,
        },
        Def {
            name: "run_in_tab",
            description: "Run ONE read statement where the user can see it: in the connection's agent tab \
                          (a query editor tab marked with the assistant icon, created on first use), with \
                          the result in the tab's grid. Same rules as run_read_query: read only, one \
                          statement, a write or a script is refused and nothing runs. You get the column \
                          names and, unless the connection is at schema only, the first 50 rows with the \
                          total. Prefer it to run_read_query when the user should see the result.",
            props: json!({ "statement": { "type": "string", "description": "Exactly one read statement." } }),
            required: &["statement"],
            on_connection: true,
        },
        Def {
            name: "open_tool",
            description: "Open a tool on a connection: er_diagram (focused on `objects`), compare (left and \
                          right tables in `objects`), monitor, query_builder (on the table in `objects`), \
                          aggregation (MongoDB, on the collection in `objects`) or activity. A tool the \
                          engine lacks returns \"Not available for this engine\".",
            props: json!({
                "tool": { "type": "string", "enum": ["er_diagram", "compare", "monitor", "query_builder", "aggregation", "activity"] },
                "objects": { "type": "array", "items": { "type": "string" }, "description": "Tables or collections the tool starts on." }
            }),
            required: &["tool"],
            on_connection: true,
        },
        Def {
            name: "start_export",
            description: "Export a whole table, view or collection to a file. The user's save dialog \
                          opens with a suggested name and nothing is written until they save. You get \
                          saved with the file name, or cancelled. No row data comes back to you.",
            props: json!({
                "object": { "type": "string", "description": "Table, view or collection name." },
                "format": { "type": "string", "enum": ["excel", "csv", "json", "sql", "markdown"] }
            }),
            required: &["object", "format"],
            on_connection: true,
        },
        Def {
            name: "get_settings",
            description: "Read the look and editor settings you may change, with their values.",
            props: json!({}),
            required: &[],
            on_connection: false,
        },
        Def {
            name: "set_setting",
            description: "Change one look or editor setting from get_settings (theme, accent, font, \
                          uiScale, cornerStyle, editorFontSize, sqlFormatKeywordCase, sqlFormatIndentWidth). \
                          The user can undo it. Every other setting is refused.",
            props: json!({
                "key": { "type": "string" },
                "value": { "description": "The new value." }
            }),
            required: &["key", "value"],
            on_connection: false,
        },
    ]
}

fn schema_of(d: &Def) -> Map<String, Value> {
    let mut props = if d.on_connection {
        where_props()
    } else {
        Map::new()
    };
    if let Value::Object(own) = &d.props {
        props.extend(own.clone());
    }
    let mut m = Map::new();
    m.insert("type".into(), json!("object"));
    m.insert("properties".into(), Value::Object(props));
    if !d.required.is_empty() {
        m.insert("required".into(), json!(d.required));
    }
    m.insert("additionalProperties".into(), json!(false));
    m
}

/// The connection's access level now (0026 AC-12, spec 0030). An open
/// connection resolves by its recorded target against the saved entries,
/// strictest wins; a closed one is the saved entry by its own name. A
/// connection that closed since the picture was built reads as missing.
/// Off reads as missing.
pub(super) fn check_access(session: &ChatSession, v: &Visible) -> Result<AiAccess, String> {
    let level = match v.conn_id.as_deref() {
        Some(id) => crate::ai::link::resolve(id, &session.saved()).map(|r| r.level),
        None => v
            .saved_name
            .as_deref()
            .and_then(|n| session.saved_meta(n))
            .map(|m| access::effective(m.ai_access, m.guard.env_label.as_deref())),
    }
    .unwrap_or(AiAccess::Off);
    if level == AiAccess::Off {
        return Err(format!("No connection named {}", v.label));
    }
    Ok(level)
}

pub(super) fn str_arg<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The Activity kind an app tool is logged under, if it is logged (AC-18).
fn activity_kind(tool: &str) -> Option<&'static str> {
    match tool {
        "open_object" | "open_editor" | "focus_tab" | "switch_connection" => Some("open"),
        "open_tool" => Some("open_tool"),
        "start_export" => Some("export"),
        "set_setting" => Some("setting"),
        "open_connection" => Some("connect"),
        _ => None,
    }
}

/// What an Activity entry names for an app tool call.
fn activity_target<'a>(tool: &'a str, input: &'a Value) -> &'a str {
    ["name", "object", "tool", "key", "tab"]
        .iter()
        .find_map(|k| str_arg(input, k))
        .or_else(|| str_arg(input, "connection"))
        .unwrap_or(tool)
}

impl ServerHandler for ChatTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let list = defs()
            .iter()
            .map(|d| Tool::new(d.name, d.description, Arc::new(schema_of(d))))
            .collect();
        Ok(ListToolsResult::with_all_items(list))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let input = Value::Object(request.arguments.unwrap_or_default());
        let r = call(&self.session, &request.name, &input).await;
        Ok(text_result(r.content, r.is_error))
    }
}

/// DH Studio's tools as the API key path hands them to the provider
/// (AC-34): the same names, descriptions and inputs as over MCP.
pub(super) fn api_defs() -> Vec<ToolDef> {
    defs()
        .iter()
        .map(|d| ToolDef {
            name: d.name,
            description: d.description,
            schema: Value::Object(schema_of(d)),
        })
        .collect()
}

fn refused(message: &str) -> ToolResult {
    ToolResult {
        content: json!({ "error": message }).to_string(),
        is_error: true,
    }
}

/// Runs one of DH Studio's tools for the agent: the MCP server and the API
/// key loop both come through here, so every check is the same.
pub(super) async fn call(session: &Arc<ChatSession>, name: &str, input: &Value) -> ToolResult {
    if !session.accepts_tool_calls() {
        return refused("No task is running: the user stopped it or it ended.");
    }
    if !session.count_tool_call() {
        session.stop();
        return refused("Tool call limit reached for this task.");
    }
    if let "list_objects" | "describe_object" | "run_read_query" | "propose_write" = name {
        let out = db::call(session, name, input).await;
        log::info!(
            "ai chat tool {name} {}",
            if out.as_ref().is_ok_and(|r| !r.is_error) {
                "ok"
            } else {
                "failed"
            }
        );
        return out.unwrap_or_else(|message| refused(&message));
    }
    let started = Instant::now();
    let out = match name {
        "get_app_state" => app::get_app_state(session).await,
        "read_tab" => app::read_tab(session, input).await,
        "suggest_editor_text" => app::suggest_editor_text(session, input).await,
        "open_object" => app::open_object(session, input).await,
        "open_editor" => drive::open_editor(session, input).await,
        "focus_tab" => drive::focus_tab(session, input).await,
        "switch_connection" => drive::switch_connection(session, input).await,
        "open_connection" => drive::open_connection(session, input).await,
        "run_in_tab" => agent_tab::run_in_tab(session, input).await,
        "open_tool" => drive::open_tool(session, input).await,
        "start_export" => drive::start_export(session, input).await,
        "get_settings" => drive::get_settings(session).await,
        "set_setting" => drive::set_setting(session, input).await,
        other => Err(format!("Unknown tool `{other}`.")),
    };
    log::info!(
        "ai chat tool {name} {}",
        if out.is_ok() { "ok" } else { "failed" }
    );
    if let Some(kind) = activity_kind(name) {
        let picture = session.picture();
        let conn_id = super::app_state::resolve(&picture, str_arg(input, "connection"))
            .ok()
            .and_then(|v| v.conn_id.clone());
        app::log(
            conn_id.as_deref(),
            kind,
            activity_target(name, input),
            started,
            &out,
        );
    }
    match out {
        Ok(content) => ToolResult {
            content,
            is_error: false,
        },
        Err(message) => refused(&message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ACP agents get permission only for the names in `DH_TOOLS`: a new
    /// tool missing there would be denied and trip the tripwire.
    #[test]
    fn the_acp_allow_list_names_every_tool() {
        let mut ours: Vec<&str> = defs().iter().map(|d| d.name).collect();
        let mut allowed = crate::ai::agent::drivers::acp::launch::DH_TOOLS.to_vec();
        ours.sort_unstable();
        allowed.sort_unstable();
        assert_eq!(ours, allowed);
    }

    #[test]
    fn every_tool_on_a_connection_takes_where_it_runs() {
        for d in defs() {
            let s = schema_of(&d);
            let props = s["properties"].as_object().unwrap();
            assert_eq!(
                props.contains_key("connection"),
                d.on_connection || d.props.get("connection").is_some(),
                "{}",
                d.name
            );
            for r in d.required {
                assert!(props.contains_key(*r), "{} requires {r}", d.name);
            }
        }
    }
}
