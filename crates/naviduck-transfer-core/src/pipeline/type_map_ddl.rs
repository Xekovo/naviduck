//! DDL preparation for Data Transfer: same-family `TableDesign` pruning, `SHOW CREATE`
//! renaming, and cross-dialect `type_map` table creation (`F-XFER-001`, §5.5).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use naviduck_db::ColumnInfo;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{FieldMapItem, ObjectNameCase, TransferAdvancedOptions};
use naviduck_schema::table_design::{DesignColumn, EntryKind, TableDesign, parse_entry, plan};
use naviduck_sql::dialect::{Dialect, ImportColumnDef, rename_create_table, strip_definer};
use naviduck_util::type_map::map_column_type;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreparedTableDdl {
    pub pre_data: Vec<String>,
    pub post_data_constraints: Vec<String>,
    pub post_data: Vec<String>,
    pub warnings: Vec<String>,
}

/// Applies `convert_object_name` casing to ASCII characters when not overridden by the user.
pub fn convert_target_name(
    source_name: &str,
    adv: &TransferAdvancedOptions,
    overridden: bool,
    existing_override: &str,
) -> String {
    if overridden && !existing_override.trim().is_empty() {
        return existing_override.trim().to_string();
    }
    if !adv.convert_object_name {
        return source_name.to_string();
    }
    match adv.name_case {
        ObjectNameCase::Lower => source_name.to_ascii_lowercase(),
        ObjectNameCase::Upper => source_name.to_ascii_uppercase(),
    }
}

/// Builds target `CREATE TABLE` (+ index/comment/owner/trigger) DDL for one table.
#[allow(clippy::too_many_arguments)]
pub fn build_table_transfer_ddl(
    source_dialect: &dyn Dialect,
    target_dialect: &dyn Dialect,
    target_scope: &Scope,
    source_name: &str,
    target_name: &str,
    source_columns: &[ColumnInfo],
    active_fields: &[FieldMapItem],
    source_design: Option<&TableDesign>,
    raw_show_create_ddl: Option<&str>,
    has_source_foreign_keys: bool,
    adv: &TransferAdvancedOptions,
) -> PreparedTableDdl {
    let mut out = PreparedTableDdl::default();
    if !adv.create_tables {
        return out;
    }

    let same_family = source_dialect.structure_sync_compatible(target_dialect)
        && target_dialect.features().table_designer;

    if same_family
        && adv.use_show_create_ddl
        && let Some(raw) = raw_show_create_ddl
        && !raw.trim().is_empty()
    {
        let target_qualified = target_dialect.qualified(target_scope, target_name);
        let mut ddl =
            rename_create_table(raw, source_name, &target_qualified, target_dialect.lex())
                .unwrap_or_else(|| raw.trim().to_string());
        if !adv.include_definers {
            ddl = strip_definer(&ddl, target_dialect.lex());
        }
        out.pre_data.push(ddl);
        return out;
    }

    if same_family && let Some(src_design) = source_design {
        let mut design = src_design.clone();
        design.name = target_name.to_string();

        // Filter & rename columns according to active field mapping.
        let mut new_cols = Vec::new();
        for f in active_fields {
            if let Some(orig) = design
                .columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&f.source_name))
            {
                let mut col = orig.clone();
                col.original = None;
                col.name = f.target_name.clone();
                if !adv.include_auto_increment {
                    col.definition = strip_auto_increment(&col.definition, target_dialect);
                }
                if !adv.include_charset {
                    col.definition = strip_column_charset(&col.definition);
                }
                new_cols.push(col);
            } else {
                let mapped = map_column_type(&f.type_name, target_dialect);
                for w in &mapped.warnings {
                    out.warnings
                        .push(format!("{target_name}.{}: {}", f.target_name, w.summary()));
                }
                let def = format_design_col_def(mapped);
                new_cols.push(DesignColumn::new(
                    (new_cols.len() + 1) as u64,
                    f.target_name.clone(),
                    def,
                ));
            }
        }
        if !new_cols.is_empty() {
            design.columns = new_cols;
        }

        // Prune constraints using `table_design::parse_entry` (no ad-hoc SQL scanner).
        // When the target dialect cannot disable FK checks during bulk load (e.g. PostgreSQL)
        // and supports ALTER TABLE ADD CONSTRAINT, defer FKs until after all tables and rows load.
        let defer_fks = adv.include_foreign_keys
            && target_dialect.import_fk_check_sql().is_none()
            && !target_dialect.features().rebuilds_tables;
        let mut deferred_fks = Vec::new();
        let target_qualified = target_dialect.qualified(target_scope, target_name);
        design.constraints.retain(|entry_sql| {
            match parse_entry(entry_sql, source_dialect).map(|e| e.kind) {
                Some(EntryKind::Primary) => true,
                Some(EntryKind::ForeignKey) => {
                    if !adv.include_foreign_keys {
                        false
                    } else if defer_fks {
                        deferred_fks.push(format!(
                            "ALTER TABLE {target_qualified} ADD {}",
                            entry_sql.trim()
                        ));
                        false
                    } else {
                        true
                    }
                }
                Some(EntryKind::Unique) => adv.include_uniques,
                Some(EntryKind::Check) => adv.include_checks,
                Some(EntryKind::Exclude) => {
                    adv.include_excludes && target_dialect.features().supports_exclude
                }
                Some(EntryKind::Index) => adv.include_indexes,
                Some(EntryKind::Advanced) | None => adv.include_other_table_options,
            }
        });

        if !adv.include_indexes {
            design.indexes.clear();
        }
        if !adv.include_engine && !adv.include_charset && !adv.include_other_table_options {
            design.options.clear();
        }
        if !adv.include_other_table_options {
            design.partition.clear();
            design.partition_children.clear();
        }
        if !adv.include_owners {
            design.owner.clear();
        }
        // `None` means "keep snapshot triggers" in `TableDesign`, so explicitly set `Some(vec![])`
        // when triggers are excluded.
        if !adv.include_triggers {
            design.triggers = Some(Vec::new());
        }

        match plan(target_dialect, target_scope, None, &design) {
            Ok(stmts) => {
                out.post_data_constraints = deferred_fks;
                for stmt in stmts {
                    let upper = stmt.trim_start().to_ascii_uppercase();
                    if upper.starts_with("CREATE TRIGGER ")
                        || upper.starts_with("CREATE OR REPLACE TRIGGER ")
                        || upper.starts_with("CREATE DEFINER")
                    {
                        if adv.include_triggers {
                            out.post_data.push(stmt);
                        }
                    } else {
                        out.pre_data.push(stmt);
                    }
                }
                return out;
            }
            Err(err) => {
                out.warnings
                    .push(format!("{target_name}: TableDesign DDL fallback ({err})"));
            }
        }
    }

    // Cross-family or `!table_designer`: build via `type_map` + `Dialect::create_table_sql`.
    let defs: Vec<ImportColumnDef> = active_fields
        .iter()
        .map(|f| {
            let meta = source_columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&f.source_name));
            let raw_ty = meta
                .map(|c| c.type_name.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(f.type_name.as_str());
            let mapped = map_column_type(raw_ty, target_dialect);
            for w in &mapped.warnings {
                out.warnings
                    .push(format!("{target_name}.{}: {}", f.target_name, w.summary()));
            }
            mapped.into_import_column_def(
                f.target_name.clone(),
                meta.is_none_or(|c| c.nullable),
                meta.is_some_and(|c| c.primary_key),
            )
        })
        .collect();
    if !defs.is_empty() {
        out.pre_data
            .push(target_dialect.create_table_sql(target_scope, target_name, &defs));
    }
    if adv.include_foreign_keys && has_source_foreign_keys && !same_family {
        out.warnings.push(format!(
            "{target_name}: cross-dialect foreign key constraints are not rebuilt automatically"
        ));
    }
    out
}

/// Builds DDL for a transferred view (either as a view definition or materialized into a table).
#[allow(clippy::too_many_arguments)]
pub fn build_view_transfer_ddl(
    source_dialect: &dyn Dialect,
    target_dialect: &dyn Dialect,
    target_scope: &Scope,
    target_name: &str,
    columns: &[ColumnInfo],
    raw_view_ddl: Option<&str>,
    transfer_as_table: bool,
    adv: &TransferAdvancedOptions,
) -> PreparedTableDdl {
    let mut out = PreparedTableDdl::default();
    if !adv.create_tables {
        return out;
    }
    if transfer_as_table {
        let defs: Vec<ImportColumnDef> = columns
            .iter()
            .map(|c| {
                let mapped = map_column_type(&c.type_name, target_dialect);
                for w in &mapped.warnings {
                    out.warnings
                        .push(format!("{target_name}.{}: {}", c.name, w.summary()));
                }
                mapped.into_import_column_def(c.name.clone(), c.nullable, false)
            })
            .collect();
        if !defs.is_empty() {
            out.pre_data
                .push(target_dialect.create_table_sql(target_scope, target_name, &defs));
        }
        return out;
    }

    if !source_dialect.structure_sync_compatible(target_dialect) {
        out.warnings.push(format!(
            "{target_name}: cross-dialect view DDL may require manual adjustment (consider 'Transfer as table')"
        ));
    }
    if let Some(raw) = raw_view_ddl.map(str::trim).filter(|s| !s.is_empty()) {
        let mut ddl = raw.to_string();
        if !adv.include_definers {
            ddl = strip_definer(&ddl, target_dialect.lex());
        }
        out.pre_data.push(ddl);
    }
    out
}

fn format_design_col_def(mapped: naviduck_util::type_map::TypeMapResult) -> String {
    let ty = match (mapped.length, mapped.scale) {
        (Some(l), Some(s)) => format!("{}({l}, {s})", mapped.sql_type),
        (Some(l), None) => format!("{}({l})", mapped.sql_type),
        _ => mapped.sql_type,
    };
    if mapped.unsigned {
        format!("{ty} UNSIGNED")
    } else {
        ty
    }
}

fn strip_auto_increment(def: &str, dialect: &dyn Dialect) -> String {
    let kw = dialect.autoincrement_keyword();
    let mut words = Vec::new();
    let tokens: Vec<&str> = def.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].eq_ignore_ascii_case(kw) {
            i += 1;
            continue;
        }
        if tokens[i].eq_ignore_ascii_case("GENERATED")
            && tokens
                .get(i + 1..i + 4)
                .is_some_and(|slice| slice.iter().any(|w| w.eq_ignore_ascii_case("IDENTITY")))
        {
            while i < tokens.len() && !tokens[i].eq_ignore_ascii_case("IDENTITY") {
                i += 1;
            }
            if i < tokens.len() {
                i += 1;
            }
            continue;
        }
        words.push(tokens[i]);
        i += 1;
    }
    words.join(" ")
}

fn strip_column_charset(def: &str) -> String {
    let tokens: Vec<&str> = def.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].eq_ignore_ascii_case("CHARACTER")
            && tokens
                .get(i + 1)
                .is_some_and(|w| w.eq_ignore_ascii_case("SET"))
        {
            i += 3;
            continue;
        }
        if (tokens[i].eq_ignore_ascii_case("CHARSET") || tokens[i].eq_ignore_ascii_case("COLLATE"))
            && tokens.get(i + 1).is_some()
        {
            i += 2;
            continue;
        }
        out.push(tokens[i]);
        i += 1;
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_mysql::MysqlDialect;
    use naviduck_postgres::PostgresDialect;
    use naviduck_sqlite::SqliteDialect;

    #[test]
    fn converts_target_names_unless_user_overrode() {
        let adv = TransferAdvancedOptions {
            convert_object_name: true,
            name_case: ObjectNameCase::Upper,
            ..Default::default()
        };
        assert_eq!(convert_target_name("Orders", &adv, false, ""), "ORDERS");
        assert_eq!(
            convert_target_name("Orders", &adv, true, "MyCustom"),
            "MyCustom"
        );
    }

    #[test]
    fn same_family_pruning_clears_triggers_and_indexes_when_unchecked() {
        let d = SqliteDialect;
        let scope = Scope::new("c", "main", None);
        let mut design = TableDesign::blank(&d);
        design.name = "orders".into();
        design.indexes = vec!["CREATE INDEX idx_orders_id ON \"orders\" (\"id\")".into()];
        design.triggers = Some(vec![
            "CREATE TRIGGER trg_orders AFTER INSERT ON \"orders\" BEGIN SELECT 1; END".into(),
        ]);

        let adv = TransferAdvancedOptions {
            include_indexes: false,
            include_triggers: false,
            ..Default::default()
        };

        let fields = vec![FieldMapItem {
            source_name: "id".into(),
            target_name: "id".into(),
            type_name: "INTEGER".into(),
            included: true,
        }];
        let cols = vec![ColumnInfo {
            name: "id".into(),
            type_name: "INTEGER".into(),
            nullable: false,
            primary_key: true,
            default: None,
            comment: None,
        }];

        let ddl = build_table_transfer_ddl(
            &d,
            &d,
            &scope,
            "orders",
            "orders_copy",
            &cols,
            &fields,
            Some(&design),
            None,
            false,
            &adv,
        );
        assert!(ddl.post_data.is_empty(), "triggers must be cleared");
        assert!(
            ddl.pre_data
                .iter()
                .all(|s| !s.to_ascii_uppercase().contains("CREATE INDEX")),
            "indexes must be cleared"
        );
        assert!(ddl.pre_data[0].contains("orders_copy"));
    }

    #[test]
    fn cross_family_ddl_maps_mysql_types_to_postgres_and_reports_fk_warning() {
        let src = MysqlDialect;
        let dst = PostgresDialect;
        let scope = Scope::new("c", "app", Some("public".into()));
        let adv = TransferAdvancedOptions::default();
        let cols = vec![
            ColumnInfo {
                name: "id".into(),
                type_name: "int unsigned".into(),
                nullable: false,
                primary_key: true,
                default: None,
                comment: None,
            },
            ColumnInfo {
                name: "status".into(),
                type_name: "enum('new','done')".into(),
                nullable: true,
                primary_key: false,
                default: None,
                comment: None,
            },
        ];
        let fields = vec![
            FieldMapItem {
                source_name: "id".into(),
                target_name: "id".into(),
                type_name: "int unsigned".into(),
                included: true,
            },
            FieldMapItem {
                source_name: "status".into(),
                target_name: "status".into(),
                type_name: "enum('new','done')".into(),
                included: true,
            },
        ];
        let res = build_table_transfer_ddl(
            &src, &dst, &scope, "orders", "orders", &cols, &fields, None, None, true, &adv,
        );
        assert_eq!(res.pre_data.len(), 1);
        assert!(res.pre_data[0].contains("\"id\" bigint NOT NULL"));
        assert!(res.pre_data[0].contains("\"status\" character varying(32)"));
        assert!(res.warnings.len() >= 3);
    }

    #[test]
    fn defers_foreign_keys_when_target_dialect_cannot_disable_fk_checks() {
        let pg = PostgresDialect;
        let pg_scope = Scope::new("c", "app", Some("public".into()));
        let mut design = TableDesign::blank(&pg);
        design.name = "a_item".into();
        design
            .constraints
            .push("CONSTRAINT \"item_owner\" FOREIGN KEY (owner_id) REFERENCES z_owner(id)".into());
        let cols = vec![ColumnInfo {
            name: "id".into(),
            type_name: "integer".into(),
            nullable: false,
            primary_key: true,
            default: None,
            comment: None,
        }];
        let fields = vec![FieldMapItem {
            source_name: "id".into(),
            target_name: "id".into(),
            type_name: "integer".into(),
            included: true,
        }];
        let adv = TransferAdvancedOptions::default();

        let pg_ddl = build_table_transfer_ddl(
            &pg,
            &pg,
            &pg_scope,
            "a_item",
            "a_item",
            &cols,
            &fields,
            Some(&design),
            None,
            true,
            &adv,
        );
        assert!(!pg_ddl.pre_data[0].contains("FOREIGN KEY"));
        assert_eq!(
            pg_ddl.post_data_constraints,
            vec![
                "ALTER TABLE \"public\".\"a_item\" ADD CONSTRAINT \"item_owner\" FOREIGN KEY (owner_id) REFERENCES z_owner(id)"
            ]
        );

        let my = MysqlDialect;
        let my_scope = Scope::new("c", "app", None);
        let mut my_design = TableDesign::blank(&my);
        my_design.name = "a_item".into();
        my_design.constraints.push(
            "CONSTRAINT `item_owner` FOREIGN KEY (`owner_id`) REFERENCES `z_owner` (`id`)".into(),
        );
        let my_ddl = build_table_transfer_ddl(
            &my,
            &my,
            &my_scope,
            "a_item",
            "a_item",
            &cols,
            &fields,
            Some(&my_design),
            None,
            true,
            &adv,
        );
        assert!(my_ddl.pre_data[0].contains("FOREIGN KEY"));
        assert!(my_ddl.post_data_constraints.is_empty());

        let sq = SqliteDialect;
        let sq_scope = Scope::new("c", "main", None);
        let mut sq_design = TableDesign::blank(&sq);
        sq_design.name = "a_item".into();
        sq_design.constraints.push(
            "CONSTRAINT \"item_owner\" FOREIGN KEY (\"owner_id\") REFERENCES \"z_owner\" (\"id\")"
                .into(),
        );
        let sq_ddl = build_table_transfer_ddl(
            &sq,
            &sq,
            &sq_scope,
            "a_item",
            "a_item",
            &cols,
            &fields,
            Some(&sq_design),
            None,
            true,
            &adv,
        );
        assert!(sq_ddl.pre_data[0].contains("FOREIGN KEY"));
        assert!(sq_ddl.post_data_constraints.is_empty());
    }
}
