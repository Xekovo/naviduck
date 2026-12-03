//! The shared SQL scanner. Callers pass a [`Lex`] from their dialect; this module does not name
//! a database product.
//!
//! [`spans`] turns a script into an ordered list of non-whitespace spans: words and other
//! punctuation, strings, quoted identifiers, PostgreSQL dollar-quoted bodies, comments,
//! `[$name]` parameters, statement terminators and parentheses (with their nesting depth).
//! Every SQL consumer in the workspace reads this list instead of scanning the text again, so
//! the same SQL cannot be read two different ways.
//!
//! The scanner is lenient by default: an unterminated string, comment or parenthesis runs to the
//! end of the input and the spans still describe it. [`check`] reports those cases for callers
//! that must reject broken SQL (the table designer's definitions).

use std::ops::Range;

/// Lexical switches for the one shared scanner. A dialect supplies these; the scanner does not
/// name MySQL, PostgreSQL or SQLite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lex {
    /// `` `ident` `` is a quoted identifier.
    pub backtick_idents: bool,
    /// `#` starts a line comment.
    pub hash_comments: bool,
    /// `$$` / `$tag$` dollar quotes.
    pub dollar_quotes: bool,
    /// `[ident]` is a quoted identifier.
    pub bracket_idents: bool,
    /// A backslash escapes the next character inside ordinary `'...'` strings.
    pub backslash_strings: bool,
    /// An `E` prefix (`E'...'`) turns on backslash escapes for that string.
    pub escape_string_prefix: bool,
    /// `"` starts a string rather than an identifier, and backslashes escape inside it.
    pub double_quote_strings: bool,
    /// `/* */` comments nest.
    pub nested_block_comments: bool,
    /// A `DELIMITER` line at the start of a statement changes the terminator.
    pub delimiter_command: bool,
    /// A standalone `GO` line ends the current batch (T-SQL / SQL Server).
    pub go_batches: bool,
    /// Alternative q and nq string quoting.
    pub alternative_quotes: bool,
    /// Procedural units keep semicolons and end at a standalone slash line.
    pub slash_blocks: bool,
}

impl Lex {
    /// MySQL and MariaDB: `` `ident` ``, `#` comments, backslash-escaped strings, `"` strings and
    /// `DELIMITER`.
    pub const MYSQL: Self = Self {
        backtick_idents: true,
        hash_comments: true,
        dollar_quotes: false,
        bracket_idents: false,
        backslash_strings: true,
        escape_string_prefix: false,
        double_quote_strings: true,
        nested_block_comments: false,
        delimiter_command: true,
        go_batches: false,
        alternative_quotes: false,
        slash_blocks: false,
    };

    /// PostgreSQL: `$tag$` bodies, `E'…'` strings and nested block comments. Backticks and
    /// brackets are ordinary characters; `"` is an identifier quote.
    pub const POSTGRES: Self = Self {
        backtick_idents: false,
        hash_comments: false,
        dollar_quotes: true,
        bracket_idents: false,
        backslash_strings: false,
        escape_string_prefix: true,
        double_quote_strings: false,
        nested_block_comments: true,
        delimiter_command: false,
        go_batches: false,
        alternative_quotes: false,
        slash_blocks: false,
    };

    /// No connection is bound: accept PostgreSQL rules plus backticks, so formatting an unbound
    /// editor cannot mangle a MySQL-style identifier. Brackets stay ordinary characters.
    pub const GENERIC: Self = Self {
        backtick_idents: true,
        hash_comments: false,
        dollar_quotes: true,
        bracket_idents: false,
        backslash_strings: false,
        escape_string_prefix: true,
        double_quote_strings: false,
        nested_block_comments: true,
        delimiter_command: false,
        go_batches: false,
        alternative_quotes: false,
        slash_blocks: false,
    };

    /// SQLite: `"ident"`, `` `ident` `` and `[ident]`.
    pub const SQLITE: Self = Self {
        backtick_idents: true,
        hash_comments: false,
        dollar_quotes: false,
        bracket_idents: true,
        backslash_strings: false,
        escape_string_prefix: false,
        double_quote_strings: false,
        nested_block_comments: false,
        delimiter_command: false,
        go_batches: false,
        alternative_quotes: false,
        slash_blocks: false,
    };

    /// Microsoft SQL Server (T-SQL): `[ident]`, `"ident"`, nested block comments and `GO` batch
    /// lines. Backslashes inside `'...'` are literal characters.
    pub const MSSQL: Self = Self {
        backtick_idents: false,
        hash_comments: false,
        dollar_quotes: false,
        bracket_idents: true,
        backslash_strings: false,
        escape_string_prefix: false,
        double_quote_strings: false,
        nested_block_comments: true,
        delimiter_command: false,
        go_batches: true,
        alternative_quotes: false,
        slash_blocks: false,
    };

    pub const ORACLE: Self = Self {
        bracket_idents: false,
        nested_block_comments: false,
        go_batches: false,
        alternative_quotes: true,
        slash_blocks: true,
        ..Self::MSSQL
    };
}

/// What a span is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    /// An identifier or keyword: ASCII letters, digits and `_`
    Word,
    /// Numbers, operators and other punctuation outside the spans below
    Other,
    /// A string literal: `'…'` (MySQL escapes with a backslash; PostgreSQL `E'…'` too)
    String,
    /// A quoted identifier: `"…"`, `` `…` `` or SQLite `[…]`
    QuotedIdent,
    /// A PostgreSQL dollar-quoted body: `$$…$$` or `$tag$…$tag$`
    DollarQuoted,
    /// `-- …` or, in MySQL, `# …` up to the end of the line
    LineComment,
    /// `/* … */`; PostgreSQL nests them
    BlockComment,
    /// A naviduck query parameter marker: `[$name]`
    Param,
    /// A MySQL `DELIMITER` line: it configures the scanner and is never sent to the server
    DelimiterLine,
    /// `(`
    OpenParen,
    /// `)`
    CloseParen,
    /// A statement terminator: `;` outside a routine body, or the current MySQL delimiter
    StatementEnd,
}

impl SpanKind {
    /// Whether the span counts as the statement's content: comments, `DELIMITER` lines and the
    /// terminator do not, so a statement made only of them is dropped.
    pub fn is_code(self) -> bool {
        !matches!(
            self,
            Self::LineComment | Self::BlockComment | Self::DelimiterLine | Self::StatementEnd
        )
    }

    pub fn is_comment(self) -> bool {
        matches!(self, Self::LineComment | Self::BlockComment)
    }

    /// Strings, quoted identifiers and dollar bodies: text the format menu must not touch.
    pub fn is_protected(self) -> bool {
        matches!(self, Self::String | Self::QuotedIdent | Self::DollarQuoted)
    }
}

/// One scanned span and its position in the script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// Byte range in the scanned text
    pub range: Range<usize>,
    pub kind: SpanKind,
    /// Parenthesis nesting at the span's first byte; an `OpenParen` opens the next level and a
    /// `CloseParen` sits at the level it closes.
    pub depth: u32,
}

impl Span {
    pub fn text<'a>(&self, sql: &'a str) -> &'a str {
        &sql[self.range.clone()]
    }
}

/// Why [`check`] rejected a script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LexError {
    UnclosedQuote,
    UnclosedComment,
    UnbalancedParentheses,
}

/// Every non-whitespace span of `sql`, in order. Never fails: unterminated spans run to the end.
pub fn spans(sql: &str, lex: Lex) -> Vec<Span> {
    let mut core = ScannerCore::new(lex);
    let mut spans = Vec::new();
    Scanner::new_batch(sql, &mut core, &mut spans).run();
    spans
}

/// Like [`spans`], but reports unterminated strings, comments and unbalanced parentheses.
pub fn check(sql: &str, lex: Lex) -> Result<(), LexError> {
    let mut core = ScannerCore::new(lex);
    let mut spans = Vec::new();
    Scanner::new_batch(sql, &mut core, &mut spans).run();
    match core.error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Top-level segments of `sql`, as byte ranges. Whitespace at parenthesis depth 0 separates
/// them, each character of `split` is a segment of its own, and strings, quoted identifiers and
/// comments are atomic: they stay inside the segment they belong to, spaces included.
/// Definition and option parsers share this split instead of walking the text with their own
/// quote handling.
pub fn segments(sql: &str, lex: Lex, split: &[char]) -> Vec<Range<usize>> {
    let mut protected = spans(sql, lex)
        .into_iter()
        .filter(|span| span.kind.is_protected() || span.kind.is_comment())
        .map(|span| span.range)
        .peekable();
    let mut out = Vec::new();
    let mut depth = 0u32;
    let mut start: Option<usize> = None;
    let mut i = 0;
    while i < sql.len() {
        if let Some(range) = protected.peek()
            && range.start == i
        {
            start.get_or_insert(i);
            i = range.end;
            protected.next();
            continue;
        }
        let c = sql[i..].chars().next().unwrap_or('\0');
        if c.is_whitespace() && depth == 0 {
            if let Some(from) = start.take() {
                out.push(from..i);
            }
        } else if depth == 0 && split.contains(&c) {
            if let Some(from) = start.take() {
                out.push(from..i);
            }
            out.push(i..i + 1);
        } else {
            start.get_or_insert(i);
        }
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += c.len_utf8();
    }
    if let Some(from) = start {
        out.push(from..sql.len());
    }
    out
}

/// Byte offsets where `delimiter` separates top-level text: outside strings, identifiers and
/// comments, and at parenthesis depth 0. `delimiter` must be ASCII.
pub fn separators(sql: &str, lex: Lex, delimiter: u8) -> Vec<usize> {
    let mut out = Vec::new();
    let mut depth = 0u32;
    let mut i = 0;
    let mut spans = spans(sql, lex).into_iter().peekable();
    while i < sql.len() {
        let Some(span) = spans.peek() else {
            push_delimiters(&mut out, &sql[i..], i, delimiter);
            break;
        };
        if span.range.start > i {
            // Whitespace between spans (spans cover every other byte).
            if depth == 0 {
                push_delimiters(&mut out, &sql[i..span.range.start], i, delimiter);
            }
            i = span.range.start;
            continue;
        }
        match span.kind {
            SpanKind::OpenParen => depth = span.depth.saturating_add(1),
            SpanKind::CloseParen => depth = span.depth.saturating_sub(1),
            // Words and punctuation can hold a delimiter byte (`,`, for example).
            SpanKind::Word | SpanKind::Other if depth == 0 => {
                push_delimiters(&mut out, span.text(sql), span.range.start, delimiter);
            }
            _ => {}
        }
        i = span.range.end;
        spans.next();
    }
    out
}

fn push_delimiters(out: &mut Vec<usize>, text: &str, offset: usize, delimiter: u8) {
    out.extend(
        text.bytes()
            .enumerate()
            .filter(|(_, b)| *b == delimiter)
            .map(|(k, _)| offset + k),
    );
}

pub(crate) struct ScannerCore {
    lex: Lex,
    /// Parenthesis nesting
    depth: u32,
    /// `CREATE TRIGGER / FUNCTION / PROCEDURE / EVENT … BEGIN` nesting: a `;` inside the body
    /// does not end the statement
    block: u32,
    /// `CASE … END` nesting inside a routine body: that `END` closes the expression, not the
    /// routine, so it must not allow a statement boundary
    case: u32,
    /// The `CASE` of an `END CASE` terminator: that word is the terminator's name, not a new
    /// opener, so the next `CASE` is skipped.
    end_case: bool,
    /// Start of the current statement, the prefix `BEGIN` is classified against
    pub(crate) statement_start: usize,
    /// MySQL's current terminator; `None` is `;`
    pub(crate) delimiter: Option<String>,
    /// Whether the current statement has content yet (`DELIMITER` lines only appear before it)
    has_code: bool,
    /// Prefix words distinguish a procedural unit from an ordinary SQL statement.
    prefix: Vec<String>,
    procedural: bool,
    /// Streaming bookkeeping: true if bytes trimmed before buffer start ended on a non-blank line.
    line_non_ws_before_buf: bool,
    /// Streaming bookkeeping: byte immediately before buffer index 0 after trimming.
    last_byte_before_buf: Option<u8>,
    error: Option<LexError>,
}

impl ScannerCore {
    pub(crate) fn new(lex: Lex) -> Self {
        Self {
            lex,
            depth: 0,
            block: 0,
            case: 0,
            end_case: false,
            statement_start: 0,
            delimiter: None,
            has_code: false,
            prefix: Vec::new(),
            procedural: false,
            line_non_ws_before_buf: false,
            last_byte_before_buf: None,
            error: None,
        }
    }

    pub(crate) fn record_trimmed_prefix(&mut self, trimmed: &str) {
        if trimmed.is_empty() {
            return;
        }
        let bytes = trimmed.as_bytes();
        self.last_byte_before_buf = bytes.last().copied();
        if let Some(last_nl) = bytes.iter().rposition(|b| *b == b'\n') {
            self.line_non_ws_before_buf = bytes[last_nl + 1..]
                .iter()
                .any(|b| !b.is_ascii_whitespace());
        } else {
            self.line_non_ws_before_buf |= bytes.iter().any(|b| !b.is_ascii_whitespace());
        }
    }

    /// Resets the per-statement state after a terminator ending at `i`.
    fn boundary(&mut self, i: usize) {
        self.has_code = false;
        self.statement_start = i;
        self.block = 0;
        self.case = 0;
        self.end_case = false;
        self.prefix.clear();
        self.procedural = false;
    }

    fn error(&mut self, error: LexError) {
        if self.error.is_none() {
            self.error = Some(error);
        }
    }
}

struct Scanner<'a, S> {
    sql: &'a str,
    bytes: &'a [u8],
    core: &'a mut ScannerCore,
    sink: &'a mut S,
    wait_for_more: bool,
}

trait SpanSink {
    fn push_span(&mut self, span: Span, custom_delimiter: bool);
}

impl SpanSink for Vec<Span> {
    fn push_span(&mut self, span: Span, _custom_delimiter: bool) {
        self.push(span);
    }
}

enum Step {
    Advance(usize),
    Pause,
}

impl<'a> Scanner<'a, Vec<Span>> {
    fn new_batch(sql: &'a str, core: &'a mut ScannerCore, spans: &'a mut Vec<Span>) -> Self {
        Self {
            sql,
            bytes: sql.as_bytes(),
            core,
            sink: spans,
            wait_for_more: false,
        }
    }

    fn run(mut self) {
        let _ = self.scan_from(0);
        if self.core.depth > 0 {
            self.core.error(LexError::UnbalancedParentheses);
        }
    }
}

pub(crate) trait StreamingSink {
    fn on_span(&mut self, sql: &str, span: Span, custom_delimiter: bool);
}

struct StreamingSinkAdapter<'a, S> {
    sql: &'a str,
    inner: &'a mut S,
}

impl<S: StreamingSink> SpanSink for StreamingSinkAdapter<'_, S> {
    fn push_span(&mut self, span: Span, custom_delimiter: bool) {
        self.inner.on_span(self.sql, span, custom_delimiter);
    }
}

pub(crate) fn scan_chunk<S: StreamingSink>(
    core: &mut ScannerCore,
    sql: &str,
    cursor: &mut usize,
    is_eof: bool,
    sink: &mut S,
) {
    let mut bridge = StreamingSinkAdapter { sql, inner: sink };
    let mut scanner = Scanner {
        sql,
        bytes: sql.as_bytes(),
        core,
        sink: &mut bridge,
        wait_for_more: !is_eof,
    };
    *cursor = scanner.scan_from(*cursor);
}

impl<'a, S: SpanSink> Scanner<'a, S> {
    fn scan_from(&mut self, start_at: usize) -> usize {
        let mut i = start_at;
        while i < self.bytes.len() {
            let line_cmd = self.core.lex.slash_blocks
                || self.core.lex.go_batches
                || (self.core.lex.delimiter_command && !self.core.has_code);
            if self.wait_for_more
                && line_cmd
                && self.at_line_start(i)
                && !self.sql[i..].contains('\n')
            {
                return i;
            }
            if self.core.lex.slash_blocks && self.at_line_start(i) {
                let end = self.sql[i..].find('\n').map_or(self.sql.len(), |n| i + n);
                if self.sql[i..end].trim() == "/" {
                    self.push_delim_aware(i..end, SpanKind::StatementEnd, false);
                    self.core.boundary(end);
                    i = end;
                    continue;
                }
            }
            if self.core.lex.alternative_quotes
                && !self.after_identifier(i)
                && let Some(quote) = alternative_quote(self.bytes, i)
            {
                match self.alternative_quoted(i, quote) {
                    Step::Advance(next) => {
                        i = next;
                        continue;
                    }
                    Step::Pause => return i,
                }
            }
            if self.core.lex.delimiter_command
                && !self.core.has_code
                && self.at_line_start(i)
                && let Some((end, next)) = delimiter_line(self.sql, i)
            {
                let was_custom = self.core.delimiter.is_some();
                self.push_delim_aware(i..end, SpanKind::DelimiterLine, was_custom);
                if let Some(next) = next {
                    self.core.delimiter = (next != ";").then_some(next);
                }
                // The line configures the scanner; a statement after it starts on the next one.
                self.core.statement_start = end;
                i = end;
                continue;
            }
            if self.core.lex.go_batches
                && self.at_line_start(i)
                && let Some(end) = go_line(self.sql, i)
            {
                self.push_delim_aware(i..end, SpanKind::StatementEnd, false);
                self.core.boundary(end);
                i = end;
                continue;
            }
            if let Some(delimiter) = self.core.delimiter.as_deref() {
                if self.wait_for_more
                    && !delimiter.is_empty()
                    && self.bytes.len() - i < delimiter.len()
                    && delimiter.as_bytes().starts_with(&self.bytes[i..])
                {
                    return i;
                }
                if self.sql[i..].starts_with(delimiter) {
                    let end = i + delimiter.len();
                    self.push_delim_aware(i..end, SpanKind::StatementEnd, true);
                    self.core.boundary(end);
                    i = end;
                    continue;
                }
            }
            let step = match self.bytes[i] {
                b'\'' => {
                    let escapes = self.core.lex.backslash_strings
                        || (self.core.lex.escape_string_prefix && self.e_prefix(i));
                    self.quoted(i, b'\'', escapes, SpanKind::String)
                }
                b'"' => {
                    let (kind, escapes) = if self.core.lex.double_quote_strings {
                        (SpanKind::String, true)
                    } else {
                        (SpanKind::QuotedIdent, false)
                    };
                    self.quoted(i, b'"', escapes, kind)
                }
                b'`' if self.core.lex.backtick_idents => {
                    self.quoted(i, b'`', false, SpanKind::QuotedIdent)
                }
                b'[' => self.bracket(i),
                b'-' if self.wait_for_more && i + 1 == self.bytes.len() => Step::Pause,
                b'-' if self.bytes.get(i + 1) == Some(&b'-') => self.line_comment(i),
                b'#' if self.core.lex.hash_comments => self.line_comment(i),
                b'/' if self.wait_for_more && i + 1 == self.bytes.len() => Step::Pause,
                b'/' if self.bytes.get(i + 1) == Some(&b'*') => self.block_comment(i),
                b'$' if self.core.lex.dollar_quotes && !self.after_identifier(i) => {
                    self.dollar_quoted(i)
                }
                b'(' => {
                    self.push(i..i + 1, SpanKind::OpenParen);
                    self.core.depth = self.core.depth.saturating_add(1);
                    Step::Advance(i + 1)
                }
                b')' => {
                    if self.core.depth == 0 {
                        self.core.error(LexError::UnbalancedParentheses);
                    }
                    self.push(i..i + 1, SpanKind::CloseParen);
                    self.core.depth = self.core.depth.saturating_sub(1);
                    Step::Advance(i + 1)
                }
                b';' if self.core.delimiter.is_none()
                    && self.core.block == 0
                    && !self.core.procedural =>
                {
                    self.push_delim_aware(i..i + 1, SpanKind::StatementEnd, false);
                    let next = i + 1;
                    self.core.boundary(next);
                    Step::Advance(next)
                }
                b if b.is_ascii_alphabetic() || b == b'_' => self.word(i),
                b if b.is_ascii_whitespace() => Step::Advance(i + 1),
                _ => self.other(i),
            };
            match step {
                Step::Advance(next) => i = next,
                Step::Pause => return i,
            }
        }
        i
    }

    fn at_line_start(&self, i: usize) -> bool {
        for &b in self.bytes[..i].iter().rev() {
            if b == b'\n' {
                return true;
            }
            if !b.is_ascii_whitespace() {
                return false;
            }
        }
        !self.core.line_non_ws_before_buf
    }

    fn byte_before(&self, i: usize, back: usize) -> Option<u8> {
        if i >= back {
            Some(self.bytes[i - back])
        } else if i == 0 && back == 1 {
            self.core.last_byte_before_buf
        } else {
            None
        }
    }

    fn after_identifier(&self, start: usize) -> bool {
        self.byte_before(start, 1)
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
    }

    fn e_prefix(&self, quote: usize) -> bool {
        self.byte_before(quote, 1)
            .is_some_and(|b| b.eq_ignore_ascii_case(&b'e'))
            && self
                .byte_before(quote, 2)
                .is_none_or(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
    }

    fn push(&mut self, range: Range<usize>, kind: SpanKind) {
        let delim = self.core.delimiter.is_some();
        self.push_delim_aware(range, kind, delim);
    }

    fn push_delim_aware(&mut self, range: Range<usize>, kind: SpanKind, custom_delimiter: bool) {
        if kind.is_code() {
            self.core.has_code = true;
        }
        self.sink.push_span(
            Span {
                range,
                kind,
                depth: self.core.depth,
            },
            custom_delimiter,
        );
    }

    fn alternative_quoted(&mut self, start: usize, quote: usize) -> Step {
        let open = self.sql[quote + 1..].chars().next();
        let Some(open) = open else {
            if self.wait_for_more {
                return Step::Pause;
            }
            self.push(start..self.sql.len(), SpanKind::String);
            self.core.error(LexError::UnclosedQuote);
            return Step::Advance(self.sql.len());
        };
        let close = match open {
            '[' => ']',
            '{' => '}',
            '(' => ')',
            '<' => '>',
            c => c,
        };
        let tail = format!("{close}'");
        let body = quote + 1 + open.len_utf8();
        let end = if let Some(n) = self.sql[body..].find(&tail) {
            body + n + tail.len()
        } else {
            if self.wait_for_more {
                return Step::Pause;
            }
            self.core.error(LexError::UnclosedQuote);
            self.sql.len()
        };
        self.push(start..end, SpanKind::String);
        Step::Advance(end)
    }

    /// A quoted span whose opening quote is at `start`; returns the index after its end.
    fn quoted(&mut self, start: usize, quote: u8, escapes: bool, kind: SpanKind) -> Step {
        let mut i = start + 1;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\\' if escapes && quote != b'`' => i += 2,
                b if b == quote => {
                    if self.bytes.get(i + 1) == Some(&quote) {
                        i += 2;
                    } else if self.wait_for_more && i + 1 == self.bytes.len() {
                        return Step::Pause;
                    } else {
                        i += 1;
                        self.push(start..i, kind);
                        return Step::Advance(i);
                    }
                }
                _ => i += 1,
            }
        }
        if self.wait_for_more {
            return Step::Pause;
        }
        self.push(start..self.bytes.len(), kind);
        self.core.error(LexError::UnclosedQuote);
        Step::Advance(self.bytes.len())
    }

    /// `[` starts a `[$name]` parameter, a SQLite bracket identifier, or plain punctuation.
    fn bracket(&mut self, start: usize) -> Step {
        if self.wait_for_more && start + 1 == self.bytes.len() {
            return Step::Pause;
        }
        if self.bytes.get(start + 1) == Some(&b'$') {
            if let Some(end) = param_end(self.sql, start) {
                self.push(start..end, SpanKind::Param);
                return Step::Advance(end);
            }
            if self.wait_for_more && !self.sql[start + 2..].contains(['\n', '[']) {
                return Step::Pause;
            }
        }
        if !self.core.lex.bracket_idents {
            return self.other(start);
        }
        let mut i = start + 1;
        while i < self.bytes.len() {
            if self.bytes[i] == b']' {
                if self.bytes.get(i + 1) == Some(&b']') {
                    i += 2;
                    continue;
                }
                if self.wait_for_more && i + 1 == self.bytes.len() {
                    return Step::Pause;
                }
                i += 1;
                self.push(start..i, SpanKind::QuotedIdent);
                return Step::Advance(i);
            }
            i += 1;
        }
        if self.wait_for_more {
            return Step::Pause;
        }
        self.push(start..self.bytes.len(), SpanKind::QuotedIdent);
        self.core.error(LexError::UnclosedQuote);
        Step::Advance(self.bytes.len())
    }

    fn line_comment(&mut self, start: usize) -> Step {
        match self.sql[start..].find('\n') {
            Some(n) => {
                let end = start + n;
                self.push(start..end, SpanKind::LineComment);
                Step::Advance(end)
            }
            None if self.wait_for_more => Step::Pause,
            None => {
                let end = self.bytes.len();
                self.push(start..end, SpanKind::LineComment);
                Step::Advance(end)
            }
        }
    }

    fn block_comment(&mut self, start: usize) -> Step {
        let nested = self.core.lex.nested_block_comments;
        let mut i = start + 2;
        let mut depth = 1usize;
        while i < self.bytes.len() {
            if self.bytes[i] == b'*' && self.bytes.get(i + 1) == Some(&b'/') {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    self.push(start..i, SpanKind::BlockComment);
                    return Step::Advance(i);
                }
                continue;
            }
            if nested && self.bytes[i] == b'/' && self.bytes.get(i + 1) == Some(&b'*') {
                depth += 1;
                i += 2;
                continue;
            }
            i += 1;
        }
        if self.wait_for_more {
            return Step::Pause;
        }
        self.push(start..self.bytes.len(), SpanKind::BlockComment);
        self.core.error(LexError::UnclosedComment);
        Step::Advance(self.bytes.len())
    }

    fn dollar_quoted(&mut self, start: usize) -> Step {
        if self.wait_for_more {
            let rest = &self.sql[start + 1..];
            if rest.find('$').is_none() {
                if rest.is_empty()
                    || (!rest.starts_with(|c: char| c.is_ascii_digit())
                        && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                {
                    return Step::Pause;
                }
                return self.other(start);
            }
        }
        match dollar_end_checked(self.sql, start) {
            DollarScan::Closed(end) => {
                self.push(start..end, SpanKind::DollarQuoted);
                Step::Advance(end)
            }
            DollarScan::Unclosed => {
                if self.wait_for_more {
                    Step::Pause
                } else {
                    self.push(start..self.sql.len(), SpanKind::DollarQuoted);
                    Step::Advance(self.sql.len())
                }
            }
            // `$1` opens nothing: it is punctuation, not an unterminated quote.
            DollarScan::NotTag => self.other(start),
        }
    }

    fn word(&mut self, start: usize) -> Step {
        let mut i = start + 1;
        while i < self.bytes.len()
            && (self.bytes[i].is_ascii_alphanumeric() || self.bytes[i] == b'_')
        {
            i += 1;
        }
        if self.wait_for_more && i == self.bytes.len() {
            return Step::Pause;
        }
        let word = &self.sql[start..i];
        let next_after_end = if self.core.delimiter.is_none() && word.eq_ignore_ascii_case("END") {
            match next_word_complete(&self.sql[i..], self.core.lex, self.wait_for_more) {
                Ok(next) => Some(next),
                Err(()) => return Step::Pause,
            }
        } else {
            None
        };
        if self.core.lex.slash_blocks && self.core.prefix.len() < 6 {
            self.core.prefix.push(word.to_ascii_uppercase());
            let words: Vec<_> = self.core.prefix.iter().map(String::as_str).collect();
            self.core.procedural |= matches!(words.as_slice(), ["BEGIN"] | ["DECLARE"])
                || (matches!(words.first(), Some(&"CREATE"))
                    && matches!(
                        words.last(),
                        Some(&"FUNCTION" | &"PROCEDURE" | &"TRIGGER" | &"PACKAGE" | &"TYPE")
                    )
                    && words[1..words.len() - 1].iter().all(|w| {
                        matches!(*w, "OR" | "REPLACE" | "EDITIONABLE" | "NONEDITIONABLE")
                    }));
        }
        if self.core.delimiter.is_none() {
            if word.eq_ignore_ascii_case("BEGIN")
                && is_routine(&self.sql[self.core.statement_start..start])
            {
                self.core.block += 1;
            } else if word.eq_ignore_ascii_case("CASE") && self.core.block > 0 {
                // `END CASE` names the terminator of a CASE statement; only a real opener counts.
                if !std::mem::take(&mut self.core.end_case) {
                    self.core.case += 1;
                }
            } else if let Some(next) = next_after_end {
                match next {
                    // `END IF`, `END LOOP`, … close the inner construct, not the routine.
                    Some(next)
                        if ["IF", "LOOP", "WHILE", "REPEAT"]
                            .iter()
                            .any(|k| next.eq_ignore_ascii_case(k)) => {}
                    // `END CASE` closes a CASE statement; the CASE that follows is its name.
                    Some(next) if next.eq_ignore_ascii_case("CASE") => {
                        self.core.case = self.core.case.saturating_sub(1);
                        self.core.end_case = true;
                    }
                    // A bare END closes a CASE expression when one is open, else the routine.
                    _ if self.core.case > 0 => self.core.case -= 1,
                    _ if self.core.block > 0 => self.core.block -= 1,
                    _ => {}
                }
            }
        }
        self.push(start..i, SpanKind::Word);
        Step::Advance(i)
    }

    /// Numbers, operators and punctuation: everything up to the next byte worth its own span.
    fn other(&mut self, start: usize) -> Step {
        let mut i = start;
        while i < self.bytes.len() {
            let b = self.bytes[i];
            let special = b.is_ascii_whitespace()
                || b.is_ascii_alphabetic()
                || b == b'_'
                || matches!(b, b'\'' | b'"' | b'`' | b'[' | b'(' | b')' | b';')
                || (b == b'-' && self.bytes.get(i + 1) == Some(&b'-'))
                || (b == b'/' && self.bytes.get(i + 1) == Some(&b'*'))
                || (b == b'#' && self.core.lex.hash_comments)
                || (b == b'$' && self.core.lex.dollar_quotes);
            if special {
                break;
            }
            if self.wait_for_more && (b == b'-' || b == b'/') && i + 1 == self.bytes.len() {
                break;
            }
            if self.core.lex.go_batches
                && self.at_line_start(i)
                && let Some(end) = go_line(self.sql, i)
            {
                self.push_delim_aware(i..end, SpanKind::StatementEnd, false);
                self.core.boundary(end);
                i = end;
                continue;
            }
            if let Some(delimiter) = self.core.delimiter.as_deref()
                && self.sql.is_char_boundary(i)
            {
                if self.sql[i..].starts_with(delimiter) {
                    break;
                }
                if self.wait_for_more
                    && self.bytes.len() - i < delimiter.len()
                    && delimiter.as_bytes().starts_with(&self.bytes[i..])
                {
                    break;
                }
            }
            i += self.sql[i..].chars().next().map_or(1, char::len_utf8);
        }
        if i == start {
            let b = self.bytes[i];
            if self.wait_for_more && ((b == b'-' || b == b'/') && i + 1 == self.bytes.len()) {
                return Step::Pause;
            }
            if self.wait_for_more
                && let Some(delimiter) = self.core.delimiter.as_deref()
                && !delimiter.is_empty()
                && self.bytes.len() - i < delimiter.len()
                && delimiter.as_bytes().starts_with(&self.bytes[i..])
            {
                return Step::Pause;
            }
            // A byte that is only special to the caller above (a stale `;` under a custom
            // delimiter, a PostgreSQL `$` that opens nothing) still needs a span of its own.
            i += 1;
        }
        self.push(start..i, SpanKind::Other);
        Step::Advance(i)
    }
}

fn after_identifier_bytes(sql: &str, start: usize) -> bool {
    start > 0
        && matches!(
            sql.as_bytes()[start - 1],
            b if b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
        )
}

/// `sql[start]` begins a valid PostgreSQL dollar quote rather than a `$tag$` inside an
/// identifier such as `foo$tag$`.
pub fn is_dollar_quote_start(sql: &str, start: usize) -> bool {
    sql.as_bytes().get(start) == Some(&b'$') && !after_identifier_bytes(sql, start)
}

fn alternative_quote(bytes: &[u8], start: usize) -> Option<usize> {
    let q = if bytes.get(start)?.eq_ignore_ascii_case(&b'n') {
        start + 1
    } else {
        start
    };
    (bytes.get(q)?.eq_ignore_ascii_case(&b'q') && bytes.get(q + 1) == Some(&b'\'')).then_some(q + 1)
}

/// The end of a dollar-quoted string starting at `start`, or `None` when `start` is not a valid
/// opening tag (for example `$1`).
pub fn skip_dollar_quoted(sql: &str, start: usize) -> Option<usize> {
    match dollar_end_checked(sql, start) {
        DollarScan::Closed(end) => Some(end),
        DollarScan::Unclosed => Some(sql.len()),
        DollarScan::NotTag => None,
    }
}

enum DollarScan {
    Closed(usize),
    Unclosed,
    NotTag,
}

fn dollar_end_checked(sql: &str, start: usize) -> DollarScan {
    let rest = &sql[start + 1..];
    let Some(tag_len) = rest.find('$') else {
        return DollarScan::NotTag;
    };
    let tag = &rest[..tag_len];
    if !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || tag.starts_with(|c: char| c.is_ascii_digit())
    {
        return DollarScan::NotTag;
    }
    let delim = &sql[start..start + tag_len + 2];
    let body = start + tag_len + 2;
    match sql[body..].find(delim) {
        Some(n) => DollarScan::Closed(body + n + delim.len()),
        None => DollarScan::Unclosed,
    }
}

/// The end of the `[$name]` marker at `start`, when it is one.
fn param_end(sql: &str, start: usize) -> Option<usize> {
    let body = &sql[start + 2..];
    let len = body.find(']')?;
    if len == 0 || body[..len].contains(['\n', '[']) {
        return None;
    }
    Some(start + 2 + len + 1)
}

fn is_routine(prefix: &str) -> bool {
    let p = prefix.trim_start().to_ascii_uppercase();
    p.starts_with("CREATE")
        && ["TRIGGER", "FUNCTION", "PROCEDURE", "EVENT"]
            .iter()
            .any(|k| p.contains(k))
}

/// The first word after `rest`, skipping whitespace and comments. Returns `Err(())` in
/// streaming mode when buffer tail is reached before determining whether a word follows.
fn next_word_complete(rest: &str, lex: Lex, wait_for_more: bool) -> Result<Option<&str>, ()> {
    let mut s = rest;
    loop {
        s = s.trim_start();
        if let Some(after) = s.strip_prefix("--") {
            let Some(n) = after.find('\n') else {
                return if wait_for_more { Err(()) } else { Ok(None) };
            };
            s = &after[n + 1..];
        } else if lex.hash_comments
            && let Some(after) = s.strip_prefix('#')
        {
            let Some(n) = after.find('\n') else {
                return if wait_for_more { Err(()) } else { Ok(None) };
            };
            s = &after[n + 1..];
        } else if let Some(after) = s.strip_prefix("/*") {
            let Some(n) = after.find("*/") else {
                return if wait_for_more { Err(()) } else { Ok(None) };
            };
            s = &after[n + 2..];
        } else {
            break;
        }
    }
    if s.is_empty() && wait_for_more {
        return Err(());
    }
    if wait_for_more && (s == "-" || s == "/") {
        return Err(());
    }
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    if end > 0 && end == s.len() && wait_for_more {
        return Err(());
    }
    Ok((end > 0).then(|| &s[..end]))
}

/// A `DELIMITER <symbol>` line at `i`: where the line ends, and the new terminator (`None` when
/// the line names none).
fn delimiter_line(sql: &str, i: usize) -> Option<(usize, Option<String>)> {
    const KEYWORD: &str = "DELIMITER";
    let rest = &sql[i..];
    if !starts_with_ignore_ascii_case(rest, KEYWORD) {
        return None;
    }
    let after = &rest[KEYWORD.len()..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    let end = rest.find('\n').map_or(sql.len(), |n| i + n);
    let next = sql[i + KEYWORD.len()..end]
        .split_whitespace()
        .next()
        .map(String::from);
    Some((end, next))
}

/// A standalone `GO` batch separator line at `i` (case-insensitive, optional whitespace or `--`
/// comment on the remainder of the line): returns the byte offset of the line end.
fn go_line(sql: &str, i: usize) -> Option<usize> {
    const KEYWORD: &str = "GO";
    let rest = &sql[i..];
    if !starts_with_ignore_ascii_case(rest, KEYWORD) {
        return None;
    }
    let end = rest.find('\n').map_or(sql.len(), |n| i + n);
    let after = sql[i + KEYWORD.len()..end].trim();
    if after.is_empty() || after.starts_with("--") {
        Some(end)
    } else {
        None
    }
}

/// `s` starts with `prefix`, ignoring ASCII case (byte-wise, so a multi-byte character at the cut
/// point cannot panic).
fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.as_bytes()
        .get(..prefix.len())
        .is_some_and(|b| b.eq_ignore_ascii_case(prefix.as_bytes()))
}

#[cfg(test)]
mod tests;
