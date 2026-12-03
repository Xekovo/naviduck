use std::ops::RangeInclusive;
use std::sync::Arc;

use gpui_kit::SharedString;
use naviduck_sql::dialect::Dialect;
use naviduck_util::sql_type::TypeKind;

use super::*;

impl GridModel {
    pub fn set_data(&mut self, columns: Vec<GridColumn>, rows: Vec<Vec<Cell>>) {
        self.columns = columns;
        self.rows = rows;
        self.cache_columns();
        self.hidden_columns.clear();
        self.hidden_rows.clear();
        self.discard();
        let max = (
            self.row_count().saturating_sub(1),
            self.columns.len().saturating_sub(1),
        );
        self.anchor = (self.anchor.0.min(max.0), self.anchor.1.min(max.1));
        self.head = self.anchor;
    }

    pub fn row_count(&self) -> usize {
        self.rows.len() + self.new_rows.len()
    }

    /// Text the cell shows and the editor starts from. In raw data mode a string value is a SQL
    /// literal (`'PENELOPE'`), including quotes. A value already typed as an expression is left as
    /// typed. NULL and an unfilled cell are empty; the grid paints NULL itself.
    pub fn raw_text(&self, r: usize, c: usize, raw_mode: bool, dialect: &dyn Dialect) -> String {
        self.shown_text(r, c, raw_mode, dialect).to_string()
    }

    /// Cell text for painting and editing. Without a bound connection raw mode cannot quote, so
    /// the stored characters are used as typed; the returned `SharedString` still shares the
    /// cell's string, so painting a frame does not copy every value.
    pub fn display_text(
        &self,
        r: usize,
        c: usize,
        raw_mode: bool,
        dialect: Option<&dyn Dialect>,
    ) -> SharedString {
        match (self.value(r, c), dialect) {
            (Some(Some(_)), Some(dialect)) => self.shown_text(r, c, raw_mode, dialect),
            (Some(Some(text)), None) => text.clone(),
            _ => SharedString::default(),
        }
    }

    /// `raw_text` for painting: shares the cell's string unless raw data mode quotes it, so a
    /// frame does not copy every visible value.
    pub fn shown_text(
        &self,
        r: usize,
        c: usize,
        raw_mode: bool,
        dialect: &dyn Dialect,
    ) -> SharedString {
        let Some(Some(s)) = self.value(r, c) else {
            return SharedString::default();
        };
        let quote = raw_mode && !self.raw.contains(&(r, c)) && self.is_text(c);
        if quote {
            dialect.string_literal(s).into()
        } else {
            s.clone()
        }
    }

    /// Cached from `columns` on every column change; the delegate calls this per cell per frame.
    pub fn kind(&self, c: usize) -> TypeKind {
        self.kinds.get(c).copied().unwrap_or(TypeKind::Other)
    }

    pub fn set_column_type(&mut self, c: usize, type_name: impl Into<SharedString>) {
        if let Some(column) = self.columns.get_mut(c) {
            column.type_name = type_name.into();
            self.cache_columns();
        }
    }

    pub fn is_text(&self, c: usize) -> bool {
        self.text_columns.get(c).copied().unwrap_or(false)
    }

    pub fn value(&self, r: usize, c: usize) -> Option<&Cell> {
        match r.checked_sub(self.rows.len()) {
            None => self.edits.get(&(r, c)).or_else(|| self.rows[r].get(c)),
            Some(n) => self.new_rows.get(n)?.get(c)?.as_ref(),
        }
    }

    pub fn head(&self) -> Pos {
        self.head
    }

    /// Rows and columns the selection covers (inclusive).
    pub fn selection(&self) -> (RangeInclusive<usize>, RangeInclusive<usize>) {
        let (a, h) = (self.anchor, self.head);
        (a.0.min(h.0)..=a.0.max(h.0), a.1.min(h.1)..=a.1.max(h.1))
    }

    pub fn is_selected(&self, r: usize, c: usize) -> bool {
        let (rows, cols) = self.selection();
        rows.contains(&r) && cols.contains(&c)
    }

    /// Selects one cell; with `extend`, the anchor stays and the selection grows to that cell.
    pub fn select(&mut self, pos: Pos, extend: bool) {
        self.head = pos;
        if !extend {
            self.anchor = pos;
        }
    }

    /// Selects the whole row (a click on the marker column).
    pub fn select_rows(&mut self, r: usize, extend: bool) {
        let last = self.columns.len().saturating_sub(1);
        if !extend {
            self.anchor = (r, 0);
        } else {
            self.anchor.1 = 0;
        }
        self.head = (r, last);
    }

    /// Selects every cell of one column. With `extend`, columns from the anchor to this one.
    pub fn select_column(&mut self, c: usize, extend: bool) {
        let last = self.row_count().saturating_sub(1);
        if !extend {
            self.anchor = (0, c);
        } else {
            self.anchor.0 = 0;
        }
        self.head = (last, c);
    }

    pub fn select_all(&mut self) {
        self.anchor = (0, 0);
        self.head = (
            self.row_count().saturating_sub(1),
            self.columns.len().saturating_sub(1),
        );
    }

    /// The selected rows, each holding only its selected columns.
    pub fn selected_values(&self) -> Vec<Vec<Option<String>>> {
        let (rows, cols) = self.selection();
        rows.filter(|&r| r < self.row_count())
            .map(|r| {
                cols.clone()
                    .map(|c| self.value(r, c).cloned().flatten().map(|s| s.to_string()))
                    .collect()
            })
            .collect()
    }

    pub fn selected_columns(&self) -> Vec<String> {
        self.selection()
            .1
            .filter_map(|c| self.columns.get(c))
            .map(|c| c.name.to_string())
            .collect()
    }

    /// The selection as tab-separated text; NULL is copied as an empty string. `header` adds a name row.
    /// `raw` is the dialect in raw data mode: values are copied as the grid shows them (strings as
    /// quoted literals), so pasting them back in raw data mode, where text is SQL, writes the same values.
    /// Cells containing a tab, a newline or a quote use quoted TSV (RFC 4180 with a tab delimiter),
    /// so a copy/paste round trip keeps one value in one cell.
    pub fn selected_tsv(&self, header: bool, data: bool, raw: Option<Arc<dyn Dialect>>) -> String {
        let mut lines = Vec::new();
        if header {
            lines.push(
                self.selected_columns()
                    .iter()
                    .map(|name| tsv_field(name))
                    .collect::<Vec<_>>()
                    .join("\t"),
            );
        }
        if data {
            let (rows, cols) = self.selection();
            for r in rows.filter(|&r| r < self.row_count()) {
                let cells: Vec<String> = cols
                    .clone()
                    .map(|c| match raw.clone() {
                        Some(dialect) => tsv_field(&self.shown_text(r, c, true, dialect.as_ref())),
                        None => tsv_field(
                            self.value(r, c)
                                .cloned()
                                .flatten()
                                .unwrap_or_default()
                                .as_ref(),
                        ),
                    })
                    .collect();
                lines.push(cells.join("\t"));
            }
        }
        lines.join("\n")
    }

    /// Converts the loaded grid rows (plus any populated new rows) and rectangular selection
    /// into an [`naviduck_model::transfer::ExportDataset`] ready for result export (`F-IO-003`).
    pub fn to_export_dataset(&self) -> naviduck_model::transfer::ExportDataset {
        use naviduck_model::transfer::{
            ExportColumn, ExportColumnKind, ExportDataset, ExportSelection, ExportValue,
        };

        let columns: Vec<ExportColumn> = self
            .columns
            .iter()
            .enumerate()
            .map(|(c, col)| ExportColumn {
                name: col.name.to_string(),
                sql_type: (!col.type_name.is_empty()).then(|| col.type_name.to_string()),
                kind: match self.kind(c) {
                    TypeKind::Number => ExportColumnKind::Real,
                    TypeKind::Bool => ExportColumnKind::Boolean,
                    TypeKind::Binary => ExportColumnKind::Binary,
                    TypeKind::Time => ExportColumnKind::DateTime,
                    TypeKind::Json => ExportColumnKind::Json,
                    TypeKind::Text | TypeKind::Other => ExportColumnKind::Text,
                },
            })
            .collect();

        let mut blob_placeholder_count = 0usize;
        let row_limit = self.rows.len()
            + self
                .new_rows
                .iter()
                .filter(|nr| nr.iter().any(|cell| matches!(cell, Some(Some(_)))))
                .count();
        let mut rows = Vec::with_capacity(row_limit);
        for r in 0..self.row_count() {
            if r >= self.rows.len()
                && !self.new_rows[r - self.rows.len()]
                    .iter()
                    .any(|cell| matches!(cell, Some(Some(_))))
            {
                continue;
            }
            let mut out_row = Vec::with_capacity(columns.len());
            for (c, col) in columns.iter().enumerate() {
                let val = match self.value(r, c) {
                    Some(Some(s)) => {
                        let s = s.as_ref();
                        if is_sqlite_blob_placeholder(s) {
                            blob_placeholder_count += 1;
                            ExportValue::Text(s.to_string())
                        } else {
                            match col.kind {
                                ExportColumnKind::Integer | ExportColumnKind::Real => {
                                    if let Ok(n) = s.trim().parse::<i64>() {
                                        ExportValue::Int(n)
                                    } else if is_plain_decimal(s) {
                                        ExportValue::Numeric(s.trim().to_string())
                                    } else {
                                        ExportValue::Text(s.to_string())
                                    }
                                }
                                ExportColumnKind::Boolean if s.eq_ignore_ascii_case("true") => {
                                    ExportValue::Bool(true)
                                }
                                ExportColumnKind::Boolean if s.eq_ignore_ascii_case("false") => {
                                    ExportValue::Bool(false)
                                }
                                _ => ExportValue::Text(s.to_string()),
                            }
                        }
                    }
                    _ => ExportValue::Null,
                };
                out_row.push(val);
            }
            rows.push(out_row);
        }

        let selection = if !columns.is_empty() && !rows.is_empty() {
            let (rs, cs) = self.selection();
            let row_start = (*rs.start()).min(rows.len() - 1);
            let row_end = (*rs.end()).min(rows.len() - 1);
            let col_start = (*cs.start()).min(columns.len() - 1);
            let col_end = (*cs.end()).min(columns.len() - 1);
            (row_start != row_end || col_start != col_end).then_some(ExportSelection {
                row_start,
                row_end,
                col_start,
                col_end,
            })
        } else {
            None
        };

        ExportDataset {
            columns,
            rows,
            selection,
            blob_placeholder_count,
        }
    }
}

fn is_sqlite_blob_placeholder(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("(BLOB) ") else {
        return false;
    };
    let Some(digits) = rest.strip_suffix(" bytes") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn is_plain_decimal(s: &str) -> bool {
    let bytes = s.trim().as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = if matches!(bytes[0], b'+' | b'-') {
        1
    } else {
        0
    };
    if i >= bytes.len() {
        return false;
    }
    let mut digits = false;
    let mut dot = false;
    while i < bytes.len() {
        match bytes[i] {
            b'0'..=b'9' => digits = true,
            b'.' if !dot => dot = true,
            _ => return false,
        }
        i += 1;
    }
    digits
}
