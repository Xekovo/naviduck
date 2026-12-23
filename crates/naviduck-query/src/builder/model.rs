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

    fn complete_sql(&self, d: &dyn Dialect) -> Option<String> {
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
                    .position(|(idx, j)| !used[idx] && j.right == eff);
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

    /// Removes a FROM item and everything tied to its effective name (alias or table name):
    /// joins touching it, output fields, conditions, group and sort keys (71 §3).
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
