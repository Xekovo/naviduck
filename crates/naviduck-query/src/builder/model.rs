//! Pure SELECT model and SQL generation for the query builder (71-query-builder.md §2, §4).
//! Identifier and pagination spelling comes from `Dialect`; no GPUI or product-id branches.

use naviduck_model::object::Scope;
use naviduck_sql::span::{self, SpanKind};
use naviduck_sql::{Dialect, Lex};
use naviduck_util::sql_format::{self, BeautifyOptions};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SelectQuery {
    pub root: Layer,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub distinct: bool,
    pub items: Vec<FromItem>,
    pub joins: Vec<Join>,
    pub select: Vec<SelectItem>,
    pub where_conditions: Vec<Condition>,
    pub group_by: Vec<ExprRef>,
    pub having: Vec<Condition>,
    pub order_by: Vec<(ExprRef, SortDir)>,
    pub limit: Option<Limit>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    pub limit: Option<u64>,
    pub offset: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FromItem {
    Table(TableRef),
    Subquery {
        query: Box<SelectQuery>,
        alias: String,
    },
    Expr {
        sql: String,
        alias: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRef {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
}

impl FromItem {
    pub fn table(name: impl Into<String>) -> Self {
        Self::Table(TableRef {
            database: None,
            schema: None,
            name: name.into(),
            alias: None,
        })
    }

    pub fn effective_name(&self) -> String {
        match self {
            Self::Table(t) => t
                .alias
                .as_deref()
                .filter(|a| !a.trim().is_empty())
                .unwrap_or(&t.name)
                .to_string(),
            Self::Subquery { alias, .. } => alias.clone(),
            Self::Expr { alias, .. } => alias.clone().unwrap_or_default(),
        }
    }

    fn sql(&self, d: &dyn Dialect) -> String {
        match self {
            Self::Table(t) => t.sql(d),
            Self::Subquery { query, alias } => {
                let inner = query.root.raw_sql(d);
                format!("({inner}) AS {}", d.quote_ident(alias))
            }
            Self::Expr { sql, alias } => {
                let mut out = sql.trim().to_string();
                if let Some(a) = alias.as_deref().filter(|a| !a.trim().is_empty()) {
                    out.push_str(&format!(" AS {}", d.quote_ident(a)));
                }
                out
            }
        }
    }
}

impl TableRef {
    pub fn sql(&self, d: &dyn Dialect) -> String {
        let db = self
            .database
            .clone()
            .or_else(|| self.schema.clone())
            .unwrap_or_default();
        let scope = Scope::new("", db, self.schema.clone());
        let base = d.qualified(&scope, &self.name);
        match self.alias.as_deref().filter(|a| !a.trim().is_empty()) {
            Some(a) => format!("{base} AS {}", d.quote_ident(a)),
            None => base,
        }
    }

    pub fn with_alias(mut self, alias: impl Into<String>) -> Self {
        self.alias = Some(alias.into());
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Join {
    pub left: String,
    pub right: String,
    pub kind: JoinKind,
    pub condition: Option<JoinCondition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
    Cross,
    Custom(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JoinCondition {
    On(Vec<Condition>),
    Using(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectItem {
    pub expr: ExprRef,
    pub alias: Option<String>,
    pub aggregate: Option<Aggregate>,
}

impl SelectItem {
    pub fn column(table: Option<&str>, name: impl Into<String>) -> Self {
        Self {
            expr: ExprRef::Column {
                table: table.map(str::to_string),
                name: name.into(),
            },
            alias: None,
            aggregate: None,
        }
    }

    pub fn all_columns(table: Option<&str>) -> Self {
        Self {
            expr: ExprRef::AllColumns(table.map(str::to_string)),
            alias: None,
            aggregate: None,
        }
    }

    fn sql(&self, d: &dyn Dialect) -> String {
        let expr = self.expr.sql(d);
        let mut out = match self.aggregate {
            Some(agg) => {
                let inner = if matches!(self.expr, ExprRef::AllColumns(_)) {
                    "*".to_string()
                } else {
                    expr
                };
                format!("{}({inner})", agg.keyword())
            }
            None => expr,
        };
        if let Some(a) = self.alias.as_deref().filter(|a| !a.trim().is_empty()) {
            out.push_str(&format!(" AS {}", d.quote_ident(a)));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExprRef {
    Column { table: Option<String>, name: String },
    AllColumns(Option<String>),
    Expr(String),
}

impl ExprRef {
    pub fn sql(&self, d: &dyn Dialect) -> String {
        match self {
            Self::Column {
                table: Some(t),
                name,
            } => {
                format!("{}.{}", d.quote_ident(t), d.quote_ident(name))
            }
            Self::Column { table: None, name } => d.quote_ident(name),
            Self::AllColumns(Some(t)) => format!("{}.*", d.quote_ident(t)),
            Self::AllColumns(None) => "*".to_string(),
            Self::Expr(s) => s.trim().to_string(),
        }
    }

    fn rename_table(&mut self, old: &str, new: &str) {
        match self {
            Self::Column { table: Some(t), .. } | Self::AllColumns(Some(t))
                if t.eq_ignore_ascii_case(old) =>
            {
                *t = new.to_string();
            }
            _ => {}
        }
    }

    pub fn refs_table(&self, key: &str) -> bool {
        match self {
            Self::Column { table: Some(t), .. } | Self::AllColumns(Some(t)) => {
                t.eq_ignore_ascii_case(key)
            }
            _ => false,
        }
    }

    fn valid(&self, lex: Lex) -> bool {
        match self {
            Self::Column { table, name } => {
                !name.trim().is_empty() && table.as_deref().is_none_or(|t| !t.trim().is_empty())
            }
            Self::AllColumns(table) => table.as_deref().is_none_or(|t| !t.trim().is_empty()),
            Self::Expr(s) => valid_fragment(s, lex),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aggregate {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

impl Aggregate {
    pub const ALL: [Self; 5] = [Self::Count, Self::Sum, Self::Avg, Self::Min, Self::Max];

    pub fn keyword(self) -> &'static str {
        match self {
            Self::Count => "COUNT",
            Self::Sum => "SUM",
            Self::Avg => "AVG",
            Self::Min => "MIN",
            Self::Max => "MAX",
        }
    }

    pub fn from_keyword(word: &str) -> Option<Self> {
        match word.to_ascii_uppercase().as_str() {
            "COUNT" => Some(Self::Count),
            "SUM" => Some(Self::Sum),
            "AVG" => Some(Self::Avg),
            "MIN" => Some(Self::Min),
            "MAX" => Some(Self::Max),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    pub not: bool,
    pub left: ExprRef,
    pub op: Operator,
    pub value: ConditionValue,
    pub connector: Connector,
    pub open: u8,
    pub close: u8,
}

impl Condition {
    pub fn eq(left: ExprRef, value: impl Into<String>) -> Self {
        Self {
            not: false,
            left,
            op: Operator::Eq,
            value: ConditionValue::Text(value.into()),
            connector: Connector::And,
            open: 0,
            close: 0,
        }
    }

    /// Switches the operator and converts the right-hand `ConditionValue` shape to match it.
    pub fn set_operator(&mut self, op: Operator) {
        self.value = match op {
            Operator::IsNull | Operator::IsNotNull => ConditionValue::None,
            Operator::In | Operator::NotIn => {
                match std::mem::replace(&mut self.value, ConditionValue::None) {
                    ConditionValue::List(items) => ConditionValue::List(items),
                    ConditionValue::Text(t) if !t.trim().is_empty() => {
                        ConditionValue::List(vec![t.trim().to_string()])
                    }
                    _ => ConditionValue::List(Vec::new()),
                }
            }
            Operator::Between => match std::mem::replace(&mut self.value, ConditionValue::None) {
                ConditionValue::Range(a, b) => ConditionValue::Range(a, b),
                ConditionValue::Text(t) if !t.trim().is_empty() => {
                    ConditionValue::Range(t.trim().to_string(), String::new())
                }
                ConditionValue::List(items) => {
                    ConditionValue::Range(items.first().cloned().unwrap_or_default(), String::new())
                }
                _ => ConditionValue::Range(String::new(), String::new()),
            },
            _ => match std::mem::replace(&mut self.value, ConditionValue::None) {
                ConditionValue::Text(t) => ConditionValue::Text(t),
                ConditionValue::List(items) => ConditionValue::Text(items.join(", ")),
                ConditionValue::Range(a, _) => ConditionValue::Text(a),
                ConditionValue::None => ConditionValue::Text(String::new()),
            },
        };
        self.op = op;
    }

    pub fn complete_sql(&self, d: &dyn Dialect) -> Option<String> {
        let left = self.left.sql(d);
        if left.is_empty() || !self.left.valid(d.lex()) {
            return None;
        }
        let body = match self.op {
            Operator::IsNull => format!("{left} IS NULL"),
            Operator::IsNotNull => format!("{left} IS NOT NULL"),
            Operator::In | Operator::NotIn => {
                let ConditionValue::List(items) = &self.value else {
                    return None;
                };
                if items.is_empty() || items.iter().any(|i| !valid_fragment(i, d.lex())) {
                    return None;
                }
                let kw = if self.op == Operator::In {
                    "IN"
                } else {
                    "NOT IN"
                };
                format!("{left} {kw} ({})", items.join(", "))
            }
            Operator::Between => {
                let ConditionValue::Range(a, b) = &self.value else {
                    return None;
                };
                if !valid_fragment(a, d.lex()) || !valid_fragment(b, d.lex()) {
                    return None;
                }
                format!("{left} BETWEEN {} AND {}", a.trim(), b.trim())
            }
            _ => {
                if let Operator::Custom(op) = &self.op
                    && !Operator::valid_custom(op)
                {
                    return None;
                }
                let ConditionValue::Text(v) = &self.value else {
                    return None;
                };
                if !valid_fragment(v, d.lex()) {
                    return None;
                }
                let op = self.op.sql();
                if op.is_empty() {
                    return None;
                }
                format!("{left} {op} {}", v.trim())
            }
        };
        Some(if self.not {
            format!("NOT {body}")
        } else {
            body
        })
    }

    pub fn references_table(&self, key: &str) -> bool {
        self.left.refs_table(key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Operator {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Like,
    NotLike,
    In,
    NotIn,
    Between,
    IsNull,
    IsNotNull,
    Custom(String),
}

impl Operator {
    pub fn sql(&self) -> String {
        match self {
            Self::Eq => "=".into(),
            Self::Ne => "<>".into(),
            Self::Lt => "<".into(),
            Self::Le => "<=".into(),
            Self::Gt => ">".into(),
            Self::Ge => ">=".into(),
            Self::Like => "LIKE".into(),
            Self::NotLike => "NOT LIKE".into(),
            Self::In => "IN".into(),
            Self::NotIn => "NOT IN".into(),
            Self::Between => "BETWEEN".into(),
            Self::IsNull => "IS NULL".into(),
            Self::IsNotNull => "IS NOT NULL".into(),
            Self::Custom(s) => {
                let trimmed = s.trim();
                match custom_keyword_canonical(trimmed) {
                    Some(canonical) => canonical.to_string(),
                    None => trimmed.to_string(),
                }
            }
        }
    }

    pub(crate) fn valid_custom(op: &str) -> bool {
        let trimmed = op.trim();
        if custom_keyword_canonical(trimmed).is_some() {
            return true;
        }
        (1..=3).contains(&trimmed.chars().count())
            && trimmed
                .chars()
                .all(|c| matches!(c, '=' | '<' | '>' | '!' | '~' | '@' | '?' | '|' | '&' | '*'))
            && trimmed.chars().any(|c| c != '*')
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConditionValue {
    None,
    Text(String),
    List(Vec<String>),
    Range(String, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Connector {
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDir {
    Asc,
    Desc,
}

impl SortDir {
    fn sql(self) -> &'static str {
        match self {
            Self::Asc => "ASC",
            Self::Desc => "DESC",
        }
    }
}

/// Reasons a structured query is not runnable as-is (71 §2, §4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuilderProblem {
    EmptyTarget,
    EmptyItemName,
    DuplicateAlias(String),
    InvalidJoin { right: String },
    IncompleteJoin(String),
    InvalidJoinKind,
    IncompleteCondition,
    UnbalancedParens,
    InvalidExpression,
    InvalidLimit,
    LimitUnsupported,
    IncompleteSubquery,
}

/// Whitelist check for custom join keyword sequences (`NATURAL JOIN`, etc.): keywords only, ending
/// in `JOIN`, so custom text cannot smuggle extra clauses or statements into FROM.
pub fn valid_custom_join(text: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.to_ascii_uppercase())
        .collect();
    if words.is_empty() || words.last().map(String::as_str) != Some("JOIN") {
        return false;
    }
    words.iter().all(|w| {
        matches!(
            w.as_str(),
            "INNER" | "LEFT" | "RIGHT" | "FULL" | "OUTER" | "CROSS" | "NATURAL" | "JOIN"
        )
    })
}

fn eq_columns_condition(
    d: &dyn Dialect,
    left_t: &str,
    left_c: &str,
    right_t: &str,
    right_c: &str,
) -> Condition {
    let mut c = Condition::eq(
        ExprRef::Column {
            table: Some(left_t.to_string()),
            name: left_c.to_string(),
        },
        format!("{}.{}", d.quote_ident(right_t), d.quote_ident(right_c)),
    );
    c.connector = Connector::And;
    c
}

pub fn move_in_list<T>(items: &mut Vec<T>, index: usize, delta: isize) -> bool {
    if index >= items.len() {
        return false;
    }
    let target = index as isize + delta;
    if target < 0 || target >= items.len() as isize {
        return false;
    }
    let item = items.remove(index);
    items.insert(target as usize, item);
    true
}

fn clean_ident_token(s: &str) -> &str {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"'))
            || (t.starts_with('`') && t.ends_with('`'))
            || (t.starts_with('[') && t.ends_with(']')))
    {
        return &t[1..t.len() - 1];
    }
    t
}

fn is_ident_word(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_') && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// Classifies a simple typed left/criteria expression as a column reference when it
/// is `col` / `t.col` / `*`, otherwise keeps the raw SQL expression text.
pub fn parse_simple_expr_ref(text: &str) -> ExprRef {
    let t = text.trim();
    if t == "*" {
        return ExprRef::AllColumns(None);
    }
    let parts: Vec<&str> = t.split('.').collect();
    if parts.len() == 1 {
        let name = clean_ident_token(parts[0]);
        if is_ident_word(name) {
            return ExprRef::Column {
                table: None,
                name: name.to_string(),
            };
        }
    } else if parts.len() == 2 {
        let p0 = clean_ident_token(parts[0]);
        let p1 = clean_ident_token(parts[1]);
        if p1 == "*" && is_ident_word(p0) {
            return ExprRef::AllColumns(Some(p0.to_string()));
        }
        if is_ident_word(p0) && is_ident_word(p1) {
            return ExprRef::Column {
                table: Some(p0.to_string()),
                name: p1.to_string(),
            };
        }
    }
    ExprRef::Expr(t.to_string())
}

fn valid_fragment(text: &str, lex: Lex) -> bool {
    let t = text.trim();
    if t.is_empty() || span::check(t, lex).is_err() {
        return false;
    }
    span::spans(t, lex).iter().all(|s| {
        !matches!(
            s.kind,
            SpanKind::StatementEnd
                | SpanKind::DelimiterLine
                | SpanKind::LineComment
                | SpanKind::BlockComment
        )
    })
}

pub fn conditions_parens_balanced(conds: &[Condition]) -> bool {
    let mut depth = 0i32;
    for c in conds {
        depth += i32::from(c.open);
        depth -= i32::from(c.close);
        if depth < 0 {
            return false;
        }
    }
    depth == 0
}

/// Custom keyword operators in longest-first order (also the parser's match table).
pub(crate) const CUSTOM_KEYWORD_OPS: &[&str] = &[
    "IS NOT DISTINCT FROM",
    "IS DISTINCT FROM",
    "IS NOT UNKNOWN",
    "IS NOT TRUE",
    "IS NOT FALSE",
    "NOT SIMILAR TO",
    "IS UNKNOWN",
    "IS TRUE",
    "IS FALSE",
    "SIMILAR TO",
    "NOT ILIKE",
    "NOT REGEXP",
    "NOT RLIKE",
    "ILIKE",
    "REGEXP",
    "RLIKE",
    "GLOB",
];

fn custom_keyword_canonical(text: &str) -> Option<&'static str> {
    let normalized = text
        .split_whitespace()
        .map(|w| w.to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join(" ");
    CUSTOM_KEYWORD_OPS
        .iter()
        .copied()
        .find(|op| *op == normalized)
}

/// Open/close counts for the conditions actually emitted, guaranteed balanced and
/// never going negative so incomplete rows with parens cannot leak stray brackets.
fn emitted_parens(kept: &[(&Condition, String)]) -> Vec<(u8, u8)> {
    let mut out: Vec<(u8, u8)> = Vec::new();
    let mut depth = 0u32;
    for (c, _) in kept {
        depth += u32::from(c.open);
        let close = u32::from(c.close).min(depth);
        depth -= close;
        out.push((c.open, close as u8));
    }
    if depth > 0 {
        for (open, _) in out.iter_mut().rev() {
            let drop = u32::from(*open).min(depth);
            *open -= drop as u8;
            depth -= drop;
            if depth == 0 {
                break;
            }
        }
    }
    out
}

fn conditions_sql(conds: &[Condition], d: &dyn Dialect) -> String {
    let kept: Vec<(&Condition, String)> = conds
        .iter()
        .filter_map(|c| c.complete_sql(d).map(|body| (c, body)))
        .collect();
    let parens = emitted_parens(&kept);
    let mut out = String::new();
    for ((c, body), (open, close)) in kept.into_iter().zip(parens) {
        if !out.is_empty() {
            out.push_str(match c.connector {
                Connector::And => " AND ",
                Connector::Or => " OR ",
            });
        }
        for _ in 0..open {
            out.push('(');
        }
        out.push_str(&body);
        for _ in 0..close {
            out.push(')');
        }
    }
    out
}

impl JoinKind {
    pub fn sql(&self) -> String {
        match self {
            Self::Inner => "INNER JOIN".into(),
            Self::Left => "LEFT OUTER JOIN".into(),
            Self::Right => "RIGHT OUTER JOIN".into(),
            Self::Full => "FULL OUTER JOIN".into(),
            Self::Cross => "CROSS JOIN".into(),
            Self::Custom(s) => s
                .split_whitespace()
                .map(|w| w.to_ascii_uppercase())
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

impl Layer {
    fn condition_problems(conds: &[Condition], d: &dyn Dialect, out: &mut Vec<BuilderProblem>) {
        let lex = d.lex();
        let mut incomplete = false;
        for c in conds {
            if !c.left.valid(lex) {
                out.push(BuilderProblem::InvalidExpression);
            }
            if c.complete_sql(d).is_none() {
                incomplete = true;
            }
        }
        if incomplete {
            out.push(BuilderProblem::IncompleteCondition);
        }
        if !conditions_parens_balanced(conds) {
            out.push(BuilderProblem::UnbalancedParens);
        }
    }

    pub fn problems(&self, d: &dyn Dialect) -> Vec<BuilderProblem> {
        let mut out = Vec::new();
        let lex = d.lex();
        let mut names = Vec::new();
        for item in &self.items {
            let name = item.effective_name();
            if !name.trim().is_empty() {
                if names.iter().any(|n: &String| n.eq_ignore_ascii_case(&name)) {
                    out.push(BuilderProblem::DuplicateAlias(name.clone()));
                }
                names.push(name);
            }
            match item {
                FromItem::Table(t) if t.name.trim().is_empty() => {
                    out.push(BuilderProblem::EmptyItemName);
                }
                FromItem::Table(_) => {}
                FromItem::Subquery { query, alias }
                    if alias.trim().is_empty() || !query.root.runnable_inner(d) =>
                {
                    out.push(BuilderProblem::IncompleteSubquery);
                }
                FromItem::Subquery { .. } => {}
                FromItem::Expr { sql, .. } if !valid_fragment(sql, lex) => {
                    out.push(BuilderProblem::InvalidExpression);
                }
                FromItem::Expr { .. } => {}
            }
        }
        let mut joined_rights: Vec<&str> = Vec::new();
        for join in &self.joins {
            let right_ok = self
                .items
                .iter()
                .skip(1)
                .any(|i| i.effective_name() == join.right);
            if !right_ok || joined_rights.contains(&join.right.as_str()) || join.left == join.right
            {
                out.push(BuilderProblem::InvalidJoin {
                    right: join.right.clone(),
                });
            } else {
                joined_rights.push(join.right.as_str());
            }
            if !self.items.iter().any(|i| i.effective_name() == join.left) {
                out.push(BuilderProblem::InvalidJoin {
                    right: join.right.clone(),
                });
            }
            if let JoinKind::Custom(k) = &join.kind
                && !valid_custom_join(k)
            {
                out.push(BuilderProblem::InvalidJoinKind);
            }
            match &join.condition {
                Some(JoinCondition::On(conds)) => {
                    if conds.is_empty() && join.kind != JoinKind::Cross {
                        out.push(BuilderProblem::IncompleteJoin(join.right.clone()));
                    }
                    Self::condition_problems(conds, d, &mut out);
                }
                Some(JoinCondition::Using(cols)) => {
                    if cols.is_empty() || cols.iter().any(|c| c.trim().is_empty()) {
                        out.push(BuilderProblem::IncompleteJoin(join.right.clone()));
                    }
                }
                None => {
                    if join.kind != JoinKind::Cross {
                        out.push(BuilderProblem::IncompleteJoin(join.right.clone()));
                    }
                }
            }
        }
        for item in &self.select {
            if !item.expr.valid(lex) {
                out.push(BuilderProblem::InvalidExpression);
            }
        }
        Self::condition_problems(&self.where_conditions, d, &mut out);
        Self::condition_problems(&self.having, d, &mut out);
        for e in &self.group_by {
            if !e.valid(lex) {
                out.push(BuilderProblem::InvalidExpression);
            }
        }
        for (e, _) in &self.order_by {
            if !e.valid(lex) {
                out.push(BuilderProblem::InvalidExpression);
            }
        }
        if let Some(limit) = self.limit {
            if !d.supports_limit_offset() {
                out.push(BuilderProblem::LimitUnsupported);
            } else if d.limit_offset_sql(limit.limit, limit.offset).is_none() {
                out.push(BuilderProblem::InvalidLimit);
            }
        }
        out
    }

    pub fn runnable(&self, d: &dyn Dialect) -> bool {
        self.runnable_inner(d)
    }

    fn runnable_inner(&self, d: &dyn Dialect) -> bool {
        self.problems(d).is_empty() && (!self.items.is_empty() || !self.select.is_empty())
    }

    pub fn raw_sql(&self, d: &dyn Dialect) -> String {
        if self.items.is_empty() && self.select.is_empty() {
            return String::new();
        }
        let mut sql = String::from("SELECT ");
        if self.distinct {
            sql.push_str("DISTINCT ");
        }
        if self.select.is_empty() {
            sql.push('*');
        } else {
            sql.push_str(
                &self
                    .select
                    .iter()
                    .map(|s| s.sql(d))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        if !self.items.is_empty() {
            sql.push_str(" FROM ");
            sql.push_str(&self.items[0].sql(d));
            let mut used = vec![false; self.joins.len()];
            for item in self.items.iter().skip(1) {
                let eff = item.effective_name();
                let found = self
                    .joins
                    .iter()
                    .enumerate()
                    .position(|(idx, j)| !used[idx] && j.right.eq_ignore_ascii_case(&eff));
                match found {
                    Some(idx) => {
                        used[idx] = true;
                        let join = &self.joins[idx];
                        sql.push(' ');
                        sql.push_str(&join.kind.sql());
                        sql.push(' ');
                        sql.push_str(&item.sql(d));
                        match &join.condition {
                            Some(JoinCondition::On(conds)) => {
                                let on = conditions_sql(conds, d);
                                if !on.is_empty() {
                                    sql.push_str(" ON ");
                                    sql.push_str(&on);
                                }
                            }
                            Some(JoinCondition::Using(cols)) if !cols.is_empty() => {
                                let list = cols
                                    .iter()
                                    .map(|c| d.quote_ident(c.trim()))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                sql.push_str(&format!(" USING ({list})"));
                            }
                            _ => {}
                        }
                    }
                    None => {
                        sql.push_str(", ");
                        sql.push_str(&item.sql(d));
                    }
                }
            }
        }
        let where_sql = conditions_sql(&self.where_conditions, d);
        if !where_sql.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&where_sql);
        }
        if !self.group_by.is_empty() {
            sql.push_str(" GROUP BY ");
            sql.push_str(
                &self
                    .group_by
                    .iter()
                    .map(|e| e.sql(d))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        let having_sql = conditions_sql(&self.having, d);
        if !having_sql.is_empty() {
            sql.push_str(" HAVING ");
            sql.push_str(&having_sql);
        }
        if !self.order_by.is_empty() {
            sql.push_str(" ORDER BY ");
            sql.push_str(
                &self
                    .order_by
                    .iter()
                    .map(|(e, dir)| format!("{} {}", e.sql(d), dir.sql()))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        if let Some(limit) = self.limit
            && let Some(clause) = d.limit_offset_sql(limit.limit, limit.offset)
        {
            sql.push(' ');
            sql.push_str(&clause);
        }
        sql
    }

    pub fn to_sql(&self, d: &dyn Dialect) -> String {
        beautify_layer(&self.raw_sql(d), d)
    }

    /// First alias candidate free among this layer's effective names (case-insensitive).
    pub fn unique_alias(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "t" } else { base };
        let free = |cand: &str| {
            self.items
                .iter()
                .all(|i| !i.effective_name().eq_ignore_ascii_case(cand))
        };
        if free(base) {
            return base.to_string();
        }
        for n in 2.. {
            let cand = format!("{base}_{n}");
            if free(&cand) {
                return cand;
            }
        }
        unreachable!()
    }

    /// Appends a table item, auto-assigning an alias when its effective name collides
    /// (e.g. self-join). Returns `(index, effective_name)`.
    pub fn add_table(&mut self, mut table: TableRef) -> (usize, String) {
        let explicit = table
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map(str::to_string);
        table.alias = explicit;
        let desired = table.alias.clone().unwrap_or_else(|| table.name.clone());
        let collision = desired.trim().is_empty()
            || self
                .items
                .iter()
                .any(|i| i.effective_name().eq_ignore_ascii_case(&desired));
        if collision {
            let base = table.name.clone();
            table.alias = Some(self.unique_alias(&base));
        }
        self.items.push(FromItem::Table(table));
        let index = self.items.len() - 1;
        (index, self.items[index].effective_name())
    }

    /// Renames an item's alias (`""` resets a table to its bare table name) and cascades
    /// the effective-name change to join sides, output fields, conditions, group and order.
    /// Returns `false` without changing anything on collision or empty required name.
    pub fn set_item_alias(&mut self, index: usize, alias: &str) -> bool {
        let Some(item) = self.items.get(index) else {
            return false;
        };
        let trimmed = alias.trim();
        let new_alias = match item {
            FromItem::Table(_) => {
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            FromItem::Subquery { .. } | FromItem::Expr { .. } => {
                if trimmed.is_empty() {
                    return false;
                }
                Some(trimmed.to_string())
            }
        };
        let new_eff = match &item {
            FromItem::Table(t) => new_alias.clone().unwrap_or_else(|| t.name.clone()),
            _ => trimmed.to_string(),
        };
        if new_eff.trim().is_empty() {
            return false;
        }
        if self
            .items
            .iter()
            .enumerate()
            .any(|(i, other)| i != index && other.effective_name().eq_ignore_ascii_case(&new_eff))
        {
            return false;
        }
        let old_eff = item.effective_name();
        match &mut self.items[index] {
            FromItem::Table(t) => t.alias = new_alias,
            FromItem::Subquery { alias, .. } => *alias = trimmed.to_string(),
            FromItem::Expr { alias, .. } => *alias = new_alias,
        }
        if old_eff != new_eff {
            self.cascade_rename(&old_eff, &new_eff);
        }
        true
    }

    fn cascade_rename(&mut self, old_eff: &str, new_eff: &str) {
        if old_eff.is_empty() || old_eff == new_eff {
            return;
        }
        for j in &mut self.joins {
            if j.left.eq_ignore_ascii_case(old_eff) {
                j.left = new_eff.to_string();
            }
            if j.right.eq_ignore_ascii_case(old_eff) {
                j.right = new_eff.to_string();
            }
            if let Some(JoinCondition::On(conds)) = &mut j.condition {
                for c in conds {
                    c.left.rename_table(old_eff, new_eff);
                }
            }
        }
        for s in &mut self.select {
            s.expr.rename_table(old_eff, new_eff);
        }
        for c in self.where_conditions.iter_mut().chain(&mut self.having) {
            c.left.rename_table(old_eff, new_eff);
        }
        for e in &mut self.group_by {
            e.rename_table(old_eff, new_eff);
        }
        for (e, _) in &mut self.order_by {
            e.rename_table(old_eff, new_eff);
        }
    }

    /// Wraps a FROM item into a `SELECT * FROM item` subquery keeping the outer
    /// effective name so outer references stay valid (71 §4).
    pub fn convert_to_subquery(&mut self, index: usize) -> bool {
        let Some(item) = self.items.get(index).cloned() else {
            return false;
        };
        if matches!(item, FromItem::Subquery { .. }) {
            return false;
        }
        let alias = item.effective_name();
        if alias.trim().is_empty() {
            return false;
        }
        let mut inner_item = item;
        if let FromItem::Table(t) = &mut inner_item {
            t.alias = None;
        }
        let inner = SelectQuery {
            root: Layer {
                items: vec![inner_item],
                select: vec![SelectItem::all_columns(None)],
                ..Layer::default()
            },
        };
        self.items[index] = FromItem::Subquery {
            query: Box::new(inner),
            alias,
        };
        true
    }

    /// Replaces a table card's table in FROM, keeping its alias (and cascading any
    /// effective-name change), dropping selected fields that do not exist on the new
    /// table; returns how many selected fields were dropped (71 §4).
    pub fn replace_table(
        &mut self,
        index: usize,
        new_table: TableRef,
        valid_columns: &[String],
    ) -> usize {
        let Some(item) = self.items.get(index) else {
            return 0;
        };
        if !matches!(item, FromItem::Table(_)) {
            return 0;
        }
        let old_eff = item.effective_name();
        let mut replacement = new_table;
        if replacement.alias.is_none()
            && let FromItem::Table(old_t) = item
        {
            replacement.alias = old_t.alias.clone();
        }
        self.items[index] = FromItem::Table(replacement);
        let new_eff = self.items[index].effective_name();
        self.cascade_rename(&old_eff, &new_eff);
        let key = new_eff;
        let before = self.select.len();
        self.select.retain(|s| {
            !(s.expr.refs_table(&key)
                && matches!(&s.expr, ExprRef::Column { name, .. } if !valid_columns.iter().any(|c| c == name)))
        });
        before - self.select.len()
    }

    /// Switches a join between ON equality conditions and USING column list (71 §4).
    pub fn toggle_join_on_using(&mut self, d: &dyn Dialect, right_key: &str) -> bool {
        let Some(j) = self
            .joins
            .iter_mut()
            .find(|j| j.right.eq_ignore_ascii_case(right_key))
        else {
            return false;
        };
        match &j.condition {
            Some(JoinCondition::Using(cols)) if !cols.is_empty() => {
                let left_t = j.left.clone();
                let right_t = j.right.clone();
                let conds = cols
                    .iter()
                    .map(|col| {
                        Condition::eq(
                            ExprRef::Column {
                                table: Some(left_t.clone()),
                                name: col.clone(),
                            },
                            format!("{}.{}", d.quote_ident(&right_t), d.quote_ident(col)),
                        )
                    })
                    .collect();
                j.condition = Some(JoinCondition::On(conds));
                true
            }
            Some(JoinCondition::On(conds)) if !conds.is_empty() => {
                let mut names = Vec::with_capacity(conds.len());
                for c in conds {
                    if c.not || c.op != Operator::Eq {
                        return false;
                    }
                    let ExprRef::Column { name, .. } = &c.left else {
                        return false;
                    };
                    if !names.contains(name) {
                        names.push(name.clone());
                    }
                }
                j.condition = Some(JoinCondition::Using(names));
                true
            }
            _ => false,
        }
    }

    pub fn is_column_selected(&self, table: &str, col: &str) -> bool {
        self.select.iter().any(|s| {
            s.aggregate.is_none()
                && matches!(&s.expr, ExprRef::Column { table: Some(t), name }
                    if t.eq_ignore_ascii_case(table) && name == col)
        })
    }

    pub fn is_table_star_selected(&self, table: &str) -> bool {
        self.select.iter().any(|s| match &s.expr {
            ExprRef::AllColumns(Some(t)) => t.eq_ignore_ascii_case(table),
            ExprRef::AllColumns(None) => true,
            _ => false,
        })
    }

    pub fn toggle_column_selected(&mut self, table: &str, col: &str, on: bool) {
        self.select.retain(|s| {
            !(s.aggregate.is_none()
                && matches!(&s.expr, ExprRef::Column { table: Some(t), name }
                    if t.eq_ignore_ascii_case(table) && name == col))
        });
        if on {
            self.select.push(SelectItem {
                expr: ExprRef::Column {
                    table: Some(table.to_string()),
                    name: col.to_string(),
                },
                alias: None,
                aggregate: None,
            });
        }
    }

    pub fn toggle_table_star(&mut self, table: &str, on: bool) {
        self.select.retain(
            |s| !matches!(&s.expr, ExprRef::AllColumns(Some(t)) if t.eq_ignore_ascii_case(table)),
        );
        if on {
            // Selecting table.* supersedes its individually checked column rows.
            self.select.retain(|s| {
                !(s.aggregate.is_none()
                    && matches!(&s.expr, ExprRef::Column { table: Some(t), .. } if t.eq_ignore_ascii_case(table)))
            });
            self.select.push(SelectItem::all_columns(Some(table)));
        }
    }

    /// Adds an auto `INNER JOIN ... ON` for foreign-key column pairs `(new_col, existing_col)`
    /// from the newly added object to an existing object (71 §3).
    pub fn add_fk_join(
        &mut self,
        d: &dyn Dialect,
        new_key: &str,
        existing_key: &str,
        cols: &[(String, String)],
    ) -> bool {
        self.add_pair_join(d, new_key, existing_key, cols)
    }

    /// Connects two field rows with `=` ON conditions (71 §3); merges into an existing
    /// join on the right-hand item when present and never connects an item to itself.
    pub fn connect_columns(
        &mut self,
        d: &dyn Dialect,
        a_key: &str,
        a_col: &str,
        b_key: &str,
        b_col: &str,
    ) -> bool {
        self.add_pair_join(d, a_key, b_key, &[(a_col.to_string(), b_col.to_string())])
    }

    pub fn has_join_between(&self, a_key: &str, b_key: &str) -> bool {
        self.joins.iter().any(|j| {
            (j.left.eq_ignore_ascii_case(a_key) && j.right.eq_ignore_ascii_case(b_key))
                || (j.left.eq_ignore_ascii_case(b_key) && j.right.eq_ignore_ascii_case(a_key))
        })
    }

    /// Creates or extends an `INNER JOIN` for equality pairs `(a_col, b_col)` aligned with
    /// `(a_key, b_key)`. Places the `JOIN` on the later FROM item and puts `=` left side on
    /// the earlier item so emitted SQL always references an already-joined table.
    pub fn add_pair_join(
        &mut self,
        d: &dyn Dialect,
        a_key: &str,
        b_key: &str,
        pairs: &[(String, String)],
    ) -> bool {
        if a_key.eq_ignore_ascii_case(b_key) || pairs.is_empty() {
            return false;
        }
        if pairs
            .iter()
            .any(|(ac, bc)| ac.trim().is_empty() || bc.trim().is_empty())
        {
            return false;
        }
        let Some(pa) = self
            .items
            .iter()
            .position(|i| i.effective_name().eq_ignore_ascii_case(a_key))
        else {
            return false;
        };
        let Some(pb) = self
            .items
            .iter()
            .position(|i| i.effective_name().eq_ignore_ascii_case(b_key))
        else {
            return false;
        };
        if pa == pb {
            return false;
        }
        let (l_eff, r_eff) = if pa < pb {
            (
                self.items[pa].effective_name(),
                self.items[pb].effective_name(),
            )
        } else {
            (
                self.items[pb].effective_name(),
                self.items[pa].effective_name(),
            )
        };
        let conds = pairs
            .iter()
            .map(|(ac, bc)| {
                if pa < pb {
                    eq_columns_condition(d, &l_eff, ac, &r_eff, bc)
                } else {
                    eq_columns_condition(d, &l_eff, bc, &r_eff, ac)
                }
            })
            .collect::<Vec<_>>();
        self.append_join_conditions(&l_eff, &r_eff, conds)
    }

    fn append_join_conditions(
        &mut self,
        left_eff: &str,
        right_eff: &str,
        conds: Vec<Condition>,
    ) -> bool {
        if let Some(j) = self
            .joins
            .iter_mut()
            .find(|j| j.right.eq_ignore_ascii_case(right_eff))
        {
            match &mut j.condition {
                Some(JoinCondition::On(existing)) => {
                    existing.extend(conds);
                    return true;
                }
                None => {
                    j.condition = Some(JoinCondition::On(conds));
                    return true;
                }
                Some(JoinCondition::Using(_)) => return false,
            }
        }
        self.joins.push(Join {
            left: left_eff.to_string(),
            right: right_eff.to_string(),
            kind: JoinKind::Inner,
            condition: Some(JoinCondition::On(conds)),
        });
        true
    }

    pub fn remove_join(&mut self, index: usize) -> bool {
        if index >= self.joins.len() {
            return false;
        }
        self.joins.remove(index);
        true
    }

    /// Removes a FROM item and everything tied to its effective name (alias or table name):
    /// joins touching it, output fields, conditions, group and sort keys (71 §3).
    /// Removes unqualified column references whose names belonged to removed cards.
    pub fn prune_unqualified_refs(&mut self, names: &[String]) {
        if names.is_empty() {
            return;
        }
        let matches_name = |n: &str| names.iter().any(|k| k.eq_ignore_ascii_case(n));
        self.select.retain(
            |s| !matches!(&s.expr, ExprRef::Column { table: None, name } if matches_name(name)),
        );
        self.group_by
            .retain(|e| !matches!(e, ExprRef::Column { table: None, name } if matches_name(name)));
        self.order_by.retain(
            |(e, _)| !matches!(e, ExprRef::Column { table: None, name } if matches_name(name)),
        );
        self.where_conditions.retain(
            |c| !matches!(&c.left, ExprRef::Column { table: None, name } if matches_name(name)),
        );
        self.having.retain(
            |c| !matches!(&c.left, ExprRef::Column { table: None, name } if matches_name(name)),
        );
        for j in &mut self.joins {
            if let Some(JoinCondition::On(conds)) = &mut j.condition {
                conds.retain(|c| !matches!(&c.left, ExprRef::Column { table: None, name } if matches_name(name)));
                rebalance(conds);
            }
        }
        rebalance(&mut self.where_conditions);
        rebalance(&mut self.having);
    }

    pub fn rebalance_conditions_parens(&mut self) {
        rebalance(&mut self.where_conditions);
        rebalance(&mut self.having);
        for j in &mut self.joins {
            if let Some(JoinCondition::On(conds)) = &mut j.condition {
                rebalance(conds);
            }
        }
    }

    pub fn remove_item(&mut self, index: usize) -> bool {
        if index >= self.items.len() {
            return false;
        }
        let removed = self.items.remove(index);
        let key = removed.effective_name();
        self.joins
            .retain(|j| !j.left.eq_ignore_ascii_case(&key) && !j.right.eq_ignore_ascii_case(&key));
        self.select.retain(|s| !s.expr.refs_table(&key));
        self.where_conditions.retain(|c| !c.references_table(&key));
        self.having.retain(|c| !c.references_table(&key));
        self.group_by.retain(|e| !e.refs_table(&key));
        self.order_by.retain(|(e, _)| !e.refs_table(&key));
        rebalance(&mut self.where_conditions);
        rebalance(&mut self.having);
        for join in &mut self.joins {
            if let Some(JoinCondition::On(conds)) = &mut join.condition {
                conds.retain(|c| !c.references_table(&key));
                rebalance(conds);
            }
        }
        true
    }
}

fn rebalance(conds: &mut [Condition]) {
    let mut depth = 0u32;
    for c in conds.iter_mut() {
        depth += u32::from(c.open);
        let close = u32::from(c.close).min(depth);
        c.close = close as u8;
        depth -= close;
    }
    if depth > 0 {
        for c in conds.iter_mut().rev() {
            let drop = (c.open as u32).min(depth) as u8;
            c.open -= drop;
            depth -= u32::from(drop);
            if depth == 0 {
                break;
            }
        }
    }
}

fn beautify_layer(raw: &str, d: &dyn Dialect) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    let options = BeautifyOptions {
        indent_spaces: Some(2),
        uppercase: true,
        max_inline: 80,
        postgres: d.features().has_schemas,
        lex: d.lex(),
    };
    sql_format::beautify(raw, &options).trim().to_string()
}

impl SelectQuery {
    pub fn to_sql(&self, d: &dyn Dialect) -> String {
        self.root.to_sql(d)
    }

    pub fn is_runnable(&self, d: &dyn Dialect) -> bool {
        self.root.runnable(d)
    }

    pub fn problems(&self, d: &dyn Dialect) -> Vec<BuilderProblem> {
        self.root.problems(d)
    }

    /// SQL shown in the preview pane: the whole query, or only `path`'s layer when
    /// `current_layer_only` is on. `path` holds indices into `Layer::items` of subqueries.
    pub fn preview_sql(&self, path: &[usize], d: &dyn Dialect, current_layer_only: bool) -> String {
        if !current_layer_only || path.is_empty() {
            return self.to_sql(d);
        }
        let mut layer = &self.root;
        for &index in path {
            let Some(FromItem::Subquery { query, .. }) = layer.items.get(index) else {
                return self.to_sql(d);
            };
            layer = &query.root;
        }
        layer.to_sql(d)
    }
}

impl FromItem {
    pub fn with_alias(self, alias: &str) -> Self {
        match self {
            FromItem::Table(mut t) => {
                t.alias = Some(alias.to_string());
                FromItem::Table(t)
            }
            FromItem::Subquery { query, .. } => FromItem::Subquery {
                query,
                alias: alias.to_string(),
            },
            FromItem::Expr { sql, .. } => FromItem::Expr {
                sql,
                alias: Some(alias.to_string()),
            },
        }
    }
}
