//! Pure query-builder session state: catalog metadata cache, layer navigation,
//! card positions and view-id mapping (71-query-builder.md §3, §5). No GPUI.

use std::collections::HashMap;

use naviduck_sql::Dialect;
use naviduck_util::diagram::Point;

use super::model::{ExprRef, FromItem, Layer, Limit, SelectItem, SelectQuery};

pub const CONN_VIEW_ID_BASE: u64 = 1_000_000;

type PlannedAutoFk = (String, String, Vec<(String, String)>);

#[derive(Clone, Debug, PartialEq)]
pub struct FieldInfo {
    pub name: String,
    pub type_name: String,
    pub primary_key: bool,
    pub is_index: bool,
    pub is_fk: bool,
}

impl FieldInfo {
    pub fn new(name: impl Into<String>, type_name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            type_name: type_name.into(),
            primary_key: false,
            is_index: false,
            is_fk: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FkInfo {
    pub column: String,
    pub ref_schema: Option<String>,
    pub ref_table: String,
    pub ref_column: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ObjectMeta {
    pub name: String,
    pub is_view: bool,
    pub schema: Option<String>,
    pub database: Option<String>,
    pub columns: Vec<FieldInfo>,
    pub foreign_keys: Vec<FkInfo>,
    pub detail_loaded: bool,
}

impl ObjectMeta {
    pub fn stub(
        name: impl Into<String>,
        is_view: bool,
        schema: Option<String>,
        database: Option<String>,
    ) -> Self {
        Self {
            name: name.into(),
            is_view,
            schema,
            database,
            columns: Vec::new(),
            foreign_keys: Vec::new(),
            detail_loaded: false,
        }
    }

    /// `(local_column, referenced_column)` pairs of this object's FKs that point at `target_table`.
    pub fn fk_pairs_to(&self, target_table: &str) -> Vec<(String, String)> {
        self.foreign_keys
            .iter()
            .filter(|fk| fk.ref_table == target_table)
            .map(|fk| (fk.column.clone(), fk.ref_column.clone()))
            .collect()
    }
}

/// Parses LIMIT and OFFSET input strings per 71 §4: empty both -> no clause; limit only ->
/// `LIMIT n`; both -> `LIMIT n OFFSET m`; invalid (non-digit / overflow / offset-only)
/// returns `None` clause so invalid input never reaches SQL, plus `true` invalid flag.
pub fn parse_limit_inputs(limit_text: &str, offset_text: &str) -> (Option<Limit>, bool) {
    let l = limit_text.trim();
    let o = offset_text.trim();
    let parse_num = |s: &str| -> Option<u64> {
        if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse::<u64>().ok()
        } else {
            None
        }
    };
    if l.is_empty() && o.is_empty() {
        return (None, false);
    }
    let Some(limit) = parse_num(l) else {
        return (None, true);
    };
    if o.is_empty() {
        return (
            Some(Limit {
                limit: Some(limit),
                offset: None,
            }),
            false,
        );
    }
    match parse_num(o) {
        Some(offset) => (
            Some(Limit {
                limit: Some(limit),
                offset: Some(offset),
            }),
            false,
        ),
        None => (None, true),
    }
}

pub fn mark_fk_flags(cols: &mut [FieldInfo], fks: &[FkInfo]) {
    for c in cols {
        if fks.iter().any(|fk| fk.column == c.name) {
            c.is_fk = true;
        }
    }
}

pub fn table_cache_key(schema: Option<&str>, name: &str) -> String {
    format!("{}\u{0}{}", schema.unwrap_or(""), name)
}

/// Case-insensitive substring filter over object names, keeping catalog order.
pub fn filter_object_indices(objects: &[ObjectMeta], filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    objects
        .iter()
        .enumerate()
        .filter(|(_, o)| needle.is_empty() || o.name.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect()
}

pub fn subquery_output_fields(q: &SelectQuery) -> Vec<FieldInfo> {
    q.root
        .select
        .iter()
        .filter_map(|s| subquery_item_name(s).map(|name| FieldInfo::new(name, "")))
        .collect()
}

fn subquery_item_name(s: &SelectItem) -> Option<String> {
    if let Some(a) = s.alias.as_deref().filter(|a| !a.trim().is_empty()) {
        return Some(a.to_string());
    }
    match &s.expr {
        ExprRef::Column { name, .. } => Some(name.clone()),
        ExprRef::AllColumns(_) => None,
        ExprRef::Expr(e) => {
            let trimmed = e.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    }
}

#[derive(Clone, Debug)]
pub struct BuilderSession {
    pub query: SelectQuery,
    /// Chain of `Layer.items` indices into `FromItem::Subquery` (empty = main query).
    pub layer_path: Vec<usize>,
    pub objects: Vec<ObjectMeta>,
    pub detail: HashMap<String, ObjectMeta>,
    pub catalog_loaded: bool,
    pub loading: bool,
    pub load_error: Option<String>,
    pub generation: u64,
    pub positions: HashMap<(Vec<usize>, String), Point>,
}

impl BuilderSession {
    pub fn new(query: SelectQuery) -> Self {
        Self {
            query,
            layer_path: Vec::new(),
            objects: Vec::new(),
            detail: HashMap::new(),
            catalog_loaded: false,
            loading: false,
            load_error: None,
            generation: 0,
            positions: HashMap::new(),
        }
    }

    pub fn current_layer(&self) -> &Layer {
        let mut layer = &self.query.root;
        for &ix in &self.layer_path {
            match layer.items.get(ix) {
                Some(FromItem::Subquery { query, .. }) => layer = &query.root,
                _ => return layer,
            }
        }
        layer
    }

    /// SQL model used for execution and editor text: tables missing from a loaded
    /// catalog are omitted together with their cascading joins, fields and conditions
    /// (71 §5), while `self.query` keeps the card visible for inspection/removal.
    pub fn sql_query(&self) -> SelectQuery {
        if !self.catalog_loaded {
            return self.query.clone();
        }
        let mut out = self.query.clone();
        fn strip(layer: &mut Layer, objects: &[ObjectMeta]) {
            let missing: Vec<usize> = layer
                .items
                .iter()
                .enumerate()
                .filter_map(|(ix, item)| match item {
                    FromItem::Table(t) => {
                        let present = objects.iter().any(|o| {
                            o.name == t.name
                                && (t.schema.is_none()
                                    || o.schema.as_deref() == t.schema.as_deref())
                        });
                        if present { None } else { Some(ix) }
                    }
                    _ => None,
                })
                .collect();
            for ix in missing.into_iter().rev() {
                layer.remove_item(ix);
            }
            for item in &mut layer.items {
                if let FromItem::Subquery { query, .. } = item {
                    strip(&mut query.root, objects);
                }
            }
        }
        strip(&mut out.root, &self.objects);
        out
    }

    pub fn sql_is_runnable(&self, d: &dyn Dialect) -> bool {
        self.sql_query().is_runnable(d)
    }

    pub fn with_current_layer_mut<R>(&mut self, f: impl FnOnce(&mut Layer) -> R) -> R {
        fn go<R, F: FnOnce(&mut Layer) -> R>(layer: &mut Layer, path: &[usize], f: F) -> R {
            let Some((&ix, rest)) = path.split_first() else {
                return f(layer);
            };
            match layer.items.get_mut(ix) {
                Some(FromItem::Subquery { query, .. }) => go(&mut query.root, rest, f),
                _ => f(layer),
            }
        }
        go(&mut self.query.root, &self.layer_path, f)
    }

    /// Breadcrumb segments from root to current layer; `None` is the root segment
    /// (localized by UI), `Some` carries the subquery alias.
    pub fn item_index_by_key(&self, key: &str) -> Option<usize> {
        self.current_layer()
            .items
            .iter()
            .position(|i| i.effective_name().eq_ignore_ascii_case(key))
    }

    pub fn clamp_layer_path(&mut self) {
        while self.breadcrumb().len() < self.layer_path.len() + 1 {
            self.layer_path.pop();
        }
    }

    pub fn with_layer_mut_at<R>(
        &mut self,
        path: &[usize],
        f: impl FnOnce(&mut Layer) -> R,
    ) -> Option<R> {
        fn go<R, F: FnOnce(&mut Layer) -> R>(
            layer: &mut Layer,
            path: &[usize],
            f: Option<F>,
        ) -> Option<R> {
            let Some((&ix, rest)) = path.split_first() else {
                return f.map(|func| func(layer));
            };
            match layer.items.get_mut(ix) {
                Some(FromItem::Subquery { query, .. }) => go(&mut query.root, rest, f),
                _ => None,
            }
        }
        go(&mut self.query.root, path, Some(f))
    }

    /// Formatted SQL of the current subquery layer taken from the canonical model
    /// (`layer_path` indices always address `self.query`, unaffected by missing-table stripping).
    pub fn current_layer_preview_sql(&self, d: &dyn Dialect) -> String {
        fn layer_at<'a>(mut layer: &'a Layer, path: &[usize]) -> &'a Layer {
            for &ix in path {
                match layer.items.get(ix) {
                    Some(FromItem::Subquery { query, .. }) => layer = &query.root,
                    _ => return layer,
                }
            }
            layer
        }
        layer_at(&self.query.root, &self.layer_path).to_sql(d)
    }

    pub fn breadcrumb(&self) -> Vec<Option<String>> {
        let mut out = vec![None];
        let mut layer = &self.query.root;
        for &ix in &self.layer_path {
            match layer.items.get(ix) {
                Some(FromItem::Subquery { alias, query, .. }) => {
                    out.push(Some(alias.clone()));
                    layer = &query.root;
                }
                _ => break,
            }
        }
        out
    }

    pub fn enter_subquery(&mut self, item_index: usize) -> bool {
        if matches!(
            self.current_layer().items.get(item_index),
            Some(FromItem::Subquery { .. })
        ) {
            self.layer_path.push(item_index);
            true
        } else {
            false
        }
    }

    pub fn go_to_layer_depth(&mut self, depth: usize) {
        self.layer_path.truncate(depth.min(self.layer_path.len()));
    }

    /// Auto-joins newly added table item `item_index` to existing tables by cached
    /// foreign keys (both directions, composite column pairs grouped per FK table; 71 §3).
    pub fn apply_auto_fk_for_item(&mut self, d: &dyn Dialect, item_index: usize) -> usize {
        let Some(FromItem::Table(t)) = self.current_layer().items.get(item_index) else {
            return 0;
        };
        let (new_key, new_name) = (
            self.current_layer().items[item_index].effective_name(),
            t.name.clone(),
        );
        let Some(new_meta) = self.object_detail(t.schema.as_deref(), &new_name) else {
            return 0;
        };
        let new_meta = new_meta.clone();
        let others: Vec<(String, String, String)> = self
            .current_layer()
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                FromItem::Table(ot) if i != item_index => Some((
                    item.effective_name(),
                    ot.name.clone(),
                    ot.schema.clone().unwrap_or_default(),
                )),
                _ => None,
            })
            .collect();
        let mut planned: Vec<PlannedAutoFk> = Vec::new();
        for (other_key, other_table, other_schema) in others {
            let fwd = new_meta.fk_pairs_to(&other_table);
            if !fwd.is_empty() {
                planned.push((new_key.clone(), other_key.clone(), fwd));
            }
            if let Some(other_meta) = self.detail.values().find(|m| {
                m.name == other_table
                    && (other_schema.is_empty()
                        || m.schema.as_deref() == Some(other_schema.as_str()))
            }) {
                let rev = other_meta.fk_pairs_to(&new_name);
                if !rev.is_empty() {
                    planned.push((other_key.clone(), new_key.clone(), rev));
                }
            }
        }
        let mut added = 0;
        self.with_current_layer_mut(|layer| {
            for (ak, bk, pairs) in planned {
                if !layer.has_join_between(&ak, &bk) && layer.add_pair_join(d, &ak, &bk, &pairs) {
                    added += 1;
                }
            }
            added
        })
    }

    pub fn invalidate_catalog(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
    }

    pub fn store_object_detail(&mut self, meta: ObjectMeta) {
        self.detail
            .insert(table_cache_key(meta.schema.as_deref(), &meta.name), meta);
    }

    pub fn object_detail(&self, schema: Option<&str>, name: &str) -> Option<&ObjectMeta> {
        self.detail.get(&table_cache_key(schema, name))
    }

    /// Columns shown on a card for item `item_index` of the current layer, plus
    /// whether a loaded catalog says the table is missing (71 §5).
    pub fn item_columns(&self, item_index: usize) -> (Vec<FieldInfo>, bool) {
        match self.current_layer().items.get(item_index) {
            Some(FromItem::Table(t)) => {
                let missing = self.catalog_loaded
                    && !self.objects.iter().any(|o| {
                        o.name == t.name
                            && (t.schema.is_none() || o.schema.as_deref() == t.schema.as_deref())
                    });
                let cols = self
                    .object_detail(t.schema.as_deref(), &t.name)
                    .map(|m| m.columns.clone())
                    .unwrap_or_default();
                (cols, missing)
            }
            Some(FromItem::Subquery { query, .. }) => (subquery_output_fields(query), false),
            Some(FromItem::Expr { sql, alias }) => {
                let label = alias
                    .clone()
                    .filter(|a| !a.trim().is_empty())
                    .unwrap_or_else(|| sql.trim().to_string());
                (vec![FieldInfo::new(label, "")], false)
            }
            None => (Vec::new(), false),
        }
    }

    pub fn position_for(&self, item_index: usize) -> Point {
        let key_name = self
            .current_layer()
            .items
            .get(item_index)
            .map(|i| i.effective_name());
        if let Some(name) = &key_name
            && let Some(p) = self.positions.get(&(self.layer_path.clone(), name.clone()))
        {
            return *p;
        }
        let col = (item_index % 3) as f32;
        let row = (item_index / 3) as f32;
        Point::new(40.0 + col * 270.0, 40.0 + row * 280.0)
    }

    pub fn set_position(&mut self, item_index: usize, point: Point) {
        if let Some(item) = self.current_layer().items.get(item_index) {
            self.positions
                .insert((self.layer_path.clone(), item.effective_name()), point);
        }
    }

    pub fn item_view_id(item_index: usize) -> u64 {
        item_index as u64 + 1
    }

    pub fn conn_view_id(join_index: usize) -> u64 {
        CONN_VIEW_ID_BASE + join_index as u64
    }

    pub fn item_index_from_view(id: u64) -> Option<usize> {
        if id == 0 || id >= CONN_VIEW_ID_BASE {
            None
        } else {
            Some((id - 1) as usize)
        }
    }

    pub fn join_index_from_view(id: u64) -> Option<usize> {
        if id < CONN_VIEW_ID_BASE {
            None
        } else {
            Some((id - CONN_VIEW_ID_BASE) as usize)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::model::{ConditionValue, Operator};

    #[test]
    fn layer_navigation_breadcrumb_and_item_columns() {
        let mut inner = SelectQuery::default();
        inner.root.select = vec![
            SelectItem {
                expr: ExprRef::Column {
                    table: None,
                    name: "id".into(),
                },
                alias: Some("sub_id".into()),
                aggregate: None,
            },
            SelectItem {
                expr: ExprRef::Expr("COUNT(*)".into()),
                alias: Some("cnt".into()),
                aggregate: None,
            },
        ];
        let mut s = BuilderSession::new(SelectQuery::default());
        s.query.root.items.push(FromItem::Subquery {
            query: Box::new(inner),
            alias: "sq".into(),
        });
        assert_eq!(s.breadcrumb(), vec![None]);
        assert!(s.enter_subquery(0));
        assert_eq!(s.breadcrumb(), vec![None, Some("sq".into())]);
        let (_, missing) = s.item_columns(0);
        assert!(!missing);
        s.go_to_layer_depth(0);
        let (sub_cols, _) = s.item_columns(0);
        assert_eq!(
            sub_cols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            vec!["sub_id", "cnt"]
        );
        s.go_to_layer_depth(0);
        assert_eq!(s.layer_path, Vec::<usize>::new());
    }

    #[test]
    fn catalog_filter_fk_pairing_missing_and_positions() {
        let mut s = BuilderSession::new(SelectQuery::default());
        s.objects = vec![
            ObjectMeta::stub("orders", false, None, None),
            ObjectMeta::stub("customers", false, None, None),
            ObjectMeta::stub("order_view", true, None, None),
        ];
        assert_eq!(filter_object_indices(&s.objects, "ORD"), vec![0, 2]);
        assert_eq!(filter_object_indices(&s.objects, "VIEW"), vec![2]);
        assert_eq!(filter_object_indices(&s.objects, "  "), vec![0, 1, 2]);

        let mut customers = ObjectMeta::stub("customers", false, None, None);
        customers.foreign_keys = vec![
            FkInfo {
                column: "cid".into(),
                ref_schema: Some("main".into()),
                ref_table: "regions".into(),
                ref_column: "id".into(),
            },
            FkInfo {
                column: "rid".into(),
                ref_schema: None,
                ref_table: "regions".into(),
                ref_column: "rid".into(),
            },
            FkInfo {
                column: "uid".into(),
                ref_schema: None,
                ref_table: "users".into(),
                ref_column: "id".into(),
            },
        ];
        assert_eq!(
            customers.fk_pairs_to("regions"),
            vec![
                ("cid".to_string(), "id".to_string()),
                ("rid".to_string(), "rid".to_string())
            ]
        );

        // Composite FK condition uses Operator/ConditionValue cleanly with typed refs.
        let cond = crate::builder::model::Condition {
            not: false,
            left: ExprRef::Column {
                table: Some("a".into()),
                name: "x".into(),
            },
            op: Operator::Eq,
            value: ConditionValue::Text("b.y".into()),
            connector: crate::builder::model::Connector::And,
            open: 0,
            close: 0,
        };
        let _ = cond;

        s.catalog_loaded = true;
        let mut o = ObjectMeta::stub("orders", false, None, None);
        o.columns = vec![FieldInfo::new("id", "INTEGER")];
        o.detail_loaded = true;
        s.store_object_detail(o);
        s.query
            .root
            .items
            .push(FromItem::Table(crate::builder::model::TableRef {
                database: None,
                schema: None,
                name: "orders".into(),
                alias: None,
            }));
        s.query
            .root
            .items
            .push(FromItem::Table(crate::builder::model::TableRef {
                database: None,
                schema: None,
                name: "gone".into(),
                alias: Some("g".into()),
            }));
        let (cols, missing0) = s.item_columns(0);
        assert_eq!(cols.len(), 1);
        assert!(!missing0);
        let (_, missing1) = s.item_columns(1);
        assert!(
            missing1,
            "table absent from loaded catalog is flagged missing"
        );

        let p = Point::new(123.0, 456.0);
        s.set_position(1, p);
        assert_eq!(s.position_for(1), p);
        assert_ne!(s.position_for(1), Point::new(0.0, 0.0));

        let vi = BuilderSession::item_view_id(2);
        let vc = BuilderSession::conn_view_id(2);
        assert_eq!(BuilderSession::item_index_from_view(vi), Some(2));
        assert_eq!(BuilderSession::item_index_from_view(vc), None);
        assert_eq!(BuilderSession::join_index_from_view(vc), Some(2));
    }

    #[test]
    fn auto_fk_joins_forward_and_reverse_without_duplicates() {
        use crate::builder::model::{JoinCondition, TableRef};
        let d = naviduck_mysql::MysqlDialect;
        let tbl = |name: &str| {
            FromItem::Table(TableRef {
                database: None,
                schema: None,
                name: name.into(),
                alias: None,
            })
        };
        let child_meta = || {
            let mut c = ObjectMeta::stub("child", false, None, None);
            c.foreign_keys = vec![
                FkInfo {
                    column: "p1".into(),
                    ref_schema: None,
                    ref_table: "parent".into(),
                    ref_column: "id1".into(),
                },
                FkInfo {
                    column: "p2".into(),
                    ref_schema: None,
                    ref_table: "parent".into(),
                    ref_column: "id2".into(),
                },
            ];
            c.columns = vec![FieldInfo::new("p1", "INT"), FieldInfo::new("other", "INT")];
            c.detail_loaded = true;
            c
        };

        // Forward: child added after parent; child FK points to parent (2-column composite).
        let mut fwd = BuilderSession::new(SelectQuery::default());
        fwd.query.root.items.push(tbl("parent"));
        fwd.query.root.items.push(tbl("child"));
        fwd.store_object_detail(child_meta());
        fwd.store_object_detail(ObjectMeta::stub("parent", false, None, None));
        assert_eq!(fwd.apply_auto_fk_for_item(&d, 1), 1);
        assert_eq!(
            fwd.apply_auto_fk_for_item(&d, 1),
            0,
            "idempotent when join exists"
        );
        let Some(JoinCondition::On(conds)) = &fwd.query.root.joins[0].condition else {
            panic!("ON conditions");
        };
        assert_eq!(conds.len(), 2, "composite FK has both equality conditions");
        assert!(fwd.query.is_runnable(&d), "{:?}", fwd.query.problems(&d));

        // Reverse: parent added after child; existing child's FK references new parent.
        let mut rev = BuilderSession::new(SelectQuery::default());
        rev.query.root.items.push(tbl("child"));
        rev.query.root.items.push(tbl("parent"));
        rev.store_object_detail(child_meta());
        rev.store_object_detail(ObjectMeta::stub("parent", false, None, None));
        assert_eq!(
            rev.apply_auto_fk_for_item(&d, 1),
            1,
            "reverse FK direction joins"
        );
        assert_eq!(rev.apply_auto_fk_for_item(&d, 1), 0);
        assert!(rev.query.is_runnable(&d), "{:?}", rev.query.problems(&d));

        let mut cols = vec![FieldInfo::new("p1", "INT"), FieldInfo::new("z", "INT")];
        mark_fk_flags(&mut cols, &child_meta().foreign_keys);
        assert!(cols[0].is_fk && !cols[1].is_fk);
    }

    #[test]
    fn limit_input_parser_and_missing_table_sql_omission() {
        assert_eq!(parse_limit_inputs("", ""), (None, false));
        assert_eq!(
            parse_limit_inputs("10", ""),
            (
                Some(Limit {
                    limit: Some(10),
                    offset: None
                }),
                false
            )
        );
        assert_eq!(
            parse_limit_inputs("10", "5"),
            (
                Some(Limit {
                    limit: Some(10),
                    offset: Some(5)
                }),
                false
            )
        );
        for (l, o) in [
            ("", "5"),
            ("-1", ""),
            ("abc", ""),
            ("999999999999999999999999", ""),
            ("10", "-2"),
        ] {
            let (limit, invalid) = parse_limit_inputs(l, o);
            assert_eq!(limit, None, "invalid input writes no limit: {l}/{o}");
            assert!(invalid);
        }

        let d = naviduck_mysql::MysqlDialect;
        let tbl = |name: &str| {
            FromItem::Table(crate::builder::model::TableRef {
                database: None,
                schema: None,
                name: name.into(),
                alias: None,
            })
        };
        let mut s = BuilderSession::new(SelectQuery::default());
        s.query.root.items.push(tbl("kept"));
        s.query.root.items.push(tbl("gone_table"));
        s.query
            .root
            .select
            .push(crate::builder::model::SelectItem::column(
                Some("kept"),
                "id",
            ));
        s.query
            .root
            .select
            .push(crate::builder::model::SelectItem::column(
                Some("gone_table"),
                "name",
            ));
        s.query.root.joins.push(crate::builder::model::Join {
            left: "kept".into(),
            right: "gone_table".into(),
            kind: crate::builder::model::JoinKind::Inner,
            condition: Some(crate::builder::model::JoinCondition::On(vec![
                crate::builder::model::Condition::eq(
                    ExprRef::Column {
                        table: Some("kept".into()),
                        name: "id".into(),
                    },
                    "1",
                ),
            ])),
        });
        // Catalog not loaded yet -> keeps both items.
        assert_eq!(s.sql_query().root.items.len(), 2);
        s.objects = vec![ObjectMeta::stub("kept", false, None, None)];
        s.catalog_loaded = true;
        let sql_q = s.sql_query();
        assert_eq!(
            sql_q.root.items.len(),
            1,
            "missing table omitted from SQL model"
        );
        assert!(sql_q.root.joins.is_empty(), "join to missing table removed");
        assert_eq!(
            sql_q.root.select.len(),
            1,
            "fields of missing table removed"
        );
        assert_eq!(
            s.query.root.items.len(),
            2,
            "in-memory cards still show missing item for removal"
        );
        assert!(s.sql_is_runnable(&d), "{:?}", sql_q.problems(&d));
    }

    #[test]
    fn current_layer_preview_ignores_missing_table_index_shift() {
        let d = naviduck_mysql::MysqlDialect;
        let tbl = |name: &str| {
            FromItem::Table(crate::builder::model::TableRef {
                database: None,
                schema: None,
                name: name.into(),
                alias: None,
            })
        };
        let mut inner_q = SelectQuery {
            root: crate::builder::model::Layer {
                items: vec![tbl("child")],
                select: vec![crate::builder::model::SelectItem::column(None, "id")],
                ..crate::builder::model::Layer::default()
            },
        };
        inner_q.root.select[0] = crate::builder::model::SelectItem::column(Some("child"), "id");
        let mut s = BuilderSession::new(SelectQuery::default());
        // Missing table first, then subquery at original index 1 -> after stripping index becomes 0.
        s.query.root.items.push(tbl("missing_first"));
        s.query.root.items.push(FromItem::Subquery {
            query: Box::new(inner_q),
            alias: "sq".into(),
        });
        s.objects = vec![ObjectMeta::stub("child", false, None, None)];
        s.catalog_loaded = true;
        s.layer_path = vec![1];
        assert!(s.sql_query().root.items.len() == 1);
        let prev = s.current_layer_preview_sql(&d);
        assert!(
            prev.contains("child") && !prev.contains("sq"),
            "preview targets real subquery layer: {prev}"
        );
    }
}
