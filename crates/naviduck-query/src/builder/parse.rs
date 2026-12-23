//! Subset SELECT parser built on `naviduck_sql::span` (71-query-builder.md §2). It accepts the
//! grammar `model::SelectQuery` emits plus equivalent hand-written formatting; anything outside
//! the subset fails conservatively so the caller can offer "cancel / replace with empty query".

use naviduck_sql::span::{self, SpanKind};
use naviduck_sql::{Dialect, Lex};

use super::model::{
    Aggregate, CUSTOM_KEYWORD_OPS, Condition, ConditionValue, Connector, ExprRef, FromItem, Join,
    JoinCondition, JoinKind, Layer, Limit, Operator, SelectItem, SelectQuery, SortDir, TableRef,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    Lexical,
    NotSelect,
    MultiStatement,
    UnsupportedSyntax,
    UnexpectedToken,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = match self {
            Self::Lexical => "unclosed quote, comment or parenthesis",
            Self::NotSelect => "not a single SELECT query",
            Self::MultiStatement => "multiple statements are not supported",
            Self::UnsupportedSyntax => "SELECT clause is outside the query builder subset",
            Self::UnexpectedToken => "unexpected token in SELECT",
        };
        f.write_str(msg)
    }
}

impl std::error::Error for ParseError {}

const CLAUSE_STOP: &[&str] = &[
    "FROM",
    "WHERE",
    "GROUP",
    "HAVING",
    "ORDER",
    "LIMIT",
    "OFFSET",
    "FETCH",
    "FOR",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "FULL",
    "CROSS",
];

const NO_ALIAS_WORDS: &[&str] = &[
    "FROM",
    "WHERE",
    "GROUP",
    "HAVING",
    "ORDER",
    "LIMIT",
    "OFFSET",
    "FETCH",
    "FOR",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "FULL",
    "CROSS",
    "ON",
    "USING",
    "AS",
    "ASC",
    "DESC",
    "AND",
    "OR",
    "NOT",
    "NULL",
    "END",
    "WHEN",
    "ELSE",
    "THEN",
    "BY",
    "DISTINCT",
    "ALL",
    "IS",
    "LIKE",
    "IN",
    "BETWEEN",
    "NULLS",
    "OVER",
    "NATURAL",
    "OUTER",
];

#[derive(Clone, Debug)]
struct Tok {
    text: String,
    kind: SpanKind,
    start: usize,
    end: usize,
    depth: u32,
}

impl Tok {
    fn is_kw(&self, kw: &str) -> bool {
        self.kind == SpanKind::Word && self.text.eq_ignore_ascii_case(kw)
    }

    fn is_other(&self, text: &str) -> bool {
        self.kind == SpanKind::Other && self.text == text
    }

    fn is_ident(&self) -> bool {
        matches!(self.kind, SpanKind::Word | SpanKind::QuotedIdent)
    }
}

fn unquote(raw: &str) -> String {
    for (open, close) in [('"', '"'), ('`', '`'), ('[', ']')] {
        if raw.starts_with(open) && raw.ends_with(close) && raw.len() >= 2 {
            let inner = &raw[1..raw.len() - 1];
            let pair = format!("{close}{close}");
            return inner.replace(&pair, &close.to_string());
        }
    }
    raw.to_string()
}

fn tokenize(sql: &str, lex: Lex) -> Result<Vec<Tok>, ParseError> {
    span::check(sql, lex).map_err(|_| ParseError::Lexical)?;
    let mut spans: Vec<_> = span::spans(sql, lex)
        .into_iter()
        .filter(|s| !s.kind.is_comment() && s.kind != SpanKind::DelimiterLine)
        .collect();
    if spans
        .last()
        .is_some_and(|s| s.kind == SpanKind::StatementEnd)
    {
        spans.pop();
    }
    if spans.iter().any(|s| s.kind == SpanKind::StatementEnd) {
        return Err(ParseError::MultiStatement);
    }
    let mut toks: Vec<Tok> = Vec::new();
    for s in spans {
        if s.kind == SpanKind::Other {
            for (off, ch) in sql[s.range.clone()].char_indices() {
                let start = s.range.start + off;
                let end = start + ch.len_utf8();
                if ch.is_ascii_digit()
                    && let Some(last) = toks.last_mut()
                    && last.kind == SpanKind::Other
                    && last.depth == s.depth
                    && last.end == start
                    && last.text.bytes().all(|b| b.is_ascii_digit())
                {
                    last.text.push(ch);
                    last.end = end;
                    continue;
                }
                toks.push(Tok {
                    text: ch.to_string(),
                    kind: SpanKind::Other,
                    start,
                    end,
                    depth: s.depth,
                });
            }
        } else {
            toks.push(Tok {
                text: s.text(sql).to_string(),
                kind: s.kind,
                start: s.range.start,
                end: s.range.end,
                depth: s.depth,
            });
        }
    }
    Ok(toks)
}

struct Parser<'a> {
    sql: &'a str,
    toks: Vec<Tok>,
    pos: usize,
    d: &'a dyn Dialect,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn kw_at(&self, idx: usize, kw: &str) -> bool {
        self.toks.get(idx).is_some_and(|t| t.is_kw(kw))
    }

    fn consume_kw(&mut self, kw: &str) -> bool {
        if self.peek().is_some_and(|t| t.is_kw(kw)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_kw(&mut self, kw: &str) -> Result<(), ParseError> {
        if self.consume_kw(kw) {
            Ok(())
        } else {
            Err(ParseError::UnexpectedToken)
        }
    }

    fn consume_comma(&mut self, base_depth: u32) -> bool {
        if self
            .peek()
            .is_some_and(|t| t.is_other(",") && t.depth == base_depth)
        {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn raw(&self, start: usize, end: usize) -> String {
        if start >= end || start >= self.toks.len() {
            return String::new();
        }
        let a = self.toks[start].start;
        let b = self.toks[end - 1].end;
        self.sql[a..b].trim().to_string()
    }

    fn ident_at(&self, idx: usize) -> Option<String> {
        let t = self.toks.get(idx)?;
        if t.is_ident() {
            Some(unquote(&t.text))
        } else {
            None
        }
    }

    fn alias_ident_at(&self, idx: usize) -> Option<String> {
        let t = self.toks.get(idx)?;
        if !t.is_ident() {
            return None;
        }
        if t.kind == SpanKind::Word {
            let upper = t.text.to_ascii_uppercase();
            if NO_ALIAS_WORDS.contains(&upper.as_str()) {
                return None;
            }
        }
        self.ident_at(idx)
    }

    fn is_layer_end(&self, base_depth: u32) -> bool {
        match self.peek() {
            None => true,
            Some(t) if t.kind == SpanKind::CloseParen && t.depth == base_depth => true,
            Some(t)
                if t.depth == base_depth
                    && CLAUSE_STOP.contains(&t.text.to_ascii_uppercase().as_str()) =>
            {
                t.kind == SpanKind::Word
            }
            _ => false,
        }
    }

    fn layer_sql(&mut self, subquery: bool) -> Result<Layer, ParseError> {
        self.expect_kw("SELECT")?;
        let base_depth = self.peek().map(|t| t.depth).unwrap_or(0);
        let distinct = if self.consume_kw("DISTINCT") {
            if self.peek_kw("ON") {
                return Err(ParseError::UnsupportedSyntax);
            }
            true
        } else {
            self.consume_kw("ALL");
            false
        };

        let mut select = Vec::new();
        loop {
            if self.is_layer_end(base_depth) {
                return Err(ParseError::UnexpectedToken);
            }
            let start = self.pos;
            let end = self.item_slice_end(base_depth, false);
            if end == start {
                return Err(ParseError::UnexpectedToken);
            }
            select.push(self.select_item(start, end)?);
            self.pos = end;
            if self.consume_comma(base_depth) {
                if self.is_layer_end(base_depth) {
                    return Err(ParseError::UnexpectedToken);
                }
                continue;
            }
            break;
        }

        let mut items = Vec::new();
        let mut joins = Vec::new();
        if self.consume_kw("FROM") {
            let first = self.parse_from_item(base_depth)?;
            items.push(first);
            loop {
                if self.consume_comma(base_depth) {
                    let item = self.parse_from_item(base_depth)?;
                    items.push(item);
                    continue;
                }
                if !self.at_join_start(base_depth) {
                    break;
                }
                let left = items
                    .last()
                    .map(FromItem::effective_name)
                    .unwrap_or_default();
                let kind = self.join_kind()?;
                let right_item = self.parse_from_item(base_depth)?;
                let right = right_item.effective_name();
                let condition = if self.consume_kw("ON") {
                    let conds = self.condition_list(base_depth)?;
                    if conds.is_empty() {
                        return Err(ParseError::UnexpectedToken);
                    }
                    Some(JoinCondition::On(conds))
                } else if self.consume_kw("USING") {
                    Some(JoinCondition::Using(self.using_columns()?))
                } else {
                    None
                };
                joins.push(Join {
                    left,
                    right,
                    kind,
                    condition,
                });
                items.push(right_item);
            }
        }

        let mut where_conditions = Vec::new();
        if self.consume_kw("WHERE") {
            where_conditions = self.condition_list(base_depth)?;
            if where_conditions.is_empty() {
                return Err(ParseError::UnexpectedToken);
            }
        }

        let mut group_by = Vec::new();
        if self.consume_kw("GROUP") {
            self.expect_kw("BY")?;
            loop {
                if self.is_layer_end(base_depth) {
                    return Err(ParseError::UnexpectedToken);
                }
                let end = self.item_slice_end(base_depth, false);
                if end == self.pos {
                    return Err(ParseError::UnexpectedToken);
                }
                group_by.push(self.expr_ref(self.pos, end)?);
                self.pos = end;
                if self.consume_comma(base_depth) {
                    continue;
                }
                break;
            }
        }

        let mut having = Vec::new();
        if self.consume_kw("HAVING") {
            having = self.condition_list(base_depth)?;
            if having.is_empty() {
                return Err(ParseError::UnexpectedToken);
            }
        }

        let mut order_by = Vec::new();
        if self.consume_kw("ORDER") {
            self.expect_kw("BY")?;
            loop {
                if self.is_layer_end(base_depth) {
                    return Err(ParseError::UnexpectedToken);
                }
                let end = self.item_slice_end(base_depth, false);
                if end == self.pos {
                    return Err(ParseError::UnexpectedToken);
                }
                let mut expr_end = end;
                let dir = if self.toks[end - 1].is_kw("DESC") {
                    expr_end -= 1;
                    SortDir::Desc
                } else if self.toks[end - 1].is_kw("ASC") {
                    expr_end -= 1;
                    SortDir::Asc
                } else {
                    SortDir::Asc
                };
                if expr_end == self.pos
                    || self.toks[self.pos..expr_end]
                        .iter()
                        .any(|t| t.is_kw("NULLS"))
                {
                    return Err(ParseError::UnsupportedSyntax);
                }
                order_by.push((self.expr_ref(self.pos, expr_end)?, dir));
                self.pos = end;
                if self.consume_comma(base_depth) {
                    continue;
                }
                break;
            }
        }

        let mut limit = None;
        if self.consume_kw("LIMIT") {
            if !self.d.supports_limit_offset() {
                return Err(ParseError::UnsupportedSyntax);
            }
            let n = self.number_token()?;
            let offset = if self.consume_kw("OFFSET") {
                Some(self.number_token()?)
            } else {
                None
            };
            limit = Some(Limit {
                limit: Some(n),
                offset,
            });
        } else if self.peek_kw("OFFSET") {
            return Err(ParseError::UnsupportedSyntax);
        }

        if subquery {
            if self
                .peek()
                .is_some_and(|t| t.kind == SpanKind::CloseParen && t.depth == base_depth)
            {
                Ok(Layer {
                    distinct,
                    items,
                    joins,
                    select,
                    where_conditions,
                    group_by,
                    having,
                    order_by,
                    limit,
                })
            } else {
                Err(ParseError::UnsupportedSyntax)
            }
        } else if self.pos == self.toks.len() {
            Ok(Layer {
                distinct,
                items,
                joins,
                select,
                where_conditions,
                group_by,
                having,
                order_by,
                limit,
            })
        } else {
            Err(ParseError::UnsupportedSyntax)
        }
    }

    fn peek_kw(&self, kw: &str) -> bool {
        self.kw_at(self.pos, kw)
    }

    fn item_slice_end(&self, base_depth: u32, _from: bool) -> usize {
        let mut i = self.pos;
        let mut rel = 0i32;
        while i < self.toks.len() {
            let t = &self.toks[i];
            if t.kind == SpanKind::OpenParen {
                rel += 1;
                i += 1;
                continue;
            }
            if t.kind == SpanKind::CloseParen {
                if rel == 0 {
                    break;
                }
                rel -= 1;
                i += 1;
                continue;
            }
            if rel == 0 && t.depth == base_depth {
                if t.is_other(",") {
                    break;
                }
                if t.kind == SpanKind::Word
                    && CLAUSE_STOP.contains(&t.text.to_ascii_uppercase().as_str())
                {
                    break;
                }
            }
            i += 1;
        }
        i
    }

    fn expr_ref(&self, start: usize, end: usize) -> Result<ExprRef, ParseError> {
        if start >= end || end > self.toks.len() {
            return Err(ParseError::UnexpectedToken);
        }
        if end - start == 1 && self.toks[start].is_other("*") {
            return Ok(ExprRef::AllColumns(None));
        }
        let ident0 = self.ident_at(start).filter(|_| self.toks[start].is_ident());
        if let Some(name) = ident0 {
            if end - start == 1 && self.toks[start].kind == SpanKind::QuotedIdent {
                return Ok(ExprRef::Column { table: None, name });
            }
            if end - start == 1 && self.toks[start].kind == SpanKind::Word {
                let upper = name.to_ascii_uppercase();
                if !matches!(
                    upper.as_str(),
                    "NULL"
                        | "TRUE"
                        | "FALSE"
                        | "CURRENT_DATE"
                        | "CURRENT_TIME"
                        | "CURRENT_TIMESTAMP"
                ) {
                    return Ok(ExprRef::Column { table: None, name });
                }
            }
            if end - start == 3
                && self.toks[start + 1].is_other(".")
                && self.toks[start + 2].is_ident()
            {
                let col = self.ident_at(start + 2).unwrap();
                return Ok(ExprRef::Column {
                    table: Some(name),
                    name: col,
                });
            }
            if end - start == 3
                && self.toks[start + 1].is_other(".")
                && self.toks[start + 2].is_other("*")
            {
                return Ok(ExprRef::AllColumns(Some(name)));
            }
        }
        let raw = self.raw(start, end);
        if raw.is_empty() {
            return Err(ParseError::UnexpectedToken);
        }
        Ok(ExprRef::Expr(raw))
    }

    fn matching_paren(&self, open_idx: usize) -> Option<usize> {
        let mut depth = 0u32;
        for (i, t) in self.toks.iter().enumerate().skip(open_idx) {
            match t.kind {
                SpanKind::OpenParen => depth += 1,
                SpanKind::CloseParen => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn select_item(&self, start: usize, end: usize) -> Result<SelectItem, ParseError> {
        let mut expr_end = end;
        let mut alias = None;
        if end - start >= 3
            && self.toks[end - 2].is_kw("AS")
            && self.toks[end - 2].depth == self.toks[start].depth
            && self.toks[end - 1].is_ident()
        {
            alias = Some(self.ident_at(end - 1).unwrap());
            expr_end = end - 2;
        } else if end - start >= 2
            && self.alias_ident_at(end - 1).is_some()
            && matches!(
                self.toks[end - 1].kind,
                SpanKind::Word | SpanKind::QuotedIdent
            )
            && self.toks[end - 2].end < self.toks[end - 1].start
            && matches!(
                self.toks[end - 2].kind,
                SpanKind::Word | SpanKind::QuotedIdent | SpanKind::CloseParen
            )
        {
            alias = self.alias_ident_at(end - 1);
            expr_end = end - 1;
        }

        if expr_end - start >= 3 {
            let agg = if self.toks[start].kind == SpanKind::Word {
                Aggregate::from_keyword(&self.toks[start].text)
            } else {
                None
            };
            if let Some(agg) = agg
                && self.toks[start + 1].kind == SpanKind::OpenParen
                && self.matching_paren(start + 1) == Some(expr_end - 1)
            {
                let expr = self.expr_ref(start + 2, expr_end - 1)?;
                return Ok(SelectItem {
                    expr,
                    alias,
                    aggregate: Some(agg),
                });
            }
        }

        Ok(SelectItem {
            expr: self.expr_ref(start, expr_end)?,
            alias,
            aggregate: None,
        })
    }

    fn at_join_start(&self, base_depth: u32) -> bool {
        self.peek().is_some_and(|t| {
            t.kind == SpanKind::Word
                && t.depth == base_depth
                && ["JOIN", "INNER", "LEFT", "RIGHT", "FULL", "CROSS", "NATURAL"]
                    .iter()
                    .any(|k| t.is_kw(k))
        })
    }

    fn join_kind(&mut self) -> Result<JoinKind, ParseError> {
        if self.consume_kw("JOIN") {
            return Ok(JoinKind::Inner);
        }
        for (first, kind) in [
            ("INNER", JoinKind::Inner),
            ("LEFT", JoinKind::Left),
            ("RIGHT", JoinKind::Right),
            ("FULL", JoinKind::Full),
            ("CROSS", JoinKind::Cross),
        ] {
            if self.consume_kw(first) {
                if first != "INNER" {
                    self.consume_kw("OUTER");
                }
                self.expect_kw("JOIN")?;
                return Ok(kind);
            }
        }
        let mut words = Vec::new();
        while let Some(t) = self.peek() {
            if t.kind != SpanKind::Word || words.len() >= 8 {
                return Err(ParseError::UnsupportedSyntax);
            }
            let w = t.text.to_ascii_uppercase();
            self.pos += 1;
            let is_join = w == "JOIN";
            words.push(w);
            if is_join {
                break;
            }
        }
        let phrase = words.join(" ");
        if super::model::valid_custom_join(&phrase) {
            Ok(JoinKind::Custom(phrase))
        } else {
            Err(ParseError::UnsupportedSyntax)
        }
    }

    fn using_columns(&mut self) -> Result<Vec<String>, ParseError> {
        if self.peek().is_none_or(|t| t.kind != SpanKind::OpenParen) {
            return Err(ParseError::UnexpectedToken);
        }
        let base = self.peek().unwrap().depth + 1;
        self.pos += 1;
        let mut cols = Vec::new();
        loop {
            let name = self.ident_at(self.pos).ok_or(ParseError::UnexpectedToken)?;
            cols.push(name);
            self.pos += 1;
            if self.consume_comma(base) {
                continue;
            }
            break;
        }
        if self
            .peek()
            .is_none_or(|t| t.kind != SpanKind::CloseParen || t.depth != base)
        {
            return Err(ParseError::UnexpectedToken);
        }
        self.pos += 1;
        Ok(cols)
    }

    fn parse_from_item(&mut self, base_depth: u32) -> Result<FromItem, ParseError> {
        if self.peek().is_some_and(|t| t.kind == SpanKind::OpenParen) {
            let open = self.pos;
            if self.kw_at(open + 1, "SELECT") {
                self.pos += 1;
                let inner_base = self.peek().map(|t| t.depth).unwrap_or(base_depth + 1);
                let inner = self.layer_sql(true)?;
                if self
                    .peek()
                    .is_none_or(|t| t.kind != SpanKind::CloseParen || t.depth != inner_base)
                {
                    return Err(ParseError::UnexpectedToken);
                }
                self.pos += 1;
                self.consume_kw("AS");
                let alias = self
                    .alias_ident_at(self.pos)
                    .ok_or(ParseError::UnexpectedToken)?;
                self.pos += 1;
                return Ok(FromItem::Subquery {
                    query: Box::new(SelectQuery { root: inner }),
                    alias,
                });
            }
            // Parenthesized expression source: take through its closing paren and optional alias.
            let close = self
                .matching_paren(open)
                .ok_or(ParseError::UnexpectedToken)?;
            let sql = self.raw(open, close + 1);
            self.pos = close + 1;
            let alias = self.take_bare_or_as_alias();
            return Ok(FromItem::Expr { sql, alias });
        }

        if self.peek().is_some_and(|t| t.is_ident()) && !self.ident_chain_is_call() {
            let p0 = self
                .ident_at(self.pos)
                .filter(|_| {
                    !self.peek().unwrap().is_kw("VALUES") && !self.peek().unwrap().is_kw("UNNEST")
                })
                .ok_or(ParseError::UnexpectedToken)?;
            self.pos += 1;
            let mut parts = vec![p0];
            while self.peek().is_some_and(|t| t.is_other(".")) {
                let Some(next) = self.ident_at(self.pos + 1) else {
                    return Err(ParseError::UnexpectedToken);
                };
                self.pos += 2;
                parts.push(next);
            }
            if parts.len() > 3 {
                return Err(ParseError::UnsupportedSyntax);
            }
            let has_schemas = self.d.features().has_schemas;
            let mut table = match parts.as_slice() {
                [name] => TableRef {
                    database: None,
                    schema: None,
                    name: name.clone(),
                    alias: None,
                },
                [scope, name] => {
                    if has_schemas {
                        TableRef {
                            database: None,
                            schema: Some(scope.clone()),
                            name: name.clone(),
                            alias: None,
                        }
                    } else {
                        TableRef {
                            database: Some(scope.clone()),
                            schema: None,
                            name: name.clone(),
                            alias: None,
                        }
                    }
                }
                [db, schema, name] => TableRef {
                    database: Some(db.clone()),
                    schema: Some(schema.clone()),
                    name: name.clone(),
                    alias: None,
                },
                _ => return Err(ParseError::UnexpectedToken),
            };
            table.alias = self.take_bare_or_as_alias();
            return Ok(FromItem::Table(table));
        }

        // Function or other expression in FROM (e.g. generate_series(...)).
        let start = self.pos;
        let end = self.parse_from_expr_end(base_depth);
        if end == start {
            return Err(ParseError::UnexpectedToken);
        }
        let sql = self.raw(start, end);
        self.pos = end;
        let alias = self.take_bare_or_as_alias();
        Ok(FromItem::Expr { sql, alias })
    }

    /// `ident(.ident)*(` is a function/table-function call, not a plain table name.
    fn ident_chain_is_call(&self) -> bool {
        if !self.peek().is_some_and(|t| t.is_ident()) {
            return false;
        }
        let mut j = self.pos + 1;
        while self.toks.get(j).is_some_and(|t| t.is_other("."))
            && self.toks.get(j + 1).is_some_and(|t| t.is_ident())
        {
            j += 2;
        }
        self.toks
            .get(j)
            .is_some_and(|t| t.kind == SpanKind::OpenParen)
    }

    fn parse_from_expr_end(&self, base_depth: u32) -> usize {
        let mut i = self.pos;
        while i < self.toks.len() {
            let t = &self.toks[i];
            if t.kind == SpanKind::CloseParen && t.depth <= base_depth {
                break;
            }
            if t.depth == base_depth
                && i > self.pos
                && self.toks[i - 1].kind == SpanKind::CloseParen
                && t.is_ident()
                && !NO_ALIAS_WORDS.contains(&t.text.to_ascii_uppercase().as_str())
                && !CLAUSE_STOP.contains(&t.text.to_ascii_uppercase().as_str())
            {
                break;
            }
            if t.depth == base_depth
                && (t.is_other(",")
                    || t.is_kw("AS")
                    || t.is_kw("ON")
                    || t.is_kw("USING")
                    || (t.kind == SpanKind::Word
                        && (CLAUSE_STOP.contains(&t.text.to_ascii_uppercase().as_str())
                            || t.is_kw("INNER")
                            || t.is_kw("LEFT"))))
            {
                break;
            }
            i += 1;
        }
        i
    }

    fn take_bare_or_as_alias(&mut self) -> Option<String> {
        if self.consume_kw("AS") {
            let name = self.alias_ident_at(self.pos);
            if name.is_some() {
                self.pos += 1;
            }
            return name;
        }
        if self.peek().is_some_and(|t| {
            t.is_ident()
                && (t.kind == SpanKind::QuotedIdent
                    || !NO_ALIAS_WORDS.contains(&t.text.to_ascii_uppercase().as_str()))
        }) {
            let name = self.ident_at(self.pos);
            self.pos += 1;
            return name;
        }
        None
    }

    fn number_token(&mut self) -> Result<u64, ParseError> {
        let Some(t) = self.peek() else {
            return Err(ParseError::UnexpectedToken);
        };
        if !t.text.is_empty() && t.text.bytes().all(|b| b.is_ascii_digit()) {
            let n = t
                .text
                .parse::<u64>()
                .map_err(|_| ParseError::UnexpectedToken)?;
            self.pos += 1;
            Ok(n)
        } else {
            Err(ParseError::UnexpectedToken)
        }
    }

    /// End index of one condition list: next clause keyword or the enclosing `)` at layer depth.
    fn condition_list_end(&self, base_depth: u32) -> usize {
        let mut i = self.pos;
        let mut rel = 0i32;
        while i < self.toks.len() {
            let t = &self.toks[i];
            if t.kind == SpanKind::OpenParen {
                rel += 1;
                i += 1;
                continue;
            }
            if t.kind == SpanKind::CloseParen {
                if rel == 0 {
                    break;
                }
                rel -= 1;
                i += 1;
                continue;
            }
            if rel == 0 && t.depth == base_depth && t.kind == SpanKind::Word {
                if let Some(phrase) = self.custom_keyword_at(i) {
                    i += phrase.split(' ').count();
                    continue;
                }
                if CLAUSE_STOP.contains(&t.text.to_ascii_uppercase().as_str()) {
                    break;
                }
            }
            i += 1;
        }
        i
    }

    fn condition_list(&mut self, base_depth: u32) -> Result<Vec<Condition>, ParseError> {
        let end = self.condition_list_end(base_depth);
        let mut out = Vec::new();
        let mut connector = Connector::And;
        loop {
            if self.pos >= end {
                break;
            }
            let mut open = 0u8;
            let mut not = false;
            loop {
                if self.pos < end && self.toks[self.pos].kind == SpanKind::OpenParen {
                    open = open.saturating_add(1);
                    self.pos += 1;
                } else if self.pos < end && self.toks[self.pos].is_kw("NOT") && !not {
                    not = true;
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let left_start = self.pos;
            let mut rel = 0i32;
            while self.pos < end {
                let t = &self.toks[self.pos];
                if t.kind == SpanKind::OpenParen {
                    rel += 1;
                    self.pos += 1;
                    continue;
                }
                if t.kind == SpanKind::CloseParen {
                    if rel == 0 {
                        break;
                    }
                    rel -= 1;
                    self.pos += 1;
                    continue;
                }
                if rel == 0 && self.pos > left_start && (is_op_start(t) || t.is_kw("OR")) {
                    break;
                }
                self.pos += 1;
            }
            if self.pos >= end || !is_op_start(&self.toks[self.pos]) || self.pos == left_start {
                return Err(ParseError::UnexpectedToken);
            }
            let left = self.expr_ref(left_start, self.pos)?;
            let op = self.operator()?;
            let value = match op {
                Operator::IsNull | Operator::IsNotNull => ConditionValue::None,
                Operator::In | Operator::NotIn => {
                    if self.peek().is_none_or(|t| t.kind != SpanKind::OpenParen) {
                        return Err(ParseError::UnexpectedToken);
                    }
                    let open_idx = self.pos;
                    let close_idx = self
                        .matching_paren(open_idx)
                        .filter(|c| *c < end)
                        .ok_or(ParseError::UnexpectedToken)?;
                    let item_base = self.toks[open_idx].depth + 1;
                    let mut items = Vec::new();
                    let mut seg_start = open_idx + 1;
                    for i in open_idx + 1..=close_idx {
                        let is_last = i == close_idx;
                        let is_comma = !is_last
                            && self.toks[i].is_other(",")
                            && self.toks[i].depth == item_base;
                        if is_last || is_comma {
                            if seg_start < i {
                                items.push(self.raw(seg_start, i));
                            } else if !is_last {
                                items.push(String::new());
                            }
                            seg_start = i + 1;
                        }
                    }
                    if close_idx == open_idx + 1 {
                        items.clear();
                    }
                    self.pos = close_idx + 1;
                    ConditionValue::List(items)
                }
                Operator::Between => {
                    let a_end = self.value_end(end, base_depth);
                    if a_end == self.pos || !self.toks.get(a_end).is_some_and(|t| t.is_kw("AND")) {
                        return Err(ParseError::UnexpectedToken);
                    }
                    if self.has_top_compare(self.pos, a_end) {
                        return Err(ParseError::UnexpectedToken);
                    }
                    let a = self.raw(self.pos, a_end);
                    self.pos = a_end + 1;
                    let b_end = self.value_end(end, base_depth);
                    if b_end == self.pos {
                        return Err(ParseError::UnexpectedToken);
                    }
                    if self.has_top_compare(self.pos, b_end) {
                        return Err(ParseError::UnexpectedToken);
                    }
                    let b = self.raw(self.pos, b_end);
                    self.pos = b_end;
                    ConditionValue::Range(a, b)
                }
                _ => {
                    let v_end = self.value_end(end, base_depth);
                    if v_end == self.pos {
                        return Err(ParseError::UnexpectedToken);
                    }
                    if self.has_top_compare(self.pos, v_end) {
                        return Err(ParseError::UnexpectedToken);
                    }
                    let text = self.raw(self.pos, v_end);
                    self.pos = v_end;
                    ConditionValue::Text(text)
                }
            };
            let mut close = 0u8;
            while self.pos < end && self.toks[self.pos].kind == SpanKind::CloseParen {
                close = close.saturating_add(1);
                self.pos += 1;
            }
            out.push(Condition {
                not,
                left,
                op,
                value,
                connector,
                open,
                close,
            });
            if self.pos >= end {
                break;
            }
            if self.toks[self.pos].is_kw("AND") || self.toks[self.pos].is_kw("OR") {
                connector = if self.toks[self.pos].is_kw("OR") {
                    Connector::Or
                } else {
                    Connector::And
                };
                self.pos += 1;
            } else {
                return Err(ParseError::UnexpectedToken);
            }
        }
        Ok(out)
    }

    fn has_top_compare(&self, start: usize, end: usize) -> bool {
        let mut rel = 0i32;
        for t in &self.toks[start..end] {
            if t.kind == SpanKind::OpenParen {
                rel += 1;
            } else if t.kind == SpanKind::CloseParen {
                rel -= 1;
            } else if rel == 0
                && t.kind == SpanKind::Other
                && matches!(t.text.as_str(), "=" | "<" | ">")
            {
                return true;
            }
        }
        false
    }

    fn value_end(&self, end: usize, base_depth: u32) -> usize {
        let mut i = self.pos;
        let mut rel = 0i32;
        while i < end {
            let t = &self.toks[i];
            if t.kind == SpanKind::OpenParen {
                rel += 1;
                i += 1;
                continue;
            }
            if t.kind == SpanKind::CloseParen {
                if rel == 0 {
                    break;
                }
                rel -= 1;
                i += 1;
                continue;
            }
            if rel == 0 {
                if t.is_other(",") || t.is_kw("AND") || t.is_kw("OR") {
                    break;
                }
                if t.kind == SpanKind::Word
                    && t.depth == base_depth
                    && CLAUSE_STOP.contains(&t.text.to_ascii_uppercase().as_str())
                {
                    break;
                }
            }
            i += 1;
        }
        i
    }

    fn custom_keyword_at(&self, idx: usize) -> Option<&'static str> {
        let base = self.toks.get(idx)?;
        for phrase in CUSTOM_KEYWORD_OPS {
            let words: Vec<&str> = phrase.split(' ').collect();
            if idx + words.len() <= self.toks.len()
                && words.iter().enumerate().all(|(i, w)| {
                    let tk = &self.toks[idx + i];
                    tk.kind == SpanKind::Word
                        && tk.depth == base.depth
                        && tk.text.eq_ignore_ascii_case(w)
                })
            {
                return Some(*phrase);
            }
        }
        None
    }

    fn operator(&mut self) -> Result<Operator, ParseError> {
        let Some(t) = self.peek() else {
            return Err(ParseError::UnexpectedToken);
        };
        let kind = t.kind;
        let text = t.text.clone();
        let start_pos = self.pos;
        if kind == SpanKind::Word
            && let Some(phrase) = self.custom_keyword_at(start_pos)
        {
            self.pos += phrase.split(' ').count();
            return Ok(Operator::Custom(phrase.to_string()));
        }
        if kind == SpanKind::Other {
            let adjacent = |offset: usize| -> Option<&str> {
                self.toks
                    .get(self.pos + offset)
                    .filter(|n| {
                        n.kind == SpanKind::Other && n.start == self.toks[self.pos + offset - 1].end
                    })
                    .map(|n| n.text.as_str())
            };
            let c2 = adjacent(1);
            let c3 = c2.and_then(|_| adjacent(2));
            if let Some(c) = c3 {
                let three = format!("{text}{}{c}", c2.unwrap());
                if Operator::valid_custom(&three) {
                    self.pos += 3;
                    return Ok(Operator::Custom(three));
                }
            }
            if let Some(c) = c2 {
                let two = format!("{text}{c}");
                if matches!(two.as_str(), ">=" | "<=" | "<>" | "!=") {
                    self.pos += 2;
                    return Ok(match two.as_str() {
                        ">=" => Operator::Ge,
                        "<=" => Operator::Le,
                        _ => Operator::Ne,
                    });
                }
                if Operator::valid_custom(&two) {
                    self.pos += 2;
                    return Ok(Operator::Custom(two));
                }
            }
            self.pos += 1;
            return Ok(match text.as_str() {
                "=" => Operator::Eq,
                "<" => Operator::Lt,
                ">" => Operator::Gt,
                _ if Operator::valid_custom(&text) => Operator::Custom(text),
                _ => return Err(ParseError::UnexpectedToken),
            });
        }
        if self.consume_kw("IS") {
            let not = self.consume_kw("NOT");
            if self.consume_kw("NULL") {
                return Ok(if not {
                    Operator::IsNotNull
                } else {
                    Operator::IsNull
                });
            }
            return Err(ParseError::UnexpectedToken);
        }
        if self.consume_kw("NOT") {
            if self.consume_kw("LIKE") {
                return Ok(Operator::NotLike);
            }
            if self.consume_kw("IN") {
                return Ok(Operator::NotIn);
            }
            return Err(ParseError::UnexpectedToken);
        }
        if self.consume_kw("LIKE") {
            return Ok(Operator::Like);
        }
        if self.consume_kw("IN") {
            return Ok(Operator::In);
        }
        if self.consume_kw("BETWEEN") {
            return Ok(Operator::Between);
        }
        Err(ParseError::UnexpectedToken)
    }
}

fn is_op_start(t: &Tok) -> bool {
    if t.kind == SpanKind::Other {
        return matches!(
            t.text.as_str(),
            "=" | "<" | ">" | "!" | "~" | "@" | "?" | "|" | "&"
        );
    }
    t.kind == SpanKind::Word
        && [
            "LIKE", "ILIKE", "NOT", "IN", "BETWEEN", "IS", "REGEXP", "RLIKE", "SIMILAR", "GLOB",
        ]
        .iter()
        .any(|k| t.is_kw(k))
}

impl SelectQuery {
    pub fn parse(sql: &str, d: &dyn Dialect) -> Result<Self, ParseError> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(Self::default());
        }
        let toks = tokenize(sql, d.lex())?;
        let mut parser = Parser {
            sql,
            toks,
            pos: 0,
            d,
        };
        if !parser.peek_kw("SELECT") {
            return Err(ParseError::NotSelect);
        }
        Ok(Self {
            root: parser.layer_sql(false)?,
        })
    }
}
