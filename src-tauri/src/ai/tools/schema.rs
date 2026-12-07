//! `list_objects` and `describe_object`: what the model learns names from.

use super::{db_err, target_schema, ToolCtx};
use crate::db::{self, SchemaObjectKind};
use serde_json::{json, Value};

pub(super) async fn list_objects(ctx: &ToolCtx, input: &Value) -> Result<Value, String> {
    let schema = target_schema(ctx, input).await;
    let kinds: &[(SchemaObjectKind, &str)] = if ctx.is_mongo() {
        &[(SchemaObjectKind::Table, "collection")]
    } else {
        &[
            (SchemaObjectKind::Table, "table"),
            (SchemaObjectKind::View, "view"),
        ]
    };
    let mut out = Vec::new();
    for (kind, label) in kinds {
        let objects =
            db::list_schema_objects(&ctx.conn_id, ctx.database.as_deref(), &schema, *kind)
                .await
                .map_err(|e| db_err(ctx, e))?;
        out.extend(
            objects
                .into_iter()
                .map(|o| json!({ "name": o.name, "kind": label })),
        );
    }
    Ok(json!({ "schema": schema, "objects": out }))
}

pub(super) async fn describe_object(ctx: &ToolCtx, input: &Value) -> Result<Value, String> {
    let Some(name) = input["name"].as_str().filter(|n| !n.is_empty()) else {
        return Err("`name` is required.".into());
    };
    let schema = if ctx.is_mongo() {
        None
    } else {
        Some(target_schema(ctx, input).await)
    };
    let t = db::table_schema(
        &ctx.conn_id,
        ctx.database.as_deref(),
        schema.as_deref(),
        name,
    )
    .await
    .map_err(|e| db_err(ctx, e))?;
    if t.columns.is_empty() {
        return Err(format!("not_found: no object named `{name}`"));
    }
    let columns: Vec<Value> = t
        .columns
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "type": c.data_type,
                "nullable": !c.not_null,
                "primary_key": c.primary_key,
            })
        })
        .collect();
    let foreign_keys: Vec<Value> = t
        .foreign_keys
        .iter()
        .map(|f| json!({ "column": f.column, "references": format!("{}.{}", f.referenced_table, f.referenced_column) }))
        .collect();
    let indexes: Vec<Value> = t
        .indexes
        .iter()
        .map(|i| json!({ "name": i.name, "unique": i.unique, "columns": i.columns }))
        .collect();
    Ok(json!({
        "name": name,
        "kind": if t.kind.is_empty() { "table" } else { t.kind.as_str() },
        "columns": columns,
        "foreign_keys": foreign_keys,
        "indexes": indexes,
    }))
}
