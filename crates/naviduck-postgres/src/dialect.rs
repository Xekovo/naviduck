//! PostgreSQL SQL dialect.

use naviduck_model::object::{ObjectKind, Scope};
use naviduck_sql::{
    ColumnType, ContextSelection, Dialect, DialectFeatures, ExplainStyle, Lex, TableOptionStyle,
    TypeArgs,
};

#[derive(Debug)]
pub struct PostgresDialect;

impl Dialect for PostgresDialect {
    fn id(&self) -> &'static str {
        "postgres"
    }
    fn lex(&self) -> Lex {
        LEX
    }
    fn quote_ident(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
    fn string_literal(&self, value: &str) -> String {
        let escaped = value.replace('\'', "''");
        if value.contains('\\') {
            format!("E'{}'", escaped.replace('\\', "\\\\"))
        } else {
            format!("'{escaped}'")
        }
    }
    fn qualify_prefix<'a>(&self, scope: &'a Scope) -> Option<&'a str> {
        scope.schema.as_deref()
    }
    fn object_kinds(&self) -> &'static [ObjectKind] {
        &[
            ObjectKind::Table,
            ObjectKind::View,
            ObjectKind::MaterializedView,
            ObjectKind::Function,
            ObjectKind::Sequence,
            ObjectKind::Tablespace,
            ObjectKind::Type,
            ObjectKind::Domain,
            ObjectKind::Extension,
            ObjectKind::ForeignServer,
            ObjectKind::Aggregate,
            ObjectKind::Cast,
            ObjectKind::Operator,
            ObjectKind::Collation,
        ]
    }
    fn definition_family(&self) -> Option<naviduck_sql::definition::DefinitionFamily> {
        Some(naviduck_sql::definition::DefinitionFamily::Postgres)
    }
    fn trigger_definitions_sql(&self, scope: &Scope, table: &str) -> Option<String> {
        let schema = self.string_literal(scope.schema.as_deref().unwrap_or("public"));
        let table = self.string_literal(table);
        Some(format!(
            "SELECT pg_get_triggerdef(t.oid, true) \
             FROM pg_trigger t \
             JOIN pg_class c ON c.oid = t.tgrelid \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = {schema} AND c.relname = {table} AND NOT t.tgisinternal \
             ORDER BY t.tgname"
        ))
    }
    fn definition_statements(
        &self,
        scope: &Scope,
        draft: &naviduck_sql::definition::DefinitionDraft,
    ) -> Result<Vec<String>, String> {
        naviduck_sql::definition::plan(
            self,
            naviduck_sql::definition::DefinitionFamily::Postgres,
            scope,
            draft,
        )
    }
    fn refresh_materialized_view(
        &self,
        scope: &naviduck_model::object::Scope,
        name: &str,
        with_data: bool,
    ) -> Option<String> {
        let tail = if with_data { "" } else { " WITH NO DATA" };
        Some(format!(
            "REFRESH MATERIALIZED VIEW {}{tail}",
            self.qualified(scope, name)
        ))
    }
    fn begin_transaction(&self) -> &'static str {
        "BEGIN"
    }
    fn is_system_database(&self, _: &str) -> bool {
        false
    }
    fn is_system_schema(&self, name: &str) -> bool {
        matches!(name, "pg_catalog" | "information_schema")
    }
    fn extra_keywords(&self) -> &'static [&'static str] {
        crate::words::KEYWORDS
    }
    fn extra_functions(&self) -> &'static [&'static str] {
        crate::words::FUNCTIONS
    }
    fn generated_default_storage(&self) -> &'static str {
        "STORED"
    }
    fn exclusive_lock_sql(&self, qualified: &str) -> Option<String> {
        Some(format!("LOCK TABLE {qualified} IN ACCESS EXCLUSIVE MODE"))
    }
    fn owned_sequences_sql(&self, qualified: &str) -> Option<String> {
        Some(format!(
            "SELECT a.attname, n.nspname, s.relname, s.oid \
             FROM pg_catalog.pg_depend dep \
             JOIN pg_catalog.pg_class s ON s.oid = dep.objid AND s.relkind = 'S' \
             JOIN pg_catalog.pg_namespace n ON n.oid = s.relnamespace \
             JOIN pg_catalog.pg_attribute a ON a.attrelid = dep.refobjid AND a.attnum = dep.refobjsubid \
             WHERE dep.classid = 'pg_catalog.pg_class'::pg_catalog.regclass AND dep.objsubid = 0 \
               AND dep.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass \
               AND dep.refobjid = {}::pg_catalog.regclass AND dep.deptype = 'a' \
               AND a.attnum > 0 AND NOT a.attisdropped \
             ORDER BY a.attnum, s.oid",
            self.string_literal(qualified)
        ))
    }
    fn lock_owned_sequence_sql(&self, qualified: &str) -> Option<String> {
        // LOCK TABLE does not accept a sequence. This read takes a transaction-long
        // RowExclusiveLock, which conflicts with ALTER SEQUENCE, without advancing it.
        Some(format!(
            "SELECT pg_catalog.pg_sequence_last_value({}::pg_catalog.regclass)",
            self.string_literal(qualified)
        ))
    }
    fn table_owner_sql(&self, table: &str, owner: &str) -> Option<String> {
        Some(format!(
            "ALTER TABLE {table} OWNER TO {}",
            self.quote_ident(owner)
        ))
    }
    fn context_selection(&self) -> ContextSelection {
        ContextSelection::Schema
    }
    fn features(&self) -> DialectFeatures {
        DialectFeatures {
            has_schemas: true,
            folds_unquoted: true,
            console_boxed_tables: true,
            console_errors_have_code: false,
            like_text_cast: true,
            supports_unlogged: true,
            separate_comments: true,
            enriches_from_catalog: true,
            supports_identity: true,
            text_rejects_nul: true,
            case_insensitive_like: true,
            supports_virtual_generated: false,
            supports_exclude: true,
            supports_partitions: true,
            errors_abort_transaction: true,
            supports_multi_statement_batch: true,
            supports_drop_cascade: true,
            ..DialectFeatures::default()
        }
    }
    fn blob_literal(&self, bytes: &[u8]) -> String {
        format!(
            "'\\x{}'::bytea",
            naviduck_sql::dialect::encode_upper_hex(bytes)
        )
    }
    fn dump_prologue_sql(&self, _disable_fk: bool) -> Vec<String> {
        // Foreign keys are restored after the data, not via SET CONSTRAINTS outside a transaction.
        vec!["SET client_encoding = 'UTF8'".into()]
    }
    fn consistent_dump_begin_sql(&self) -> Option<&'static str> {
        Some("BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
    }
    fn upsert_strategy(&self) -> naviduck_sql::dialect::UpsertStrategy {
        naviduck_sql::dialect::UpsertStrategy::OnConflictDoUpdate
    }
    fn insert_ignore_strategy(&self) -> naviduck_sql::dialect::InsertIgnoreStrategy {
        naviduck_sql::dialect::InsertIgnoreStrategy::OnConflictDoNothing
    }
    fn identity_values_override_sql(&self) -> Option<&'static str> {
        Some("OVERRIDING SYSTEM VALUE")
    }
    fn structure_sync_key(&self) -> Option<&'static str> {
        Some("postgres")
    }
    fn sequence_last_value_sql(&self, scope: &Scope, name: &str) -> Option<String> {
        Some(format!(
            "SELECT last_value FROM {}",
            self.qualified(scope, name)
        ))
    }
    fn sequence_restart_sql(&self, scope: &Scope, name: &str, value: i64) -> Option<String> {
        Some(format!(
            "ALTER SEQUENCE {} RESTART WITH {value}",
            self.qualified(scope, name)
        ))
    }
    fn table_option_style(&self) -> TableOptionStyle {
        TableOptionStyle::StorageParameters
    }
    fn table_option_keys(&self) -> &'static [&'static str] {
        crate::words::TABLE_OPTIONS
    }
    fn explain_style(&self) -> ExplainStyle {
        ExplainStyle::JsonNodes
    }
    fn column_types(&self) -> &'static [ColumnType] {
        COLUMN_TYPES
    }
    fn default_column_type(&self) -> &'static str {
        "integer"
    }
    fn added_column_type(&self) -> &'static str {
        "text"
    }
    fn index_methods(&self) -> &'static [&'static str] {
        &["BTREE", "HASH", "GIN", "GIST", "BRIN"]
    }
    fn default_schema(&self) -> Option<&'static str> {
        Some("public")
    }
    fn session_context_sql(&self) -> Option<&'static str> {
        Some(
            "SELECT pg_catalog.current_database(), pg_catalog.current_schema(), \
             pg_catalog.current_setting('search_path')",
        )
    }
    fn set_search_path_sql(&self, schema: &str) -> Option<String> {
        Some(format!("SET search_path TO {}", self.quote_ident(schema)))
    }
    fn restore_search_path_sql(&self, path: &str) -> Option<String> {
        Some(format!(
            "SELECT pg_catalog.set_config('search_path', {}, false)",
            self.string_literal(path)
        ))
    }
    fn console_prompt(&self, database: &str, superuser: bool, continuation: bool) -> String {
        let mark = if superuser { '#' } else { '>' };
        format!("{database}{}{mark}", if continuation { '-' } else { '=' })
    }
    fn rename_object(
        &self,
        scope: &Scope,
        kind: ObjectKind,
        old: &str,
        new: &str,
    ) -> Option<String> {
        let (from, to) = (self.qualified(scope, old), self.quote_ident(new));
        Some(match kind {
            ObjectKind::Table => format!("ALTER TABLE {from} RENAME TO {to}"),
            ObjectKind::View => format!("ALTER VIEW {from} RENAME TO {to}"),
            ObjectKind::MaterializedView => {
                format!("ALTER MATERIALIZED VIEW {from} RENAME TO {to}")
            }
            ObjectKind::Sequence => format!("ALTER SEQUENCE {from} RENAME TO {to}"),
            _ => return None,
        })
    }
    fn duplicate_table(
        &self,
        scope: &Scope,
        old: &str,
        new: &str,
        with_data: bool,
        _: Option<&str>,
    ) -> Option<Vec<String>> {
        let (from, to) = (self.qualified(scope, old), self.qualified(scope, new));
        let mut out = vec![format!("CREATE TABLE {to} (LIKE {from} INCLUDING ALL)")];
        if with_data {
            out.push(format!("INSERT INTO {to} SELECT * FROM {from}"));
        }
        Some(out)
    }
}

const LEX: Lex = Lex::POSTGRES;

// Names are what PostgreSQL `format_type` prints. Synonyms collapse onto those names.
const COLUMN_TYPES: &[ColumnType] = &[
    ColumnType {
        name: "integer",
        synonyms: &["INT", "INT4"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "bigint",
        synonyms: &["INT8"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "smallint",
        synonyms: &["INT2"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "character varying",
        synonyms: &["VARCHAR"],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "character",
        synonyms: &["CHAR"],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "text",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "numeric",
        synonyms: &["DECIMAL"],
        args: TypeArgs::LengthAndScale,
    },
    ColumnType {
        name: "real",
        synonyms: &["FLOAT4"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "double precision",
        synonyms: &["FLOAT8"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "boolean",
        synonyms: &["BOOL"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "date",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "time without time zone",
        synonyms: &["TIME"],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "time with time zone",
        synonyms: &["TIMETZ"],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "timestamp without time zone",
        synonyms: &["TIMESTAMP"],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "timestamp with time zone",
        synonyms: &["TIMESTAMPTZ"],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "bytea",
        synonyms: &["BLOB"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "json",
        synonyms: &[],
        args: TypeArgs::None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_has_no_master_table() {
        assert!(PostgresDialect.master_table_sql("pagila").is_none());
    }

    #[test]
    fn copy_as_insert_and_update_statements_format() {
        let scope = Scope::new("c", "pagila", Some("public".into()));
        let cols = vec!["actor_id".into(), "first_name".into(), "note".into()];
        let rows = vec![vec![Some("1".into()), Some("O'Hara".into()), None]];
        assert_eq!(
            PostgresDialect.insert_statements(&scope, "actor", &cols, &rows),
            "INSERT INTO \"public\".\"actor\" (\"actor_id\", \"first_name\", \"note\") VALUES ('1', 'O''Hara', NULL);"
        );
        assert_eq!(
            PostgresDialect.update_statements(&scope, "actor", &cols, &["actor_id".into()], &rows),
            "UPDATE \"public\".\"actor\" SET \"first_name\" = 'O''Hara', \"note\" = NULL WHERE \"actor_id\" = '1';"
        );
    }

    #[test]
    fn transfer_capabilities_emit_identity_override_and_sync_key() {
        assert_eq!(
            PostgresDialect.fetch_page_clause(50, 10),
            "LIMIT 50 OFFSET 10"
        );
        assert_eq!(
            PostgresDialect.identity_values_override_sql(),
            Some("OVERRIDING SYSTEM VALUE")
        );
        assert_eq!(PostgresDialect.structure_sync_key(), Some("postgres"));
        assert!(
            PostgresDialect
                .lock_table_sql("\"public\".\"t\"", false)
                .is_none()
        );
    }
}
