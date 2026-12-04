//! Built-in transfer format codecs (`txt`, `csv`, `xlsx`, `json`, `xml`, `html`, `markdown`, `sql`).

pub mod csv;
pub mod html;
pub mod json;
pub mod markdown;
pub mod sql;
pub mod txt;
pub mod value_format;
pub mod xlsx;
pub mod xml;

use std::sync::Arc;

use naviduck_model::object::Scope;
use naviduck_model::transfer::SqlSyntax;
use naviduck_sql::dialect::{Dialect, encode_upper_hex};

/// Adapts a `&dyn naviduck_sql::Dialect` to [`SqlSyntax`] so codecs in `FormatRegistry`
/// remain decoupled from `naviduck-sql`.
pub struct DialectSqlSyntax<'a> {
    pub dialect: &'a dyn Dialect,
    pub connection_scope: Option<&'a Scope>,
}

/// Owned variant of [`DialectSqlSyntax`] used by boxed [`naviduck_app_state::registry::StreamExporter`]s.
pub struct OwnedDialectSqlSyntax {
    pub dialect: Arc<dyn Dialect>,
}

impl SqlSyntax for OwnedDialectSqlSyntax {
    fn quote_ident(&self, name: &str) -> String {
        self.dialect.quote_ident(name)
    }

    fn string_literal(&self, value: &str) -> String {
        self.dialect.string_literal(value)
    }

    fn qualify_table(&self, schema: Option<&str>, table: &str) -> String {
        match schema.filter(|s| !s.trim().is_empty()) {
            Some(schema) => format!(
                "{}.{}",
                self.dialect.quote_ident(schema.trim()),
                self.dialect.quote_ident(table)
            ),
            None => self.dialect.quote_ident(table),
        }
    }

    fn begin_transaction(&self) -> &'static str {
        self.dialect.begin_transaction()
    }

    fn bool_literal(&self, value: bool) -> &'static str {
        self.dialect.bool_literal(value)
    }

    fn blob_literal(&self, bytes: &[u8]) -> Option<String> {
        Some(self.dialect.blob_literal(bytes))
    }
}

impl SqlSyntax for DialectSqlSyntax<'_> {
    fn quote_ident(&self, name: &str) -> String {
        self.dialect.quote_ident(name)
    }

    fn string_literal(&self, value: &str) -> String {
        self.dialect.string_literal(value)
    }

    fn qualify_table(&self, schema: Option<&str>, table: &str) -> String {
        match schema.filter(|s| !s.trim().is_empty()) {
            Some(schema) => format!(
                "{}.{}",
                self.dialect.quote_ident(schema.trim()),
                self.dialect.quote_ident(table)
            ),
            None => self.dialect.quote_ident(table),
        }
    }

    fn begin_transaction(&self) -> &'static str {
        self.dialect.begin_transaction()
    }

    fn blob_literal(&self, bytes: &[u8]) -> Option<String> {
        Some(self.dialect.blob_literal(bytes))
    }
}

pub(crate) fn hex_prefixed(bytes: &[u8]) -> String {
    format!("0x{}", encode_upper_hex(bytes))
}
