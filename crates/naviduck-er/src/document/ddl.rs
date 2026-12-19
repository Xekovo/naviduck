//! Offline DDL preview generation for physical model objects and summary text for
//! conceptual/logical entities.

use naviduck_model::object::Scope;
use naviduck_schema::object_design;
use naviduck_sql::definition::DefinitionDraft;
use naviduck_sql::dialect::Dialect;

use super::model::{Model, ModelDefinition, ModelEntity, ModelTable};

/// Generates offline CREATE SQL preview for a physical table using `TableDesign::create_sql`
/// and optional role header, indexes, and comments.
pub fn table_ddl_preview(
    table: &ModelTable,
    database: &str,
    schema: Option<&str>,
    dialect: &dyn Dialect,
) -> String {
    let mut lines = Vec::new();
    if let Some(header) = table.role.ddl_comment_header() {
        lines.push(header.to_string());
    }
    let scope = Scope::new(
        "",
        database,
        schema.filter(|s| !s.is_empty()).map(str::to_string),
    );
    let name = if table.design.name.trim().is_empty() {
        "untitled_table"
    } else {
        table.design.name.trim()
    };
    match table.design.create_sql(dialect, &scope, name) {
        Ok(sql) => lines.push(format!("{sql};")),
        Err(err) => lines.push(format!("-- {err}")),
    }
    for idx in &table.design.indexes {
        let trimmed = idx.trim();
        if !trimmed.is_empty() {
            lines.push(format!("{trimmed};"));
        }
    }
    if !table.design.comment.trim().is_empty() && dialect.features().separate_comments {
        lines.push(format!(
            "COMMENT ON TABLE {} IS {};",
            dialect.qualified(&scope, name),
            dialect.string_literal(table.design.comment.trim())
        ));
    }
    lines.join("\n")
}

/// Generates offline CREATE SQL preview for a physical view, function, or procedure.
pub fn definition_ddl_preview(
    def: &ModelDefinition,
    database: &str,
    schema: Option<&str>,
    dialect: &dyn Dialect,
) -> String {
    let scope = Scope::new(
        "",
        database,
        schema.filter(|s| !s.is_empty()).map(str::to_string),
    );
    let raw = def.raw
        || naviduck_sql::span::spans(&def.body, dialect.lex())
            .into_iter()
            .find(|sp| !sp.kind.is_comment() && !sp.text(&def.body).trim().is_empty())
            .is_some_and(|sp| sp.text(&def.body).eq_ignore_ascii_case("CREATE"));
    let draft = DefinitionDraft {
        kind: def.kind.into(),
        name: if def.name.trim().is_empty() {
            "untitled".to_string()
        } else {
            def.name.trim().to_string()
        },
        previous: None,
        body: def.body.clone(),
        raw,
        loaded: String::new(),
        server_ddl: String::new(),
        options: def.options.clone(),
    };
    match object_design::plan(dialect, &scope, &draft) {
        Ok(stmts) if !stmts.is_empty() => stmts
            .into_iter()
            .map(|s| format!("{};", s.trim_end_matches(';')))
            .collect::<Vec<_>>()
            .join("\n\n"),
        Ok(_) => def.body.clone(),
        Err(err) => format!("-- {err}"),
    }
}

/// Human-readable specification preview for a conceptual/logical entity.
pub fn entity_summary_preview(entity: &ModelEntity, model: &Model) -> String {
    let mut lines = vec![format!("ENTITY {}", entity.name)];
    if !entity.display_name.is_empty() {
        lines.push(format!("  Display Name: {}", entity.display_name));
    }
    if !entity.comment.is_empty() {
        lines.push(format!("  Comment: {}", entity.comment));
    }
    lines.push("  Attributes:".into());
    for attr in &entity.attributes {
        let mut flags = Vec::new();
        if attr.primary_key {
            flags.push("PK");
        }
        if !attr.nullable {
            flags.push("NOT NULL");
        }
        if attr.indexed {
            flags.push("INDEX");
        }
        let flag_str = if flags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", flags.join(", "))
        };
        lines.push(format!(
            "    - {}: {}{flag_str}",
            attr.name, attr.logical_type
        ));
    }
    let rels: Vec<_> = model
        .relationships
        .iter()
        .filter(|r| r.from_entity == entity.id || r.to_entity == entity.id)
        .collect();
    if !rels.is_empty() {
        lines.push("  Relationships:".into());
        for r in rels {
            let from_name = model
                .find_entity(r.from_entity)
                .map_or("?", |e| e.name.as_str());
            let to_name = model
                .find_entity(r.to_entity)
                .map_or("?", |e| e.name.as_str());
            lines.push(format!(
                "    - {} ({} {} -> {} {})",
                r.name,
                from_name,
                r.from_cardinality.label(),
                r.to_cardinality.label(),
                to_name
            ));
        }
    }
    lines.join("\n")
}
