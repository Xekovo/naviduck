//! Synchronization and workspace comparison engine (`F-MDL-006`, `F-MDL-007`, `F-MDL-008`;
//! 70-models-er.md §8.2, §9, §10).
//!
//! Computes structural diffs between model snapshots, live database snapshots, or two `.nmodel`
//! workspaces, builds ordered deployment scripts, checks concurrent database baselines before
//! executing DDL, and applies local model updates with diagram cascade cleanup.

pub mod dialog;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use naviduck_db::{DbResult, Relational};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_schema::object_design;
use naviduck_schema::table_design::{
    self, ColumnProperty, DesignColumn, EntryKind, TableDesign, TableSnapshot, edit_column,
    parse_entry, sqlite_table_names,
};
use naviduck_sql::definition::DefinitionDraft;
use naviduck_sql::dialect::Dialect;
use uuid::Uuid;

use crate::document::WorkspaceDoc;
use crate::document::ddl::{definition_ddl_preview, table_ddl_preview};
use crate::document::model::{
    Model, ModelDatabase, ModelDefinition, ModelKind, ModelRoutineKind, ModelSchema, ModelTable,
    TableRole,
};
use crate::forward::export_sql::routine_drop_sql;
use crate::reverse::{ReverseObjectKind, ReverseSourceObject, load_reverse_scope};

pub use dialog::open_sync_compare_dialog;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncMode {
    ModelToDatabase,
    DatabaseToModel,
    CompareWorkspaces,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdentifierCase {
    Ignore,
    Respect,
    #[default]
    ServerDefault,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareOptions {
    pub tables: bool,
    pub views: bool,
    pub functions: bool,
    pub primary_keys: bool,
    pub foreign_keys: bool,
    pub indexes: bool,
    pub uniques: bool,
    pub checks: bool,
    pub excludes: bool,
    pub triggers: bool,
    pub auto_increment: bool,
    pub charset: bool,
    pub collation: bool,
    pub definer: bool,
    pub owner: bool,
    pub partitions: bool,
    pub rules: bool,
    pub sequences: bool,
    pub sequence_last_value: bool,
    pub identity_last_value: bool,
    pub storage: bool,
    pub table_options: bool,
    pub use_cascade: bool,
    pub identifier_case: IdentifierCase,
}

impl Default for CompareOptions {
    fn default() -> Self {
        Self {
            tables: true,
            views: true,
            functions: true,
            primary_keys: true,
            foreign_keys: true,
            indexes: true,
            uniques: true,
            checks: true,
            excludes: true,
            triggers: true,
            auto_increment: true,
            charset: true,
            collation: true,
            definer: true,
            owner: true,
            partitions: true,
            rules: true,
            sequences: true,
            sequence_last_value: true,
            identity_last_value: true,
            storage: true,
            table_options: true,
            use_cascade: false,
            identifier_case: IdentifierCase::ServerDefault,
        }
    }
}

impl CompareOptions {
    pub fn is_case_sensitive(&self, dialect: Option<&dyn Dialect>) -> bool {
        match self.identifier_case {
            IdentifierCase::Ignore => false,
            IdentifierCase::Respect => true,
            IdentifierCase::ServerDefault => dialect
                .is_some_and(|d| d.features().folds_unquoted || d.features().folds_unquoted_upper),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyncObjectKind {
    Table,
    View,
    Function,
    Procedure,
}

impl SyncObjectKind {
    pub fn group_order(self) -> usize {
        match self {
            Self::Table => 0,
            Self::View => 1,
            Self::Function => 2,
            Self::Procedure => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiffOp {
    Create,
    Modify,
    Delete,
    Same,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubDiffOp {
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubItemDiff {
    pub label: String,
    pub op: SubDiffOp,
    pub source_detail: String,
    pub target_detail: String,
}

#[derive(Clone, Debug)]
pub struct SnapshotTable {
    pub name: String,
    pub role: TableRole,
    pub design: TableDesign,
    pub live_snapshot: Option<TableSnapshot>,
    pub parse_error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SnapshotDefinition {
    pub kind: ModelRoutineKind,
    pub name: String,
    pub definition: ModelDefinition,
    pub ddl: String,
    pub parse_error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CatalogSnapshot {
    pub model_name: String,
    pub database: String,
    pub schema: String,
    pub tables: Vec<SnapshotTable>,
    pub views: Vec<SnapshotDefinition>,
    pub routines: Vec<SnapshotDefinition>,
}

impl CatalogSnapshot {
    pub fn from_model(
        model: &Model,
        database: &str,
        schema: &str,
        dialect: Option<&dyn Dialect>,
    ) -> Self {
        let Some(db) = model
            .databases
            .iter()
            .find(|d| d.name.eq_ignore_ascii_case(database))
            .or_else(|| model.databases.first())
        else {
            return Self {
                model_name: model.name.clone(),
                database: database.to_string(),
                schema: schema.to_string(),
                ..Default::default()
            };
        };
        let Some(sch) = db
            .schemas
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(schema))
            .or_else(|| db.schemas.first())
        else {
            return Self {
                model_name: model.name.clone(),
                database: db.name.clone(),
                schema: schema.to_string(),
                ..Default::default()
            };
        };
        Self::from_model_schema(&model.name, &db.name, sch, dialect)
    }

    pub fn from_model_schema(
        model_name: &str,
        db_name: &str,
        sch: &ModelSchema,
        dialect: Option<&dyn Dialect>,
    ) -> Self {
        let tables = sch
            .tables
            .iter()
            .map(|t| SnapshotTable {
                name: t.design.name.clone(),
                role: t.role,
                design: t.design.clone(),
                live_snapshot: None,
                parse_error: None,
            })
            .collect();
        let views = sch
            .views
            .iter()
            .map(|v| {
                let ddl = match dialect {
                    Some(d) => definition_ddl_preview(v, db_name, Some(&sch.name), d),
                    None => v.body.clone(),
                };
                SnapshotDefinition {
                    kind: ModelRoutineKind::View,
                    name: v.name.clone(),
                    definition: v.clone(),
                    ddl,
                    parse_error: None,
                }
            })
            .collect();
        let routines = sch
            .routines
            .iter()
            .map(|r| {
                let ddl = match dialect {
                    Some(d) => definition_ddl_preview(r, db_name, Some(&sch.name), d),
                    None => r.body.clone(),
                };
                SnapshotDefinition {
                    kind: r.kind,
                    name: r.name.clone(),
                    definition: r.clone(),
                    ddl,
                    parse_error: None,
                }
            })
            .collect();
        Self {
            model_name: model_name.to_string(),
            database: db_name.to_string(),
            schema: sch.name.clone(),
            tables,
            views,
            routines,
        }
    }

    /// Loads a full live database snapshot on `r` (read-only metadata queries only).
    pub async fn load_live(
        r: &mut dyn Relational,
        scope: &Scope,
        include_system: bool,
    ) -> DbResult<Self> {
        let d = r.dialect();
        let reverse_objs = load_reverse_scope(r, scope, include_system).await?;
        let mut table_snapshots: HashMap<String, TableSnapshot> = HashMap::new();
        for obj in &reverse_objs {
            if obj.kind == ReverseObjectKind::Table
                && obj.parse_error.is_none()
                && let Ok(snap) = table_design::load(r, scope, &obj.name).await
            {
                table_snapshots.insert(obj.name.clone(), snap);
            }
        }
        Ok(Self::from_reverse_objects(
            scope,
            reverse_objs,
            table_snapshots,
            d.as_ref(),
        ))
    }

    pub fn from_reverse_objects(
        scope: &Scope,
        objects: Vec<ReverseSourceObject>,
        mut table_snapshots: HashMap<String, TableSnapshot>,
        dialect: &dyn Dialect,
    ) -> Self {
        let mut tables = Vec::new();
        let mut views = Vec::new();
        let mut routines = Vec::new();
        let schema_name = scope.schema.clone().unwrap_or_default();

        for obj in objects {
            match obj.kind {
                ReverseObjectKind::Table => {
                    let live_snap = table_snapshots.remove(&obj.name);
                    let design = obj
                        .table_design
                        .or_else(|| live_snap.as_ref().map(|s| s.design.clone()))
                        .unwrap_or_else(|| {
                            let mut d = TableDesign::blank(dialect);
                            d.name = obj.name.clone();
                            d
                        });
                    tables.push(SnapshotTable {
                        name: obj.name,
                        role: TableRole::Normal,
                        design,
                        live_snapshot: live_snap,
                        parse_error: obj.parse_error,
                    });
                }
                ReverseObjectKind::View => {
                    let ddl = obj.definition_ddl.unwrap_or_default();
                    let def = ModelDefinition::from_ddl(ModelRoutineKind::View, &obj.name, &ddl);
                    views.push(SnapshotDefinition {
                        kind: ModelRoutineKind::View,
                        name: obj.name,
                        definition: def,
                        ddl,
                        parse_error: obj.parse_error,
                    });
                }
                ReverseObjectKind::Function | ReverseObjectKind::Procedure => {
                    let rkind = if obj.kind == ReverseObjectKind::Procedure {
                        ModelRoutineKind::Procedure
                    } else {
                        ModelRoutineKind::Function
                    };
                    let ddl = obj.definition_ddl.unwrap_or_default();
                    let def = ModelDefinition::from_ddl(rkind, &obj.name, &ddl);
                    routines.push(SnapshotDefinition {
                        kind: rkind,
                        name: obj.name,
                        definition: def,
                        ddl,
                        parse_error: obj.parse_error,
                    });
                }
            }
        }

        Self {
            model_name: String::new(),
            database: scope.database.clone(),
            schema: schema_name,
            tables,
            views,
            routines,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiffItem {
    pub key: String,
    pub model_name: String,
    pub database: String,
    pub schema: String,
    pub kind: SyncObjectKind,
    pub name: String,
    pub op: DiffOp,
    pub selected: bool,
    pub parse_error: Option<String>,
    pub source_ddl: String,
    pub target_ddl: String,
    pub sub_diffs: Vec<SubItemDiff>,
    pub source_table: Option<SnapshotTable>,
    pub target_table: Option<SnapshotTable>,
    pub source_def: Option<SnapshotDefinition>,
    pub target_def: Option<SnapshotDefinition>,
    pub statements: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct DeploymentStep {
    pub item_key: String,
    pub object_name: String,
    pub kind: SyncObjectKind,
    pub op: DiffOp,
    pub sql: String,
}

#[derive(Clone, Debug)]
pub struct ComparePlan {
    pub items: Vec<DiffItem>,
    pub steps: Vec<DeploymentStep>,
}

/// Compares `source` (Referenced Objects) against `target` (Current Objects) and builds
/// per-object diffs, side-by-side DDL, sub-item field diffs, and ordered deployment statements.
pub fn diff_snapshots(
    mode: SyncMode,
    source: &CatalogSnapshot,
    target: &CatalogSnapshot,
    scope: &Scope,
    dialect: Option<&dyn Dialect>,
    opts: &CompareOptions,
    occupied_sqlite_tables: &[String],
) -> ComparePlan {
    let case_sensitive = opts.is_case_sensitive(dialect);
    let norm = |s: &str| {
        if case_sensitive {
            s.to_string()
        } else {
            s.to_ascii_lowercase()
        }
    };

    let mut items = Vec::new();

    if opts.tables {
        let mut target_map: HashMap<String, &SnapshotTable> = HashMap::new();
        for t in &target.tables {
            target_map.insert(norm(&t.name), t);
        }
        let mut seen_target: HashSet<String> = HashSet::new();

        for src in &source.tables {
            let k = norm(&src.name);
            if let Some(&tgt) = target_map.get(&k) {
                seen_target.insert(k);
                items.push(build_table_diff(
                    mode,
                    source,
                    Some(src),
                    Some(tgt),
                    scope,
                    dialect,
                    opts,
                    occupied_sqlite_tables,
                ));
            } else {
                items.push(build_table_diff(
                    mode,
                    source,
                    Some(src),
                    None,
                    scope,
                    dialect,
                    opts,
                    occupied_sqlite_tables,
                ));
            }
        }
        for tgt in &target.tables {
            let k = norm(&tgt.name);
            if !seen_target.contains(&k) {
                items.push(build_table_diff(
                    mode,
                    source,
                    None,
                    Some(tgt),
                    scope,
                    dialect,
                    opts,
                    occupied_sqlite_tables,
                ));
            }
        }
    }

    if opts.views {
        diff_definitions(
            mode,
            source,
            &source.views,
            &target.views,
            SyncObjectKind::View,
            scope,
            dialect,
            opts,
            &norm,
            &mut items,
        );
    }

    if opts.functions && dialect.is_none_or(|d| d.object_kinds().contains(&ObjectKind::Function)) {
        diff_definitions(
            mode,
            source,
            &source.routines,
            &target.routines,
            SyncObjectKind::Function,
            scope,
            dialect,
            opts,
            &norm,
            &mut items,
        );
    }

    let steps = rebuild_deployment_steps(&items, dialect);
    ComparePlan { items, steps }
}

/// Compares two model workspaces by matching models by name and diffing each matching schema.
pub fn diff_workspaces(
    reference_ws: &WorkspaceDoc,
    current_ws: &WorkspaceDoc,
    opts: &CompareOptions,
    resolve_dialect: impl Fn(&str) -> Option<std::sync::Arc<dyn Dialect>>,
) -> ComparePlan {
    let mut all_items = Vec::new();
    let mut all_steps = Vec::new();

    for ref_model in &reference_ws.models {
        if !ref_model.kind.is_physical() {
            continue;
        }
        let dialect = ref_model.kind.target_driver().and_then(&resolve_dialect);
        let case_sensitive = opts.is_case_sensitive(dialect.as_deref());
        let cur_model = current_ws.models.iter().find(|m| {
            if case_sensitive {
                m.name == ref_model.name
            } else {
                m.name.eq_ignore_ascii_case(&ref_model.name)
            }
        });

        for db in &ref_model.databases {
            for sch in &db.schemas {
                let src_snap = CatalogSnapshot::from_model_schema(
                    &ref_model.name,
                    &db.name,
                    sch,
                    dialect.as_deref(),
                );
                let tgt_snap = match cur_model {
                    Some(cm) => {
                        let c_sch = cm
                            .databases
                            .iter()
                            .find(|cd| cd.name.eq_ignore_ascii_case(&db.name))
                            .and_then(|cd| {
                                cd.schemas
                                    .iter()
                                    .find(|cs| cs.name.eq_ignore_ascii_case(&sch.name))
                            });
                        match c_sch {
                            Some(cs) => CatalogSnapshot::from_model_schema(
                                &cm.name,
                                &db.name,
                                cs,
                                dialect.as_deref(),
                            ),
                            None => CatalogSnapshot {
                                model_name: cm.name.clone(),
                                database: db.name.clone(),
                                schema: sch.name.clone(),
                                ..Default::default()
                            },
                        }
                    }
                    None => CatalogSnapshot {
                        model_name: ref_model.name.clone(),
                        database: db.name.clone(),
                        schema: sch.name.clone(),
                        ..Default::default()
                    },
                };
                let scope = Scope::new(
                    "",
                    &db.name,
                    (!sch.name.is_empty()).then(|| sch.name.clone()),
                );
                let plan = diff_snapshots(
                    SyncMode::CompareWorkspaces,
                    &src_snap,
                    &tgt_snap,
                    &scope,
                    dialect.as_deref(),
                    opts,
                    &[],
                );
                all_items.extend(plan.items);
                all_steps.extend(plan.steps);
            }
        }

        // Also include schemas/objects that exist ONLY in current_ws for matching physical models -> Delete.
        if let Some(cm) = cur_model
            && cm.kind.is_physical()
        {
            for db in &cm.databases {
                for sch in &db.schemas {
                    let exists_in_ref = ref_model.databases.iter().any(|rd| {
                        rd.name.eq_ignore_ascii_case(&db.name)
                            && rd
                                .schemas
                                .iter()
                                .any(|rs| rs.name.eq_ignore_ascii_case(&sch.name))
                    });
                    if exists_in_ref {
                        continue;
                    }
                    let src_snap = CatalogSnapshot {
                        model_name: ref_model.name.clone(),
                        database: db.name.clone(),
                        schema: sch.name.clone(),
                        ..Default::default()
                    };
                    let tgt_snap = CatalogSnapshot::from_model_schema(
                        &cm.name,
                        &db.name,
                        sch,
                        dialect.as_deref(),
                    );
                    let scope = Scope::new(
                        "",
                        &db.name,
                        (!sch.name.is_empty()).then(|| sch.name.clone()),
                    );
                    let plan = diff_snapshots(
                        SyncMode::CompareWorkspaces,
                        &src_snap,
                        &tgt_snap,
                        &scope,
                        dialect.as_deref(),
                        opts,
                        &[],
                    );
                    all_items.extend(plan.items);
                    all_steps.extend(plan.steps);
                }
            }
        }
    }

    ComparePlan {
        items: all_items,
        steps: all_steps,
    }
}

/// Recomputes ordered [`DeploymentStep`] entries from the currently checked [`DiffItem`] rows.
pub fn rebuild_deployment_steps(
    items: &[DiffItem],
    dialect: Option<&dyn Dialect>,
) -> Vec<DeploymentStep> {
    let mut steps = Vec::new();
    let selected: Vec<&DiffItem> = items
        .iter()
        .filter(|it| it.selected && it.op != DiffOp::Same && it.parse_error.is_none())
        .collect();

    // 1. Drop routines & views before tables, then drop tables in reverse FK order.
    let drop_items: Vec<&DiffItem> = selected
        .iter()
        .copied()
        .filter(|it| it.op == DiffOp::Delete)
        .collect();
    for it in drop_items
        .iter()
        .filter(|it| !matches!(it.kind, SyncObjectKind::Table))
    {
        for sql in &it.statements {
            steps.push(DeploymentStep {
                item_key: it.key.clone(),
                object_name: it.name.clone(),
                kind: it.kind,
                op: it.op,
                sql: sql.clone(),
            });
        }
    }
    let drop_tables: Vec<&DiffItem> = drop_items
        .iter()
        .copied()
        .filter(|it| it.kind == SyncObjectKind::Table)
        .collect();
    let ordered_drop_tables = order_diff_tables_by_fk(&drop_tables, dialect, true);
    for it in ordered_drop_tables {
        for sql in &it.statements {
            steps.push(DeploymentStep {
                item_key: it.key.clone(),
                object_name: it.name.clone(),
                kind: it.kind,
                op: it.op,
                sql: sql.clone(),
            });
        }
    }

    // 2. Create tables in FK topological order (parents before children).
    let create_tables: Vec<&DiffItem> = selected
        .iter()
        .copied()
        .filter(|it| it.op == DiffOp::Create && it.kind == SyncObjectKind::Table)
        .collect();
    for it in order_diff_tables_by_fk(&create_tables, dialect, false) {
        for sql in &it.statements {
            steps.push(DeploymentStep {
                item_key: it.key.clone(),
                object_name: it.name.clone(),
                kind: it.kind,
                op: it.op,
                sql: sql.clone(),
            });
        }
    }

    // 3. Modify tables.
    for it in selected
        .iter()
        .filter(|it| it.op == DiffOp::Modify && it.kind == SyncObjectKind::Table)
    {
        for sql in &it.statements {
            steps.push(DeploymentStep {
                item_key: it.key.clone(),
                object_name: it.name.clone(),
                kind: it.kind,
                op: it.op,
                sql: sql.clone(),
            });
        }
    }

    // 4. Create / Modify views and routines.
    for it in selected
        .iter()
        .filter(|it| it.op != DiffOp::Delete && it.kind != SyncObjectKind::Table)
    {
        for sql in &it.statements {
            steps.push(DeploymentStep {
                item_key: it.key.clone(),
                object_name: it.name.clone(),
                kind: it.kind,
                op: it.op,
                sql: sql.clone(),
            });
        }
    }

    steps
}

fn order_diff_tables_by_fk<'a>(
    items: &[&'a DiffItem],
    dialect: Option<&dyn Dialect>,
    reverse: bool,
) -> Vec<&'a DiffItem> {
    let Some(d) = dialect else {
        return if reverse {
            items.iter().copied().rev().collect()
        } else {
            items.to_vec()
        };
    };
    let n = items.len();
    let name_to_ix: HashMap<String, usize> = items
        .iter()
        .enumerate()
        .map(|(i, it)| (it.name.to_ascii_lowercase(), i))
        .collect();
    let mut edges = vec![Vec::<usize>::new(); n];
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
            if let Some(entry) = parse_entry(c, d)
                && entry.kind == EntryKind::ForeignKey
                && let Some(&parent_ix) =
                    name_to_ix.get(&entry.reference_table.to_ascii_lowercase())
                && parent_ix != child_ix
                && !edges[parent_ix].contains(&child_ix)
            {
                edges[parent_ix].push(child_ix);
                indegree[child_ix] += 1;
            }
        }
    }
    let mut ready: Vec<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
    let mut ordered = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    while !ready.is_empty() {
        let u = ready.remove(0);
        seen[u] = true;
        ordered.push(items[u]);
        for &v in &edges[u] {
            indegree[v] -= 1;
            if indegree[v] == 0 {
                ready.push(v);
            }
        }
    }
    for (i, s) in seen.iter().enumerate() {
        if !s {
            ordered.push(items[i]);
        }
    }
    if reverse {
        ordered.reverse();
    }
    ordered
}

#[allow(clippy::too_many_arguments)]
fn build_table_diff(
    mode: SyncMode,
    snap_meta: &CatalogSnapshot,
    source: Option<&SnapshotTable>,
    target: Option<&SnapshotTable>,
    scope: &Scope,
    dialect: Option<&dyn Dialect>,
    opts: &CompareOptions,
    occupied_sqlite: &[String],
) -> DiffItem {
    let parse_error = source
        .and_then(|s| s.parse_error.clone())
        .or_else(|| target.and_then(|t| t.parse_error.clone()));
    let name = source
        .map(|s| s.name.clone())
        .or_else(|| target.map(|t| t.name.clone()))
        .unwrap_or_default();
    let key = format!(
        "{}:{}:{}:table:{name}",
        snap_meta.model_name, snap_meta.database, snap_meta.schema
    );
    let render_preview = |t: &SnapshotTable| -> String {
        match dialect {
            Some(d) => {
                let mut tmp = ModelTable::new(&t.name, t.role, t.design.clone());
                tmp.design.name = t.name.clone();
                table_ddl_preview(&tmp, &scope.database, scope.schema.as_deref(), d)
            }
            None => format!("-- Table {}", t.name),
        }
    };
    let source_ddl = source.map(render_preview).unwrap_or_default();
    let target_ddl = target.map(render_preview).unwrap_or_default();

    let (op, sub_diffs, statements) = match (source, target) {
        (Some(src), None) => {
            let stmts = if parse_error.is_none() {
                match dialect {
                    Some(d) => table_design::plan_with(d, scope, None, &src.design, &[])
                        .unwrap_or_else(|e| vec![format!("-- {e}")]),
                    None => Vec::new(),
                }
            } else {
                Vec::new()
            };
            let subs = src
                .design
                .columns
                .iter()
                .map(|c| SubItemDiff {
                    label: c.name.clone(),
                    op: SubDiffOp::Added,
                    source_detail: c.definition.clone(),
                    target_detail: String::new(),
                })
                .collect();
            (DiffOp::Create, subs, stmts)
        }
        (None, Some(tgt)) => {
            let stmts = if parse_error.is_none() {
                match dialect {
                    Some(d) => d
                        .drop_object_sql(
                            scope,
                            ObjectKind::Table,
                            &tgt.name,
                            false,
                            opts.use_cascade,
                        )
                        .into_iter()
                        .collect(),
                    None => Vec::new(),
                }
            } else {
                Vec::new()
            };
            let subs = tgt
                .design
                .columns
                .iter()
                .map(|c| SubItemDiff {
                    label: c.name.clone(),
                    op: SubDiffOp::Removed,
                    source_detail: String::new(),
                    target_detail: c.definition.clone(),
                })
                .collect();
            (DiffOp::Delete, subs, stmts)
        }
        (Some(src), Some(tgt)) => {
            let case_sensitive = opts.is_case_sensitive(dialect);
            let sub_diffs =
                compute_table_sub_diffs(&src.design, &tgt.design, dialect, opts, case_sensitive);
            let norm_src = normalize_table_for_compare(&src.design, dialect, opts);
            let norm_tgt = normalize_table_for_compare(&tgt.design, dialect, opts);
            let is_same = parse_error.is_none()
                && sub_diffs.is_empty()
                && norm_src.options == norm_tgt.options
                && norm_src.comment == norm_tgt.comment
                && norm_src.owner == norm_tgt.owner
                && norm_src.partition == norm_tgt.partition
                && (!opts.triggers
                    || norm_src.triggers.as_deref().unwrap_or(&[])
                        == norm_tgt.triggers.as_deref().unwrap_or(&[]));

            if is_same {
                (DiffOp::Same, Vec::new(), Vec::new())
            } else {
                let stmts = if parse_error.is_none() {
                    match (mode, dialect, tgt.live_snapshot.as_ref()) {
                        (SyncMode::ModelToDatabase, Some(d), Some(live_snap)) => {
                            let aligned = align_design_for_plan(
                                &live_snap.design,
                                &src.design,
                                opts,
                                case_sensitive,
                            );
                            table_design::plan_with(
                                d,
                                scope,
                                Some(live_snap),
                                &aligned,
                                occupied_sqlite,
                            )
                            .unwrap_or_else(|e| vec![format!("-- {e}")])
                        }
                        (_, Some(d), _) => {
                            let before_snap =
                                TableSnapshot::from_design(tgt.design.clone(), target_ddl.clone());
                            let aligned = align_design_for_plan(
                                &tgt.design,
                                &src.design,
                                opts,
                                case_sensitive,
                            );
                            table_design::plan_with(
                                d,
                                scope,
                                Some(&before_snap),
                                &aligned,
                                occupied_sqlite,
                            )
                            .unwrap_or_else(|e| vec![format!("-- {e}")])
                        }
                        _ => Vec::new(),
                    }
                } else {
                    Vec::new()
                };
                if stmts.is_empty() && sub_diffs.is_empty() && parse_error.is_none() {
                    (DiffOp::Same, Vec::new(), Vec::new())
                } else {
                    (DiffOp::Modify, sub_diffs, stmts)
                }
            }
        }
        (None, None) => (DiffOp::Same, Vec::new(), Vec::new()),
    };

    DiffItem {
        key,
        model_name: snap_meta.model_name.clone(),
        database: snap_meta.database.clone(),
        schema: snap_meta.schema.clone(),
        kind: SyncObjectKind::Table,
        name,
        op,
        selected: op != DiffOp::Same && parse_error.is_none(),
        parse_error,
        source_ddl,
        target_ddl,
        sub_diffs,
        source_table: source.cloned(),
        target_table: target.cloned(),
        source_def: None,
        target_def: None,
        statements,
    }
}

#[allow(clippy::too_many_arguments)]
fn diff_definitions(
    _mode: SyncMode,
    snap_meta: &CatalogSnapshot,
    sources: &[SnapshotDefinition],
    targets: &[SnapshotDefinition],
    default_kind: SyncObjectKind,
    scope: &Scope,
    dialect: Option<&dyn Dialect>,
    opts: &CompareOptions,
    norm: &dyn Fn(&str) -> String,
    out: &mut Vec<DiffItem>,
) {
    let mut target_map: HashMap<String, &SnapshotDefinition> = HashMap::new();
    for t in targets {
        target_map.insert(norm(&t.name), t);
    }
    let mut seen: HashSet<String> = HashSet::new();

    let kind_of = |d: &SnapshotDefinition| match d.kind {
        ModelRoutineKind::View => SyncObjectKind::View,
        ModelRoutineKind::Function => SyncObjectKind::Function,
        ModelRoutineKind::Procedure => SyncObjectKind::Procedure,
    };

    for src in sources {
        let k = norm(&src.name);
        let obj_kind = if default_kind == SyncObjectKind::View {
            SyncObjectKind::View
        } else {
            kind_of(src)
        };
        let key = format!(
            "{}:{}:{}:{:?}:{}",
            snap_meta.model_name, snap_meta.database, snap_meta.schema, obj_kind, src.name
        );
        if let Some(&tgt) = target_map.get(&k) {
            seen.insert(k);
            let parse_error = src.parse_error.clone().or_else(|| tgt.parse_error.clone());
            let same = parse_error.is_none()
                && normalize_ddl_text(&src.ddl) == normalize_ddl_text(&tgt.ddl);
            let op = if same { DiffOp::Same } else { DiffOp::Modify };
            let stmts = if !same && parse_error.is_none() {
                build_definition_modify_sql(dialect, scope, src, tgt)
            } else {
                Vec::new()
            };
            out.push(DiffItem {
                key,
                model_name: snap_meta.model_name.clone(),
                database: snap_meta.database.clone(),
                schema: snap_meta.schema.clone(),
                kind: obj_kind,
                name: src.name.clone(),
                op,
                selected: op != DiffOp::Same && parse_error.is_none(),
                parse_error,
                source_ddl: src.ddl.clone(),
                target_ddl: tgt.ddl.clone(),
                sub_diffs: Vec::new(),
                source_table: None,
                target_table: None,
                source_def: Some(src.clone()),
                target_def: Some(tgt.clone()),
                statements: stmts,
            });
        } else {
            let parse_error = src.parse_error.clone();
            let stmts = if parse_error.is_none() {
                build_definition_create_sql(dialect, scope, src)
            } else {
                Vec::new()
            };
            out.push(DiffItem {
                key,
                model_name: snap_meta.model_name.clone(),
                database: snap_meta.database.clone(),
                schema: snap_meta.schema.clone(),
                kind: obj_kind,
                name: src.name.clone(),
                op: DiffOp::Create,
                selected: parse_error.is_none(),
                parse_error,
                source_ddl: src.ddl.clone(),
                target_ddl: String::new(),
                sub_diffs: Vec::new(),
                source_table: None,
                target_table: None,
                source_def: Some(src.clone()),
                target_def: None,
                statements: stmts,
            });
        }
    }

    for tgt in targets {
        let k = norm(&tgt.name);
        if seen.contains(&k) {
            continue;
        }
        let obj_kind = if default_kind == SyncObjectKind::View {
            SyncObjectKind::View
        } else {
            kind_of(tgt)
        };
        let key = format!(
            "{}:{}:{}:{:?}:{}",
            snap_meta.model_name, snap_meta.database, snap_meta.schema, obj_kind, tgt.name
        );
        let parse_error = tgt.parse_error.clone();
        let stmts = if parse_error.is_none() {
            build_definition_drop_sql(dialect, scope, tgt, opts.use_cascade)
        } else {
            Vec::new()
        };
        out.push(DiffItem {
            key,
            model_name: snap_meta.model_name.clone(),
            database: snap_meta.database.clone(),
            schema: snap_meta.schema.clone(),
            kind: obj_kind,
            name: tgt.name.clone(),
            op: DiffOp::Delete,
            selected: parse_error.is_none(),
            parse_error,
            source_ddl: String::new(),
            target_ddl: tgt.ddl.clone(),
            sub_diffs: Vec::new(),
            source_table: None,
            target_table: None,
            source_def: None,
            target_def: Some(tgt.clone()),
            statements: stmts,
        });
    }
}

fn build_definition_create_sql(
    dialect: Option<&dyn Dialect>,
    scope: &Scope,
    src: &SnapshotDefinition,
) -> Vec<String> {
    let Some(d) = dialect else {
        return Vec::new();
    };
    let draft = DefinitionDraft {
        kind: src.kind.into(),
        name: src.name.clone(),
        previous: None,
        body: src.definition.body.clone(),
        raw: src.definition.raw,
        loaded: String::new(),
        server_ddl: String::new(),
        options: src.definition.options.clone(),
    };
    object_design::plan(d, scope, &draft).unwrap_or_else(|_| vec![src.ddl.clone()])
}

fn build_definition_modify_sql(
    dialect: Option<&dyn Dialect>,
    scope: &Scope,
    src: &SnapshotDefinition,
    tgt: &SnapshotDefinition,
) -> Vec<String> {
    let Some(d) = dialect else {
        return Vec::new();
    };
    let draft = DefinitionDraft {
        kind: src.kind.into(),
        name: src.name.clone(),
        previous: Some(tgt.name.clone()),
        body: src.definition.body.clone(),
        raw: src.definition.raw,
        loaded: tgt.definition.body.clone(),
        server_ddl: tgt.ddl.clone(),
        options: src.definition.options.clone(),
    };
    object_design::plan(d, scope, &draft).unwrap_or_else(|_| {
        let mut stmts = build_definition_drop_sql(Some(d), scope, tgt, false);
        stmts.extend(build_definition_create_sql(Some(d), scope, src));
        stmts
    })
}

fn build_definition_drop_sql(
    dialect: Option<&dyn Dialect>,
    scope: &Scope,
    tgt: &SnapshotDefinition,
    cascade: bool,
) -> Vec<String> {
    let Some(d) = dialect else {
        return Vec::new();
    };
    if tgt.kind == ModelRoutineKind::View {
        d.drop_object_sql(scope, ObjectKind::View, &tgt.name, true, cascade)
            .into_iter()
            .collect()
    } else {
        routine_drop_sql(d, scope, &tgt.definition, true, cascade)
            .into_iter()
            .collect()
    }
}

fn normalize_ddl_text(ddl: &str) -> String {
    ddl.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(';')
        .to_string()
}

fn normalize_table_for_compare(
    design: &TableDesign,
    dialect: Option<&dyn Dialect>,
    opts: &CompareOptions,
) -> TableDesign {
    let mut out = design.clone();
    if let Some(d) = dialect {
        for col in &mut out.columns {
            let mut def = col.definition.clone();
            if !opts.charset
                && let Ok(u) = edit_column(&def, ColumnProperty::Charset, "", d)
            {
                def = u;
            }
            if !opts.collation
                && let Ok(u) = edit_column(&def, ColumnProperty::Collation, "", d)
            {
                def = u;
            }
            if !opts.auto_increment {
                if let Ok(u) = edit_column(&def, ColumnProperty::AutoIncrement, "", d) {
                    def = u;
                }
                if let Ok(u) = edit_column(&def, ColumnProperty::Identity, "", d) {
                    def = u;
                }
            }
            col.definition = def;
        }
        out.constraints.retain(|c| {
            let Some(e) = parse_entry(c, d) else {
                return true;
            };
            match e.kind {
                EntryKind::Primary => opts.primary_keys,
                EntryKind::ForeignKey => opts.foreign_keys,
                EntryKind::Unique => opts.uniques,
                EntryKind::Check => opts.checks,
                EntryKind::Exclude => opts.excludes,
                EntryKind::Index => opts.indexes,
                EntryKind::Advanced => true,
            }
        });
    }
    if !opts.indexes {
        out.indexes.clear();
    }
    if !opts.triggers {
        out.triggers = None;
    }
    if !opts.table_options {
        out.options.clear();
    }
    if !opts.owner {
        out.owner.clear();
    }
    if !opts.partitions {
        out.partition.clear();
        out.partition_children.clear();
    }
    out
}

fn compute_table_sub_diffs(
    src_raw: &TableDesign,
    tgt_raw: &TableDesign,
    dialect: Option<&dyn Dialect>,
    opts: &CompareOptions,
    case_sensitive: bool,
) -> Vec<SubItemDiff> {
    let src = normalize_table_for_compare(src_raw, dialect, opts);
    let tgt = normalize_table_for_compare(tgt_raw, dialect, opts);
    let key_of = |s: &str| {
        if case_sensitive {
            s.to_string()
        } else {
            s.to_ascii_lowercase()
        }
    };
    let mut diffs = Vec::new();
    let tgt_cols: HashMap<String, &DesignColumn> =
        tgt.columns.iter().map(|c| (key_of(&c.name), c)).collect();
    let mut seen = HashSet::new();

    for sc in &src.columns {
        let k = key_of(&sc.name);
        if let Some(&tc) = tgt_cols.get(&k) {
            seen.insert(k);
            if sc.definition.trim() != tc.definition.trim() || sc.comment != tc.comment {
                diffs.push(SubItemDiff {
                    label: sc.name.clone(),
                    op: SubDiffOp::Changed,
                    source_detail: sc.definition.clone(),
                    target_detail: tc.definition.clone(),
                });
            }
        } else {
            diffs.push(SubItemDiff {
                label: sc.name.clone(),
                op: SubDiffOp::Added,
                source_detail: sc.definition.clone(),
                target_detail: String::new(),
            });
        }
    }
    for tc in &tgt.columns {
        if !seen.contains(&key_of(&tc.name)) {
            diffs.push(SubItemDiff {
                label: tc.name.clone(),
                op: SubDiffOp::Removed,
                source_detail: String::new(),
                target_detail: tc.definition.clone(),
            });
        }
    }

    let src_constraints: HashSet<&str> = src.constraints.iter().map(String::as_str).collect();
    let tgt_constraints: HashSet<&str> = tgt.constraints.iter().map(String::as_str).collect();
    for c in &src.constraints {
        if !tgt_constraints.contains(c.as_str()) {
            diffs.push(SubItemDiff {
                label: c.clone(),
                op: SubDiffOp::Added,
                source_detail: c.clone(),
                target_detail: String::new(),
            });
        }
    }
    for c in &tgt.constraints {
        if !src_constraints.contains(c.as_str()) {
            diffs.push(SubItemDiff {
                label: c.clone(),
                op: SubDiffOp::Removed,
                source_detail: String::new(),
                target_detail: c.clone(),
            });
        }
    }

    let src_indexes: HashSet<&str> = src.indexes.iter().map(String::as_str).collect();
    let tgt_indexes: HashSet<&str> = tgt.indexes.iter().map(String::as_str).collect();
    for idx in &src.indexes {
        if !tgt_indexes.contains(idx.as_str()) {
            diffs.push(SubItemDiff {
                label: idx.clone(),
                op: SubDiffOp::Added,
                source_detail: idx.clone(),
                target_detail: String::new(),
            });
        }
    }
    for idx in &tgt.indexes {
        if !src_indexes.contains(idx.as_str()) {
            diffs.push(SubItemDiff {
                label: idx.clone(),
                op: SubDiffOp::Removed,
                source_detail: String::new(),
                target_detail: idx.clone(),
            });
        }
    }

    diffs
}

fn align_design_for_plan(
    before: &TableDesign,
    after: &TableDesign,
    opts: &CompareOptions,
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
        } else {
            col.original = None;
        }
    }
    if !opts.triggers && before.triggers.is_some() {
        aligned.triggers = before.triggers.clone();
    }
    if !opts.table_options {
        aligned.options = before.options.clone();
    }
    if !opts.owner {
        aligned.owner = before.owner.clone();
    }
    if !opts.partitions {
        aligned.partition = before.partition.clone();
        aligned.partition_children = before.partition_children.clone();
    }
    aligned
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaselineChange {
    pub kind: SyncObjectKind,
    pub name: String,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct ExecutionLogEntry {
    pub sql: String,
    pub duration_ms: u128,
    pub success: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum ExecuteReport {
    ConcurrentBaselineMismatch(Vec<BaselineChange>),
    Completed {
        logs: Vec<ExecutionLogEntry>,
        succeeded: usize,
        failed: usize,
        rolled_back: bool,
        stopped_early: bool,
    },
}

/// Checks live target database baseline against the snapshot captured during Step 2 comparison.
pub fn detect_baseline_changes(
    selected_items: &[&DiffItem],
    fresh_live: &CatalogSnapshot,
    case_sensitive: bool,
) -> Vec<BaselineChange> {
    let eq = |a: &str, b: &str| {
        if case_sensitive {
            a == b
        } else {
            a.eq_ignore_ascii_case(b)
        }
    };
    let mut changes = Vec::new();
    for it in selected_items {
        if !it.selected || it.op == DiffOp::Same {
            continue;
        }
        match it.kind {
            SyncObjectKind::Table => {
                let fresh = fresh_live.tables.iter().find(|t| eq(&t.name, &it.name));
                match (it.op, &it.target_table, fresh) {
                    (DiffOp::Create, _, Some(_)) => changes.push(BaselineChange {
                        kind: it.kind,
                        name: it.name.clone(),
                        reason: "Table was created on target database after comparison.".into(),
                    }),
                    (DiffOp::Modify | DiffOp::Delete, Some(orig), None) => {
                        let _ = orig;
                        changes.push(BaselineChange {
                            kind: it.kind,
                            name: it.name.clone(),
                            reason: "Table was dropped on target database after comparison.".into(),
                        });
                    }
                    (DiffOp::Modify | DiffOp::Delete, Some(orig), Some(now)) => {
                        let changed = match (&orig.live_snapshot, &now.live_snapshot) {
                            (Some(a), Some(b)) => a != b,
                            _ => orig.design != now.design,
                        };
                        if changed {
                            changes.push(BaselineChange {
                                kind: it.kind,
                                name: it.name.clone(),
                                reason:
                                    "Table structure changed on target database after comparison."
                                        .into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            SyncObjectKind::View => {
                let fresh = fresh_live.views.iter().find(|v| eq(&v.name, &it.name));
                check_def_baseline(it, fresh, eq, &mut changes);
            }
            SyncObjectKind::Function | SyncObjectKind::Procedure => {
                let fresh = fresh_live.routines.iter().find(|r| eq(&r.name, &it.name));
                check_def_baseline(it, fresh, eq, &mut changes);
            }
        }
    }
    changes
}

fn check_def_baseline(
    it: &DiffItem,
    fresh: Option<&SnapshotDefinition>,
    _eq: impl Fn(&str, &str) -> bool,
    changes: &mut Vec<BaselineChange>,
) {
    match (it.op, &it.target_def, fresh) {
        (DiffOp::Create, _, Some(_)) => changes.push(BaselineChange {
            kind: it.kind,
            name: it.name.clone(),
            reason: "Object was created on target database after comparison.".into(),
        }),
        (DiffOp::Modify | DiffOp::Delete, Some(_), None) => changes.push(BaselineChange {
            kind: it.kind,
            name: it.name.clone(),
            reason: "Object was dropped on target database after comparison.".into(),
        }),
        (DiffOp::Modify | DiffOp::Delete, Some(orig), Some(now))
            if normalize_ddl_text(&orig.ddl) != normalize_ddl_text(&now.ddl) =>
        {
            changes.push(BaselineChange {
                kind: it.kind,
                name: it.name.clone(),
                reason: "Object definition changed on target database after comparison.".into(),
            });
        }
        _ => {}
    }
}

/// Re-reads the target database baseline on `r`, verifies no concurrent changes occurred for
/// checked items, and executes `steps` on the exclusive operation session.
pub async fn verify_and_execute_deployment(
    r: &mut dyn Relational,
    scope: &Scope,
    items: &[DiffItem],
    steps: &[DeploymentStep],
    opts: &CompareOptions,
    continue_on_error: bool,
) -> DbResult<ExecuteReport> {
    let d = r.dialect();
    let fresh = CatalogSnapshot::load_live(r, scope, false).await?;
    let selected: Vec<&DiffItem> = items
        .iter()
        .filter(|it| it.selected && it.op != DiffOp::Same && it.parse_error.is_none())
        .collect();
    let changes =
        detect_baseline_changes(&selected, &fresh, opts.is_case_sensitive(Some(d.as_ref())));
    if !changes.is_empty() {
        return Ok(ExecuteReport::ConcurrentBaselineMismatch(changes));
    }

    if let Some(sql) = d.prepare_database_sql(&scope.database) {
        r.execute(&sql).await?;
    }
    if let Some(schema) = scope.schema.as_deref().or(d.default_schema())
        && let Some(sql) = d.set_search_path_sql(schema)
    {
        r.execute(&sql).await?;
    }

    let transactional = d.features().transactional_ddl;
    let errors_abort_tx = d.features().errors_abort_transaction;
    if transactional {
        r.execute(if d.features().begin_immediate {
            "BEGIN IMMEDIATE"
        } else {
            d.begin_transaction()
        })
        .await?;
    }

    let mut logs = Vec::with_capacity(steps.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut stopped_early = false;
    let mut rolled_back = false;

    for (ix, step) in steps.iter().enumerate() {
        let use_savepoint = transactional && continue_on_error && errors_abort_tx;
        let sp_name = format!("naviduck_sync_sp_{ix}");
        if use_savepoint {
            r.execute(&d.savepoint_sql(&sp_name)).await?;
        }
        let started = Instant::now();
        let res = r.execute(&step.sql).await;
        let duration_ms = started.elapsed().as_millis();
        match res {
            Ok(_) => {
                if use_savepoint && let Some(rel_sql) = d.release_savepoint_sql(&sp_name) {
                    let _ = r.execute(&rel_sql).await;
                }
                succeeded += 1;
                logs.push(ExecutionLogEntry {
                    sql: step.sql.clone(),
                    duration_ms,
                    success: true,
                    error: None,
                });
            }
            Err(err) => {
                failed += 1;
                if use_savepoint {
                    let _ = r.execute(&d.rollback_savepoint_sql(&sp_name)).await;
                }
                logs.push(ExecutionLogEntry {
                    sql: step.sql.clone(),
                    duration_ms,
                    success: false,
                    error: Some(err.to_string()),
                });
                if !continue_on_error {
                    stopped_early = true;
                    break;
                }
            }
        }
    }

    if transactional {
        if stopped_early {
            let _ = r.execute("ROLLBACK").await;
            rolled_back = true;
        } else if let Err(err) = r.execute("COMMIT").await {
            let _ = r.execute("ROLLBACK").await;
            return Err(err);
        }
    }

    Ok(ExecuteReport::Completed {
        logs,
        succeeded,
        failed,
        rolled_back,
        stopped_early,
    })
}

/// Fetches occupied SQLite table names when `dialect.features().rebuilds_tables` is true.
pub async fn load_occupied_tables(r: &mut dyn Relational, scope: &Scope) -> Vec<String> {
    if r.dialect().features().rebuilds_tables {
        sqlite_table_names(r, scope).await.unwrap_or_default()
    } else {
        Vec::new()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelApplyStatus {
    Applied,
    Skipped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelApplyLogEntry {
    pub kind: SyncObjectKind,
    pub name: String,
    pub op: DiffOp,
    pub status: ModelApplyStatus,
    pub detail: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ModelApplyReport {
    pub applied_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub removed_from_diagrams: BTreeMap<String, Vec<String>>,
    pub entries: Vec<ModelApplyLogEntry>,
}

/// Applies checked [`DiffItem`] entries locally into `target_doc` for
/// `DatabaseToModel` (`F-MDL-007`) and `CompareWorkspaces` (`F-MDL-008`).
/// Never writes to any database or modifies the reference workspace.
pub fn apply_diff_items_to_workspace(
    target_doc: &mut WorkspaceDoc,
    reference_ws: Option<&WorkspaceDoc>,
    fixed_target_model_id: Option<Uuid>,
    items: &[DiffItem],
    case_sensitive: bool,
) -> ModelApplyReport {
    let eq = |a: &str, b: &str| {
        if case_sensitive {
            a == b
        } else {
            a.eq_ignore_ascii_case(b)
        }
    };
    let mut entries = Vec::new();
    let mut applied_count = 0usize;
    let mut skipped_count = 0usize;
    let mut failed_count = 0usize;
    let mut removed_from_diagrams: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for it in items {
        if it.op == DiffOp::Same {
            continue;
        }
        if let Some(err) = &it.parse_error {
            failed_count += 1;
            entries.push(ModelApplyLogEntry {
                kind: it.kind,
                name: it.name.clone(),
                op: it.op,
                status: ModelApplyStatus::Failed,
                detail: Some(err.clone()),
            });
            continue;
        }
        if !it.selected {
            skipped_count += 1;
            entries.push(ModelApplyLogEntry {
                kind: it.kind,
                name: it.name.clone(),
                op: it.op,
                status: ModelApplyStatus::Skipped,
                detail: Some("Unchecked".into()),
            });
            continue;
        }

        // Resolve target model inside target_doc.
        let model_id = if let Some(fixed) = fixed_target_model_id {
            fixed
        } else if let Some(existing) = target_doc
            .models
            .iter()
            .find(|m| eq(&m.name, &it.model_name))
        {
            if !existing.kind.is_physical() {
                failed_count += 1;
                entries.push(ModelApplyLogEntry {
                    kind: it.kind,
                    name: it.name.clone(),
                    op: it.op,
                    status: ModelApplyStatus::Failed,
                    detail: Some(format!(
                        "Target model '{}' is not a physical model.",
                        existing.name
                    )),
                });
                continue;
            }
            existing.id
        } else if it.op == DiffOp::Create {
            let ref_spec = reference_ws
                .and_then(|ws| ws.models.iter().find(|m| eq(&m.name, &it.model_name)))
                .map(|m| m.kind.clone());
            let Some(ModelKind::Physical(spec)) = ref_spec else {
                failed_count += 1;
                entries.push(ModelApplyLogEntry {
                    kind: it.kind,
                    name: it.name.clone(),
                    op: it.op,
                    status: ModelApplyStatus::Failed,
                    detail: Some("Target model kind is unsupported.".into()),
                });
                continue;
            };
            let mut new_model = Model::new_physical(&it.model_name, spec, None);
            new_model.databases.clear();
            let id = new_model.id;
            target_doc.models.push(new_model);
            id
        } else {
            failed_count += 1;
            entries.push(ModelApplyLogEntry {
                kind: it.kind,
                name: it.name.clone(),
                op: it.op,
                status: ModelApplyStatus::Failed,
                detail: Some(format!("Target model '{}' not found.", it.model_name)),
            });
            continue;
        };

        match it.op {
            DiffOp::Create | DiffOp::Modify => {
                let Some(model) = target_doc.model_mut(model_id) else {
                    continue;
                };
                if !model.kind.is_physical() {
                    failed_count += 1;
                    entries.push(ModelApplyLogEntry {
                        kind: it.kind,
                        name: it.name.clone(),
                        op: it.op,
                        status: ModelApplyStatus::Failed,
                        detail: Some("Target model must be physical.".into()),
                    });
                    continue;
                }
                let schema = ensure_schema_mut(model, &it.database, &it.schema, eq);
                match it.kind {
                    SyncObjectKind::Table => {
                        let Some(src_tbl) = &it.source_table else {
                            failed_count += 1;
                            entries.push(ModelApplyLogEntry {
                                kind: it.kind,
                                name: it.name.clone(),
                                op: it.op,
                                status: ModelApplyStatus::Failed,
                                detail: Some("Missing source table definition.".into()),
                            });
                            continue;
                        };
                        if let Some(existing) =
                            schema.tables.iter_mut().find(|t| eq(t.name(), &it.name))
                        {
                            existing.role = src_tbl.role;
                            existing.design = src_tbl.design.clone();
                        } else {
                            schema.tables.push(ModelTable::new(
                                &src_tbl.name,
                                src_tbl.role,
                                src_tbl.design.clone(),
                            ));
                        }
                    }
                    SyncObjectKind::View => {
                        let Some(src_def) = &it.source_def else {
                            failed_count += 1;
                            continue;
                        };
                        if let Some(existing) =
                            schema.views.iter_mut().find(|v| eq(&v.name, &it.name))
                        {
                            existing.body = src_def.definition.body.clone();
                            existing.raw = src_def.definition.raw;
                            existing.options = src_def.definition.options.clone();
                        } else {
                            schema.views.push(ModelDefinition {
                                id: Uuid::new_v4(),
                                kind: ModelRoutineKind::View,
                                name: src_def.name.clone(),
                                body: src_def.definition.body.clone(),
                                raw: src_def.definition.raw,
                                options: src_def.definition.options.clone(),
                            });
                        }
                    }
                    SyncObjectKind::Function | SyncObjectKind::Procedure => {
                        let Some(src_def) = &it.source_def else {
                            failed_count += 1;
                            continue;
                        };
                        if let Some(existing) =
                            schema.routines.iter_mut().find(|r| eq(&r.name, &it.name))
                        {
                            existing.kind = src_def.kind;
                            existing.body = src_def.definition.body.clone();
                            existing.raw = src_def.definition.raw;
                            existing.options = src_def.definition.options.clone();
                        } else {
                            schema.routines.push(ModelDefinition {
                                id: Uuid::new_v4(),
                                kind: src_def.kind,
                                name: src_def.name.clone(),
                                body: src_def.definition.body.clone(),
                                raw: src_def.definition.raw,
                                options: src_def.definition.options.clone(),
                            });
                        }
                    }
                }
                applied_count += 1;
                entries.push(ModelApplyLogEntry {
                    kind: it.kind,
                    name: it.name.clone(),
                    op: it.op,
                    status: ModelApplyStatus::Applied,
                    detail: None,
                });
            }
            DiffOp::Delete => {
                let obj_id = find_object_id_in_model(
                    target_doc.model(model_id),
                    &it.database,
                    &it.schema,
                    it.kind,
                    &it.name,
                    eq,
                );
                if let Some(oid) = obj_id {
                    let diag_names = target_doc.diagrams_referencing(oid);
                    if !diag_names.is_empty() {
                        removed_from_diagrams.insert(it.name.clone(), diag_names.clone());
                    }
                    target_doc.delete_model_object(model_id, oid);
                    applied_count += 1;
                    entries.push(ModelApplyLogEntry {
                        kind: it.kind,
                        name: it.name.clone(),
                        op: DiffOp::Delete,
                        status: ModelApplyStatus::Applied,
                        detail: if diag_names.is_empty() {
                            None
                        } else {
                            Some(format!("Removed from diagrams: {}", diag_names.join(", ")))
                        },
                    });
                } else {
                    skipped_count += 1;
                    entries.push(ModelApplyLogEntry {
                        kind: it.kind,
                        name: it.name.clone(),
                        op: DiffOp::Delete,
                        status: ModelApplyStatus::Skipped,
                        detail: Some("Object no longer exists in target model.".into()),
                    });
                }
            }
            DiffOp::Same => {}
        }
    }

    ModelApplyReport {
        applied_count,
        skipped_count,
        failed_count,
        removed_from_diagrams,
        entries,
    }
}

fn ensure_schema_mut<'a>(
    model: &'a mut Model,
    database: &str,
    schema_name: &str,
    eq: impl Fn(&str, &str) -> bool,
) -> &'a mut ModelSchema {
    let db_name = if database.trim().is_empty() {
        "Database"
    } else {
        database.trim()
    };
    let db_ix = model
        .databases
        .iter()
        .position(|d| eq(&d.name, db_name))
        .unwrap_or_else(|| {
            model.databases.push(ModelDatabase {
                id: Uuid::new_v4(),
                name: db_name.to_string(),
                schemas: Vec::new(),
            });
            model.databases.len() - 1
        });
    let db = &mut model.databases[db_ix];
    let sch_ix = db
        .schemas
        .iter()
        .position(|s| eq(&s.name, schema_name))
        .unwrap_or_else(|| {
            db.schemas.push(ModelSchema::new(schema_name));
            db.schemas.len() - 1
        });
    &mut db.schemas[sch_ix]
}

fn find_object_id_in_model(
    model: Option<&Model>,
    database: &str,
    schema_name: &str,
    kind: SyncObjectKind,
    name: &str,
    eq: impl Fn(&str, &str) -> bool,
) -> Option<Uuid> {
    let model = model?;
    let db = model
        .databases
        .iter()
        .find(|d| eq(&d.name, database))
        .or_else(|| model.databases.first())?;
    let sch = db
        .schemas
        .iter()
        .find(|s| eq(&s.name, schema_name))
        .or_else(|| db.schemas.first())?;
    match kind {
        SyncObjectKind::Table => sch.tables.iter().find(|t| eq(t.name(), name)).map(|t| t.id),
        SyncObjectKind::View => sch.views.iter().find(|v| eq(&v.name, name)).map(|v| v.id),
        SyncObjectKind::Function | SyncObjectKind::Procedure => sch
            .routines
            .iter()
            .find(|r| eq(&r.name, name))
            .map(|r| r.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::diagram::{DiagramDoc, DiagramItemDoc};
    use crate::document::model::{ModelingMethod, PhysicalSpec};
    use naviduck_util::diagram::Rect;

    #[test]
    fn diff_snapshots_detects_create_modify_delete_same_and_respects_options() {
        let pg = naviduck_postgres::PostgresDialect;
        let scope = Scope::new("c1", "app", Some("public".into()));

        let mut model = Model::new_physical(
            "App",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "postgres".into(),
                target_version: "16".into(),
            },
            Some("public"),
        );
        // Same table
        let mut users = TableDesign::blank(&pg);
        users.name = "users".into();
        // Modified table (extra column)
        let mut orders = TableDesign::blank(&pg);
        orders.name = "orders".into();
        orders
            .columns
            .push(DesignColumn::new(2, "total", "numeric(10,2) NOT NULL"));
        // Created table (with FK referencing orders)
        let mut items = TableDesign::blank(&pg);
        items.name = "order_items".into();
        items
            .columns
            .push(DesignColumn::new(2, "order_id", "integer NOT NULL"));
        items.constraints.push(
            "CONSTRAINT fk_item_order FOREIGN KEY (\"order_id\") REFERENCES \"orders\" (\"id\")"
                .into(),
        );

        let sch = &mut model.databases[0].schemas[0];
        sch.tables
            .push(ModelTable::new("users", TableRole::Normal, users.clone()));
        sch.tables
            .push(ModelTable::new("orders", TableRole::Normal, orders.clone()));
        sch.tables
            .push(ModelTable::new("order_items", TableRole::Normal, items));

        // Target DB has users (identical), orders (without `total`), and legacy_logs (to be deleted).
        let mut orders_old = TableDesign::blank(&pg);
        orders_old.name = "orders".into();
        let mut legacy = TableDesign::blank(&pg);
        legacy.name = "legacy_logs".into();

        let src_snap = CatalogSnapshot::from_model(&model, "Database", "public", Some(&pg));
        let tgt_snap = CatalogSnapshot {
            model_name: "DB".into(),
            database: "app".into(),
            schema: "public".into(),
            tables: vec![
                SnapshotTable {
                    name: "users".into(),
                    role: TableRole::Normal,
                    design: users,
                    live_snapshot: None,
                    parse_error: None,
                },
                SnapshotTable {
                    name: "orders".into(),
                    role: TableRole::Normal,
                    design: orders_old,
                    live_snapshot: None,
                    parse_error: None,
                },
                SnapshotTable {
                    name: "legacy_logs".into(),
                    role: TableRole::Normal,
                    design: legacy,
                    live_snapshot: None,
                    parse_error: None,
                },
            ],
            views: Vec::new(),
            routines: Vec::new(),
        };

        let plan = diff_snapshots(
            SyncMode::ModelToDatabase,
            &src_snap,
            &tgt_snap,
            &scope,
            Some(&pg),
            &CompareOptions::default(),
            &[],
        );

        assert_eq!(plan.items.len(), 4);
        let find = |n: &str| plan.items.iter().find(|i| i.name == n).unwrap();
        assert_eq!(find("users").op, DiffOp::Same);
        assert_eq!(find("orders").op, DiffOp::Modify);
        assert_eq!(find("orders").sub_diffs.len(), 1);
        assert_eq!(find("orders").sub_diffs[0].label, "total");
        assert_eq!(find("order_items").op, DiffOp::Create);
        assert_eq!(find("legacy_logs").op, DiffOp::Delete);
        assert!(plan.steps.iter().any(|s| {
            s.sql
                .contains("ALTER TABLE \"public\".\"orders\" ADD COLUMN")
        }));
        assert!(
            plan.steps
                .iter()
                .any(|s| s.sql.contains("DROP TABLE \"public\".\"legacy_logs\""))
        );
    }

    #[test]
    fn sqlite_sync_to_database_executes_and_blocks_concurrent_baseline_drift() {
        use naviduck_db::driver::Driver as _;
        use naviduck_db::params::ConnectParams;

        let driver = naviduck_sqlite::SqliteDriver::default();
        let db_file = std::env::temp_dir().join(format!(
            "naviduck-er-sync-live-{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&db_file);

        let scope = Scope::new("sqlite-sync-test", "main", None);

        naviduck_db::runtime::runtime().block_on(async {
            let mut session = driver
                .connect(ConnectParams {
                    file: Some(db_file.clone()),
                    create_new: true,
                    ..Default::default()
                })
                .await
                .unwrap();
            let r = session.relational().unwrap();
            r.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)")
                .await
                .unwrap();
            r.execute("CREATE TABLE old_tmp (id INTEGER PRIMARY KEY)")
                .await
                .unwrap();

            let d = r.dialect();
            let live_snap = CatalogSnapshot::load_live(r, &scope, false).await.unwrap();
            let occupied = load_occupied_tables(r, &scope).await;

            // Build model with modified `users` (extra `email`), new `orders`, and without `old_tmp`.
            let mut model = Model::new_physical(
                "M",
                PhysicalSpec {
                    method: ModelingMethod::Relational,
                    target_driver: "sqlite".into(),
                    target_version: "3".into(),
                },
                None,
            );
            let mut users = live_snap
                .tables
                .iter()
                .find(|t| t.name == "users")
                .unwrap()
                .design
                .clone();
            users
                .columns
                .push(DesignColumn::new(99, "email", "TEXT"));
            let mut orders = TableDesign::blank(d.as_ref());
            orders.name = "orders".into();

            model.databases[0].schemas[0]
                .tables
                .push(ModelTable::new("users", TableRole::Normal, users));
            model.databases[0].schemas[0]
                .tables
                .push(ModelTable::new("orders", TableRole::Normal, orders));

            let src_snap =
                CatalogSnapshot::from_model(&model, "Database", "", Some(d.as_ref()));
            let opts = CompareOptions::default();
            let plan = diff_snapshots(
                SyncMode::ModelToDatabase,
                &src_snap,
                &live_snap,
                &scope,
                Some(d.as_ref()),
                &opts,
                &occupied,
            );

            // Simulate concurrent drift before execution -> must reject!
            r.execute("ALTER TABLE users ADD COLUMN concurrent_col TEXT")
                .await
                .unwrap();
            let drifted = verify_and_execute_deployment(
                r,
                &scope,
                &plan.items,
                &plan.steps,
                &opts,
                false,
            )
            .await
            .unwrap();
            assert!(
                matches!(drifted, ExecuteReport::ConcurrentBaselineMismatch(ref c) if c.iter().any(|b| b.name == "users")),
                "{drifted:?}"
            );

            // Recompare against fresh snapshot and deploy cleanly.
            let fresh_snap = CatalogSnapshot::load_live(r, &scope, false).await.unwrap();
            let fresh_occupied = load_occupied_tables(r, &scope).await;
            let plan2 = diff_snapshots(
                SyncMode::ModelToDatabase,
                &src_snap,
                &fresh_snap,
                &scope,
                Some(d.as_ref()),
                &opts,
                &fresh_occupied,
            );
            let exec = verify_and_execute_deployment(
                r,
                &scope,
                &plan2.items,
                &plan2.steps,
                &opts,
                false,
            )
            .await
            .unwrap();
            match exec {
                ExecuteReport::Completed {
                    succeeded,
                    failed,
                    rolled_back,
                    ..
                } => {
                    assert!(succeeded > 0);
                    assert_eq!(failed, 0);
                    assert!(!rolled_back);
                }
                other => panic!("unexpected: {other:?}"),
            }

            let after = CatalogSnapshot::load_live(r, &scope, false).await.unwrap();
            assert!(after.tables.iter().any(|t| t.name == "orders"));
            assert!(!after.tables.iter().any(|t| t.name == "old_tmp"));
            let users_after = after.tables.iter().find(|t| t.name == "users").unwrap();
            assert!(users_after.design.columns.iter().any(|c| c.name == "email"));
        });

        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn compare_workspaces_applies_changes_and_cleans_diagram_refs_without_touching_reference() {
        let sqlite = naviduck_sqlite::SqliteDialect;

        let mut ref_ws = WorkspaceDoc::new("Reference");
        let mut ref_model = Model::new_physical(
            "Core",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "sqlite".into(),
                target_version: "3".into(),
            },
            None,
        );
        let mut t1 = TableDesign::blank(&sqlite);
        t1.name = "accounts".into();
        t1.columns.push(DesignColumn::new(2, "balance", "REAL"));
        ref_model.databases[0].schemas[0]
            .tables
            .push(ModelTable::new("accounts", TableRole::Normal, t1));
        ref_ws.models.push(ref_model);

        let mut cur_ws = WorkspaceDoc::new("Current");
        let mut cur_model = Model::new_physical(
            "Core",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "sqlite".into(),
                target_version: "3".into(),
            },
            None,
        );
        let mut cur_t1 = TableDesign::blank(&sqlite);
        cur_t1.name = "accounts".into();
        let mt1 = ModelTable::new("accounts", TableRole::Normal, cur_t1);
        let mt1_id = mt1.id;

        let mut cur_t2 = TableDesign::blank(&sqlite);
        cur_t2.name = "obsolete".into();
        let mt2 = ModelTable::new("obsolete", TableRole::Normal, cur_t2);
        let mt2_id = mt2.id;

        cur_model.databases[0].schemas[0].tables.push(mt1);
        cur_model.databases[0].schemas[0].tables.push(mt2);
        let cur_model_id = cur_model.id;
        cur_ws.models.push(cur_model);

        let mut diag = DiagramDoc::new("ER", Some(cur_model_id));
        diag.items.push(DiagramItemDoc::Table {
            id: 1,
            model_id: cur_model_id,
            table_id: mt1_id,
            rect: Rect::new(10.0, 10.0, 180.0, 90.0),
            color: None,
            bold_border: false,
            style_override: None,
            constrain_proportions: false,
            locked: false,
            z_index: 0,
        });
        diag.items.push(DiagramItemDoc::Table {
            id: 2,
            model_id: cur_model_id,
            table_id: mt2_id,
            rect: Rect::new(220.0, 10.0, 180.0, 90.0),
            color: None,
            bold_border: false,
            style_override: None,
            constrain_proportions: false,
            locked: false,
            z_index: 0,
        });
        cur_ws.diagrams.push(diag);

        let ref_snapshot = ref_ws.clone();
        let plan = diff_workspaces(&ref_ws, &cur_ws, &CompareOptions::default(), |_| {
            Some(std::sync::Arc::new(naviduck_sqlite::SqliteDialect))
        });
        assert_eq!(plan.items.len(), 2);

        let report =
            apply_diff_items_to_workspace(&mut cur_ws, Some(&ref_ws), None, &plan.items, false);
        assert_eq!(report.applied_count, 2);
        assert_eq!(report.failed_count, 0);
        assert!(report.removed_from_diagrams.contains_key("obsolete"));
        // Reference workspace is untouched.
        assert_eq!(ref_ws, ref_snapshot);
        // Current workspace updated in-place preserving `accounts` UUID and removing `obsolete` diagram item.
        let sch = &cur_ws.models[0].databases[0].schemas[0];
        assert_eq!(sch.tables.len(), 1);
        assert_eq!(sch.tables[0].id, mt1_id);
        assert_eq!(sch.tables[0].design.columns.len(), 2);
        assert_eq!(cur_ws.diagrams[0].items.len(), 1);
        assert_eq!(
            cur_ws.diagrams[0].items[0].referenced_object_id(),
            Some(mt1_id)
        );
    }
}
