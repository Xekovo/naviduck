//! Streaming SQL script statement splitter built directly on the [`crate::span`] scanner.
//! Used when executing large `.sql` files incrementally (`F-QRY-015`) without buffering the entire
//! file in memory.

use crate::span::{self, Lex, ScannerCore, Span, SpanKind, StreamingSink};

/// One complete SQL statement emitted by [`ScriptSplitter`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptStatement {
    /// Trimmed SQL text (preserving leading comments, without the trailing terminator).
    pub text: String,
    /// Whether the active terminator came from a `DELIMITER` command (so callers avoid joining
    /// with `;` in multi-statement batches).
    pub custom_delimiter: bool,
}

/// Incremental statement splitter equivalent to scanning the full script at once.
pub struct ScriptSplitter {
    core: ScannerCore,
    buf: String,
    cursor: usize,
    stmt_start: usize,
    stmt_has_code: bool,
}

impl ScriptSplitter {
    pub fn new(lex: Lex) -> Self {
        Self {
            core: ScannerCore::new(lex),
            buf: String::new(),
            cursor: 0,
            stmt_start: 0,
            stmt_has_code: false,
        }
    }

    /// Appends a UTF-8 chunk of SQL script and yields all statements now known to be complete.
    pub fn push_chunk(&mut self, chunk: &str) -> Vec<ScriptStatement> {
        self.drain_consumed_prefix();
        self.buf.push_str(chunk);
        self.scan(false)
    }

    /// Marks end-of-file and flushes the final trailing statement, if any.
    pub fn finish(&mut self) -> Vec<ScriptStatement> {
        self.drain_consumed_prefix();
        let mut out = self.scan(true);
        let tail = self.buf[self.stmt_start..].trim();
        if self.stmt_has_code && !tail.is_empty() {
            out.push(ScriptStatement {
                text: tail.to_string(),
                custom_delimiter: self.core.delimiter.is_some(),
            });
        }
        self.buf.clear();
        self.cursor = 0;
        self.stmt_start = 0;
        self.stmt_has_code = false;
        out
    }

    fn drain_consumed_prefix(&mut self) {
        if self.stmt_start == 0 {
            return;
        }
        let prefix = &self.buf[..self.stmt_start];
        self.core.record_trimmed_prefix(prefix);
        self.cursor = self.cursor.saturating_sub(self.stmt_start);
        self.core.statement_start = self.core.statement_start.saturating_sub(self.stmt_start);
        self.buf.drain(..self.stmt_start);
        self.stmt_start = 0;
    }

    fn scan(&mut self, is_eof: bool) -> Vec<ScriptStatement> {
        struct Collector<'a> {
            stmt_start: &'a mut usize,
            stmt_has_code: &'a mut bool,
            out: Vec<ScriptStatement>,
        }

        impl StreamingSink for Collector<'_> {
            fn on_span(&mut self, sql: &str, span: Span, custom_delimiter: bool) {
                match span.kind {
                    SpanKind::DelimiterLine => {
                        if !*self.stmt_has_code {
                            *self.stmt_start = span.range.end;
                        }
                    }
                    SpanKind::StatementEnd => {
                        let raw = &sql[*self.stmt_start..span.range.start];
                        let trimmed = raw.trim();
                        if *self.stmt_has_code && !trimmed.is_empty() {
                            self.out.push(ScriptStatement {
                                text: trimmed.to_string(),
                                custom_delimiter,
                            });
                        }
                        *self.stmt_start = span.range.end;
                        *self.stmt_has_code = false;
                    }
                    kind if kind.is_comment() => {}
                    _ => *self.stmt_has_code = true,
                }
            }
        }

        let mut collector = Collector {
            stmt_start: &mut self.stmt_start,
            stmt_has_code: &mut self.stmt_has_code,
            out: Vec::new(),
        };
        span::scan_chunk(
            &mut self.core,
            &self.buf,
            &mut self.cursor,
            is_eof,
            &mut collector,
        );
        collector.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_split(sql: &str, lex: Lex) -> Vec<String> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut code = false;
        for span in span::spans(sql, lex) {
            match span.kind {
                SpanKind::DelimiterLine => {
                    if !code {
                        start = span.range.end;
                    }
                }
                SpanKind::StatementEnd => {
                    let trimmed = sql[start..span.range.start].trim();
                    if code && !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                    start = span.range.end;
                    code = false;
                }
                kind if kind.is_comment() => {}
                _ => code = true,
            }
        }
        let trimmed = sql[start..].trim();
        if code && !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
        out
    }

    fn split_with_chunk_size(sql: &str, lex: Lex, chunk_chars: usize) -> Vec<ScriptStatement> {
        let mut splitter = ScriptSplitter::new(lex);
        let mut out = Vec::new();
        let mut start = 0;
        while start < sql.len() {
            let mut count = 0;
            let mut end = start;
            for (off, ch) in sql[start..].char_indices() {
                end = start + off + ch.len_utf8();
                count += 1;
                if count >= chunk_chars {
                    break;
                }
            }
            out.extend(splitter.push_chunk(&sql[start..end]));
            start = end;
        }
        out.extend(splitter.finish());
        out
    }

    #[test]
    fn streaming_matches_batch_across_chunk_sizes_and_dialects() {
        let cases: &[(&str, Lex)] = &[
            (
                "SELECT 'a''b;c', \"d;e\", `f;g` -- comment;\n;\
                 /* multi\nline ; */ SELECT 1-2;\n\
                 DELIMITER $$\n\
                 CREATE PROCEDURE p()\nBEGIN\n  IF 1 THEN SELECT 1; END IF;\n  SELECT 'done';\nEND$$\n\
                 DELIMITER ;\n\
                 CALL p(); SELECT 你好 FROM t;",
                Lex::MYSQL,
            ),
            (
                "SELECT E'a\\';b', 'c\\'; SELECT $$x;y$$, $tag$a;b$tag$; /* outer /* nested ; */ */ SELECT 2;",
                Lex::POSTGRES,
            ),
            (
                "SELECT [a]]b]; INSERT INTO t VALUES ('x;y'); -- trailing",
                Lex::SQLITE,
            ),
            (
                "SELECT 1; SELECT [x]\nGO\nINSERT INTO t VALUES (2)\n  GO -- batch\nSELECT 3;",
                Lex::MSSQL,
            ),
            (
                "SELECT q'[hello;world]', nq'{a;b}' FROM DUAL;\n\
                 CREATE OR REPLACE PROCEDURE p AS\nBEGIN\n  NULL;\nEND;\n/\nSELECT 1 FROM DUAL;",
                Lex::ORACLE,
            ),
            (
                "CREATE PROCEDURE p() BEGIN SELECT 1; END   /* c */   IF; SELECT 2;",
                Lex::MYSQL,
            ),
        ];

        for (sql, lex) in cases {
            let expected = reference_split(sql, *lex);
            for chunk in [1, 2, 3, 5, 11, 64] {
                let actual: Vec<String> = split_with_chunk_size(sql, *lex, chunk)
                    .into_iter()
                    .map(|s| s.text)
                    .collect();
                assert_eq!(
                    actual, expected,
                    "mismatch for chunk_chars={chunk} on sql={sql:?}"
                );
            }
        }
    }
}
