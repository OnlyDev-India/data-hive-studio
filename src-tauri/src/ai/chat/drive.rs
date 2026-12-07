//! Driving the app (spec 0029 AC-10, AC-14 to AC-17): the rest of the
//! navigation tools, tools on a connection, exports through your save
//! dialog, look settings on an allowlist with Undo, and the connect card.
//! Rust checks the connection, the engine and the allowlist; the webview
//! carries the action out. Nothing here writes data, writes a file or opens
//! a connection without your click.

use super::app::{find_tab, refresh, step, step_with_undo};
use super::app_state::Visible;
use super::tools::{check_access, str_arg};
use super::{ChatSession, YOU_WAIT};
use crate::api::DbKind;
use serde_json::{json, Value};

/// The open connection a call names, checked.
pub(super) fn open_conn(session: &ChatSession, input: &Value) -> Result<(Visible, String), String> {
    let picture = session.picture();
    let v = super::app_state::resolve(&picture, str_arg(input, "connection"))?;
    check_access(session, v)?;
    let conn_id = v.conn_id.clone().ok_or_else(|| {
        format!(
            "{} is not open. Use open_connection to ask the user to connect.",
            v.label
        )
    })?;
    Ok((v.clone(), conn_id))
}

/// "Opened X", with "in the background" when the view stayed put (AC-11).
fn opened(what: &str, answer: &Value) -> String {
    if answer["background"].as_bool().unwrap_or(false) {
        format!("Opened {what} in the background")
    } else {
        format!("Opened {what}")
    }
}

fn tab_reply(r: &Value) -> String {
    json!({ "tab": r["tab"], "background": r["background"].as_bool().unwrap_or(false) }).to_string()
}

/// `open_editor` (AC-10): a new editor tab with the text, not run.
pub(super) async fn open_editor(session: &ChatSession, input: &Value) -> Result<String, String> {
    let (v, conn_id) = open_conn(session, input)?;
    let text = input["text"].as_str().ok_or("`text` is required.")?;
    let args = json!({
        "conn_id": conn_id,
        "mongo": v.is_mongo(),
        "database": str_arg(input, "database").or(v.database.as_deref()),
        "text": text,
    });
    let answer = session.app_action("open_editor", args).await;
    let target = answer
        .as_ref()
        .ok()
        .map(|r| json!({ "conn_id": conn_id, "tab": r["tab"] }));
    let label = match &answer {
        Ok(r) => opened("a new editor", r),
        Err(_) => "Could not open an editor".into(),
    };
    step(session, "open_editor", label, target, answer.is_ok());
    answer.map(|r| tab_reply(&r))
}

/// `focus_tab` (AC-10).
pub(super) async fn focus_tab(session: &ChatSession, input: &Value) -> Result<String, String> {
    let tab = str_arg(input, "tab").ok_or("`tab` is required.")?;
    let p = refresh(session).await;
    let (v, t) = find_tab(&p, str_arg(input, "connection"), Some(tab))?;
    check_access(session, v)?;
    let conn_id = v.conn_id.clone().unwrap_or_default();
    let answer = session
        .app_action("focus_tab", json!({ "conn_id": conn_id, "tab": t.id }))
        .await;
    let target = Some(json!({ "conn_id": conn_id, "tab": t.id }));
    let label = match &answer {
        Ok(r) if r["background"].as_bool().unwrap_or(false) => {
            format!("Left {} for you: you were typing", t.title)
        }
        Ok(_) => format!("Showed {}", t.title),
        Err(_) => format!("Could not show {}", t.title),
    };
    step(session, "focus_tab", label, target, answer.is_ok());
    answer.map(|r| tab_reply(&r))
}

/// `switch_connection` (AC-10): another open connection becomes active.
pub(super) async fn switch_connection(
    session: &ChatSession,
    input: &Value,
) -> Result<String, String> {
    str_arg(input, "connection").ok_or("`connection` is required.")?;
    let (v, conn_id) = open_conn(session, input)?;
    let answer = session
        .app_action("switch_connection", json!({ "conn_id": conn_id }))
        .await;
    let label = match &answer {
        Ok(r) if r["background"].as_bool().unwrap_or(false) => {
            format!("Did not switch to {}: you were typing", v.label)
        }
        Ok(_) => format!("Switched to {}", v.label),
        Err(_) => format!("Could not switch to {}", v.label),
    };
    step(session, "switch_connection", label, None, answer.is_ok());
    let r = answer?;
    refresh(session).await;
    Ok(json!({
        "switched": !r["background"].as_bool().unwrap_or(false),
        // No app wide current database: name it on the calls that use it.
        "database": str_arg(input, "database"),
    })
    .to_string())
}

/// What `open_tool` can open, and on which engines (as the app's own
/// menus offer them).
pub(super) fn tool_supported(tool: &str, kind: DbKind) -> Result<bool, String> {
    use DbKind::*;
    Ok(match tool {
        "er_diagram" | "compare" | "activity" => true,
        "monitor" => matches!(kind, Postgres | Mongodb),
        "query_builder" => matches!(kind, Postgres | Sqlite | Mysql | Mariadb),
        "aggregation" => matches!(kind, Mongodb),
        other => return Err(format!("Unknown tool `{other}`.")),
    })
}

fn tool_name(tool: &str) -> &'static str {
    match tool {
        "er_diagram" => "the ER diagram",
        "compare" => "table compare",
        "monitor" => "the server monitor",
        "query_builder" => "the query builder",
        "aggregation" => "the aggregation builder",
        _ => "Activity",
    }
}

/// `open_tool` (AC-14).
pub(super) async fn open_tool(session: &ChatSession, input: &Value) -> Result<String, String> {
    let (v, conn_id) = open_conn(session, input)?;
    let tool = str_arg(input, "tool").ok_or("`tool` is required.")?;
    let kind = v
        .kind
        .ok_or("DH Studio does not know this connection's engine.")?;
    if !tool_supported(tool, kind)? {
        return Err("Not available for this engine".into());
    }
    let objects: Vec<&str> = input["objects"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if tool == "aggregation" && objects.is_empty() {
        return Err("Name the collection in `objects`.".into());
    }
    let args = json!({
        "conn_id": conn_id,
        "tool": tool,
        "kind": v.engine,
        "database": str_arg(input, "database").or(v.database.as_deref()),
        "schema": str_arg(input, "schema"),
        "objects": objects,
    });
    let answer = session.app_action("open_tool", args).await;
    let target = answer
        .as_ref()
        .ok()
        .map(|r| json!({ "conn_id": conn_id, "tab": r["tab"] }));
    let label = match &answer {
        Ok(r) => opened(tool_name(tool), r),
        Err(_) => format!("Could not open {}", tool_name(tool)),
    };
    step(session, "open_tool", label, target, answer.is_ok());
    answer.map(|r| tab_reply(&r))
}

const EXPORT_FORMATS: [&str; 5] = ["excel", "csv", "json", "sql", "markdown"];

/// `start_export` (AC-15): your save dialog decides; no row reaches the
/// agent, so it works at schema only too.
pub(super) async fn start_export(session: &ChatSession, input: &Value) -> Result<String, String> {
    let (v, conn_id) = open_conn(session, input)?;
    let object = str_arg(input, "object").ok_or("`object` is required.")?;
    let format = str_arg(input, "format")
        .map(str::to_lowercase)
        .ok_or("`format` is required.")?;
    if !EXPORT_FORMATS.contains(&format.as_str()) {
        return Err(format!("`format` is one of {}.", EXPORT_FORMATS.join(", ")));
    }
    let args = json!({
        "conn_id": conn_id,
        "mongo": v.is_mongo(),
        "database": str_arg(input, "database").or(v.database.as_deref()),
        "schema": str_arg(input, "schema"),
        "object": object,
        "format": format,
    });
    let answer = session
        .app_action_within("start_export", args, YOU_WAIT)
        .await;
    let (label, ok) = match &answer {
        Ok(r) if r["status"] == "saved" => (
            format!(
                "Exported {object} to {}",
                r["file"].as_str().unwrap_or("a file")
            ),
            true,
        ),
        Ok(_) => (format!("Export of {object} cancelled"), true),
        Err(_) => (format!("Could not export {object}"), false),
    };
    step(session, "start_export", label, None, ok);
    let r = answer?;
    Ok(if r["status"] == "saved" {
        json!({ "status": "saved", "file": r["file"] })
    } else {
        json!({ "status": "cancelled" })
    }
    .to_string())
}

/// The look and editor settings the assistant may read and change, with the
/// values each takes (AC-16). Anything else is refused, so a new setting
/// stays out of reach until it is added here on purpose.
const SETTINGS: [(&str, Allowed); 8] = [
    ("theme", Allowed::OneOf(&["system", "light", "dark"])),
    (
        "accent",
        Allowed::OneOf(&[
            "blue", "graphite", "purple", "pink", "red", "orange", "yellow", "green", "teal",
        ]),
    ),
    ("font", Allowed::OneOf(&["plex", "system"])),
    ("uiScale", Allowed::Range(50, 200)),
    ("cornerStyle", Allowed::OneOf(&["sharp", "soft", "round"])),
    ("editorFontSize", Allowed::Range(10, 24)),
    (
        "sqlFormatKeywordCase",
        Allowed::OneOf(&["preserve", "upper", "lower"]),
    ),
    ("sqlFormatIndentWidth", Allowed::Range(1, 8)),
];

#[derive(Clone, Copy)]
enum Allowed {
    OneOf(&'static [&'static str]),
    Range(i64, i64),
}

/// The value `set_setting` may store for `key`, or why not.
pub(super) fn check_setting(key: &str, value: &Value) -> Result<Value, String> {
    let (_, allowed) = SETTINGS
        .iter()
        .find(|(k, _)| *k == key)
        .ok_or("This setting can't be changed by the assistant")?;
    match allowed {
        Allowed::OneOf(values) => value
            .as_str()
            .filter(|v| values.contains(v))
            .map(|v| json!(v))
            .ok_or_else(|| format!("`{key}` is one of {}.", values.join(", "))),
        Allowed::Range(lo, hi) => value
            .as_i64()
            .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
            .filter(|n| (*lo..=*hi).contains(n))
            .map(|n| json!(n))
            .ok_or_else(|| format!("`{key}` is a whole number from {lo} to {hi}.")),
    }
}

/// `get_settings`: the allowlisted keys and their values.
pub(super) async fn get_settings(session: &ChatSession) -> Result<String, String> {
    let all = session.app_action("get_settings", json!({})).await?;
    let mut out = serde_json::Map::new();
    for (key, _) in SETTINGS {
        if let Some(v) = all.get(key) {
            out.insert(key.to_string(), v.clone());
        }
    }
    Ok(Value::Object(out).to_string())
}

/// `set_setting` (AC-16): shows old and new value, with Undo.
pub(super) async fn set_setting(session: &ChatSession, input: &Value) -> Result<String, String> {
    let key = str_arg(input, "key").ok_or("`key` is required.")?;
    let value = check_setting(key, &input["value"])?;
    let before = session.app_action("get_settings", json!({})).await?;
    let old = before.get(key).cloned().unwrap_or(Value::Null);
    session
        .app_action("set_setting", json!({ "key": key, "value": value }))
        .await?;
    let label = format!("Changed {key} from {} to {value}", show(&old));
    let id = step_with_undo(session, "set_setting", label, None, true, !old.is_null());
    if !old.is_null() {
        session.keep_undo(&id, key, old.clone());
    }
    Ok(json!({ "key": key, "old": old, "new": value }).to_string())
}

fn show(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// `open_connection` (AC-17): a card with Connect and Cancel; the agent
/// never connects on its own.
pub(super) async fn open_connection(
    session: &ChatSession,
    input: &Value,
) -> Result<String, String> {
    let picture = refresh(session).await;
    let v = super::app_state::resolve(&picture, str_arg(input, "connection"))?;
    check_access(session, v)?;
    if v.is_open() {
        return Err(format!("{} is already open.", v.label));
    }
    let saved_name = v
        .saved_name
        .clone()
        .ok_or("Only a saved connection can be opened.")?;
    let payload = json!({
        "name": v.label,
        "engine": v.engine,
        "label": v.env_label,
        "reason": str_arg(input, "reason").unwrap_or_default(),
    });
    if session.ask_card("connect", payload).await != "connect" {
        step(
            session,
            "open_connection",
            format!("Did not connect to {}", v.label),
            None,
            true,
        );
        return Ok(json!({ "status": "cancelled" }).to_string());
    }
    let answer = session
        .app_action_within("connect", json!({ "saved_name": saved_name }), YOU_WAIT)
        .await;
    let label = match &answer {
        Ok(_) => format!("Connected to {}", v.label),
        Err(_) => format!("Could not connect to {}", v.label),
    };
    step(session, "open_connection", label, None, answer.is_ok());
    answer?;
    refresh(session).await;
    Ok(json!({ "status": "connected" }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allowlisted_look_settings_with_valid_values_pass() {
        assert_eq!(
            check_setting("theme", &json!("dark")).unwrap(),
            json!("dark")
        );
        assert_eq!(
            check_setting("editorFontSize", &json!("16")).unwrap(),
            json!(16)
        );
        assert!(check_setting("editorFontSize", &json!(40)).is_err());
        assert!(check_setting("theme", &json!("neon")).is_err());
        for key in [
            "confirm_writes",
            "read_only",
            "ai_access",
            "saveAppActivity",
            "enabled",
            "env_label",
        ] {
            assert_eq!(
                check_setting(key, &json!(true)).unwrap_err(),
                "This setting can't be changed by the assistant"
            );
        }
    }

    #[test]
    fn tools_follow_the_engines_the_app_offers_them_on() {
        assert!(tool_supported("monitor", DbKind::Postgres).unwrap());
        assert!(!tool_supported("monitor", DbKind::Sqlite).unwrap());
        assert!(!tool_supported("aggregation", DbKind::Postgres).unwrap());
        assert!(!tool_supported("query_builder", DbKind::Mongodb).unwrap());
        assert!(tool_supported("er_diagram", DbKind::Mysql).unwrap());
        assert!(tool_supported("nope", DbKind::Mysql).is_err());
    }
}
