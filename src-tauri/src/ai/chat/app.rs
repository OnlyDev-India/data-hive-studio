//! App tools on the app wide chat (spec 0029): Rust resolves the connection
//! and tab and checks access, then the webview carries the action out
//! through `app_action`. Each one shows as a step row, and the ones that
//! change what you see are logged in Activity with origin `assistant`
//! (AC-18).

use super::app_state::{self, AppStateIn, Picture, TabIn, Visible};
use super::tools::{check_access, str_arg};
use super::{now_ms, ChatSession};
use crate::ai::events::AiEvent;
use crate::ai::tools::{target_schema, ToolCtx, ORIGIN};
use serde_json::{json, Value};
use std::time::Instant;

/// Tab kinds that hold editor text.
const EDITOR_KINDS: [&str; 2] = ["sql", "mongo-console"];

/// One step row in the chat; returns its id.
pub(super) fn step(
    session: &ChatSession,
    action: &str,
    label: String,
    target: Option<Value>,
    ok: bool,
) -> String {
    step_with_undo(session, action, label, target, ok, false)
}

pub(super) fn step_with_undo(
    session: &ChatSession,
    action: &str,
    label: String,
    target: Option<Value>,
    ok: bool,
    undo: bool,
) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    session.emit(AiEvent::AppStep {
        id: id.clone(),
        action: action.into(),
        label,
        target,
        ok,
        at: now_ms(),
        undo,
    });
    id
}

/// One Activity entry for an app tool call; a refused or failed call is
/// logged as failed.
pub(super) fn log(
    conn_id: Option<&str>,
    kind: &str,
    target: &str,
    started: Instant,
    out: &Result<String, String>,
) {
    let conn_id = conn_id.unwrap_or_default();
    match out {
        Ok(_) => crate::activity::log_ok_origin(conn_id, kind, target, started, 0, ORIGIN),
        Err(e) => crate::activity::log_err_origin(
            conn_id,
            kind,
            target,
            started,
            &crate::db::DbError::InvalidOperation(e.clone()),
            ORIGIN,
        ),
    }
}

/// The app as it is now: the webview reports again, Rust applies access.
/// Falls back to the last picture if the webview can't answer.
pub(super) async fn refresh(session: &ChatSession) -> Picture {
    let fresh = match session.app_action("app_state", json!({})).await {
        Ok(report) => serde_json::from_value::<AppStateIn>(report).ok(),
        Err(_) => None,
    };
    match fresh {
        Some(input) => {
            let picture = app_state::build(&input, &session.saved(), crate::ai::link::live_conn);
            session.set_picture(picture.clone());
            picture
        }
        None => session.picture(),
    }
}

pub(super) async fn get_app_state(session: &ChatSession) -> Result<String, String> {
    Ok(app_state::render(&refresh(session).await))
}

/// The tab a call names, on the connection it names (else the active one,
/// else any visible one where the id is unique); with no tab, the active
/// tab of that connection.
pub(super) fn find_tab<'a>(
    p: &'a Picture,
    connection: Option<&str>,
    tab: Option<&str>,
) -> Result<(&'a Visible, &'a TabIn), String> {
    let named = connection
        .map(|_| app_state::resolve(p, connection))
        .transpose()?;
    let Some(id) = tab else {
        let v = named.map_or_else(|| app_state::resolve(p, None), Ok)?;
        let active = v
            .active_tab
            .as_deref()
            .ok_or_else(|| format!("{} has no open tab.", v.label))?;
        let t = v
            .tabs
            .iter()
            .find(|t| t.id == active)
            .ok_or("The active tab is gone.")?;
        return Ok((v, t));
    };
    if let Some(v) = named {
        let t = v
            .tabs
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| format!("No tab {id} on {}.", v.label))?;
        return Ok((v, t));
    }
    if let Ok(v) = app_state::resolve(p, None) {
        if let Some(t) = v.tabs.iter().find(|t| t.id == id) {
            return Ok((v, t));
        }
    }
    let mut hits = p
        .conns
        .iter()
        .filter_map(|v| v.tabs.iter().find(|t| t.id == id).map(|t| (v, t)));
    match (hits.next(), hits.next()) {
        (Some(hit), None) => Ok(hit),
        (Some(_), Some(_)) => Err(format!(
            "Several connections have a tab {id}. Name the connection."
        )),
        _ => Err(format!("No tab {id}. Check the app state.")),
    }
}

/// The editor tab a call targets, as `(visible, tab)`.
async fn editor_tab(session: &ChatSession, input: &Value) -> Result<(Visible, TabIn), String> {
    let p = refresh(session).await;
    let (v, t) = find_tab(&p, str_arg(input, "connection"), str_arg(input, "tab"))?;
    if !EDITOR_KINDS.contains(&t.kind.as_str()) {
        return Err(format!(
            "Tab {} is not a query editor. Name an editor tab from the app state.",
            t.id
        ));
    }
    check_access(session, v)?;
    Ok((v.clone(), t.clone()))
}

/// `read_tab` (AC-9): an editor tab's text and selection.
pub(super) async fn read_tab(session: &ChatSession, input: &Value) -> Result<String, String> {
    let (v, t) = editor_tab(session, input).await?;
    let conn_id = v.conn_id.clone().unwrap_or_default();
    let answer = session
        .app_action("read_tab", json!({ "conn_id": conn_id, "tab": t.id }))
        .await;
    let target = Some(json!({ "conn_id": conn_id, "tab": t.id }));
    step(
        session,
        "read_tab",
        format!("Read {}", t.title),
        target,
        answer.is_ok(),
    );
    let r = answer?;
    Ok(json!({
        "tab": t.id,
        "title": t.title,
        "connection": v.label,
        "text": r["text"],
        "selection": r["selection"],
    })
    .to_string())
}

/// `suggest_editor_text`: the full new text, shown in that tab as an inline
/// diff you accept or reject (0026 AC-6).
pub(super) async fn suggest_editor_text(
    session: &ChatSession,
    input: &Value,
) -> Result<String, String> {
    let text = input["text"].as_str().ok_or("`text` is required.")?;
    let (v, t) = editor_tab(session, input).await?;
    let conn_id = v.conn_id.clone().unwrap_or_default();
    let args = json!({
        "conn_id": conn_id,
        "tab": t.id,
        "text": text,
        "note": str_arg(input, "note").unwrap_or_default(),
    });
    let answer = session.app_action("suggest_editor_text", args).await;
    let target = Some(json!({ "conn_id": conn_id, "tab": t.id }));
    let label = if answer.is_ok() {
        format!("Suggested a change in {}", t.title)
    } else {
        format!("Could not suggest a change in {}", t.title)
    };
    step(
        session,
        "suggest_editor_text",
        label,
        target,
        answer.is_ok(),
    );
    answer?;
    Ok(json!({ "status": "pending", "note": "The user sees it as a diff and accepts or rejects it." }).to_string())
}

/// Whether `name` is a table, view or collection there, so a wrong name is
/// refused before any tab opens. Reads its columns, as `describe_object`
/// does: an object with none does not exist.
async fn object_exists(
    v: &Visible,
    conn_id: &str,
    input: &Value,
    name: &str,
) -> Result<bool, String> {
    let ctx = ToolCtx {
        conn_id: conn_id.to_string(),
        database: str_arg(input, "database")
            .or(v.database.as_deref())
            .map(str::to_string),
        schema: None,
        kind: v.kind.ok_or("unknown engine")?,
        access: v.access,
        read_only: v.read_only,
    };
    let schema = if v.is_mongo() {
        None
    } else {
        Some(target_schema(&ctx, input).await)
    };
    let t = crate::db::table_schema(conn_id, ctx.database.as_deref(), schema.as_deref(), name)
        .await
        .map_err(|e| e.to_string())?;
    Ok(!t.columns.is_empty())
}

/// `open_object` (AC-10).
pub(super) async fn open_object(session: &ChatSession, input: &Value) -> Result<String, String> {
    let picture = session.picture();
    let v = app_state::resolve(&picture, str_arg(input, "connection"))?;
    check_access(session, v)?;
    let conn_id = v
        .conn_id
        .clone()
        .ok_or_else(|| format!("{} is not open.", v.label))?;
    let name = str_arg(input, "name").ok_or("`name` is required.")?;
    if !object_exists(v, &conn_id, input, name).await? {
        return Err(format!(
            "No object named {name} on {}. Check the name with the user.",
            v.label
        ));
    }
    let view = match str_arg(input, "view") {
        None | Some("data") => "data",
        Some("structure") => "structure",
        Some(_) => return Err("`view` is data or structure.".into()),
    };
    let args = json!({
        "conn_id": conn_id,
        "mongo": v.is_mongo(),
        "database": str_arg(input, "database").or(v.database.as_deref()),
        "schema": str_arg(input, "schema"),
        "name": name,
        "view": view,
    });
    let answer = session.app_action("open_object", args).await;
    let ok = answer.is_ok();
    let target = answer
        .as_ref()
        .ok()
        .map(|r| json!({ "conn_id": conn_id, "tab": r["tab"] }));
    step(
        session,
        "open_object",
        if ok {
            format!("Opened {name}")
        } else {
            format!("Could not open {name}")
        },
        target,
        ok,
    );
    let r = answer?;
    Ok(
        json!({ "tab": r["tab"], "background": r["background"].as_bool().unwrap_or(false) })
            .to_string(),
    )
}
