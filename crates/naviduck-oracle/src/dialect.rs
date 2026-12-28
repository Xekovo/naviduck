use naviduck_model::object::{ObjectKind, Scope};
use naviduck_sql::{
    ContextSelection, Dialect, DialectFeatures, ExplainStyle, Lex, TableOptionStyle,
};

#[derive(Debug, Default)]
pub struct OracleDialect;

impl Dialect for OracleDialect {
    fn id(&self) -> &'static str {
        "oracle"
    }
    fn lex(&self) -> Lex {
        Lex::ORACLE
    }
    fn quote_ident(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
    fn string_literal(&self, value: &str) -> String {
        format!("'{}'", value.replace('\'', "''"))
    }
    fn typed_literal(&self, value: Option<&str>, type_name: &str) -> String {
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            return "NULL".into();
        };
        let ty = type_name.to_ascii_uppercase();
        if ty.starts_with("RAW") || ty == "LONG RAW" || ty == "BLOB" {
            return format!(
                "HEXTORAW({})",
                self.string_literal(value.strip_prefix("0x").unwrap_or(value))
            );
        }
        let normalized = value.replace(' ', "T");
        if ty == "DATE" {
            return format!(
                "TO_DATE({}, 'YYYY-MM-DD\"T\"HH24:MI:SS')",
                self.string_literal(&normalized)
            );
        }
        if ty.starts_with("TIMESTAMP") {
            let (function, value, tz_format) = if ty.contains("TIME ZONE") {
                (
                    "TO_TIMESTAMP_TZ",
                    normalized
                        .strip_suffix('Z')
                        .map_or_else(|| normalized.clone(), |v| format!("{v}+00:00")),
                    "TZH:TZM",
                )
            } else {
                ("TO_TIMESTAMP", normalized, "")
            };
            let fraction = if value.contains('.') { ".FF9" } else { "" };
            return format!(
                "{function}({}, 'YYYY-MM-DD\"T\"HH24:MI:SS{fraction}{tz_format}')",
                self.string_literal(&value)
            );
        }
        self.string_literal(value)
    }
    fn qualify_prefix<'a>(&self, scope: &'a Scope) -> Option<&'a str> {
        scope.schema.as_deref()
    }
    fn object_kinds(&self) -> &'static [ObjectKind] {
        &[
            ObjectKind::Table,
            ObjectKind::View,
            ObjectKind::Function,
            ObjectKind::Sequence,
            ObjectKind::Index,
            ObjectKind::Trigger,
        ]
    }
    fn begin_transaction(&self) -> &'static str {
        "SET TRANSACTION READ WRITE"
    }
    fn dump_routine_terminator(&self) -> Option<&'static str> {
        Some("/")
    }
    fn rollback_savepoint_sql(&self, name: &str) -> String {
        format!("ROLLBACK TO {name}")
    }
    fn release_savepoint_sql(&self, _: &str) -> Option<String> {
        None
    }
    fn drop_keyword(&self, kind: ObjectKind) -> Option<&'static str> {
        match kind {
            ObjectKind::Table => Some("TABLE"),
            ObjectKind::View => Some("VIEW"),
            ObjectKind::Sequence => Some("SEQUENCE"),
            ObjectKind::Index => Some("INDEX"),
            ObjectKind::Trigger => Some("TRIGGER"),
            // The shared function category includes procedures; its kind alone is ambiguous.
            _ => None,
        }
    }
    fn is_system_database(&self, _: &str) -> bool {
        false
    }
    fn is_system_schema(&self, name: &str) -> bool {
        matches!(
            name,
            "SYS"
                | "SYSTEM"
                | "PDBADMIN"
                | "OUTLN"
                | "DBSNMP"
                | "APPQOSSYS"
                | "AUDSYS"
                | "CTXSYS"
                | "DVSYS"
                | "DVF"
                | "GSMADMIN_INTERNAL"
                | "LBACSYS"
                | "MDSYS"
                | "OJVMSYS"
                | "OLAPSYS"
                | "ORDDATA"
                | "ORDSYS"
                | "WMSYS"
                | "XDB"
                | "XS$NULL"
                | "GGSYS"
                | "REMOTE_SCHEDULER_AGENT"
                | "SYSBACKUP"
                | "SYSDG"
                | "SYSKM"
                | "SYSRAC"
        ) || name.starts_with("APEX_")
            || name.starts_with("FLOWS_")
    }
    fn extra_keywords(&self) -> &'static [&'static str] {
        &[
            "ROWNUM",
            "ROWID",
            "VARCHAR2",
            "NVARCHAR2",
            "NUMBER",
            "DUAL",
            "CONNECT",
            "PRIOR",
            "START",
            "LEVEL",
            "MINUS",
            "RETURNING",
            "DECLARE",
            "EXCEPTION",
            "ELSIF",
            "PACKAGE",
            "SYSDATE",
            "SYSTIMESTAMP",
        ]
    }
    fn extra_functions(&self) -> &'static [&'static str] {
        &[
            "NVL",
            "NVL2",
            "DECODE",
            "TO_CHAR",
            "TO_DATE",
            "TO_TIMESTAMP",
            "TO_NUMBER",
            "SYS_CONTEXT",
            "HEXTORAW",
            "RAWTOHEX",
            "LISTAGG",
            "TRUNC",
            "ADD_MONTHS",
            "DBMS_LOB",
        ]
    }
    fn rename_object(
        &self,
        scope: &Scope,
        kind: ObjectKind,
        old: &str,
        new: &str,
    ) -> Option<String> {
        (kind == ObjectKind::Table).then(|| {
            format!(
                "ALTER TABLE {} RENAME TO {}",
                self.qualified(scope, old),
                self.quote_ident(new)
            )
        })
    }
    fn duplicate_table(
        &self,
        _: &Scope,
        _: &str,
        _: &str,
        _: bool,
        _: Option<&str>,
    ) -> Option<Vec<String>> {
        None
    }
    fn console_prompt(&self, _: &str, _: bool, continuation: bool) -> String {
        if continuation {
            "  ...>".into()
        } else {
            "SQL>".into()
        }
    }
    fn context_selection(&self) -> ContextSelection {
        ContextSelection::Schema
    }
    fn session_context_sql(&self) -> Option<&'static str> {
        Some(
            "SELECT SYS_CONTEXT('USERENV','SERVICE_NAME'), SYS_CONTEXT('USERENV','CURRENT_SCHEMA'), SYS_CONTEXT('USERENV','CURRENT_SCHEMA') FROM DUAL",
        )
    }
    fn set_search_path_sql(&self, schema: &str) -> Option<String> {
        Some(format!(
            "ALTER SESSION SET CURRENT_SCHEMA = {}",
            self.quote_ident(schema)
        ))
    }
    fn restore_search_path_sql(&self, path: &str) -> Option<String> {
        self.set_search_path_sql(path)
    }
    fn features(&self) -> DialectFeatures {
        DialectFeatures {
            has_schemas: true,
            folds_unquoted_upper: true,
            empty_string_is_null: true,
            transactional_ddl: false,
            fetch_first: true,
            table_designer: false,
            separate_comments: true,
            drop_index_by_name: true,
            drop_trigger_by_name: true,
            supports_identity: true,
            identity_editable: false,
            supports_index_method: false,
            supports_partitions: false,
            console_boxed_tables: true,
            supports_extended_insert: false,
            max_blob_literal_bytes: Some(2000),
            ..DialectFeatures::default()
        }
    }
    fn blob_literal(&self, bytes: &[u8]) -> String {
        format!(
            "HEXTORAW('{}')",
            naviduck_sql::dialect::encode_upper_hex(bytes)
        )
    }
    fn structure_sync_key(&self) -> Option<&'static str> {
        Some("oracle")
    }
    fn table_option_style(&self) -> TableOptionStyle {
        TableOptionStyle::StorageParameters
    }
    fn explain_style(&self) -> ExplainStyle {
        ExplainStyle::PlanTable
    }
    #[allow(clippy::too_many_arguments)]
    fn select_page(
        &self,
        scope: &Scope,
        table: &str,
        filter: &str,
        order: &str,
        limit: Option<u64>,
        offset: u64,
        _: bool,
    ) -> String {
        let mut sql = format!("SELECT * FROM {}", self.qualified(scope, table));
        if !filter.trim().is_empty() {
            sql.push_str(&format!(" WHERE {}", filter.trim()));
        }
        if !order.trim().is_empty() {
            sql.push_str(&format!(" ORDER BY {}", order.trim()));
        }
        if offset > 0 {
            sql.push_str(&format!(" OFFSET {offset} ROWS"));
        }
        if let Some(limit) = limit {
            sql.push_str(&format!(" FETCH NEXT {limit} ROWS ONLY"));
        }
        sql
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paging_and_transactions_use_native_syntax() {
        let d = OracleDialect;
        let scope = Scope::new("c", "svc", Some("A\"B".into()));
        assert_eq!(
            d.select_page(&scope, "T", "ID > 0", "ID", Some(20), 40, false),
            "SELECT * FROM \"A\"\"B\".\"T\" WHERE ID > 0 ORDER BY ID OFFSET 40 ROWS FETCH NEXT 20 ROWS ONLY"
        );
        assert_eq!(d.begin_transaction(), "SET TRANSACTION READ WRITE");
        assert_eq!(d.rollback_savepoint_sql("sp"), "ROLLBACK TO sp");
        assert!(d.release_savepoint_sql("sp").is_none());
        assert!(!d.features().table_designer);
        assert_eq!(
            d.fetch_page_clause(20, 40),
            "OFFSET 40 ROWS FETCH NEXT 20 ROWS ONLY"
        );
        assert_eq!(d.structure_sync_key(), Some("oracle"));
    }
}
