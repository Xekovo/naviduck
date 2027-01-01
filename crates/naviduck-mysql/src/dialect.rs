//! MySQL and MariaDB SQL dialect. Both drivers share this implementation.

use naviduck_model::object::{ObjectKind, Scope};
use naviduck_sql::{
    ColumnType, ConstraintKind, ContextSelection, Dialect, DialectFeatures, ExplainStyle, Lex,
    TableOptionStyle, TypeArgs,
};

#[derive(Debug)]
pub struct MysqlDialect;

impl Dialect for MysqlDialect {
    fn id(&self) -> &'static str {
        "mysql"
    }
    fn lex(&self) -> Lex {
        LEX
    }
    fn quote_ident(&self, name: &str) -> String {
        format!("`{}`", name.replace('`', "``"))
    }
    fn string_literal(&self, value: &str) -> String {
        let escaped = value.replace('\'', "''");
        format!("'{}'", escaped.replace('\\', "\\\\"))
    }
    fn qualify_prefix<'a>(&self, scope: &'a Scope) -> Option<&'a str> {
        Some(scope.database.as_str())
    }
    fn object_kinds(&self) -> &'static [ObjectKind] {
        &[
            ObjectKind::Table,
            ObjectKind::View,
            ObjectKind::Function,
            ObjectKind::Event,
            ObjectKind::Tablespace,
        ]
    }
    fn lists_kind(&self, kind: ObjectKind, driver: &str, version: &str) -> bool {
        if kind == ObjectKind::Sequence {
            return naviduck_sql::definition::mariadb_sequences(driver, version);
        }
        self.object_kinds().contains(&kind)
    }
    fn definition_family(&self) -> Option<naviduck_sql::definition::DefinitionFamily> {
        Some(naviduck_sql::definition::DefinitionFamily::Mysql)
    }
    fn trigger_definitions_sql(&self, scope: &Scope, table: &str) -> Option<String> {
        let database = self.string_literal(&scope.database);
        let table = self.string_literal(table);
        // Names are quoted in SQL so a backtick in the identifier cannot break the statement.
        Some(format!(
            "SELECT CONCAT( \
                'CREATE TRIGGER `', REPLACE(TRIGGER_NAME, '`', '``'), '` ', \
                ACTION_TIMING, ' ', EVENT_MANIPULATION, \
                ' ON `', REPLACE(EVENT_OBJECT_TABLE, '`', '``'), '` FOR EACH ', \
                ACTION_ORIENTATION, ' ', ACTION_STATEMENT) \
             FROM information_schema.TRIGGERS \
             WHERE EVENT_OBJECT_SCHEMA = {database} AND EVENT_OBJECT_TABLE = {table} \
             ORDER BY TRIGGER_NAME, EVENT_MANIPULATION"
        ))
    }
    fn definition_statements(
        &self,
        scope: &naviduck_model::object::Scope,
        draft: &naviduck_sql::definition::DefinitionDraft,
    ) -> Result<Vec<String>, String> {
        naviduck_sql::definition::plan(
            self,
            naviduck_sql::definition::DefinitionFamily::Mysql,
            scope,
            draft,
        )
    }
    fn begin_transaction(&self) -> &'static str {
        "START TRANSACTION"
    }
    fn is_system_database(&self, name: &str) -> bool {
        matches!(
            name,
            "information_schema" | "mysql" | "performance_schema" | "sys"
        )
    }
    fn is_system_schema(&self, _: &str) -> bool {
        false
    }
    fn extra_keywords(&self) -> &'static [&'static str] {
        crate::words::KEYWORDS
    }
    fn extra_functions(&self) -> &'static [&'static str] {
        crate::words::FUNCTIONS
    }
    fn ident_quote(&self) -> char {
        '`'
    }
    fn drop_constraint_clause(&self, kind: ConstraintKind, name: &str) -> Option<String> {
        Some(match kind {
            ConstraintKind::Primary => "DROP PRIMARY KEY".into(),
            ConstraintKind::ForeignKey => format!("DROP FOREIGN KEY {}", self.quote_ident(name)),
            ConstraintKind::Index => format!("DROP INDEX {}", self.quote_ident(name)),
            // MySQL drops UNIQUE and CHECK constraints through DROP INDEX / DROP CHECK, which
            // this designer does not model; an EXCLUDE constraint does not exist there.
            ConstraintKind::Unique | ConstraintKind::Check | ConstraintKind::Exclude => {
                return None;
            }
        })
    }
    fn context_selection(&self) -> ContextSelection {
        ContextSelection::Database
    }
    fn features(&self) -> DialectFeatures {
        DialectFeatures {
            limit_unkeyed_writes: true,
            supports_column_position: true,
            standalone_indexes: false,
            supports_zerofill: true,
            supports_on_update: true,
            transactional_ddl: false,
            drop_index_alters_table: true,
            rewrites_columns: true,
            inline_table_options: true,
            supports_profile: true,
            counts_changed_rows: true,
            switches_database: true,
            column_comment_inline: true,
            supports_index_comment: true,
            supports_column_charset: true,
            supports_unsigned: true,
            supports_index_expression: false,
            supports_partitions: true,
            supports_multi_statement_batch: true,
            needs_delimiter_for_routines: true,
            supports_lock_tables: true,
            supports_single_tx_snapshot: true,
            ..DialectFeatures::default()
        }
    }
    fn script_autocommit_off_sql(&self) -> &'static str {
        "SET autocommit = 0"
    }
    fn blob_literal(&self, bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return "X''".into();
        }
        format!("0x{}", naviduck_sql::dialect::encode_upper_hex(bytes))
    }
    fn dump_prologue_sql(&self, disable_fk: bool) -> Vec<String> {
        let mut out = vec!["SET NAMES utf8mb4".into()];
        if disable_fk {
            out.push("SET FOREIGN_KEY_CHECKS = 0".into());
        }
        out
    }
    fn dump_epilogue_sql(&self, disable_fk: bool) -> Vec<String> {
        if disable_fk {
            vec!["SET FOREIGN_KEY_CHECKS = 1".into()]
        } else {
            Vec::new()
        }
    }
    fn consistent_dump_begin_sql(&self) -> Option<&'static str> {
        Some("START TRANSACTION WITH CONSISTENT SNAPSHOT")
    }
    fn upsert_strategy(&self) -> naviduck_sql::dialect::UpsertStrategy {
        naviduck_sql::dialect::UpsertStrategy::MySqlOnDuplicateKey
    }
    fn insert_ignore_strategy(&self) -> naviduck_sql::dialect::InsertIgnoreStrategy {
        naviduck_sql::dialect::InsertIgnoreStrategy::MySqlInsertIgnore
    }
    fn import_fk_check_sql(&self) -> Option<(&'static str, &'static str)> {
        Some(("SET FOREIGN_KEY_CHECKS = 0", "SET FOREIGN_KEY_CHECKS = 1"))
    }
    fn replace_batch_sql(
        &self,
        scope: &Scope,
        table: &str,
        columns: &[String],
        _key_columns: &[String],
        value_tuples: &[Vec<String>],
    ) -> Option<String> {
        if columns.is_empty() || value_tuples.is_empty() {
            return None;
        }
        let target = self.qualified(scope, table);
        let col_list = columns
            .iter()
            .map(|c| self.quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        let values_sql = value_tuples
            .iter()
            .map(|tuple| format!("({})", tuple.join(", ")))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "REPLACE INTO {target} ({col_list}) VALUES {values_sql}"
        ))
    }
    fn lock_table_sql(&self, qualified: &str, write: bool) -> Option<String> {
        let mode = if write { "WRITE" } else { "READ" };
        Some(format!("LOCK TABLES {qualified} {mode}"))
    }
    fn lock_tables_sql(&self, tables: &[(&str, bool)]) -> Option<String> {
        if tables.is_empty() {
            return None;
        }
        let items = tables
            .iter()
            .map(|(q, write)| format!("{q} {}", if *write { "WRITE" } else { "READ" }))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!("LOCK TABLES {items}"))
    }
    fn unlock_tables_sql(&self) -> Option<&'static str> {
        Some("UNLOCK TABLES")
    }
    fn structure_sync_key(&self) -> Option<&'static str> {
        Some("mysql")
    }
    fn sequence_last_value_sql(&self, scope: &Scope, name: &str) -> Option<String> {
        Some(format!(
            "SELECT next_not_cached_value FROM {}",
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
        TableOptionStyle::Clauses
    }
    fn table_option_keys(&self) -> &'static [&'static str] {
        crate::words::TABLE_OPTIONS
    }
    fn explain_style(&self) -> ExplainStyle {
        ExplainStyle::TableAndJson
    }
    fn column_types(&self) -> &'static [ColumnType] {
        COLUMN_TYPES
    }
    fn default_column_type(&self) -> &'static str {
        "int"
    }
    fn added_column_type(&self) -> &'static str {
        "text"
    }
    fn index_methods(&self) -> &'static [&'static str] {
        &["BTREE", "HASH"]
    }
    fn session_context_sql(&self) -> Option<&'static str> {
        Some("SELECT DATABASE()")
    }
    fn prepare_database_sql(&self, database: &str) -> Option<String> {
        (!database.is_empty()).then(|| format!("USE {}", self.quote_ident(database)))
    }
    fn console_prompt(&self, _: &str, _: bool, continuation: bool) -> String {
        if continuation {
            "    ->".into()
        } else {
            "mysql>".into()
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
            ObjectKind::Table | ObjectKind::View => Some(format!(
                "RENAME TABLE {} TO {}",
                self.qualified(scope, old),
                self.qualified(scope, new)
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
        _: Option<&str>,
    ) -> Option<Vec<String>> {
        let (from, to) = (self.qualified(scope, old), self.qualified(scope, new));
        let mut out = vec![format!("CREATE TABLE {to} LIKE {from}")];
        if with_data {
            out.push(format!("INSERT INTO {to} SELECT * FROM {from}"));
        }
        Some(out)
    }
}

const LEX: Lex = Lex::MYSQL;

// Names are what MySQL 8.4 prints in SHOW CREATE TABLE. Synonyms collapse onto those names.
const COLUMN_TYPES: &[ColumnType] = &[
    ColumnType {
        name: "int",
        synonyms: &["INTEGER", "INT"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "bigint",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "smallint",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "tinyint",
        synonyms: &["BOOLEAN", "BOOL"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "varchar",
        synonyms: &[],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "char",
        synonyms: &[],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "text",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "decimal",
        synonyms: &["NUMERIC"],
        args: TypeArgs::LengthAndScale,
    },
    ColumnType {
        name: "double",
        synonyms: &["DOUBLE PRECISION", "REAL"],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "date",
        synonyms: &[],
        args: TypeArgs::None,
    },
    ColumnType {
        name: "time",
        synonyms: &[],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "timestamp",
        synonyms: &[],
        args: TypeArgs::Length,
    },
    ColumnType {
        name: "blob",
        synonyms: &[],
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
    fn mysql_has_no_master_table() {
        assert!(MysqlDialect.master_table_sql("testdb").is_none());
    }

    #[test]
    fn transfer_capabilities_and_locks_generate_mysql_syntax() {
        let scope = Scope::new("c", "app", None);
        assert_eq!(
            MysqlDialect.fetch_page_clause(100, 20),
            "LIMIT 100 OFFSET 20"
        );
        assert_eq!(
            MysqlDialect.replace_batch_sql(
                &scope,
                "items",
                &["id".into(), "name".into()],
                &["id".into()],
                &[vec!["1".into(), "'a'".into()]]
            ),
            Some("REPLACE INTO `app`.`items` (`id`, `name`) VALUES (1, 'a')".into())
        );
        assert_eq!(
            MysqlDialect.lock_tables_sql(&[("`app`.`a`", false), ("`app`.`b`", false)]),
            Some("LOCK TABLES `app`.`a` READ, `app`.`b` READ".into())
        );
        assert_eq!(MysqlDialect.unlock_tables_sql(), Some("UNLOCK TABLES"));
        assert_eq!(MysqlDialect.structure_sync_key(), Some("mysql"));
        assert!(!MysqlDialect.features().supports_insert_delayed);
    }
}
