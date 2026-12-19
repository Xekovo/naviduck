//! Pure SQL export generator for physical models (`F-MDL-006`, 70-models-er.md §8.1).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use naviduck_model::object::{ObjectKind, Scope};
use naviduck_schema::table_design::{
    ColumnProperty, EntryKind, TableDesign, edit_column, parse_entry,
};
use naviduck_sql::dialect::Dialect;
use naviduck_sql::span::{self, SpanKind};
use uuid::Uuid;

use crate::document::ddl::definition_ddl_preview;
use crate::document::model::{Model, ModelDefinition, ModelRoutineKind, ModelSchema, ModelTable};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExportObjectKind {
    Table,
    View,
    Function,
    Procedure,
}

#[derive(Clone, Debug)]
pub struct ExportSqlOptions {
    pub database: String,
    pub schema: String,
    pub server_version: String,
    pub include_schema_name: bool,
    pub include_drop_sql: bool,
    pub drop_cascade: bool,
    pub include_primary_keys: bool,
    pub include_indexes: bool,
    pub include_foreign_keys: bool,
    pub include_uniques: bool,
    pub include_checks: bool,
    pub include_triggers: bool,
    pub include_character_set: bool,
    pub include_auto_increment: bool,
    pub include_excludes: bool,
}

impl Default for ExportSqlOptions {
    fn default() -> Self {
        Self {
            database: String::new(),
            schema: String::new(),
            server_version: String::new(),
            include_schema_name: false,
            include_drop_sql: false,
            drop_cascade: false,
            include_primary_keys: true,
            include_indexes: true,
            include_foreign_keys: true,
            include_uniques: true,
            include_checks: true,
            include_triggers: true,
            include_character_set: true,
            include_auto_increment: true,
            include_excludes: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ExportObjectSelection {
    /// Selected object IDs. When `None`, every object in the target schema is exported.
    pub selected_ids: Option<HashSet<Uuid>>,
}

impl ExportObjectSelection {
    pub fn contains(&self, id: Uuid) -> bool {
        self.selected_ids.as_ref().is_none_or(|s| s.contains(&id))
    }
}

#[derive(Clone, Debug)]
pub struct ExportSqlResult {
    pub sql: String,
    pub statement_count: usize,
    pub warnings: Vec<String>,
}

/// Generates a UTF-8 SQL script (no BOM) for the selected objects in `model`.
pub fn generate_model_sql(
    model: &Model,
    dialect: &dyn Dialect,
    opts: &ExportSqlOptions,
    selection: &ExportObjectSelection,
) -> Result<ExportSqlResult, String> {
    let schema = find_schema(model, &opts.database, &opts.schema)
        .ok_or_else(|| "Target database/schema not found in model.".to_string())?;

    let scope = if opts.include_schema_name {
        Scope::new(
            "",
            &opts.database,
            (!opts.schema.trim().is_empty()).then(|| opts.schema.clone()),
        )
    } else {
        Scope::new("", "", None)
    };

    let tables: Vec<&ModelTable> = schema
        .tables
        .iter()
        .filter(|t| selection.contains(t.id))
        .collect();
    let views: Vec<&ModelDefinition> = schema
        .views
        .iter()
        .filter(|v| selection.contains(v.id))
        .collect();
    let routines: Vec<&ModelDefinition> = schema
        .routines
        .iter()
        .filter(|r| selection.contains(r.id))
        .collect();

    let (ordered_tables, deferred_fks) = order_tables_and_cycles(&tables, dialect);
    let mut warnings = Vec::new();
    let mut blocks: Vec<String> = Vec::new();
    let mut statement_count = 0usize;

    blocks.push(format!(
        "-- Naviduck Model SQL Export ({})",
        model.name.trim()
    ));

    if opts.include_drop_sql {
        let mut drops = Vec::new();
        for r in routines.iter().rev() {
            if let Some(stmt) = routine_drop_sql(dialect, &scope, r, true, opts.drop_cascade) {
                drops.push(format!("{stmt};"));
                statement_count += 1;
            }
        }
        for v in views.iter().rev() {
            if let Some(stmt) =
                dialect.drop_object_sql(&scope, ObjectKind::View, &v.name, true, opts.drop_cascade)
            {
                drops.push(format!("{stmt};"));
                statement_count += 1;
            }
        }
        for tbl in ordered_tables.iter().rev() {
            if let Some(stmt) = dialect.drop_object_sql(
                &scope,
                ObjectKind::Table,
                &tbl.design.name,
                true,
                opts.drop_cascade,
            ) {
                drops.push(format!("{stmt};"));
                statement_count += 1;
            }
        }
        if !drops.is_empty() {
            blocks.push(drops.join("\n"));
        }
    }

    for tbl in &ordered_tables {
        let deferred_for_table: Vec<usize> = deferred_fks
            .iter()
            .filter(|(tid, _)| *tid == tbl.id)
            .map(|(_, ix)| *ix)
            .collect();
        let filtered = filter_table_design(&tbl.design, dialect, opts, &deferred_for_table);
        let mut tbl_lines = Vec::new();
        if let Some(header) = tbl.role.ddl_comment_header() {
            tbl_lines.push(header.to_string());
        }
        match filtered.create_sql(dialect, &scope, &filtered.name) {
            Ok(sql) => {
                tbl_lines.push(format!("{sql};"));
                statement_count += 1;
            }
            Err(err) => {
                warnings.push(format!("{}: {err}", tbl.design.name));
                tbl_lines.push(format!("-- Failed to generate {}: {err}", tbl.design.name));
            }
        }
        if opts.include_indexes {
            for idx in &filtered.indexes {
                let trimmed = idx.trim().trim_end_matches(';');
                if !trimmed.is_empty() {
                    tbl_lines.push(format!("{trimmed};"));
                    statement_count += 1;
                }
            }
        }
        if dialect.features().separate_comments {
            if !filtered.comment.trim().is_empty() {
                tbl_lines.push(format!(
                    "COMMENT ON TABLE {} IS {};",
                    dialect.qualified(&scope, &filtered.name),
                    dialect.string_literal(filtered.comment.trim())
                ));
                statement_count += 1;
            }
            for col in &filtered.columns {
                if !col.comment.trim().is_empty() {
                    tbl_lines.push(format!(
                        "COMMENT ON COLUMN {}.{} IS {};",
                        dialect.qualified(&scope, &filtered.name),
                        dialect.quote_ident(&col.name),
                        dialect.string_literal(col.comment.trim())
                    ));
                    statement_count += 1;
                }
            }
        }
        if !filtered.owner.trim().is_empty()
            && let Some(sql) =
                dialect.table_owner_sql(&dialect.qualified(&scope, &filtered.name), &filtered.owner)
        {
            tbl_lines.push(format!("{};", sql.trim_end_matches(';')));
            statement_count += 1;
        }
        if opts.include_triggers {
            for trig in filtered.triggers.iter().flatten() {
                let trimmed = trig.trim().trim_end_matches(';');
                if !trimmed.is_empty() {
                    tbl_lines.push(format!("{trimmed};"));
                    statement_count += 1;
                }
            }
        }
        blocks.push(tbl_lines.join("\n"));
    }

    if opts.include_foreign_keys && !deferred_fks.is_empty() {
        let mut alter_lines = Vec::new();
        for (tbl_id, constraint_ix) in deferred_fks {
            let Some(tbl) = tables.iter().find(|t| t.id == tbl_id) else {
                continue;
            };
            let Some(raw) = tbl.design.constraints.get(constraint_ix) else {
                continue;
            };
            if dialect.features().rebuilds_tables {
                warnings.push(format!(
                    "Cyclic foreign key on '{}' cannot be deferred via ALTER TABLE on this database.",
                    tbl.design.name
                ));
                continue;
            }
            let stmt = format!(
                "ALTER TABLE {} ADD {};",
                dialect.qualified(&scope, &tbl.design.name),
                raw.trim().trim_end_matches(';')
            );
            alter_lines.push(stmt);
            statement_count += 1;
        }
        if !alter_lines.is_empty() {
            blocks.push(alter_lines.join("\n"));
        }
    }

    for v in &views {
        let db_name = if opts.include_schema_name {
            opts.database.as_str()
        } else {
            ""
        };
        let sch_name = if opts.include_schema_name && !opts.schema.trim().is_empty() {
            Some(opts.schema.as_str())
        } else {
            None
        };
        let ddl = definition_ddl_preview(v, db_name, sch_name, dialect);
        if !ddl.trim().is_empty() {
            blocks.push(ddl);
            statement_count += 1;
        }
    }

    for r in &routines {
        let db_name = if opts.include_schema_name {
            opts.database.as_str()
        } else {
            ""
        };
        let sch_name = if opts.include_schema_name && !opts.schema.trim().is_empty() {
            Some(opts.schema.as_str())
        } else {
            None
        };
        let ddl = definition_ddl_preview(r, db_name, sch_name, dialect);
        if !ddl.trim().is_empty() {
            if dialect.features().needs_delimiter_for_routines && ddl.contains(';') {
                blocks.push(format!(
                    "DELIMITER ;;\n{};;\nDELIMITER ;",
                    ddl.trim().trim_end_matches(';')
                ));
            } else {
                blocks.push(ddl);
            }
            statement_count += 1;
        }
    }

    Ok(ExportSqlResult {
        sql: format!("{}\n", blocks.join("\n\n")),
        statement_count,
        warnings,
    })
}

/// Atomically writes UTF-8 SQL (no BOM) to `path`, verifying that its parent directory exists.
pub fn write_model_sql_atomic(path: &Path, sql: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "Invalid destination path.".to_string())?;
    if !parent.exists() {
        return Err(format!("Directory does not exist: {}", parent.display()));
    }
    naviduck_model::paths::write_atomic(path, sql.as_bytes())
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

pub(crate) fn find_schema<'a>(
    model: &'a Model,
    database: &str,
    schema: &str,
) -> Option<&'a ModelSchema> {
    let db = model
        .databases
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(database))
        .or_else(|| model.databases.first())?;
    db.schemas
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(schema))
        .or_else(|| db.schemas.first())
}

pub(crate) fn routine_drop_sql(
    dialect: &dyn Dialect,
    scope: &Scope,
    def: &ModelDefinition,
    if_exists: bool,
    cascade: bool,
) -> Option<String> {
    if !dialect.object_kinds().contains(&ObjectKind::Function) {
        return None;
    }
    let kw = match def.kind {
        ModelRoutineKind::Procedure => "PROCEDURE",
        ModelRoutineKind::Function => "FUNCTION",
        ModelRoutineKind::View => "VIEW",
    };
    let target = dialect.qualified(scope, &def.name);
    let mut sql = if if_exists {
        format!("DROP {kw} IF EXISTS {target}")
    } else {
        format!("DROP {kw} {target}")
    };
    if cascade && dialect.features().supports_drop_cascade {
        sql.push_str(" CASCADE");
    }
    Some(sql)
}

/// Orders `tables` topologically by foreign key references (parents before children).
/// Foreign key constraints that close a dependency cycle are returned in `deferred` as
/// `(child_table_id, constraint_index)` so they can be emitted as trailing `ALTER TABLE` clauses.
pub(crate) fn order_tables_and_cycles<'a>(
    tables: &[&'a ModelTable],
    dialect: &dyn Dialect,
) -> (Vec<&'a ModelTable>, Vec<(Uuid, usize)>) {
    let n = tables.len();
    let name_to_ix: HashMap<String, usize> = tables
        .iter()
        .enumerate()
        .map(|(i, t)| (t.design.name.to_ascii_lowercase(), i))
        .collect();

    // edges[parent] contains children that reference parent.
    let mut edges: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    let mut indegree: Vec<usize> = vec![0; n];
    let mut fk_refs: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n]; // child -> [(constraint_ix, parent_ix)]

    for (child_ix, tbl) in tables.iter().enumerate() {
        for (c_ix, raw) in tbl.design.constraints.iter().enumerate() {
            if let Some(entry) = parse_entry(raw, dialect)
                && entry.kind == EntryKind::ForeignKey
                && let Some(&parent_ix) =
                    name_to_ix.get(&entry.reference_table.to_ascii_lowercase())
            {
                if parent_ix == child_ix {
                    continue;
                }
                fk_refs[child_ix].push((c_ix, parent_ix));
                if edges[parent_ix].insert(child_ix) {
                    indegree[child_ix] += 1;
                }
            }
        }
    }

    let mut ready: BTreeSet<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
    let mut ordered_indices = Vec::with_capacity(n);
    let mut seen = vec![false; n];

    while let Some(u) = ready.pop_first() {
        seen[u] = true;
        ordered_indices.push(u);
        for &v in &edges[u] {
            indegree[v] -= 1;
            if indegree[v] == 0 {
                ready.insert(v);
            }
        }
    }

    // Any remaining nodes participate in a cycle; append them in deterministic order.
    let mut pos_in_order = vec![0usize; n];
    for (i, s) in seen.iter().enumerate() {
        if !s {
            ordered_indices.push(i);
        }
    }
    for (pos, &ix) in ordered_indices.iter().enumerate() {
        pos_in_order[ix] = pos;
    }

    let mut deferred = Vec::new();
    for &child_ix in &ordered_indices {
        for &(c_ix, parent_ix) in &fk_refs[child_ix] {
            if pos_in_order[parent_ix] > pos_in_order[child_ix] {
                deferred.push((tables[child_ix].id, c_ix));
            }
        }
    }

    let ordered = ordered_indices.into_iter().map(|i| tables[i]).collect();
    (ordered, deferred)
}

fn filter_table_design(
    src: &TableDesign,
    dialect: &dyn Dialect,
    opts: &ExportSqlOptions,
    deferred_fk_indices: &[usize],
) -> TableDesign {
    let mut out = src.clone();

    if !opts.include_character_set || !opts.include_auto_increment {
        for col in &mut out.columns {
            let mut def = col.definition.clone();
            if !opts.include_character_set {
                if let Ok(updated) = edit_column(&def, ColumnProperty::Charset, "", dialect) {
                    def = updated;
                }
                if let Ok(updated) = edit_column(&def, ColumnProperty::Collation, "", dialect) {
                    def = updated;
                }
            }
            if !opts.include_auto_increment {
                if let Ok(updated) = edit_column(&def, ColumnProperty::AutoIncrement, "", dialect) {
                    def = updated;
                }
                if let Ok(updated) = edit_column(&def, ColumnProperty::Identity, "", dialect) {
                    def = updated;
                }
            }
            col.definition = def;
        }
        out.options = strip_table_options(&out.options, dialect, opts);
    }

    let mut filtered_constraints = Vec::with_capacity(src.constraints.len());
    for (ix, raw) in src.constraints.iter().enumerate() {
        let Some(entry) = parse_entry(raw, dialect) else {
            filtered_constraints.push(raw.clone());
            continue;
        };
        let keep = match entry.kind {
            EntryKind::Primary => opts.include_primary_keys,
            EntryKind::Unique => opts.include_uniques,
            EntryKind::Check => opts.include_checks,
            EntryKind::Exclude => opts.include_excludes && dialect.features().supports_exclude,
            EntryKind::Index => opts.include_indexes,
            EntryKind::ForeignKey => {
                opts.include_foreign_keys && !deferred_fk_indices.contains(&ix)
            }
            EntryKind::Advanced => true,
        };
        if keep {
            filtered_constraints.push(raw.clone());
        }
    }
    out.constraints = filtered_constraints;

    if !opts.include_indexes {
        out.indexes.clear();
    }
    if !opts.include_triggers {
        out.triggers = Some(Vec::new());
    }
    out
}

fn strip_table_options(options: &str, dialect: &dyn Dialect, opts: &ExportSqlOptions) -> String {
    let trimmed = options.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let spans = span::spans(trimmed, dialect.lex());
    let mut skip_ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let tokens: Vec<_> = spans
        .iter()
        .filter(|s| s.kind != SpanKind::LineComment && s.kind != SpanKind::BlockComment)
        .collect();
    let mut i = 0;
    while i < tokens.len() {
        let word = tokens[i].text(trimmed);
        if !opts.include_character_set
            && word.eq_ignore_ascii_case("DEFAULT")
            && tokens.get(i + 1).is_some_and(|t| {
                t.text(trimmed).eq_ignore_ascii_case("CHARSET")
                    || t.text(trimmed).eq_ignore_ascii_case("CHARACTER")
            })
        {
            let start = tokens[i].range.start;
            let mut end_idx = i + 1;
            if tokens[end_idx]
                .text(trimmed)
                .eq_ignore_ascii_case("CHARACTER")
                && tokens
                    .get(end_idx + 1)
                    .is_some_and(|t| t.text(trimmed).eq_ignore_ascii_case("SET"))
            {
                end_idx += 1;
            }
            if tokens
                .get(end_idx + 1)
                .is_some_and(|t| t.text(trimmed) == "=")
            {
                end_idx += 1;
            }
            if tokens.get(end_idx + 1).is_some() {
                end_idx += 1;
            }
            skip_ranges.push(start..tokens[end_idx].range.end);
            i = end_idx + 1;
            continue;
        }
        if !opts.include_character_set
            && (word.eq_ignore_ascii_case("CHARSET") || word.eq_ignore_ascii_case("COLLATE"))
        {
            let start = tokens[i].range.start;
            let mut end_idx = i;
            if tokens
                .get(end_idx + 1)
                .is_some_and(|t| t.text(trimmed) == "=")
            {
                end_idx += 1;
            }
            if tokens.get(end_idx + 1).is_some() {
                end_idx += 1;
            }
            skip_ranges.push(start..tokens[end_idx].range.end);
            i = end_idx + 1;
            continue;
        }
        if !opts.include_auto_increment && word.eq_ignore_ascii_case("AUTO_INCREMENT") {
            let start = tokens[i].range.start;
            let mut end_idx = i;
            if tokens
                .get(end_idx + 1)
                .is_some_and(|t| t.text(trimmed) == "=")
            {
                end_idx += 1;
                if tokens.get(end_idx + 1).is_some() {
                    end_idx += 1;
                }
            }
            skip_ranges.push(start..tokens[end_idx].range.end);
            i = end_idx + 1;
            continue;
        }
        i += 1;
    }

    if skip_ranges.is_empty() {
        return trimmed.to_string();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut cursor = 0;
    for r in skip_ranges {
        if r.start > cursor {
            out.push_str(&trimmed[cursor..r.start]);
        }
        cursor = r.end;
    }
    if cursor < trimmed.len() {
        out.push_str(&trimmed[cursor..]);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_schema::table_design::DesignColumn;

    use crate::document::model::{ModelingMethod, PhysicalSpec, TableRole};

    #[test]
    fn topological_order_puts_parents_first_and_defers_cycles() {
        let pg = naviduck_postgres::PostgresDialect;
        let mut users = TableDesign::blank(&pg);
        users.name = "users".into();

        let mut orders = TableDesign::blank(&pg);
        orders.name = "orders".into();
        orders
            .columns
            .push(DesignColumn::new(2, "user_id", "integer NOT NULL"));
        orders.constraints.push(
            "CONSTRAINT fk_orders_user FOREIGN KEY (\"user_id\") REFERENCES \"users\" (\"id\")"
                .into(),
        );

        let mut items = TableDesign::blank(&pg);
        items.name = "order_items".into();
        items
            .columns
            .push(DesignColumn::new(2, "order_id", "integer NOT NULL"));
        items.constraints.push(
            "CONSTRAINT fk_items_order FOREIGN KEY (\"order_id\") REFERENCES \"orders\" (\"id\")"
                .into(),
        );

        let mut model = Model::new_physical(
            "Shop",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "postgres".into(),
                target_version: "16".into(),
            },
            Some("public"),
        );
        // Deliberately push child before parent.
        model.databases[0].schemas[0].tables.push(ModelTable::new(
            "order_items",
            TableRole::Normal,
            items,
        ));
        model.databases[0].schemas[0].tables.push(ModelTable::new(
            "orders",
            TableRole::Normal,
            orders,
        ));
        model.databases[0].schemas[0].tables.push(ModelTable::new(
            "users",
            TableRole::Normal,
            users,
        ));

        let opts = ExportSqlOptions {
            database: "Database".into(),
            schema: "public".into(),
            include_drop_sql: true,
            drop_cascade: true,
            include_schema_name: true,
            ..Default::default()
        };
        let res =
            generate_model_sql(&model, &pg, &opts, &ExportObjectSelection::default()).unwrap();
        let u_pos = res.sql.find("CREATE TABLE \"public\".\"users\"").unwrap();
        let o_pos = res.sql.find("CREATE TABLE \"public\".\"orders\"").unwrap();
        let i_pos = res
            .sql
            .find("CREATE TABLE \"public\".\"order_items\"")
            .unwrap();
        assert!(u_pos < o_pos && o_pos < i_pos, "{}", res.sql);
        assert!(
            res.sql
                .contains("DROP TABLE IF EXISTS \"public\".\"order_items\" CASCADE;")
        );
        assert!(
            res.sql
                .contains("DROP TABLE IF EXISTS \"public\".\"users\" CASCADE;")
        );

        // Now introduce a cycle users -> order_items.
        model.databases[0].schemas[0].tables[2]
            .design
            .constraints
            .push(
                "CONSTRAINT fk_users_item FOREIGN KEY (\"id\") REFERENCES \"order_items\" (\"id\")"
                    .into(),
            );
        let cyc =
            generate_model_sql(&model, &pg, &opts, &ExportObjectSelection::default()).unwrap();
        assert!(cyc.sql.contains("ALTER TABLE"), "{}", cyc.sql);
    }

    #[test]
    fn mysql_export_respects_drop_cascade_and_option_toggles() {
        let mysql = naviduck_mysql::MysqlDialect;
        let mut model = Model::new_physical(
            "MyShop",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "mysql".into(),
                target_version: "8.4".into(),
            },
            None,
        );
        let mut tbl = TableDesign::blank(&mysql);
        tbl.name = "users".into();
        tbl.columns[0].definition = "int NOT NULL AUTO_INCREMENT".into();
        tbl.columns.push(DesignColumn::new(
            2,
            "email",
            "varchar(255) CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci NOT NULL",
        ));
        tbl.constraints.push("UNIQUE (`email`)".into());
        tbl.constraints.push("CHECK (id > 0)".into());
        tbl.options = "ENGINE=InnoDB AUTO_INCREMENT=10 DEFAULT CHARSET=utf8mb4".into();
        model.databases[0].schemas[0]
            .tables
            .push(ModelTable::new("users", TableRole::Normal, tbl));

        let opts = ExportSqlOptions {
            database: "Database".into(),
            schema: String::new(),
            include_schema_name: false,
            include_drop_sql: true,
            drop_cascade: true, // MySQL ignores CASCADE because supports_drop_cascade is false.
            include_primary_keys: true,
            include_indexes: false,
            include_foreign_keys: true,
            include_uniques: false,
            include_checks: false,
            include_triggers: false,
            include_character_set: false,
            include_auto_increment: false,
            include_excludes: false,
            ..Default::default()
        };
        let res =
            generate_model_sql(&model, &mysql, &opts, &ExportObjectSelection::default()).unwrap();
        assert!(res.sql.contains("DROP TABLE IF EXISTS `users`;"));
        assert!(!res.sql.contains("CASCADE"));
        assert!(!res.sql.contains("AUTO_INCREMENT"));
        assert!(!res.sql.contains("CHARSET"));
        assert!(!res.sql.contains("UNIQUE"));
        assert!(!res.sql.contains("CHECK"));
        assert!(res.sql.contains("CREATE TABLE `users`"));
    }
}
