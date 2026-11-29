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
    Scanner::new(sql, lex).run().0
}

/// Like [`spans`], but reports unterminated strings, comments and unbalanced parentheses.
pub fn check(sql: &str, lex: Lex) -> Result<(), LexError> {
    match Scanner::new(sql, lex).run().1 {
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

struct Scanner<'a> {
    sql: &'a str,
    bytes: &'a [u8],
    lex: Lex,
    spans: Vec<Span>,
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
    statement_start: usize,
    /// MySQL's current terminator; `None` is `;`
    delimiter: Option<String>,
    /// Whether the current statement has content yet (`DELIMITER` lines only appear before it)
    has_code: bool,
    /// Prefix words distinguish a procedural unit from an ordinary SQL statement.
    prefix: Vec<String>,
    procedural: bool,
    error: Option<LexError>,
}

impl<'a> Scanner<'a> {
    fn new(sql: &'a str, lex: Lex) -> Self {
        Self {
            sql,
            bytes: sql.as_bytes(),
            lex,
            spans: Vec::new(),
            depth: 0,
            block: 0,
            case: 0,
            end_case: false,
            statement_start: 0,
            delimiter: None,
            has_code: false,
            prefix: Vec::new(),
            procedural: false,
            error: None,
        }
    }

    fn run(mut self) -> (Vec<Span>, Option<LexError>) {
        let mut i = 0;
        while i < self.bytes.len() {
            if self.lex.slash_blocks && at_line_start(self.bytes, i) {
                let end = self.sql[i..].find('\n').map_or(self.sql.len(), |n| i + n);
                if self.sql[i..end].trim() == "/" {
                    self.push(i..end, SpanKind::StatementEnd);
                    self.boundary(end);
                    i = end;
                    continue;
                }
            }
            if self.lex.alternative_quotes
                && !after_identifier(self.sql, i)
                && let Some(quote) = alternative_quote(self.bytes, i)
            {
                i = self.alternative_quoted(i, quote);
                continue;
            }
            if self.lex.delimiter_command
                && !self.has_code
                && at_line_start(self.bytes, i)
                && let Some((end, next)) = delimiter_line(self.sql, i)
            {
                self.spans.push(Span {
                    range: i..end,
                    kind: SpanKind::DelimiterLine,
                    depth: self.depth,
                });
                if let Some(next) = next {
                    self.delimiter = (next != ";").then_some(next);
                }
                // The line configures the scanner; a statement after it starts on the next one.
                self.statement_start = end;
                i = end;
                continue;
            }
            if self.lex.go_batches
                && at_line_start(self.bytes, i)
                && let Some(end) = go_line(self.sql, i)
            {
                self.push(i..end, SpanKind::StatementEnd);
                self.boundary(end);
                i = end;
                continue;
            }
            if let Some(delimiter) = self.delimiter.as_deref()
                && self.sql[i..].starts_with(delimiter)
            {
                let end = i + delimiter.len();
                self.push(i..end, SpanKind::StatementEnd);
                self.boundary(end);
                i = end;
                continue;
            }
            match self.bytes[i] {
                b'\'' => {
                    let escapes = self.lex.backslash_strings
                        || (self.lex.escape_string_prefix && e_prefix(self.bytes, i));
                    i = self.quoted(i, b'\'', escapes, SpanKind::String);
                }
                b'"' => {
                    let (kind, escapes) = if self.lex.double_quote_strings {
                        (SpanKind::String, true)
                    } else {
                        (SpanKind::QuotedIdent, false)
                    };
                    i = self.quoted(i, b'"', escapes, kind);
                }
                b'`' if self.lex.backtick_idents => {
                    i = self.quoted(i, b'`', false, SpanKind::QuotedIdent);
                }
                b'[' => i = self.bracket(i),
                b'-' if self.bytes.get(i + 1) == Some(&b'-') => i = self.line_comment(i),
                b'#' if self.lex.hash_comments => i = self.line_comment(i),
                b'/' if self.bytes.get(i + 1) == Some(&b'*') => i = self.block_comment(i),
                b'$' if self.lex.dollar_quotes && is_dollar_quote_start(self.sql, i) => {
                    i = self.dollar_quoted(i);
                }
                b'(' => {
                    self.push(i..i + 1, SpanKind::OpenParen);
                    self.depth = self.depth.saturating_add(1);
                    i += 1;
                }
                b')' => {
                    if self.depth == 0 {
                        self.error(LexError::UnbalancedParentheses);
                    }
                    self.push(i..i + 1, SpanKind::CloseParen);
                    self.depth = self.depth.saturating_sub(1);
                    i += 1;
                }
                b';' if self.delimiter.is_none() && self.block == 0 && !self.procedural => {
                    self.push(i..i + 1, SpanKind::StatementEnd);
                    i += 1;
                    self.boundary(i);
                }
                b if b.is_ascii_alphabetic() || b == b'_' => i = self.word(i),
                b if b.is_ascii_whitespace() => i += 1,
                _ => i = self.other(i),
            }
        }
        if self.depth > 0 {
            self.error(LexError::UnbalancedParentheses);
        }
        (self.spans, self.error)
    }

    fn push(&mut self, range: Range<usize>, kind: SpanKind) {
        if kind.is_code() {
            self.has_code = true;
        }
        self.spans.push(Span {
            range,
            kind,
            depth: self.depth,
        });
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

    fn alternative_quoted(&mut self, start: usize, quote: usize) -> usize {
        let open = self.sql[quote + 1..].chars().next();
        let Some(open) = open else {
            self.push(start..self.sql.len(), SpanKind::String);
            self.error(LexError::UnclosedQuote);
            return self.sql.len();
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
            self.error(LexError::UnclosedQuote);
            self.sql.len()
        };
        self.push(start..end, SpanKind::String);
        end
    }

    fn error(&mut self, error: LexError) {
        if self.error.is_none() {
            self.error = Some(error);
        }
    }

    /// A quoted span whose opening quote is at `start`; returns the index after its end.
    fn quoted(&mut self, start: usize, quote: u8, escapes: bool, kind: SpanKind) -> usize {
        let mut i = start + 1;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\\' if escapes && quote != b'`' => i += 2,
                b if b == quote => {
                    if self.bytes.get(i + 1) == Some(&quote) {
                        i += 2;
                    } else {
                        i += 1;
                        self.push(start..i, kind);
                        return i;
                    }
                }
                _ => i += 1,
            }
        }
        self.push(start..self.bytes.len(), kind);
        self.error(LexError::UnclosedQuote);
        self.bytes.len()
    }

    /// `[` starts a `[$name]` parameter, a SQLite bracket identifier, or plain punctuation.
    fn bracket(&mut self, start: usize) -> usize {
        if self.bytes.get(start + 1) == Some(&b'$')
            && let Some(end) = param_end(self.sql, start)
        {
            self.push(start..end, SpanKind::Param);
            return end;
        }
        if !self.lex.bracket_idents {
            return self.other(start);
        }
        let mut i = start + 1;
        while i < self.bytes.len() {
            if self.bytes[i] == b']' {
                if self.bytes.get(i + 1) == Some(&b']') {
                    i += 2;
                    continue;
                }
                i += 1;
                self.push(start..i, SpanKind::QuotedIdent);
                return i;
            }
            i += 1;
        }
        self.push(start..self.bytes.len(), SpanKind::QuotedIdent);
        self.error(LexError::UnclosedQuote);
        self.bytes.len()
    }

    fn line_comment(&mut self, start: usize) -> usize {
        let end = self.sql[start..]
            .find('\n')
            .map_or(self.bytes.len(), |n| start + n);
        self.push(start..end, SpanKind::LineComment);
        end
    }

    fn block_comment(&mut self, start: usize) -> usize {
        let nested = self.lex.nested_block_comments;
        let mut i = start + 2;
        let mut depth = 1usize;
        while i < self.bytes.len() {
            if self.bytes[i] == b'*' && self.bytes.get(i + 1) == Some(&b'/') {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    self.push(start..i, SpanKind::BlockComment);
                    return i;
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
        self.push(start..self.bytes.len(), SpanKind::BlockComment);
        self.error(LexError::UnclosedComment);
        self.bytes.len()
    }

    fn dollar_quoted(&mut self, start: usize) -> usize {
        match dollar_end(self.sql, start) {
            Some(end) => {
                self.push(start..end, SpanKind::DollarQuoted);
                end
            }
            // `$1` opens nothing: it is punctuation, not an unterminated quote.
            None => self.other(start),
        }
    }

    fn word(&mut self, start: usize) -> usize {
        let mut i = start + 1;
        while i < self.bytes.len()
            && (self.bytes[i].is_ascii_alphanumeric() || self.bytes[i] == b'_')
        {
            i += 1;
        }
        let word = &self.sql[start..i];
        if self.lex.slash_blocks && self.prefix.len() < 6 {
            self.prefix.push(word.to_ascii_uppercase());
            let words: Vec<_> = self.prefix.iter().map(String::as_str).collect();
            self.procedural |= matches!(words.as_slice(), ["BEGIN"] | ["DECLARE"])
                || (matches!(words.first(), Some(&"CREATE"))
                    && matches!(
                        words.last(),
                        Some(&"FUNCTION" | &"PROCEDURE" | &"TRIGGER" | &"PACKAGE" | &"TYPE")
                    )
                    && words[1..words.len() - 1].iter().all(|w| {
                        matches!(*w, "OR" | "REPLACE" | "EDITIONABLE" | "NONEDITIONABLE")
                    }));
        }
        if self.delimiter.is_none() {
            if word.eq_ignore_ascii_case("BEGIN")
                && is_routine(&self.sql[self.statement_start..start])
            {
                self.block += 1;
            } else if word.eq_ignore_ascii_case("CASE") && self.block > 0 {
                // `END CASE` names the terminator of a CASE statement; only a real opener counts.
                if !std::mem::take(&mut self.end_case) {
                    self.case += 1;
                }
            } else if word.eq_ignore_ascii_case("END") {
                match next_word(&self.sql[i..], self.lex) {
                    // `END IF`, `END LOOP`, … close the inner construct, not the routine.
                    Some(next)
                        if ["IF", "LOOP", "WHILE", "REPEAT"]
                            .iter()
                            .any(|k| next.eq_ignore_ascii_case(k)) => {}
                    // `END CASE` closes a CASE statement; the CASE that follows is its name.
                    Some(next) if next.eq_ignore_ascii_case("CASE") => {
                        self.case = self.case.saturating_sub(1);
                        self.end_case = true;
                    }
                    // A bare END closes a CASE expression when one is open, else the routine.
                    _ if self.case > 0 => self.case -= 1,
                    _ if self.block > 0 => self.block -= 1,
                    _ => {}
                }
            }
        }
        self.push(start..i, SpanKind::Word);
        i
    }

    /// Numbers, operators and punctuation: everything up to the next byte worth its own span.
    fn other(&mut self, start: usize) -> usize {
        let mut i = start;
        while i < self.bytes.len() {
            let b = self.bytes[i];
            let special = b.is_ascii_whitespace()
                || b.is_ascii_alphabetic()
                || b == b'_'
                || matches!(b, b'\'' | b'"' | b'`' | b'[' | b'(' | b')' | b';')
                || (b == b'-' && self.bytes.get(i + 1) == Some(&b'-'))
                || (b == b'/' && self.bytes.get(i + 1) == Some(&b'*'))
                || (b == b'#' && self.lex.hash_comments)
                || (b == b'$' && self.lex.dollar_quotes);
            if special {
                break;
            }
            if self.lex.go_batches
                && at_line_start(self.bytes, i)
                && let Some(end) = go_line(self.sql, i)
            {
                self.push(i..end, SpanKind::StatementEnd);
                self.boundary(end);
                i = end;
                continue;
            }
            if let Some(delimiter) = self.delimiter.as_deref()
                && self.sql.is_char_boundary(i)
                && self.sql[i..].starts_with(delimiter)
            {
                break;
            }
            i += self.sql[i..].chars().next().map_or(1, char::len_utf8);
        }
        // A byte that is only special to the caller above (a stale `;` under a custom
        // delimiter, a PostgreSQL `$` that opens nothing) still needs a span of its own.
        if i == start {
            i += 1;
        }
        self.push(start..i, SpanKind::Other);
        i
    }
}

/// `sql[start]` begins a valid PostgreSQL dollar quote rather than a `$tag$` inside an
/// identifier such as `foo$tag$`.
pub fn is_dollar_quote_start(sql: &str, start: usize) -> bool {
    sql.as_bytes().get(start) == Some(&b'$') && !after_identifier(sql, start)
}

fn after_identifier(sql: &str, start: usize) -> bool {
    start > 0
        && matches!(
            sql.as_bytes()[start - 1],
            b if b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
        )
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
    dollar_end(sql, start)
}

fn dollar_end(sql: &str, start: usize) -> Option<usize> {
    let rest = &sql[start + 1..];
    let tag_len = rest.find('$')?;
    let tag = &rest[..tag_len];
    if !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || tag.starts_with(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    let delim = &sql[start..start + tag_len + 2];
    let body = start + tag_len + 2;
    Some(
        sql[body..]
            .find(delim)
            .map_or(sql.len(), |n| body + n + delim.len()),
    )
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

/// `E'…'`: a PostgreSQL escape string, where a backslash escapes the next character.
fn e_prefix(bytes: &[u8], quote: usize) -> bool {
    quote > 0
        && bytes[quote - 1].eq_ignore_ascii_case(&b'e')
        && (quote < 2 || !(bytes[quote - 2].is_ascii_alphanumeric() || bytes[quote - 2] == b'_'))
}

fn is_routine(prefix: &str) -> bool {
    let p = prefix.trim_start().to_ascii_uppercase();
    p.starts_with("CREATE")
        && ["TRIGGER", "FUNCTION", "PROCEDURE", "EVENT"]
            .iter()
            .any(|k| p.contains(k))
}

/// The first word after `rest`, skipping whitespace and comments: the word that decides whether
/// an `END` closes an `IF`, names a `CASE` terminator or closes the routine itself.
fn next_word(rest: &str, lex: Lex) -> Option<&str> {
    let mut s = rest;
    loop {
        s = s.trim_start();
        if let Some(after) = s.strip_prefix("--") {
            s = after.find('\n').map_or("", |n| &after[n + 1..]);
        } else if lex.hash_comments
            && let Some(after) = s.strip_prefix('#')
        {
            s = after.find('\n').map_or("", |n| &after[n + 1..]);
        } else if let Some(after) = s.strip_prefix("/*") {
            s = after.find("*/").map_or("", |n| &after[n + 2..]);
        } else {
            break;
        }
    }
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    (end > 0).then(|| &s[..end])
}

fn at_line_start(bytes: &[u8], i: usize) -> bool {
    bytes[..i]
        .iter()
        .rev()
        .take_while(|b| **b != b'\n')
        .all(|b| b.is_ascii_whitespace())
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
