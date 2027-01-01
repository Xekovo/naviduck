//! Real-time live database structure snapshot loader, structural diff engine,
//! FK-topological deployment planner, and baseline verification (`F-XFER-003`,
//! `80-data-transfer-sync.md` §7.3).
//!
//! Pure logic and driver-trait layer with zero GPUI dependencies.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use naviduck_db::{DbResult, Relational};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{IdentifierCase, StructureCompareOptions};
use naviduck_sql::TableOptionStyle;
use naviduck_sql::definition::{
    DefinitionDraft, DefinitionKind, rename_created_object_name, routine_definition_kind,
};
use naviduck_sql::dialect::{Dialect, strip_definer};
use naviduck_sql::span::{self, SpanKind};

use crate::object_design;
use crate::table_design::{
    self, ColumnProperty, DesignColumn, EntryKind, TableDesign, TableSnapshot, column_properties,
    edit_column, edit_table_option, parse_entry, table_option,
};

/// Object category tracked by live Structure Synchronization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SchemaItemKind {
    Table,
    View,
    Function,
    Procedure,
    Sequence,
    Event,
    Trigger,
    Index,
}

impl SchemaItemKind {
    pub fn key_prefix(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::View => "view",
            Self::Function => "function",
            Self::Procedure => "procedure",
            Self::Sequence => "sequence",
            Self::Event => "event",
            Self::Trigger => "trigger",
            Self::Index => "index",
        }
    }

    pub fn group_order(self) -> usize {
        match self {
            Self::Table => 0,
            Self::View => 1,
            Self::Function => 2,
            Self::Procedure => 3,
            Self::Sequence => 4,
            Self::Event => 5,
            Self::Trigger => 6,
            Self::Index => 7,
        }
    }

    pub fn definition_kind(self) -> Option<DefinitionKind> {
        Some(match self {
            Self::Table => return None,
            Self::View => DefinitionKind::View,
            Self::Function => DefinitionKind::Function,
            Self::Procedure => DefinitionKind::Procedure,
            Self::Sequence => DefinitionKind::Sequence,
            Self::Event => DefinitionKind::Event,
            Self::Trigger => DefinitionKind::Trigger,
            Self::Index => DefinitionKind::Index,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SchemaDiffOp {
    Create,
    Modify,
    Delete,
    Same,
}

impl SchemaDiffOp {
    pub fn group_order(self) -> usize {
        match self {
            Self::Create => 0,
            Self::Modify => 1,
            Self::Delete => 2,
            Self::Same => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemaSubOp {
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaSubItemDiff {
    pub label: String,
    pub op: SchemaSubOp,
    pub source_detail: String,
    pub target_detail: String,
}

#[derive(Clone, Debug)]
pub struct LiveTableSnapshot {
    pub name: String,
    pub design: TableDesign,
    pub snapshot: Option<TableSnapshot>,
    pub ddl: String,
    pub comment: Option<String>,
    pub parse_error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LiveDdlObject {
    pub kind: SchemaItemKind,
    pub name: String,
    pub match_key: String,
    pub ddl: String,
    pub error: Option<String>,
    pub ambiguous: bool,
    pub sequence_last_value: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct LiveSchemaSnapshot {
    pub database: String,
    pub schema: String,
    pub tables: Vec<LiveTableSnapshot>,
    pub objects: Vec<LiveDdlObject>,
}

#[derive(Clone, Debug)]
pub struct SchemaDiffItem {
    pub key: String,
    pub kind: SchemaItemKind,
    pub name: String,
    pub op: SchemaDiffOp,
    pub selected: bool,
    pub selectable: bool,
    pub ambiguous: bool,
    pub parse_error: Option<String>,
    pub warning: Option<String>,
    pub source_ddl: String,
    pub target_ddl: String,
    pub sub_items: Vec<SchemaSubItemDiff>,
    pub statements: Vec<String>,
    pub target_baseline_hash: Option<String>,
    pub source_table: Option<LiveTableSnapshot>,
    pub target_table: Option<LiveTableSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaDeployStep {
    pub item_key: String,
    pub object_name: String,
    pub kind: SchemaItemKind,
    pub op: SchemaDiffOp,
    pub sql: String,
}

#[derive(Clone, Debug, Default)]
pub struct SchemaDiffPlan {
    pub items: Vec<SchemaDiffItem>,
    pub steps: Vec<SchemaDeployStep>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaselineChange {
    pub key: String,
    pub kind: SchemaItemKind,
    pub name: String,
    pub reason: String,
}

/// Evaluates whether identifier matching is case-sensitive under `opts` for `dialect`.
pub fn is_case_sensitive(opts: &StructureCompareOptions, dialect: &dyn Dialect) -> bool {
    match opts.identifier_case {
        IdentifierCase::Ignore => false,
        IdentifierCase::Respect => true,
        IdentifierCase::ServerDefault => {
            dialect.features().folds_unquoted || dialect.features().folds_unquoted_upper
        }
    }
}

fn norm_ident(name: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        name.to_string()
    } else {
        name.to_ascii_lowercase()
    }
}

fn stable_hash(text: &str) -> String {
    // Deterministic FNV-1a 64-bit fingerprint for concurrent baseline drift detection.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn table_baseline_hash(tbl: &LiveTableSnapshot) -> String {
    if let Some(snap) = &tbl.snapshot {
        let ser = serde_json::to_string(snap).unwrap_or_else(|_| tbl.ddl.clone());
        stable_hash(&ser)
    } else {
        stable_hash(&tbl.ddl)
    }
}

/// Loads live table and non-table metadata snapshots from `rel` for `scope`.
///
/// Returns `Ok(None)` when `cancel` is triggered before completion.
#[allow(clippy::too_many_arguments)]
pub async fn load_live_snapshot(
    rel: &mut dyn Relational,
    scope: &Scope,
    opts: &StructureCompareOptions,
    driver_name: &str,
    server_version: &str,
    include_system: bool,
    cancel: &AtomicBool,
    on_progress: &mut (dyn FnMut(String) + Send),
) -> DbResult<Option<LiveSchemaSnapshot>> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let d = rel.dialect();
    if let Some(sql) = d.prepare_database_sql(&scope.database) {
        rel.execute(&sql).await?;
    }
    if let Some(schema) = scope.schema.as_deref().or(d.default_schema())
        && let Some(sql) = d.set_search_path_sql(schema)
    {
        rel.execute(&sql).await?;
    }

    let mut snap = LiveSchemaSnapshot {
        database: scope.database.clone(),
        schema: scope.schema.clone().unwrap_or_default(),
        tables: Vec::new(),
        objects: Vec::new(),
    };

    if opts.tables {
        let table_objs = rel.list_objects(scope, ObjectKind::Table).await?;
        for obj in table_objs {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if !include_system && d.is_system_object(&obj.name) {
                continue;
            }
            on_progress(obj.name.clone());
            match table_design::load(rel, scope, &obj.name).await {
                Ok(ts) => {
                    let comment =
                        (!ts.design.comment.is_empty()).then(|| ts.design.comment.clone());
                    let ddl = ts.ddl.clone();
                    let design = ts.design.clone();
                    snap.tables.push(LiveTableSnapshot {
                        name: obj.name,
                        design,
                        snapshot: Some(ts),
                        ddl,
                        comment,
                        parse_error: None,
                    });
                }
                Err(err) => {
                    let mut blank = TableDesign::blank(d.as_ref());
                    blank.name = obj.name.clone();
                    snap.tables.push(LiveTableSnapshot {
                        name: obj.name,
                        design: blank,
                        snapshot: None,
                        ddl: String::new(),
                        comment: None,
                        parse_error: Some(err.to_string()),
                    });
                }
            }
        }
    }

    let case_sensitive = is_case_sensitive(opts, d.as_ref());

    if opts.views && d.object_kinds().contains(&ObjectKind::View) {
        let views = rel.list_objects(scope, ObjectKind::View).await?;
        for obj in views {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if !include_system && d.is_system_object(&obj.name) {
                continue;
            }
            on_progress(obj.name.clone());
            let (ddl, error) = match rel.object_ddl(scope, ObjectKind::View, &obj.name).await {
                Ok(ddl) if !ddl.trim().is_empty() => (ddl, None),
                Ok(_) => (String::new(), Some("Empty view DDL returned.".into())),
                Err(e) => (String::new(), Some(e.to_string())),
            };
            snap.objects.push(LiveDdlObject {
                kind: SchemaItemKind::View,
                match_key: norm_ident(&obj.name, case_sensitive),
                name: obj.name,
                ddl,
                error,
                ambiguous: false,
                sequence_last_value: None,
            });
        }
    }

    if opts.functions && d.object_kinds().contains(&ObjectKind::Function) {
        let funcs = rel.list_objects(scope, ObjectKind::Function).await?;
        let mut name_counts: HashMap<String, usize> = HashMap::new();
        for obj in &funcs {
            if !include_system && d.is_system_object(&obj.name) {
                continue;
            }
            *name_counts
                .entry(norm_ident(&obj.name, case_sensitive))
                .or_insert(0) += 1;
        }
        for (idx, obj) in funcs.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if !include_system && d.is_system_object(&obj.name) {
                continue;
            }
            on_progress(obj.name.clone());
            let base_key = norm_ident(&obj.name, case_sensitive);
            let is_overloaded = name_counts.get(&base_key).copied().unwrap_or(0) > 1;
            let args_prop = obj
                .properties
                .iter()
                .find(|(k, _)| k == "arguments")
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            let type_prop = obj
                .properties
                .iter()
                .find(|(k, _)| k == "type")
                .map(|(_, v)| v.as_str());

            let (ddl, mut error) =
                match rel.object_ddl(scope, ObjectKind::Function, &obj.name).await {
                    Ok(ddl) if !ddl.trim().is_empty() => (ddl, None),
                    Ok(_) => (String::new(), Some("Empty routine DDL returned.".into())),
                    Err(e) => (String::new(), Some(e.to_string())),
                };

            let item_kind = if let Some(tp) = type_prop {
                if tp.eq_ignore_ascii_case("PROCEDURE") {
                    SchemaItemKind::Procedure
                } else {
                    SchemaItemKind::Function
                }
            } else if routine_definition_kind(&ddl, d.lex()) == DefinitionKind::Procedure {
                SchemaItemKind::Procedure
            } else {
                SchemaItemKind::Function
            };

            let match_key = if is_overloaded {
                if error.is_none() {
                    error = Some(
                        "Overloaded routines with identical names cannot be disambiguated safely."
                            .into(),
                    );
                }
                if !args_prop.is_empty() {
                    format!("{base_key}({args_prop})")
                } else {
                    format!("{base_key}#{idx}")
                }
            } else {
                base_key
            };

            snap.objects.push(LiveDdlObject {
                kind: item_kind,
                name: obj.name,
                match_key,
                ddl,
                error,
                ambiguous: is_overloaded,
                sequence_last_value: None,
            });
        }
    }

    if opts.sequences && d.lists_kind(ObjectKind::Sequence, driver_name, server_version) {
        let seqs = rel.list_objects(scope, ObjectKind::Sequence).await?;
        for obj in seqs {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if !include_system && d.is_system_object(&obj.name) {
                continue;
            }
            on_progress(obj.name.clone());
            let (ddl, error) = match rel.object_ddl(scope, ObjectKind::Sequence, &obj.name).await {
                Ok(ddl) if !ddl.trim().is_empty() => (ddl, None),
                Ok(_) => (String::new(), Some("Empty sequence DDL returned.".into())),
                Err(e) => (String::new(), Some(e.to_string())),
            };
            let last_val = if opts.sequence_last_value && error.is_none() {
                if let Some(q) = d.sequence_last_value_sql(scope, &obj.name) {
                    rel.execute(&q)
                        .await
                        .ok()
                        .and_then(|sets| {
                            sets.into_iter()
                                .flat_map(|s| s.rows)
                                .next()
                                .and_then(|r| r.first().cloned().flatten())
                        })
                        .and_then(|v| v.trim().parse::<i64>().ok())
                } else {
                    None
                }
            } else {
                None
            };
            snap.objects.push(LiveDdlObject {
                kind: SchemaItemKind::Sequence,
                match_key: norm_ident(&obj.name, case_sensitive),
                name: obj.name,
                ddl,
                error,
                ambiguous: false,
                sequence_last_value: last_val,
            });
        }
    }

    if opts.events && d.object_kinds().contains(&ObjectKind::Event) {
        let events = rel.list_objects(scope, ObjectKind::Event).await?;
        for obj in events {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if !include_system && d.is_system_object(&obj.name) {
                continue;
            }
            on_progress(obj.name.clone());
            let (ddl, error) = match rel.object_ddl(scope, ObjectKind::Event, &obj.name).await {
                Ok(ddl) if !ddl.trim().is_empty() => (ddl, None),
                Ok(_) => (String::new(), Some("Empty event DDL returned.".into())),
                Err(e) => (String::new(), Some(e.to_string())),
            };
            snap.objects.push(LiveDdlObject {
                kind: SchemaItemKind::Event,
                match_key: norm_ident(&obj.name, case_sensitive),
                name: obj.name,
                ddl,
                error,
                ambiguous: false,
                sequence_last_value: None,
            });
        }
    }

    // Standalone indexes are only compared independently when table comparison is off,
    // avoiding duplicate CREATE INDEX generation when tables already manage their indexes.
    if !opts.tables && opts.indexes && d.object_kinds().contains(&ObjectKind::Index) {
        let indexes = rel.list_objects(scope, ObjectKind::Index).await?;
        for obj in indexes {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if !include_system && d.is_system_object(&obj.name) {
                continue;
            }
            on_progress(obj.name.clone());
            let (ddl, error) = match rel.object_ddl(scope, ObjectKind::Index, &obj.name).await {
                Ok(ddl) if !ddl.trim().is_empty() => (ddl, None),
                Ok(_) => (String::new(), Some("Empty index DDL returned.".into())),
                Err(e) => (String::new(), Some(e.to_string())),
            };
            snap.objects.push(LiveDdlObject {
                kind: SchemaItemKind::Index,
                match_key: norm_ident(&obj.name, case_sensitive),
                name: obj.name,
                ddl,
                error,
                ambiguous: false,
                sequence_last_value: None,
            });
        }
    }

    Ok(Some(snap))
}

/// Compares two live schema snapshots and builds ordered deployment steps.
pub fn diff_live_snapshots(
    source: &LiveSchemaSnapshot,
    target: &LiveSchemaSnapshot,
    target_scope: &Scope,
    source_dialect: &dyn Dialect,
    target_dialect: &dyn Dialect,
    opts: &StructureCompareOptions,
    occupied_sqlite_tables: &[String],
) -> SchemaDiffPlan {
    let case_sensitive = is_case_sensitive(opts, target_dialect);
    let mut items = Vec::new();

    if opts.tables {
        let mut target_map: HashMap<String, &LiveTableSnapshot> = HashMap::new();
        for t in &target.tables {
            target_map.insert(norm_ident(&t.name, case_sensitive), t);
        }
        let mut seen = HashSet::new();

        for src in &source.tables {
            let key = norm_ident(&src.name, case_sensitive);
            if let Some(&tgt) = target_map.get(&key) {
                seen.insert(key);
                items.push(diff_table(
                    Some(src),
                    Some(tgt),
                    target_scope,
                    target_dialect,
                    opts,
                    case_sensitive,
                    occupied_sqlite_tables,
                ));
            } else {
                items.push(diff_table(
                    Some(src),
                    None,
                    target_scope,
                    target_dialect,
                    opts,
                    case_sensitive,
                    occupied_sqlite_tables,
                ));
            }
        }

        for tgt in &target.tables {
            let key = norm_ident(&tgt.name, case_sensitive);
            if !seen.contains(&key) {
                items.push(diff_table(
                    None,
                    Some(tgt),
                    target_scope,
                    target_dialect,
                    opts,
                    case_sensitive,
                    occupied_sqlite_tables,
                ));
            }
        }
    }

    diff_non_table_objects(
        &source.objects,
        &target.objects,
        target_scope,
        source_dialect,
        target_dialect,
        opts,
        case_sensitive,
        &mut items,
    );

    let steps = rebuild_schema_deploy_steps(&items, target_dialect);
    SchemaDiffPlan { items, steps }
}

/// Recomputes ordered deployment steps from the currently checked items.
pub fn rebuild_schema_deploy_steps(
    items: &[SchemaDiffItem],
    dialect: &dyn Dialect,
) -> Vec<SchemaDeployStep> {
    let selected: Vec<&SchemaDiffItem> = items
        .iter()
        .filter(|it| it.selected && it.selectable && it.op != SchemaDiffOp::Same)
        .collect();
    let mut steps = Vec::new();

    // 1. Drop non-table objects first (deterministic reverse kind order, then name),
    //    then drop tables in reverse FK topological order (children before parents).
    let mut drop_non_tables: Vec<&SchemaDiffItem> = selected
        .iter()
        .copied()
        .filter(|it| it.op == SchemaDiffOp::Delete && it.kind != SchemaItemKind::Table)
        .collect();
    drop_non_tables.sort_by(|a, b| {
        b.kind
            .group_order()
            .cmp(&a.kind.group_order())
            .then_with(|| a.name.cmp(&b.name))
    });
    for it in drop_non_tables {
        push_item_steps(it, &mut steps);
    }

    let mut drop_tables: Vec<&SchemaDiffItem> = selected
        .iter()
        .copied()
        .filter(|it| it.op == SchemaDiffOp::Delete && it.kind == SchemaItemKind::Table)
        .collect();
    drop_tables.sort_by(|a, b| a.name.cmp(&b.name));
    for it in order_tables_by_fk(&drop_tables, dialect, true) {
        push_item_steps(it, &mut steps);
    }

    // 2. Create tables in FK topological order (parents before children), breaking any
    //    FK cycle by deferring forward-referencing FKs to ALTER TABLE ... ADD after creation.
    let mut create_tables: Vec<&SchemaDiffItem> = selected
        .iter()
        .copied()
        .filter(|it| it.op == SchemaDiffOp::Create && it.kind == SchemaItemKind::Table)
        .collect();
    create_tables.sort_by(|a, b| a.name.cmp(&b.name));
    let ordered_create = order_tables_by_fk(&create_tables, dialect, false);
    let pos_by_name: HashMap<String, usize> = ordered_create
        .iter()
        .enumerate()
        .map(|(i, it)| (it.name.to_ascii_lowercase(), i))
        .collect();
    let mut deferred_fks = Vec::new();
    let mut deferred_triggers = Vec::new();
    for (idx, it) in ordered_create.iter().enumerate() {
        let stmts = split_deferred_cycle_fks(it, &pos_by_name, idx, dialect, &mut deferred_fks);
        for sql in stmts {
            let step = SchemaDeployStep {
                item_key: it.key.clone(),
                object_name: it.name.clone(),
                kind: it.kind,
                op: it.op,
                sql,
            };
            if is_create_trigger_sql(&step.sql) {
                deferred_triggers.push(step);
            } else {
                steps.push(step);
            }
        }
    }
    steps.extend(deferred_fks);

    // 3. Modify tables in deterministic order.
    let mut modify_tables: Vec<&SchemaDiffItem> = selected
        .iter()
        .copied()
        .filter(|it| it.op == SchemaDiffOp::Modify && it.kind == SchemaItemKind::Table)
        .collect();
    modify_tables.sort_by(|a, b| a.name.cmp(&b.name));
    for it in modify_tables {
        for sql in &it.statements {
            let step = SchemaDeployStep {
                item_key: it.key.clone(),
                object_name: it.name.clone(),
                kind: it.kind,
                op: it.op,
                sql: sql.clone(),
            };
            if is_create_trigger_sql(&step.sql) {
                deferred_triggers.push(step);
            } else {
                steps.push(step);
            }
        }
    }

    // 4. Create / Modify non-table objects in deterministic kind + name order.
    let mut other_changes: Vec<&SchemaDiffItem> = selected
        .iter()
        .copied()
        .filter(|it| it.op != SchemaDiffOp::Delete && it.kind != SchemaItemKind::Table)
        .collect();
    other_changes.sort_by(|a, b| {
        a.kind
            .group_order()
            .cmp(&b.kind.group_order())
            .then_with(|| a.name.cmp(&b.name))
    });
    for it in other_changes {
        push_item_steps(it, &mut steps);
    }
    steps.extend(deferred_triggers);

    steps
}

fn is_create_trigger_sql(sql: &str) -> bool {
    let trimmed = sql.trim_start();
    let upper: String = trimmed
        .chars()
        .take(32)
        .collect::<String>()
        .to_ascii_uppercase();
    upper.starts_with("CREATE TRIGGER ")
        || upper.starts_with("CREATE OR REPLACE TRIGGER ")
        || upper.starts_with("CREATE CONSTRAINT TRIGGER ")
}

fn push_item_steps(it: &SchemaDiffItem, out: &mut Vec<SchemaDeployStep>) {
    for sql in &it.statements {
        out.push(SchemaDeployStep {
            item_key: it.key.clone(),
            object_name: it.name.clone(),
            kind: it.kind,
            op: it.op,
            sql: sql.clone(),
        });
    }
}

fn split_deferred_cycle_fks(
    it: &SchemaDiffItem,
    pos_by_name: &HashMap<String, usize>,
    my_idx: usize,
    dialect: &dyn Dialect,
    deferred_alters: &mut Vec<SchemaDeployStep>,
) -> Vec<String> {
    if dialect.features().rebuilds_tables || it.statements.is_empty() {
        return it.statements.clone();
    }
    let Some(src) = it.source_table.as_ref() else {
        return it.statements.clone();
    };
    let to_defer: Vec<String> = src
        .design
        .constraints
        .iter()
        .filter(|c| {
            parse_entry(c, dialect).is_some_and(|entry| {
                entry.kind == EntryKind::ForeignKey
                    && pos_by_name
                        .get(&entry.reference_table.to_ascii_lowercase())
                        .is_some_and(|&rp| rp > my_idx)
            })
        })
        .map(|c| c.trim().to_string())
        .collect();
    if to_defer.is_empty() {
        return it.statements.clone();
    }

    let stmt0 = &it.statements[0];
    let Some(open_idx) = stmt0.find(" (\n") else {
        return it.statements.clone();
    };
    let header = &stmt0[..open_idx];
    let Some(qualified_table) = header
        .strip_prefix("CREATE UNLOGGED TABLE ")
        .or_else(|| header.strip_prefix("CREATE TABLE "))
    else {
        return it.statements.clone();
    };
    let body_start = open_idx + 3;
    let Some(rel_close) = stmt0[body_start..].rfind("\n)") else {
        return it.statements.clone();
    };
    let body_end = body_start + rel_close;
    let body = &stmt0[body_start..body_end];
    let suffix = &stmt0[body_end..];
    let Some(first) = body.strip_prefix("  ") else {
        return it.statements.clone();
    };

    let mut kept_parts = Vec::new();
    let mut actually_deferred = Vec::new();
    for part in first.split(",\n  ") {
        let trimmed = part.trim();
        if to_defer.iter().any(|d| d == trimmed) {
            actually_deferred.push(trimmed.to_string());
        } else {
            kept_parts.push(part);
        }
    }
    if actually_deferred.is_empty() || kept_parts.is_empty() {
        return it.statements.clone();
    }

    for fk in actually_deferred {
        deferred_alters.push(SchemaDeployStep {
            item_key: it.key.clone(),
            object_name: it.name.clone(),
            kind: it.kind,
            op: it.op,
            sql: format!("ALTER TABLE {qualified_table} ADD {fk}"),
        });
    }

    let mut out = it.statements.clone();
    out[0] = format!("{header} (\n  {}{suffix}", kept_parts.join(",\n  "));
    out
}

fn order_tables_by_fk<'a>(
    items: &[&'a SchemaDiffItem],
    dialect: &dyn Dialect,
    reverse: bool,
) -> Vec<&'a SchemaDiffItem> {
    let n = items.len();
    if n <= 1 {
        return items.to_vec();
    }
    let name_to_ix: HashMap<String, usize> = items
        .iter()
        .enumerate()
        .map(|(i, it)| (it.name.to_ascii_lowercase(), i))
        .collect();
    let mut edges: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    let mut indegree = vec![0usize; n];
    for (child_ix, it) in items.iter().enumerate() {
        let design = it
            .source_table
            .as_ref()
            .or(it.target_table.as_ref())
            .map(|t| &t.design);
        let Some(design) = design else {
            continue;
        };
        for c in &design.constraints {
            if let Some(entry) = parse_entry(c, dialect)
                && entry.kind == EntryKind::ForeignKey
                && let Some(&parent_ix) =
                    name_to_ix.get(&entry.reference_table.to_ascii_lowercase())
                && parent_ix != child_ix
                && edges[parent_ix].insert(child_ix)
            {
                indegree[child_ix] += 1;
            }
        }
    }

    let mut ready: BTreeSet<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
    let mut ordered = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    while let Some(u) = ready.pop_first() {
        seen[u] = true;
        ordered.push(items[u]);
        for &v in &edges[u] {
            indegree[v] -= 1;
            if indegree[v] == 0 {
                ready.insert(v);
            }
        }
    }
    for (i, is_seen) in seen.iter().enumerate() {
        if !is_seen {
            ordered.push(items[i]);
        }
    }
    if reverse {
        ordered.reverse();
    }
    ordered
}

fn diff_table(
    source: Option<&LiveTableSnapshot>,
    target: Option<&LiveTableSnapshot>,
    target_scope: &Scope,
    dialect: &dyn Dialect,
    opts: &StructureCompareOptions,
    case_sensitive: bool,
    occupied_sqlite: &[String],
) -> SchemaDiffItem {
    let name = source
        .map(|s| s.name.clone())
        .or_else(|| target.map(|t| t.name.clone()))
        .unwrap_or_default();
    let key = format!(
        "schema_diff:{}:{}",
        SchemaItemKind::Table.key_prefix(),
        norm_ident(&name, case_sensitive)
    );
    let parse_error = source
        .and_then(|s| s.parse_error.clone())
        .or_else(|| target.and_then(|t| t.parse_error.clone()));
    let source_ddl = source.map(|s| s.ddl.clone()).unwrap_or_default();
    let target_ddl = target.map(|t| t.ddl.clone()).unwrap_or_default();
    let target_baseline_hash = target.map(table_baseline_hash);

    if let Some(err) = parse_error {
        let op = match (source, target) {
            (Some(_), None) => SchemaDiffOp::Create,
            (None, Some(_)) => SchemaDiffOp::Delete,
            _ => SchemaDiffOp::Modify,
        };
        return SchemaDiffItem {
            key,
            kind: SchemaItemKind::Table,
            name,
            op,
            selected: false,
            selectable: false,
            ambiguous: false,
            parse_error: Some(err),
            warning: None,
            source_ddl,
            target_ddl,
            sub_items: Vec::new(),
            statements: Vec::new(),
            target_baseline_hash,
            source_table: source.cloned(),
            target_table: target.cloned(),
        };
    }

    match (source, target) {
        (Some(src), None) => {
            let mut create_design = strip_unchecked_for_create(&src.design, dialect, opts);
            create_design.name = src.name.clone();
            match table_design::plan_with(
                dialect,
                target_scope,
                None,
                &create_design,
                occupied_sqlite,
            ) {
                Ok(statements) => {
                    let sub_items = src
                        .design
                        .columns
                        .iter()
                        .map(|c| SchemaSubItemDiff {
                            label: c.name.clone(),
                            op: SchemaSubOp::Added,
                            source_detail: c.definition.clone(),
                            target_detail: String::new(),
                        })
                        .collect();
                    SchemaDiffItem {
                        key,
                        kind: SchemaItemKind::Table,
                        name,
                        op: SchemaDiffOp::Create,
                        selected: true,
                        selectable: true,
                        ambiguous: false,
                        parse_error: None,
                        warning: None,
                        source_ddl,
                        target_ddl,
                        sub_items,
                        statements,
                        target_baseline_hash,
                        source_table: source.cloned(),
                        target_table: None,
                    }
                }
                Err(err) => SchemaDiffItem {
                    key,
                    kind: SchemaItemKind::Table,
                    name,
                    op: SchemaDiffOp::Create,
                    selected: false,
                    selectable: false,
                    ambiguous: false,
                    parse_error: Some(err.to_string()),
                    warning: None,
                    source_ddl,
                    target_ddl,
                    sub_items: Vec::new(),
                    statements: Vec::new(),
                    target_baseline_hash,
                    source_table: source.cloned(),
                    target_table: None,
                },
            }
        }
        (None, Some(tgt)) => {
            let drop_sql = dialect.drop_object_sql(
                target_scope,
                ObjectKind::Table,
                &tgt.name,
                true,
                opts.use_cascade,
            );
            let sub_items = tgt
                .design
                .columns
                .iter()
                .map(|c| SchemaSubItemDiff {
                    label: c.name.clone(),
                    op: SchemaSubOp::Removed,
                    source_detail: String::new(),
                    target_detail: c.definition.clone(),
                })
                .collect();
            match drop_sql {
                Some(sql) => SchemaDiffItem {
                    key,
                    kind: SchemaItemKind::Table,
                    name,
                    op: SchemaDiffOp::Delete,
                    selected: true,
                    selectable: true,
                    ambiguous: false,
                    parse_error: None,
                    warning: None,
                    source_ddl,
                    target_ddl,
                    sub_items,
                    statements: vec![sql],
                    target_baseline_hash,
                    source_table: None,
                    target_table: target.cloned(),
                },
                None => SchemaDiffItem {
                    key,
                    kind: SchemaItemKind::Table,
                    name,
                    op: SchemaDiffOp::Delete,
                    selected: false,
                    selectable: false,
                    ambiguous: false,
                    parse_error: None,
                    warning: Some("Target dialect cannot generate DROP TABLE.".into()),
                    source_ddl,
                    target_ddl,
                    sub_items,
                    statements: Vec::new(),
                    target_baseline_hash,
                    source_table: None,
                    target_table: target.cloned(),
                },
            }
        }
        (Some(src), Some(tgt)) => {
            let sub_items =
                compute_table_sub_diffs(&src.design, &tgt.design, dialect, opts, case_sensitive);
            let norm_src = normalize_table_for_compare(&src.design, dialect, opts);
            let norm_tgt = normalize_table_for_compare(&tgt.design, dialect, opts);
            let is_same = sub_items.is_empty()
                && norm_src.options == norm_tgt.options
                && norm_src.comment == norm_tgt.comment
                && norm_src.partition == norm_tgt.partition
                && norm_src.partition_children == norm_tgt.partition_children
                && (!opts.triggers
                    || norm_src.triggers.as_deref().unwrap_or(&[])
                        == norm_tgt.triggers.as_deref().unwrap_or(&[]));

            if is_same {
                return SchemaDiffItem {
                    key,
                    kind: SchemaItemKind::Table,
                    name,
                    op: SchemaDiffOp::Same,
                    selected: false,
                    selectable: false,
                    ambiguous: false,
                    parse_error: None,
                    warning: None,
                    source_ddl,
                    target_ddl,
                    sub_items: Vec::new(),
                    statements: Vec::new(),
                    target_baseline_hash,
                    source_table: source.cloned(),
                    target_table: target.cloned(),
                };
            }

            let aligned =
                align_table_for_modify(&tgt.design, &src.design, dialect, opts, case_sensitive);
            let fallback_snap = TableSnapshot::from_design(tgt.design.clone(), tgt.ddl.clone());
            let before_snap = tgt.snapshot.as_ref().unwrap_or(&fallback_snap);
            match table_design::plan_with(
                dialect,
                target_scope,
                Some(before_snap),
                &aligned,
                occupied_sqlite,
            ) {
                Ok(statements) if statements.is_empty() && sub_items.is_empty() => SchemaDiffItem {
                    key,
                    kind: SchemaItemKind::Table,
                    name,
                    op: SchemaDiffOp::Same,
                    selected: false,
                    selectable: false,
                    ambiguous: false,
                    parse_error: None,
                    warning: None,
                    source_ddl,
                    target_ddl,
                    sub_items: Vec::new(),
                    statements: Vec::new(),
                    target_baseline_hash,
                    source_table: source.cloned(),
                    target_table: target.cloned(),
                },
                Ok(statements) => {
                    let selectable = !statements.is_empty();
                    let warning = if statements.is_empty() {
                        Some(
                            "Differences detected, but target dialect produced no migration SQL."
                                .into(),
                        )
                    } else {
                        None
                    };
                    SchemaDiffItem {
                        key,
                        kind: SchemaItemKind::Table,
                        name,
                        op: SchemaDiffOp::Modify,
                        selected: selectable,
                        selectable,
                        ambiguous: false,
                        parse_error: None,
                        warning,
                        source_ddl,
                        target_ddl,
                        sub_items,
                        statements,
                        target_baseline_hash,
                        source_table: source.cloned(),
                        target_table: target.cloned(),
                    }
                }
                Err(err) => SchemaDiffItem {
                    key,
                    kind: SchemaItemKind::Table,
                    name,
                    op: SchemaDiffOp::Modify,
                    selected: false,
                    selectable: false,
                    ambiguous: false,
                    parse_error: Some(err.to_string()),
                    warning: None,
                    source_ddl,
                    target_ddl,
                    sub_items,
                    statements: Vec::new(),
                    target_baseline_hash,
                    source_table: source.cloned(),
                    target_table: target.cloned(),
                },
            }
        }
        (None, None) => SchemaDiffItem {
            key,
            kind: SchemaItemKind::Table,
            name,
            op: SchemaDiffOp::Same,
            selected: false,
            selectable: false,
            ambiguous: false,
            parse_error: None,
            warning: None,
            source_ddl,
            target_ddl,
            sub_items: Vec::new(),
            statements: Vec::new(),
            target_baseline_hash,
            source_table: None,
            target_table: None,
        },
    }
}

fn constraint_kind_enabled(kind: EntryKind, opts: &StructureCompareOptions) -> bool {
    match kind {
        EntryKind::Primary => opts.primary_keys,
        EntryKind::ForeignKey => opts.foreign_keys,
        EntryKind::Unique => opts.uniques,
        EntryKind::Check => opts.checks,
        EntryKind::Exclude => opts.excludes,
        EntryKind::Index => opts.indexes,
        EntryKind::Advanced => true,
    }
}

fn strip_table_option_key(options: &str, key: &str, d: &dyn Dialect) -> String {
    if d.table_option_style() == TableOptionStyle::Clauses && !d.table_option_keys().contains(&key)
    {
        return options.to_string();
    }
    edit_table_option(options, key, "", d).unwrap_or_else(|_| options.to_string())
}

fn copy_table_option_key(target_opts: &str, from_opts: &str, key: &str, d: &dyn Dialect) -> String {
    if d.table_option_style() == TableOptionStyle::Clauses && !d.table_option_keys().contains(&key)
    {
        return target_opts.to_string();
    }
    let val = match table_option(from_opts, key, d) {
        Ok(v) => v,
        Err(_) => return target_opts.to_string(),
    };
    edit_table_option(target_opts, key, &val, d).unwrap_or_else(|_| target_opts.to_string())
}

fn strip_column_unchecked_attrs(
    def: &str,
    d: &dyn Dialect,
    opts: &StructureCompareOptions,
) -> String {
    let mut out = def.to_string();
    if !opts.charset {
        if let Ok(u) = edit_column(&out, ColumnProperty::Charset, "", d) {
            out = u;
        }
        if let Ok(u) = edit_column(&out, ColumnProperty::Collation, "", d) {
            out = u;
        }
    }
    if !opts.auto_increment {
        if let Ok(u) = edit_column(&out, ColumnProperty::AutoIncrement, "", d) {
            out = u;
        }
        if let Ok(u) = edit_column(&out, ColumnProperty::Identity, "", d) {
            out = u;
        }
    }
    out
}

fn align_column_unchecked_attrs(
    src_def: &str,
    tgt_def: &str,
    d: &dyn Dialect,
    opts: &StructureCompareOptions,
) -> String {
    let mut out = src_def.to_string();
    let tgt_props = column_properties(tgt_def, d);
    if !opts.charset {
        if let Ok(u) = edit_column(&out, ColumnProperty::Charset, &tgt_props.charset, d) {
            out = u;
        }
        if let Ok(u) = edit_column(&out, ColumnProperty::Collation, &tgt_props.collation, d) {
            out = u;
        }
    }
    if !opts.auto_increment {
        if let Ok(u) = edit_column(
            &out,
            ColumnProperty::AutoIncrement,
            if tgt_props.auto_increment { "true" } else { "" },
            d,
        ) {
            out = u;
        }
        if d.features().identity_editable
            && let Ok(u) = edit_column(&out, ColumnProperty::Identity, &tgt_props.identity, d)
        {
            out = u;
        }
    }
    out
}

fn normalize_table_for_compare(
    design: &TableDesign,
    d: &dyn Dialect,
    opts: &StructureCompareOptions,
) -> TableDesign {
    let mut out = design.clone();
    for col in &mut out.columns {
        col.definition = strip_column_unchecked_attrs(&col.definition, d, opts);
    }
    out.constraints
        .retain(|c| parse_entry(c, d).is_none_or(|e| constraint_kind_enabled(e.kind, opts)));
    if !opts.indexes {
        out.indexes.clear();
    }
    if !opts.triggers {
        out.triggers = None;
    }
    if !opts.table_options {
        out.options.clear();
        out.comment.clear();
    } else {
        if !opts.charset {
            out.options = strip_table_option_key(&out.options, "charset", d);
            out.options = strip_table_option_key(&out.options, "collation", d);
        }
        if !opts.auto_increment {
            out.options = strip_table_option_key(&out.options, "auto_increment", d);
        }
        if !opts.storage {
            for k in ["tablespace", "fillfactor", "autovacuum_enabled"] {
                out.options = strip_table_option_key(&out.options, k, d);
            }
        }
    }
    if !opts.partitions {
        out.partition.clear();
        out.partition_children.clear();
    }
    out
}

fn strip_unchecked_for_create(
    design: &TableDesign,
    d: &dyn Dialect,
    opts: &StructureCompareOptions,
) -> TableDesign {
    let mut out = normalize_table_for_compare(design, d, opts);
    if !opts.triggers {
        // Explicit empty Vec prevents TableSnapshot fallback from restoring triggers.
        out.triggers = Some(Vec::new());
    }
    out
}

fn align_table_for_modify(
    before: &TableDesign,
    after: &TableDesign,
    d: &dyn Dialect,
    opts: &StructureCompareOptions,
    case_sensitive: bool,
) -> TableDesign {
    let mut aligned = after.clone();
    aligned.name = before.name.clone();

    for col in &mut aligned.columns {
        if let Some(prev) = before.columns.iter().find(|bc| {
            if case_sensitive {
                bc.name == col.name
            } else {
                bc.name.eq_ignore_ascii_case(&col.name)
            }
        }) {
            col.id = prev.id;
            col.original = Some(prev.name.clone());
            col.definition =
                align_column_unchecked_attrs(&col.definition, &prev.definition, d, opts);
        } else {
            col.original = None;
            col.definition = strip_column_unchecked_attrs(&col.definition, d, opts);
        }
    }

    // Preserve target constraints for disabled dimensions and drop source constraints for them
    // so `plan_with` generates zero ALTER statements for unchecked dimensions.
    let mut merged_constraints: Vec<String> = aligned
        .constraints
        .into_iter()
        .filter(|c| parse_entry(c, d).is_none_or(|e| constraint_kind_enabled(e.kind, opts)))
        .collect();
    for bc in &before.constraints {
        if let Some(e) = parse_entry(bc, d)
            && !constraint_kind_enabled(e.kind, opts)
        {
            merged_constraints.push(bc.clone());
        }
    }
    aligned.constraints = merged_constraints;

    if !opts.indexes {
        aligned.indexes = before.indexes.clone();
    }
    if !opts.triggers {
        aligned.triggers = Some(before.triggers.clone().unwrap_or_default());
    }
    if !opts.table_options {
        aligned.options = before.options.clone();
        aligned.comment = before.comment.clone();
    } else {
        if !opts.charset {
            aligned.options =
                copy_table_option_key(&aligned.options, &before.options, "charset", d);
            aligned.options =
                copy_table_option_key(&aligned.options, &before.options, "collation", d);
        }
        if !opts.auto_increment {
            aligned.options =
                copy_table_option_key(&aligned.options, &before.options, "auto_increment", d);
        }
        if !opts.storage {
            for k in ["tablespace", "fillfactor", "autovacuum_enabled"] {
                aligned.options = copy_table_option_key(&aligned.options, &before.options, k, d);
            }
        }
    }
    if !opts.partitions {
        aligned.partition = before.partition.clone();
        aligned.partition_children = before.partition_children.clone();
    }
    aligned.owner = before.owner.clone();
    aligned
}

fn compute_table_sub_diffs(
    src_raw: &TableDesign,
    tgt_raw: &TableDesign,
    dialect: &dyn Dialect,
    opts: &StructureCompareOptions,
    case_sensitive: bool,
) -> Vec<SchemaSubItemDiff> {
    let src = normalize_table_for_compare(src_raw, dialect, opts);
    let tgt = normalize_table_for_compare(tgt_raw, dialect, opts);
    let key_of = |s: &str| norm_ident(s, case_sensitive);

    let mut diffs = Vec::new();
    let tgt_cols: HashMap<String, &DesignColumn> =
        tgt.columns.iter().map(|c| (key_of(&c.name), c)).collect();
    let mut seen = HashSet::new();

    for sc in &src.columns {
        let k = key_of(&sc.name);
        if let Some(&tc) = tgt_cols.get(&k) {
            seen.insert(k);
            if sc.definition.trim() != tc.definition.trim() || sc.comment != tc.comment {
                diffs.push(SchemaSubItemDiff {
                    label: sc.name.clone(),
                    op: SchemaSubOp::Changed,
                    source_detail: sc.definition.clone(),
                    target_detail: tc.definition.clone(),
                });
            }
        } else {
            diffs.push(SchemaSubItemDiff {
                label: sc.name.clone(),
                op: SchemaSubOp::Added,
                source_detail: sc.definition.clone(),
                target_detail: String::new(),
            });
        }
    }
    for tc in &tgt.columns {
        if !seen.contains(&key_of(&tc.name)) {
            diffs.push(SchemaSubItemDiff {
                label: tc.name.clone(),
                op: SchemaSubOp::Removed,
                source_detail: String::new(),
                target_detail: tc.definition.clone(),
            });
        }
    }

    let src_constraints: HashSet<&str> = src.constraints.iter().map(String::as_str).collect();
    let tgt_constraints: HashSet<&str> = tgt.constraints.iter().map(String::as_str).collect();
    for c in &src.constraints {
        if !tgt_constraints.contains(c.as_str()) {
            diffs.push(SchemaSubItemDiff {
                label: c.clone(),
                op: SchemaSubOp::Added,
                source_detail: c.clone(),
                target_detail: String::new(),
            });
        }
    }
    for c in &tgt.constraints {
        if !src_constraints.contains(c.as_str()) {
            diffs.push(SchemaSubItemDiff {
                label: c.clone(),
                op: SchemaSubOp::Removed,
                source_detail: String::new(),
                target_detail: c.clone(),
            });
        }
    }

    let src_indexes: HashSet<&str> = src.indexes.iter().map(String::as_str).collect();
    let tgt_indexes: HashSet<&str> = tgt.indexes.iter().map(String::as_str).collect();
    for idx in &src.indexes {
        if !tgt_indexes.contains(idx.as_str()) {
            diffs.push(SchemaSubItemDiff {
                label: idx.clone(),
                op: SchemaSubOp::Added,
                source_detail: idx.clone(),
                target_detail: String::new(),
            });
        }
    }
    for idx in &tgt.indexes {
        if !src_indexes.contains(idx.as_str()) {
            diffs.push(SchemaSubItemDiff {
                label: idx.clone(),
                op: SchemaSubOp::Removed,
                source_detail: String::new(),
                target_detail: idx.clone(),
            });
        }
    }

    if opts.triggers {
        let src_trigs = src.triggers.as_deref().unwrap_or(&[]);
        let tgt_trigs = tgt.triggers.as_deref().unwrap_or(&[]);
        let src_set: HashSet<&str> = src_trigs.iter().map(String::as_str).collect();
        let tgt_set: HashSet<&str> = tgt_trigs.iter().map(String::as_str).collect();
        for tr in src_trigs {
            if !tgt_set.contains(tr.as_str()) {
                diffs.push(SchemaSubItemDiff {
                    label: "TRIGGER".into(),
                    op: SchemaSubOp::Added,
                    source_detail: tr.clone(),
                    target_detail: String::new(),
                });
            }
        }
        for tr in tgt_trigs {
            if !src_set.contains(tr.as_str()) {
                diffs.push(SchemaSubItemDiff {
                    label: "TRIGGER".into(),
                    op: SchemaSubOp::Removed,
                    source_detail: String::new(),
                    target_detail: tr.clone(),
                });
            }
        }
    }

    if opts.table_options && (src.options != tgt.options || src.comment != tgt.comment) {
        diffs.push(SchemaSubItemDiff {
            label: "TABLE OPTIONS".into(),
            op: SchemaSubOp::Changed,
            source_detail: src.options.clone(),
            target_detail: tgt.options.clone(),
        });
    }

    if opts.partitions
        && (src.partition != tgt.partition || src.partition_children != tgt.partition_children)
    {
        diffs.push(SchemaSubItemDiff {
            label: "PARTITIONS".into(),
            op: SchemaSubOp::Changed,
            source_detail: src.partition.clone(),
            target_detail: tgt.partition.clone(),
        });
    }

    diffs
}

/// Normalizes a non-table DDL statement for structural comparison using the shared SQL lexer:
/// strips optional `DEFINER`, neutralizes the created object's schema/database prefix, drops
/// comments/whitespace, lowercases SQL keywords/unquoted words, and preserves string literals
/// verbatim (`80-data-transfer-sync.md` §7.3).
pub fn normalize_ddl_for_compare(
    ddl: &str,
    kind: SchemaItemKind,
    object_name: &str,
    dialect: &dyn Dialect,
    opts: &StructureCompareOptions,
    case_sensitive: bool,
) -> String {
    let lex = dialect.lex();
    let stripped = if opts.definer {
        ddl.to_string()
    } else {
        strip_definer(ddl, lex)
    };
    let neutralized = kind
        .definition_kind()
        .and_then(|dk| {
            rename_created_object_name(
                &stripped,
                dk,
                &format!("__target__.{}", norm_ident(object_name, case_sensitive)),
                lex,
            )
        })
        .unwrap_or(stripped);

    let spans = span::spans(&neutralized, lex);
    let mut tokens = Vec::with_capacity(spans.len());
    for sp in spans {
        if sp.kind.is_comment() || sp.kind == SpanKind::StatementEnd {
            continue;
        }
        let raw = sp.text(&neutralized);
        let tok = match sp.kind {
            SpanKind::String => raw.to_string(),
            SpanKind::QuotedIdent => {
                if case_sensitive {
                    raw.to_string()
                } else {
                    raw.to_ascii_lowercase()
                }
            }
            SpanKind::Word => raw.to_ascii_lowercase(),
            _ => raw.to_string(),
        };
        tokens.push(tok);
    }
    tokens.join(" ")
}

fn prepare_source_ddl_for_target(
    ddl: &str,
    kind: SchemaItemKind,
    name: &str,
    target_scope: &Scope,
    target_dialect: &dyn Dialect,
    opts: &StructureCompareOptions,
) -> (String, Option<String>) {
    let lex = target_dialect.lex();
    let cleaned = if opts.definer {
        ddl.trim().trim_end_matches(';').to_string()
    } else {
        strip_definer(ddl.trim().trim_end_matches(';'), lex)
    };
    let Some(dk) = kind.definition_kind() else {
        return (cleaned, None);
    };
    let target_qualified = target_dialect.qualified(target_scope, name);
    match rename_created_object_name(&cleaned, dk, &target_qualified, lex) {
        Some(rewritten) => (rewritten, None),
        None => (
            cleaned,
            Some("Could not rewrite object schema prefix cleanly; review generated DDL.".into()),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn diff_non_table_objects(
    sources: &[LiveDdlObject],
    targets: &[LiveDdlObject],
    target_scope: &Scope,
    _source_dialect: &dyn Dialect,
    target_dialect: &dyn Dialect,
    opts: &StructureCompareOptions,
    case_sensitive: bool,
    out: &mut Vec<SchemaDiffItem>,
) {
    let mut target_map: HashMap<(SchemaItemKind, String), &LiveDdlObject> = HashMap::new();
    for t in targets {
        target_map.insert((t.kind, t.match_key.clone()), t);
    }
    let mut seen: HashSet<(SchemaItemKind, String)> = HashSet::new();

    for src in sources {
        let map_key = (src.kind, src.match_key.clone());
        let item_key = format!("schema_diff:{}:{}", src.kind.key_prefix(), src.match_key);
        if let Some(&tgt) = target_map.get(&map_key) {
            seen.insert(map_key);
            let error = src.error.clone().or_else(|| tgt.error.clone());
            let ambiguous = src.ambiguous || tgt.ambiguous;
            if let Some(err) = error {
                out.push(SchemaDiffItem {
                    key: item_key,
                    kind: src.kind,
                    name: src.name.clone(),
                    op: SchemaDiffOp::Modify,
                    selected: false,
                    selectable: false,
                    ambiguous,
                    parse_error: Some(err),
                    warning: None,
                    source_ddl: src.ddl.clone(),
                    target_ddl: tgt.ddl.clone(),
                    sub_items: Vec::new(),
                    statements: Vec::new(),
                    target_baseline_hash: Some(stable_hash(&tgt.ddl)),
                    source_table: None,
                    target_table: None,
                });
                continue;
            }

            let src_norm = normalize_ddl_for_compare(
                &src.ddl,
                src.kind,
                &src.name,
                target_dialect,
                opts,
                case_sensitive,
            );
            let tgt_norm = normalize_ddl_for_compare(
                &tgt.ddl,
                tgt.kind,
                &tgt.name,
                target_dialect,
                opts,
                case_sensitive,
            );
            let ddl_differs = src_norm != tgt_norm;
            let seq_val_differs = src.kind == SchemaItemKind::Sequence
                && opts.sequence_last_value
                && src.sequence_last_value.is_some()
                && src.sequence_last_value != tgt.sequence_last_value;

            if !ddl_differs && !seq_val_differs {
                out.push(SchemaDiffItem {
                    key: item_key,
                    kind: src.kind,
                    name: src.name.clone(),
                    op: SchemaDiffOp::Same,
                    selected: false,
                    selectable: false,
                    ambiguous: false,
                    parse_error: None,
                    warning: None,
                    source_ddl: src.ddl.clone(),
                    target_ddl: tgt.ddl.clone(),
                    sub_items: Vec::new(),
                    statements: Vec::new(),
                    target_baseline_hash: Some(stable_hash(&tgt.ddl)),
                    source_table: None,
                    target_table: None,
                });
                continue;
            }

            let (prepared_ddl, mut warning) = prepare_source_ddl_for_target(
                &src.ddl,
                src.kind,
                &src.name,
                target_scope,
                target_dialect,
                opts,
            );
            let mut statements = Vec::new();
            if ddl_differs {
                if let Some(dk) = src.kind.definition_kind() {
                    let draft = DefinitionDraft {
                        kind: dk,
                        name: src.name.clone(),
                        previous: Some(tgt.name.clone()),
                        body: prepared_ddl.clone(),
                        raw: true,
                        loaded: tgt.ddl.clone(),
                        server_ddl: tgt.ddl.clone(),
                        options: BTreeMap::new(),
                    };
                    match object_design::plan(target_dialect, target_scope, &draft) {
                        Ok(stmts) if !stmts.is_empty() => statements.extend(stmts),
                        _ => {
                            if let Some(drop_sql) = target_dialect.drop_definition_sql(
                                target_scope,
                                dk,
                                &tgt.name,
                                true,
                                false,
                            ) {
                                statements.push(drop_sql);
                            }
                            statements.push(prepared_ddl);
                        }
                    }
                } else {
                    statements.push(prepared_ddl);
                }
            }
            if seq_val_differs
                && let Some(val) = src.sequence_last_value
                && let Some(restart_sql) =
                    target_dialect.sequence_restart_sql(target_scope, &src.name, val)
            {
                statements.push(restart_sql);
                if warning.is_none() && !ddl_differs {
                    warning = Some(format!(
                        "Sequence value differs (source: {val}, target: {}).",
                        tgt.sequence_last_value
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "unknown".into())
                    ));
                }
            }

            let selectable = !statements.is_empty();
            out.push(SchemaDiffItem {
                key: item_key,
                kind: src.kind,
                name: src.name.clone(),
                op: SchemaDiffOp::Modify,
                selected: selectable,
                selectable,
                ambiguous: false,
                parse_error: None,
                warning,
                source_ddl: src.ddl.clone(),
                target_ddl: tgt.ddl.clone(),
                sub_items: Vec::new(),
                statements,
                target_baseline_hash: Some(stable_hash(&tgt.ddl)),
                source_table: None,
                target_table: None,
            });
        } else {
            if let Some(err) = src.error.clone() {
                out.push(SchemaDiffItem {
                    key: item_key,
                    kind: src.kind,
                    name: src.name.clone(),
                    op: SchemaDiffOp::Create,
                    selected: false,
                    selectable: false,
                    ambiguous: src.ambiguous,
                    parse_error: Some(err),
                    warning: None,
                    source_ddl: src.ddl.clone(),
                    target_ddl: String::new(),
                    sub_items: Vec::new(),
                    statements: Vec::new(),
                    target_baseline_hash: None,
                    source_table: None,
                    target_table: None,
                });
                continue;
            }
            let (prepared_ddl, warning) = prepare_source_ddl_for_target(
                &src.ddl,
                src.kind,
                &src.name,
                target_scope,
                target_dialect,
                opts,
            );
            let mut statements = vec![prepared_ddl];
            if src.kind == SchemaItemKind::Sequence
                && opts.sequence_last_value
                && let Some(val) = src.sequence_last_value
                && let Some(restart_sql) =
                    target_dialect.sequence_restart_sql(target_scope, &src.name, val)
            {
                statements.push(restart_sql);
            }
            out.push(SchemaDiffItem {
                key: item_key,
                kind: src.kind,
                name: src.name.clone(),
                op: SchemaDiffOp::Create,
                selected: true,
                selectable: true,
                ambiguous: false,
                parse_error: None,
                warning,
                source_ddl: src.ddl.clone(),
                target_ddl: String::new(),
                sub_items: Vec::new(),
                statements,
                target_baseline_hash: None,
                source_table: None,
                target_table: None,
            });
        }
    }

    for tgt in targets {
        let map_key = (tgt.kind, tgt.match_key.clone());
        if seen.contains(&map_key) {
            continue;
        }
        let item_key = format!("schema_diff:{}:{}", tgt.kind.key_prefix(), tgt.match_key);
        if let Some(err) = tgt.error.clone() {
            out.push(SchemaDiffItem {
                key: item_key,
                kind: tgt.kind,
                name: tgt.name.clone(),
                op: SchemaDiffOp::Delete,
                selected: false,
                selectable: false,
                ambiguous: tgt.ambiguous,
                parse_error: Some(err),
                warning: None,
                source_ddl: String::new(),
                target_ddl: tgt.ddl.clone(),
                sub_items: Vec::new(),
                statements: Vec::new(),
                target_baseline_hash: Some(stable_hash(&tgt.ddl)),
                source_table: None,
                target_table: None,
            });
            continue;
        }
        let drop_sql = tgt.kind.definition_kind().and_then(|dk| {
            target_dialect.drop_definition_sql(target_scope, dk, &tgt.name, true, opts.use_cascade)
        });
        match drop_sql {
            Some(sql) => out.push(SchemaDiffItem {
                key: item_key,
                kind: tgt.kind,
                name: tgt.name.clone(),
                op: SchemaDiffOp::Delete,
                selected: true,
                selectable: true,
                ambiguous: false,
                parse_error: None,
                warning: None,
                source_ddl: String::new(),
                target_ddl: tgt.ddl.clone(),
                sub_items: Vec::new(),
                statements: vec![sql],
                target_baseline_hash: Some(stable_hash(&tgt.ddl)),
                source_table: None,
                target_table: None,
            }),
            None => out.push(SchemaDiffItem {
                key: item_key,
                kind: tgt.kind,
                name: tgt.name.clone(),
                op: SchemaDiffOp::Delete,
                selected: false,
                selectable: false,
                ambiguous: false,
                parse_error: None,
                warning: Some(
                    "Target dialect cannot generate DROP statement for this object.".into(),
                ),
                source_ddl: String::new(),
                target_ddl: tgt.ddl.clone(),
                sub_items: Vec::new(),
                statements: Vec::new(),
                target_baseline_hash: Some(stable_hash(&tgt.ddl)),
                source_table: None,
                target_table: None,
            }),
        }
    }
}

/// Checks live `fresh_target` against selected items' comparison-time target baselines.
///
/// Catches tables/objects created externally before a `Create`, dropped externally before a
/// `Modify`/`Delete`, or modified externally before a `Modify`/`Delete`.
pub fn detect_target_changes(
    selected_items: &[&SchemaDiffItem],
    fresh_target: &LiveSchemaSnapshot,
    case_sensitive: bool,
) -> Vec<BaselineChange> {
    let mut changes = Vec::new();
    for it in selected_items {
        if !it.selected || !it.selectable || it.op == SchemaDiffOp::Same {
            continue;
        }
        let target_key = norm_ident(&it.name, case_sensitive);
        if it.kind == SchemaItemKind::Table {
            let fresh = fresh_target
                .tables
                .iter()
                .find(|t| norm_ident(&t.name, case_sensitive) == target_key);
            match (it.op, &it.target_baseline_hash, fresh) {
                (SchemaDiffOp::Create, _, Some(_)) => changes.push(BaselineChange {
                    key: it.key.clone(),
                    kind: it.kind,
                    name: it.name.clone(),
                    reason: "Table was created on target after comparison.".into(),
                }),
                (SchemaDiffOp::Modify | SchemaDiffOp::Delete, Some(_), None) => {
                    changes.push(BaselineChange {
                        key: it.key.clone(),
                        kind: it.kind,
                        name: it.name.clone(),
                        reason: "Table was dropped on target after comparison.".into(),
                    })
                }
                (SchemaDiffOp::Modify | SchemaDiffOp::Delete, Some(before_hash), Some(now))
                    if &table_baseline_hash(now) != before_hash =>
                {
                    changes.push(BaselineChange {
                        key: it.key.clone(),
                        kind: it.kind,
                        name: it.name.clone(),
                        reason: "Table structure changed on target after comparison.".into(),
                    });
                }
                _ => {}
            }
        } else {
            let fresh = fresh_target
                .objects
                .iter()
                .find(|o| o.kind == it.kind && norm_ident(&o.name, case_sensitive) == target_key);
            match (it.op, &it.target_baseline_hash, fresh) {
                (SchemaDiffOp::Create, _, Some(_)) => changes.push(BaselineChange {
                    key: it.key.clone(),
                    kind: it.kind,
                    name: it.name.clone(),
                    reason: "Object was created on target after comparison.".into(),
                }),
                (SchemaDiffOp::Modify | SchemaDiffOp::Delete, Some(_), None) => {
                    changes.push(BaselineChange {
                        key: it.key.clone(),
                        kind: it.kind,
                        name: it.name.clone(),
                        reason: "Object was dropped on target after comparison.".into(),
                    })
                }
                (SchemaDiffOp::Modify | SchemaDiffOp::Delete, Some(before_hash), Some(now))
                    if &stable_hash(&now.ddl) != before_hash =>
                {
                    changes.push(BaselineChange {
                        key: it.key.clone(),
                        kind: it.kind,
                        name: it.name.clone(),
                        reason: "Object definition changed on target after comparison.".into(),
                    });
                }
                _ => {}
            }
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_table(
        name: &str,
        cols: &[(&str, &str)],
        constraints: &[&str],
        d: &dyn Dialect,
    ) -> LiveTableSnapshot {
        let design = TableDesign {
            name: name.into(),
            columns: cols
                .iter()
                .enumerate()
                .map(|(i, (cn, def))| DesignColumn::new((i + 1) as u64, *cn, *def))
                .collect(),
            constraints: constraints.iter().map(|s| s.to_string()).collect(),
            ..TableDesign::default()
        };
        let ddl = design
            .create_sql(d, &Scope::new("c", "db", None), name)
            .unwrap_or_default();
        LiveTableSnapshot {
            name: name.into(),
            snapshot: Some(TableSnapshot::from_design(design.clone(), ddl.clone())),
            design,
            ddl,
            comment: None,
            parse_error: None,
        }
    }

    #[test]
    fn fk_topological_order_puts_parents_before_children_on_create_and_reverse_on_drop() {
        let d = naviduck_mysql::MysqlDialect;
        let scope = Scope::new("c", "dst", None);
        let parent = mk_table(
            "users",
            &[("id", "int NOT NULL")],
            &["PRIMARY KEY (id)"],
            &d,
        );
        let child = mk_table(
            "orders",
            &[("id", "int NOT NULL"), ("user_id", "int NOT NULL")],
            &[
                "PRIMARY KEY (id)",
                "CONSTRAINT fk_u FOREIGN KEY (user_id) REFERENCES users (id)",
            ],
            &d,
        );

        let src = LiveSchemaSnapshot {
            database: "src".into(),
            schema: String::new(),
            tables: vec![child.clone(), parent.clone()],
            objects: Vec::new(),
        };
        let tgt = LiveSchemaSnapshot {
            database: "dst".into(),
            schema: String::new(),
            tables: Vec::new(),
            objects: Vec::new(),
        };

        let plan = diff_live_snapshots(
            &src,
            &tgt,
            &scope,
            &d,
            &d,
            &StructureCompareOptions::default(),
            &[],
        );
        let created_names: Vec<_> = plan.steps.iter().map(|s| s.object_name.as_str()).collect();
        assert_eq!(created_names, vec!["users", "orders"]);

        let drop_plan = diff_live_snapshots(
            &tgt,
            &src,
            &scope,
            &d,
            &d,
            &StructureCompareOptions::default(),
            &[],
        );
        let dropped_names: Vec<_> = drop_plan
            .steps
            .iter()
            .map(|s| s.object_name.as_str())
            .collect();
        assert_eq!(dropped_names, vec!["orders", "users"]);
    }

    #[test]
    fn mutual_fk_cycle_defers_forward_foreign_key_until_both_tables_exist() {
        let d = naviduck_mysql::MysqlDialect;
        let scope = Scope::new("c", "dst", None);
        let a_item = mk_table(
            "a_item",
            &[("id", "int NOT NULL"), ("owner_id", "int")],
            &[
                "PRIMARY KEY (id)",
                "CONSTRAINT item_owner FOREIGN KEY (owner_id) REFERENCES z_owner (id)",
            ],
            &d,
        );
        let z_owner = mk_table(
            "z_owner",
            &[("id", "int NOT NULL"), ("item_id", "int")],
            &[
                "PRIMARY KEY (id)",
                "CONSTRAINT owner_item FOREIGN KEY (item_id) REFERENCES a_item (id)",
            ],
            &d,
        );

        let src = LiveSchemaSnapshot {
            database: "src".into(),
            schema: String::new(),
            tables: vec![a_item, z_owner],
            objects: Vec::new(),
        };
        let tgt = LiveSchemaSnapshot {
            database: "dst".into(),
            schema: String::new(),
            tables: Vec::new(),
            objects: Vec::new(),
        };

        let plan = diff_live_snapshots(
            &src,
            &tgt,
            &scope,
            &d,
            &d,
            &StructureCompareOptions::default(),
            &[],
        );
        assert_eq!(plan.steps.len(), 3, "{:?}", plan.steps);
        assert!(plan.steps[0].sql.starts_with("CREATE TABLE `dst`.`a_item`"));
        assert!(!plan.steps[0].sql.contains("item_owner"));
        assert!(
            plan.steps[1]
                .sql
                .starts_with("CREATE TABLE `dst`.`z_owner`")
        );
        assert!(plan.steps[1].sql.contains("owner_item"));
        assert_eq!(
            plan.steps[2].sql,
            "ALTER TABLE `dst`.`a_item` ADD CONSTRAINT item_owner FOREIGN KEY (owner_id) REFERENCES z_owner (id)"
        );
    }

    #[test]
    fn table_attached_triggers_run_after_functions() {
        let d = naviduck_postgres::PostgresDialect;
        let scope = Scope::new("c", "dst", Some("public".into()));
        let mut tbl = mk_table(
            "a_item",
            &[("id", "integer NOT NULL")],
            &["PRIMARY KEY (id)"],
            &d,
        );
        tbl.design.triggers = Some(vec![
            "CREATE TRIGGER inc BEFORE INSERT ON a_item FOR EACH ROW EXECUTE FUNCTION bump();"
                .into(),
        ]);

        let src = LiveSchemaSnapshot {
            database: "src".into(),
            schema: "public".into(),
            tables: vec![tbl],
            objects: vec![LiveDdlObject {
                kind: SchemaItemKind::Function,
                name: "bump".into(),
                match_key: "bump".into(),
                ddl: "CREATE FUNCTION public.bump() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END; $$".into(),
                error: None,
                ambiguous: false,
                sequence_last_value: None,
            }],
        };
        let tgt = LiveSchemaSnapshot {
            database: "dst".into(),
            schema: "public".into(),
            tables: Vec::new(),
            objects: Vec::new(),
        };

        let plan = diff_live_snapshots(
            &src,
            &tgt,
            &scope,
            &d,
            &d,
            &StructureCompareOptions::default(),
            &[],
        );
        assert_eq!(plan.steps.len(), 3, "{:?}", plan.steps);
        assert!(plan.steps[0].sql.starts_with("CREATE TABLE"));
        assert!(plan.steps[1].sql.contains("CREATE FUNCTION"));
        assert!(plan.steps[2].sql.starts_with("CREATE TRIGGER inc"));
    }

    #[test]
    fn unchecked_dimensions_do_not_produce_diff_or_migration_sql() {
        let d = naviduck_mysql::MysqlDialect;
        let scope = Scope::new("c", "dst", None);
        let src_tbl = mk_table(
            "items",
            &[
                ("id", "int NOT NULL AUTO_INCREMENT"),
                ("code", "varchar(20) CHARACTER SET utf8mb4"),
            ],
            &[
                "PRIMARY KEY (id)",
                "CONSTRAINT uq_code UNIQUE (code)",
                "CONSTRAINT fk_other FOREIGN KEY (id) REFERENCES other (id)",
            ],
            &d,
        );
        let tgt_tbl = mk_table(
            "items",
            &[
                ("id", "int NOT NULL"),
                ("code", "varchar(20) CHARACTER SET latin1"),
            ],
            &["PRIMARY KEY (id)"],
            &d,
        );
        let src = LiveSchemaSnapshot {
            database: "src".into(),
            schema: String::new(),
            tables: vec![src_tbl],
            objects: Vec::new(),
        };
        let tgt = LiveSchemaSnapshot {
            database: "dst".into(),
            schema: String::new(),
            tables: vec![tgt_tbl],
            objects: Vec::new(),
        };

        let opts = StructureCompareOptions {
            foreign_keys: false,
            uniques: false,
            charset: false,
            auto_increment: false,
            ..StructureCompareOptions::default()
        };
        let plan = diff_live_snapshots(&src, &tgt, &scope, &d, &d, &opts, &[]);
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].op, SchemaDiffOp::Same);
        assert!(plan.steps.is_empty());
    }

    #[test]
    fn normalize_ddl_ignores_keyword_case_but_preserves_string_literals() {
        let d = naviduck_postgres::PostgresDialect;
        let opts = StructureCompareOptions::default();
        let a = normalize_ddl_for_compare(
            "create view public.v1 as select 'Hello World' as msg;",
            SchemaItemKind::View,
            "v1",
            &d,
            &opts,
            true,
        );
        let b = normalize_ddl_for_compare(
            "CREATE VIEW other.v1 AS SELECT 'Hello World' AS msg",
            SchemaItemKind::View,
            "v1",
            &d,
            &opts,
            true,
        );
        assert_eq!(a, b);

        let c = normalize_ddl_for_compare(
            "CREATE VIEW other.v1 AS SELECT 'hello world' AS msg",
            SchemaItemKind::View,
            "v1",
            &d,
            &opts,
            true,
        );
        assert_ne!(a, c);
    }

    #[test]
    fn detect_target_changes_catches_create_conflict_and_modify_drift() {
        let d = naviduck_sqlite::SqliteDialect;
        let scope = Scope::new("c", "main", None);
        let t_src = mk_table(
            "t1",
            &[("id", "INTEGER NOT NULL")],
            &["PRIMARY KEY (id)"],
            &d,
        );
        let t_new = mk_table(
            "t2",
            &[("id", "INTEGER NOT NULL")],
            &["PRIMARY KEY (id)"],
            &d,
        );
        let t_tgt_old = mk_table("t1", &[("id", "INTEGER")], &[], &d);
        let t_tgt_changed = mk_table("t1", &[("id", "TEXT")], &[], &d);

        let src = LiveSchemaSnapshot {
            database: "main".into(),
            schema: String::new(),
            tables: vec![t_src, t_new.clone()],
            objects: Vec::new(),
        };
        let tgt = LiveSchemaSnapshot {
            database: "main".into(),
            schema: String::new(),
            tables: vec![t_tgt_old],
            objects: Vec::new(),
        };

        let plan = diff_live_snapshots(
            &src,
            &tgt,
            &scope,
            &d,
            &d,
            &StructureCompareOptions::default(),
            &[],
        );
        let refs: Vec<&SchemaDiffItem> = plan.items.iter().collect();

        let fresh = LiveSchemaSnapshot {
            database: "main".into(),
            schema: String::new(),
            tables: vec![t_tgt_changed, t_new],
            objects: Vec::new(),
        };
        let changes = detect_target_changes(&refs, &fresh, false);
        assert_eq!(changes.len(), 2, "{changes:?}");
    }
}
