//! SQLite SQL dialect.

use naviduck_model::object::{ObjectKind, Scope};
use naviduck_sql::{
    ColumnType, ContextSelection, Dialect, DialectFeatures, ExplainStyle, Lex, TableOptionStyle,
    TypeArgs, rename_create_table,
};

#[derive(Debug)]
pub struct SqliteDialect;

impl Dialect for SqliteDialect {
    fn id(&self) -> &'static str {
        "sqlite"
    }
    fn lex(&self) -> Lex {
        LEX
    }
    fn quote_ident(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
    fn string_literal(&self, value: &str) -> String {
        format!("'{}'", value.replace('\'', "''"))
    }
    fn qualify_prefix<'a>(&self, scope: &'a Scope) -> Option<&'a str> {
        Some(scope.database.as_str())
    }
    fn object_kinds(&self) -> &'static [ObjectKind] {
        &[
            ObjectKind::Table,
            ObjectKind::View,
            ObjectKind::Index,
            ObjectKind::Trigger,
        ]
    }
    fn definition_family(&self) -> Option<naviduck_sql::definition::DefinitionFamily> {
        Some(naviduck_sql::definition::DefinitionFamily::Sqlite)
    }
    fn master_table_sql(&self, database: &str) -> Option<String> {
        Some(format!(
            "SELECT * FROM {}.sqlite_master",
            self.quote_ident(database)
        ))
    }
    fn definition_statements(
        &self,
        scope: &naviduck_model::object::Scope,
        draft: &naviduck_sql::definition::DefinitionDraft,
    ) -> Result<Vec<String>, String> {
        naviduck_sql::definition::plan(
            self,
            naviduck_sql::definition::DefinitionFamily::Sqlite,
            scope,
            draft,
        )
    }
    fn begin_transaction(&self) -> &'static str {
        "BEGIN"
    }
    fn dump_prologue_sql(&self, disable_fk: bool) -> Vec<String> {
        if disable_fk {
            vec!["PRAGMA foreign_keys = OFF".into()]
        } else {
            Vec::new()
        }
    }
    fn dump_epilogue_sql(&self, disable_fk: bool) -> Vec<String> {
        if disable_fk {
            vec!["PRAGMA foreign_keys = ON".into()]
        } else {
            Vec::new()
        }
    }
    fn consistent_dump_begin_sql(&self) -> Option<&'static str> {
        Some("BEGIN")
    }
    fn upsert_strategy(&self) -> naviduck_sql::dialect::UpsertStrategy {
        naviduck_sql::dialect::UpsertStrategy::OnConflictDoUpdate
    }
    fn insert_ignore_strategy(&self) -> naviduck_sql::dialect::InsertIgnoreStrategy {
        naviduck_sql::dialect::InsertIgnoreStrategy::OnConflictDoNothing
    }
    fn import_fk_check_sql(&self) -> Option<(&'static str, &'static str)> {
        Some(("PRAGMA foreign_keys = OFF", "PRAGMA foreign_keys = ON"))
    }
    fn structure_sync_key(&self) -> Option<&'static str> {
        Some("sqlite")
    }
    fn structure_rebuild_prologue_sql(&self) -> Vec<&'static str> {
        vec![
            "PRAGMA foreign_keys = OFF",
            "PRAGMA legacy_alter_table = ON",
        ]
    }
    fn structure_rebuild_epilogue_sql(&self) -> Vec<&'static str> {
        vec![
            "PRAGMA legacy_alter_table = OFF",
            "PRAGMA foreign_keys = ON",
        ]
    }
    fn is_system_database(&self, _: &str) -> bool {
        false
    }
    fn is_system_schema(&self, _: &str) -> bool {
        false
    }
    fn is_system_object(&self, name: &str) -> bool {
        name.starts_with("sqlite_")
    }
    fn extra_keywords(&self) -> &'static [&'static str] {
        crate::words::KEYWORDS
    }
    fn extra_functions(&self) -> &'static [&'static str] {
        crate::words::FUNCTIONS
    }
    fn autoincrement_keyword(&self) -> &'static str {
        "AUTOINCREMENT"
    }
    fn context_selection(&self) -> ContextSelection {
        ContextSelection::File
    }
    fn features(&self) -> DialectFeatures {
        DialectFeatures {
            exposes_rowid: true,
            drop_index_by_name: true,
            drop_trigger_by_name: true,
            begin_immediate: true,
            rebuilds_tables: true,
            supports_column_comments: false,
            autoincrement_needs_integer_key: true,
            supports_index_method: false,
            fk_reference_schema: false,
            ..DialectFeatures::default()
        }
    }
    fn table_option_style(&self) -> TableOptionStyle {
        TableOptionStyle::TableFlags
    }
    fn bool_table_options(&self) -> &'static [&'static str] {
        &["without_rowid", "strict"]
    }
    fn explain_style(&self) -> ExplainStyle {
        ExplainStyle::QueryPlanRows
    }
    fn column_types(&self) -> &'static [ColumnType] {
        COLUMN_TYPES
    }
    fn table_rebuild_catalog(&self) -> Option<&'static str> {
        Some("main")
    }
    fn console_prompt(&self, _: &str, _: bool, continuation: bool) -> String {
        if continuation {
            "   ...>".into()
        } else {
            "sqlite>".into()
        }
    }
    fn rename_object(
        &self,
        scope: &Scope,
        kind: ObjectKind,
        old: &str,
        new: &str,
    ) -> Option<String> {
        match kind {
            ObjectKind::Table => Some(format!(
                "ALTER TABLE {} RENAME TO {}",
                self.qualified(scope, old),
                self.quote_ident(new)
            )),
            _ => None,
        }
    }
    fn duplicate_table(
        &self,
        scope: &Scope,
        old: &str,
        new: &str,
        with_data: bool,
        ddl: Option<&str>,
    ) -> Option<Vec<String>> {
        let (from, to) = (self.qualified(scope, old), self.qualified(scope, new));
        let create = rename_create_table(ddl?, old, &to, self.lex())?;
        let mut out = vec![create];
        if with_data {
            out.push(format!("INSERT INTO {to} SELECT * FROM {from}"));
        }
        Some(out)
    }
}

const LEX: Lex = Lex::SQLITE;

// SQLite stores the declared type text, so these spellings come back unchanged.
// `int` becomes `INTEGER` because only that exact name aliases rowid.
const COLUMN_TYPES: &[ColumnType] = &[
    ColumnType {
        name: "INTEGER",
        synonyms: &["INT"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "BIGINT",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "SMALLINT",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "VARCHAR",
        synonyms: &[],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "CHAR",
        synonyms: &[],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "TEXT",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "DECIMAL",
        synonyms: &[],
        args: TypeArgs::LengthAndScale,
    },
    ColumnType {
        name: "NUMERIC",
        synonyms: &[],
        args: TypeArgs::LengthAndScale,
    },
    ColumnType {
        name: "REAL",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "DOUBLE PRECISION",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "BOOLEAN",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "DATE",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "TIME",
        synonyms: &[],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "TIMESTAMP",
        synonyms: &[],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "BLOB",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "JSON",
        synonyms: &[],
        args: TypeArgs::None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_master_table_is_qualified() {
        assert_eq!(
            SqliteDialect.master_table_sql("main").as_deref(),
            Some("SELECT * FROM \"main\".sqlite_master")
        );
    }

    #[test]
    fn transfer_capabilities_use_upsert_for_replace_and_sqlite_sync_key() {
        let scope = Scope::new("c", "main", None);
        assert_eq!(SqliteDialect.fetch_page_clause(25, 5), "LIMIT 25 OFFSET 5");
        assert_eq!(SqliteDialect.structure_sync_key(), Some("sqlite"));
        assert_eq!(
            SqliteDialect.replace_batch_sql(
                &scope,
                "items",
                &["id".into(), "v".into()],
                &["id".into()],
                &[vec!["1".into(), "'x'".into()]]
            ),
            Some("INSERT INTO \"main\".\"items\" (\"id\", \"v\") VALUES (1, 'x') ON CONFLICT (\"id\") DO UPDATE SET \"v\" = EXCLUDED.\"v\"".into())
        );
    }
}
