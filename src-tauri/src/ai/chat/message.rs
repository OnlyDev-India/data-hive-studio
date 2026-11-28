//! One message you send on the app wide chat (spec 0029): your text, the
//! `@` chips you attached (AC-25), and for the editor actions the mode with
//! that tab's text (AC-24, AC-32). Rust turns it into what the agent reads:
//! the app state block, the mode's template, the chips' context blocks,
//! then your text.

use super::app_state::{self, Picture, Visible};
use super::tools::check_access;
use super::ChatSession;
use serde::{Deserialize, Serialize};

/// The schema the app state block may carry: about 8,000 tokens at four
/// characters a token.
const BUDGET_CHARS: usize = 8_000 * 4;

/// What a message asks for. Every mode but `chat` carries an editor tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendMode {
    #[default]
    Chat,
    Cmdk,
    Explain,
    Fix,
}

impl SendMode {
    /// The label your message shows with in the chat.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Chat => None,
            Self::Cmdk => Some("Cmd+K"),
            Self::Explain => Some("Explain"),
            Self::Fix => Some("Fix with AI"),
        }
    }
}

/// A table, view or collection you picked from the `@` menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chip {
    pub conn_id: String,
    /// `table`, `view` or `collection`.
    pub kind: String,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub schema: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outgoing {
    pub text: String,
    #[serde(default)]
    pub chips: Vec<Chip>,
    #[serde(default)]
    pub mode: SendMode,
    #[serde(default)]
    pub tab_id: Option<String>,
    #[serde(default)]
    pub editor_text: Option<String>,
    #[serde(default)]
    pub selection: Option<String>,
    /// Fix only: the statement that failed and the database's error.
    #[serde(default)]
    pub statement: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

impl Outgoing {
    /// What the chat shows folded under the label: the code the action is
    /// about.
    pub fn detail(&self) -> Option<String> {
        let code = match self.mode {
            SendMode::Chat => None,
            SendMode::Fix => self.statement.as_deref(),
            _ => self
                .selection
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(self.editor_text.as_deref()),
        };
        code.map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_string)
    }

    /// Fails when there is nothing to send, or an editor action names a tab
    /// that is not on a connection the assistant may see: that tab's text
    /// never leaves the machine.
    pub fn check(&self, picture: &Picture) -> Result<(), String> {
        if self.mode == SendMode::Chat {
            return if self.text.trim().is_empty() {
                Err("empty".into())
            } else {
                Ok(())
            };
        }
        let tab = self.tab_id.as_deref().ok_or("no_tab")?;
        tab_conn(picture, tab)
            .map(|_| ())
            .ok_or_else(|| "tab_not_visible".into())
    }
}

fn tab_conn<'a>(picture: &'a Picture, tab: &str) -> Option<&'a Visible> {
    picture
        .conns
        .iter()
        .find(|c| c.tabs.iter().any(|t| t.id == tab))
}

fn fence(lang: &str, code: &str) -> String {
    format!("```{lang}\n{}\n```", code.trim_end())
}

/// The mode's instruction, with the code it is about.
pub fn template(out: &Outgoing, picture: &Picture) -> String {
    let text = out.text.trim();
    let Some(tab) = out.tab_id.as_deref() else {
        return text.to_string();
    };
    let Some(conn) = tab_conn(picture, tab) else {
        return text.to_string();
    };
    let lang = if conn.is_mongo() { "js" } else { "sql" };
    let on = format!("editor tab `{tab}` on {}", conn.label);
    let editor = out.editor_text.as_deref().unwrap_or_default();
    let selection = out.selection.as_deref().filter(|s| !s.trim().is_empty());
    let request = |head: String| {
        if text.is_empty() {
            head
        } else {
            format!("{head}\n\nThe user adds: {text}")
        }
    };
    match out.mode {
        SendMode::Chat => text.to_string(),
        SendMode::Explain => request(format!(
            "Explain the query in {on}: what it does, step by step, in plain words. Do not change it.\n\n{}",
            fence(lang, selection.unwrap_or(editor))
        )),
        SendMode::Fix => request(format!(
            "This statement failed in {on}.\n\nStatement:\n{}\n\nDatabase error:\n{}\n\nFind the cause, send the \
             corrected text to that tab with suggest_editor_text (tab `{tab}`), then say in a line or two what was wrong.",
            fence(lang, out.statement.as_deref().unwrap_or(editor)),
            fence("text", out.last_error.as_deref().unwrap_or("(no error text)")),
        )),
        SendMode::Cmdk => {
            let mut head = format!(
                "Write or change the query in {on} as the user asks below. Send the result with \
                 suggest_editor_text aimed at tab `{tab}`; do not run it.\n\nCurrent text:\n{}",
                fence(lang, editor)
            );
            if let Some(sel) = selection {
                head.push_str(&format!("\n\nThe user selected this part:\n{}", fence(lang, sel)));
            }
            format!("{head}\n\nRequest: {text}")
        }
    }
}

/// The chips' context blocks: each object's connection, name, and its
/// columns and types (a collection's sampled fields), within the 0026
/// schema budget; past it, names only.
pub async fn chip_blocks(
    session: &ChatSession,
    chips: &[Chip],
    picture: &Picture,
) -> Option<String> {
    let mut lines = Vec::new();
    let mut used = 0;
    for chip in chips {
        let Some(v) = picture
            .conns
            .iter()
            .find(|c| c.conn_id.as_deref() == Some(chip.conn_id.as_str()))
        else {
            continue;
        };
        if check_access(session, v).is_err() {
            continue;
        }
        let mut place = format!("{} ({}) on {}", chip.name, chip.kind, v.label);
        if let Some(db) = chip.database.as_deref().or(v.database.as_deref()) {
            place.push_str(&format!(", database {db}"));
        }
        if let Some(schema) = &chip.schema {
            place.push_str(&format!(", schema {schema}"));
        }
        let columns = if used < BUDGET_CHARS {
            let target = if v.is_mongo() {
                None
            } else {
                chip.schema.as_deref()
            };
            crate::db::table_schema(&chip.conn_id, chip.database.as_deref(), target, &chip.name)
                .await
                .ok()
                .map(|t| {
                    t.columns
                        .into_iter()
                        .map(|c| format!("{} {}", c.name, c.data_type))
                        .collect::<Vec<_>>()
                })
        } else {
            None
        };
        let line = match columns {
            Some(cols) if used + place.len() + cols.join(", ").len() < BUDGET_CHARS => {
                format!("- {place}: {}", cols.join(", "))
            }
            _ => format!("- {place} (call describe_object for its columns)"),
        };
        used += line.len() + 1;
        lines.push(line);
    }
    (!lines.is_empty()).then(|| format!("Objects the user attached:\n{}", lines.join("\n")))
}

/// Everything the agent reads for one message.
pub async fn compose(session: &ChatSession, out: &Outgoing, picture: &Picture) -> String {
    let mut parts = vec![app_state::render(picture)];
    if let Some(chips) = chip_blocks(session, &out.chips, picture).await {
        parts.push(chips);
    }
    parts.push(template(out, picture));
    parts.join("\n\n")
}

/// The heads `template` starts each editor action with, and their labels.
const HEADS: [(&str, SendMode); 3] = [
    ("Explain the query in editor tab", SendMode::Explain),
    ("This statement failed in editor tab", SendMode::Fix),
    ("Write or change the query in editor tab", SendMode::Cmdk),
];

/// A message as `compose` sent it, read back for History: the label of an
/// editor action, and your own words without the app state block, the
/// chips' blocks or the mode's instruction.
pub fn unwrap_sent(sent: &str) -> (Option<&'static str>, String) {
    let mut rest = sent.trim();
    if let Some(body) = rest.strip_prefix("```app-state") {
        rest = body
            .find("```")
            .map_or("", |end| &body[end + 3..])
            .trim_start();
    }
    if rest.starts_with("Objects the user attached:") {
        rest = rest.split_once("\n\n").map_or("", |(_, r)| r).trim_start();
    }
    let Some((_, mode)) = HEADS.iter().find(|(head, _)| rest.starts_with(head)) else {
        return (None, rest.trim().to_string());
    };
    let own = match mode {
        SendMode::Cmdk => rest.rsplit_once("\n\nRequest: ").map(|(_, r)| r),
        _ => rest.rsplit_once("\n\nThe user adds: ").map(|(_, r)| r),
    };
    (mode.label(), own.unwrap_or_default().trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::chat::app_state::TabIn;

    #[test]
    fn a_sent_message_reads_back_as_your_words() {
        let p = picture();
        let block = app_state::render(&p);
        let chat = format!(
            "{block}\n\nObjects the user attached:\n- orders (table) on shop\n\nhow many orders?"
        );
        assert_eq!(unwrap_sent(&chat), (None, "how many orders?".into()));
        let fix = format!(
            "{block}\n\n{}",
            template(
                &Outgoing {
                    text: "quick".into(),
                    ..fix()
                },
                &p
            )
        );
        assert_eq!(unwrap_sent(&fix), (Some("Fix with AI"), "quick".into()));
        let cmdk = Outgoing {
            mode: SendMode::Cmdk,
            tab_id: Some("sql:1".into()),
            editor_text: Some("select 1".into()),
            text: "count orders".into(),
            ..Default::default()
        };
        assert_eq!(
            unwrap_sent(&template(&cmdk, &p)),
            (Some("Cmd+K"), "count orders".into())
        );
    }
    use crate::ai::settings::AiAccess;

    fn picture() -> Picture {
        Picture {
            conns: vec![Visible {
                label: "shop".into(),
                name: "shop".into(),
                conn_id: Some("c1".into()),
                saved_name: None,
                kind: Some(crate::api::DbKind::Postgres),
                engine: "PostgreSQL".into(),
                env_label: None,
                access: AiAccess::SchemaResults,
                read_only: false,
                database: Some("shop".into()),
                tabs: vec![TabIn {
                    id: "sql:1".into(),
                    kind: "sql".into(),
                    title: "Query".into(),
                    object: None,
                    agent: false,
                }],
                active_tab: Some("sql:1".into()),
            }],
            active: Some(0),
        }
    }

    fn fix() -> Outgoing {
        Outgoing {
            mode: SendMode::Fix,
            tab_id: Some("sql:1".into()),
            statement: Some("selct 1".into()),
            last_error: Some("syntax error at \"selct\"".into()),
            ..Default::default()
        }
    }

    #[test]
    fn an_editor_action_needs_a_tab_on_a_visible_connection() {
        let p = picture();
        assert!(fix().check(&p).is_ok());
        let hidden = Outgoing {
            tab_id: Some("sql:9".into()),
            ..fix()
        };
        assert_eq!(hidden.check(&p).unwrap_err(), "tab_not_visible");
        assert_eq!(Outgoing::default().check(&p).unwrap_err(), "empty");
    }

    #[test]
    fn fix_carries_the_statement_the_error_and_the_tab_to_answer_in() {
        let t = template(&fix(), &picture());
        assert!(t.contains("```sql\nselct 1\n```"));
        assert!(t.contains("syntax error"));
        assert!(t.contains("suggest_editor_text (tab `sql:1`)"));
        assert_eq!(fix().detail().as_deref(), Some("selct 1"));
    }

    #[test]
    fn explain_prefers_the_selection_and_chat_is_your_text_alone() {
        let out = Outgoing {
            mode: SendMode::Explain,
            tab_id: Some("sql:1".into()),
            editor_text: Some("select 1; select 2".into()),
            selection: Some("select 2".into()),
            text: "briefly".into(),
            ..Default::default()
        };
        let t = template(&out, &picture());
        assert!(t.contains("```sql\nselect 2\n```") && t.ends_with("The user adds: briefly"));
        let chat = Outgoing {
            text: " hi ".into(),
            ..Default::default()
        };
        assert_eq!(template(&chat, &picture()), "hi");
    }
}
