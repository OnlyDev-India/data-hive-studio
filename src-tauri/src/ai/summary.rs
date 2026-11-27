//! The schema summary sent with the system prompt (AC-13): table or
//! collection names with their columns and types, up to about 8,000 tokens
//! (estimated as characters / 4), then names only. Details past the budget
//! come on demand through `describe_object`.

use super::tools::{self, ToolCtx};
use crate::db::{self, SchemaObjectKind};

/// About 8,000 tokens at four characters a token.
pub const BUDGET_CHARS: usize = 8_000 * 4;

/// Builds the summary text one object at a time. Pure, so the budget rule
/// is testable without a database.
pub struct SummaryBuilder {
    budget: usize,
    full: Vec<String>,
    used: usize,
    names_only: Vec<String>,
}

impl SummaryBuilder {
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            full: Vec::new(),
            used: 0,
            names_only: Vec::new(),
        }
    }

    /// True while there is room left for another object with its columns.
    pub fn has_room(&self) -> bool {
        self.names_only.is_empty() && self.used < self.budget
    }

    /// Adds an object with its columns, or only its name once the line
    /// would go past the budget (and for every object after it).
    pub fn push(&mut self, name: &str, columns: &[(String, String)]) {
        if self.has_room() {
            let cols: Vec<String> = columns.iter().map(|(c, t)| format!("{c} {t}")).collect();
            let line = format!("- {name}({})", cols.join(", "));
            if self.used + line.len() < self.budget {
                self.used += line.len() + 1;
                self.full.push(line);
                return;
            }
        }
        self.names_only.push(name.to_string());
    }

    pub fn finish(self, schema: &str, noun: &str) -> String {
        let mut out = format!("Schema summary ({noun}s in {schema}, with columns and types):\n");
        if self.full.is_empty() && self.names_only.is_empty() {
            out.push_str(&format!("(no {noun}s)"));
            return out;
        }
        out.push_str(&self.full.join("\n"));
        if !self.names_only.is_empty() {
            if !self.full.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!(
                "More {noun}s, names only (call describe_object for their columns): {}",
                self.names_only.join(", ")
            ));
        }
        out
    }
}

/// The summary for the session's database and schema, or `None` when the
/// object list can't be read (the model can still call `list_objects`).
pub async fn schema_summary(ctx: &ToolCtx) -> Option<String> {
    let mongo = super::prompt::is_mongo(ctx.kind);
    let schema = tools::target_schema(ctx, &serde_json::Value::Null).await;
    let kinds: &[SchemaObjectKind] = if mongo {
        &[SchemaObjectKind::Table]
    } else {
        &[SchemaObjectKind::Table, SchemaObjectKind::View]
    };
    let mut names = Vec::new();
    for kind in kinds {
        let objects =
            db::list_schema_objects(&ctx.conn_id, ctx.database.as_deref(), &schema, *kind)
                .await
                .ok()?;
        names.extend(objects.into_iter().map(|o| o.name));
    }
    let mut b = SummaryBuilder::new(BUDGET_CHARS);
    for name in &names {
        if !b.has_room() {
            b.push(name, &[]);
            continue;
        }
        let target = if mongo { None } else { Some(schema.as_str()) };
        let columns =
            match db::table_schema(&ctx.conn_id, ctx.database.as_deref(), target, name).await {
                Ok(t) => t
                    .columns
                    .into_iter()
                    .map(|c| (c.name, c.data_type))
                    .collect(),
                Err(_) => Vec::new(),
            };
        b.push(name, &columns);
    }
    Some(b.finish(&schema, if mongo { "collection" } else { "table" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(n: usize) -> Vec<(String, String)> {
        (0..n)
            .map(|i| (format!("c{i}"), "text".to_string()))
            .collect()
    }

    #[test]
    fn small_schema_is_sent_in_full() {
        let mut b = SummaryBuilder::new(BUDGET_CHARS);
        b.push(
            "users",
            &[("id".into(), "int".into()), ("email".into(), "text".into())],
        );
        b.push("orders", &cols(1));
        let s = b.finish("public", "table");
        assert!(s.contains("- users(id int, email text)"));
        assert!(s.contains("- orders(c0 text)"));
        assert!(!s.contains("names only"));
    }

    #[test]
    fn past_the_budget_only_names_are_sent() {
        let mut b = SummaryBuilder::new(60);
        b.push("a", &cols(2));
        b.push("big", &cols(20));
        // Once one object falls back to its name, every later one does too,
        // even if it would fit.
        b.push("c", &cols(1));
        let s = b.finish("public", "table");
        assert!(s.contains("- a(c0 text, c1 text)"));
        assert!(!s.contains("big("));
        assert!(s.ends_with("names only (call describe_object for their columns): big, c"));
    }

    #[test]
    fn the_budget_is_about_eight_thousand_tokens() {
        let mut b = SummaryBuilder::new(BUDGET_CHARS);
        for i in 0..2_000 {
            b.push(&format!("t{i}"), &cols(5));
        }
        let s = b.finish("public", "table");
        let full_part = s.split("More tables").next().unwrap();
        assert!(full_part.len() <= BUDGET_CHARS + 100);
        assert!(s.contains("t1999"));
    }

    #[test]
    fn empty_schema_says_so() {
        let s = SummaryBuilder::new(BUDGET_CHARS).finish("main", "collection");
        assert!(s.ends_with("(no collections)"));
    }
}
