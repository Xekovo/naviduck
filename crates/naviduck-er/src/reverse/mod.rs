//! Reverse database to model engine and wizard (`F-MDL-005`, 70-models-er.md §7).
//!
//! Reads relational catalog metadata (`list_objects`, `table_columns`, `foreign_keys`,
//! `object_ddl`, `naviduck_schema::table_design::load`) over a read-only metadata session
//! and writes verified objects into a target model/diagram without modifying the database.

pub mod wizard;

use std::collections::HashSet;

use naviduck_db::{ColumnInfo, DbResult, ForeignKey, Relational};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_schema::table_design::{
    self, DesignEntry, EntryKind, TableDesign, parse_entry, split_field_list,
};
use naviduck_sql::dialect::Dialect;
use naviduck_sql::span::{self, Lex, SpanKind};
use naviduck_util::diagram::{AutoLayoutOptions, Point, Rect};
use uuid::Uuid;

use crate::diagram_editor::actions::{apply_auto_layout, fitted_card_size};
use crate::document::WorkspaceDoc;
use crate::document::diagram::{DiagramDoc, DiagramItemDoc};
use crate::document::model::{
    EntityAttribute, LogicalType, Model, ModelDatabase, ModelDefinition, ModelEntity, ModelKind,
    ModelObjectRef, ModelRelationship, ModelRoutineKind, ModelSchema, ModelTable, TableRole,
};

pub use wizard::open_reverse_database_dialog;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReverseObjectKind {
    Table,
    View,
    Function,
    Procedure,
}

impl ReverseObjectKind {
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Table => "er.model.cat_tables",
            Self::View => "er.model.cat_views",
            Self::Function => "er.reverse.functions",
            Self::Procedure => "er.reverse.procedures",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ReverseSourceObject {
    pub kind: ReverseObjectKind,
    pub name: String,
    pub columns: Vec<ColumnInfo>,
    pub table_design: Option<TableDesign>,
    pub foreign_keys: Vec<ForeignKey>,
    pub definition_ddl: Option<String>,
    pub parse_error: Option<String>,
    pub conflict: bool,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub enum ReverseTargetModel {
    New(Model),
    Existing(Uuid),
}

#[derive(Clone, Debug)]
pub enum ReverseDiagramTarget {
    New(String),
    Existing(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportEntryStatus {
    Imported,
    Skipped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportLogEntry {
    pub kind: ReverseObjectKind,
    pub name: String,
    pub status: ImportEntryStatus,
    pub detail: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ReverseImportReport {
    pub model_id: Uuid,
    pub diagram_id: Option<Uuid>,
    pub entries: Vec<ImportLogEntry>,
    pub imported_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
}

/// Classifies `CREATE ... PROCEDURE` vs `CREATE ... FUNCTION` using the shared SQL lexer.
pub fn classify_routine_kind(ddl: &str, lex: Lex) -> ModelRoutineKind {
    for sp in span::spans(ddl, lex) {
        if sp.kind.is_comment() {
            continue;
        }
        if sp.kind == SpanKind::OpenParen {
            break;
        }
        if sp.kind == SpanKind::Word {
            let word = sp.text(ddl);
            if word.eq_ignore_ascii_case("PROCEDURE") {
                return ModelRoutineKind::Procedure;
            }
            if word.eq_ignore_ascii_case("FUNCTION") {
                return ModelRoutineKind::Function;
            }
        }
    }
    ModelRoutineKind::Function
}

/// Ensures explicit `foreign_keys` metadata (e.g. SQLite inline `REFERENCES`) is present in
/// `TableDesign::constraints` without duplicating table-level constraints or guessing.
pub fn reconcile_table_foreign_keys(
    design: &mut TableDesign,
    scope: &Scope,
    fks: &[ForeignKey],
    dialect: &dyn Dialect,
) {
    let mut existing: Vec<DesignEntry> = design
        .constraints
        .iter()
        .filter_map(|c| parse_entry(c, dialect))
        .filter(|e| e.kind == EntryKind::ForeignKey)
        .collect();

    let strip_quotes = |s: &str| -> String {
        let t = s.trim();
        for (open, close) in [('`', '`'), ('"', '"'), ('[', ']')] {
            if let Some(inner) = t.strip_prefix(open).and_then(|r| r.strip_suffix(close)) {
                return inner.to_string();
            }
        }
        t.to_string()
    };

    for fk in fks {
        if fk.column.is_empty() || fk.table.is_empty() || fk.referenced.is_empty() {
            continue;
        }
        if !design
            .columns
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&fk.column))
        {
            continue;
        }
        let already_covered = existing.iter().any(|entry| {
            if !entry.reference_table.eq_ignore_ascii_case(&fk.table) {
                return false;
            }
            let local = split_field_list(&entry.fields, dialect).unwrap_or_default();
            let refs = split_field_list(&entry.reference_fields, dialect).unwrap_or_default();
            local.iter().zip(refs.iter()).any(|(l, r)| {
                strip_quotes(l).eq_ignore_ascii_case(&fk.column)
                    && strip_quotes(r).eq_ignore_ascii_case(&fk.referenced)
            })
        });
        if already_covered {
            continue;
        }
        let mut entry = DesignEntry::new(EntryKind::ForeignKey);
        entry.fields = dialect.quote_ident(&fk.column);
        entry.reference_schema = if dialect.features().fk_reference_schema
            && !fk.schema.is_empty()
            && scope
                .schema
                .as_deref()
                .is_none_or(|s| !s.eq_ignore_ascii_case(&fk.schema))
        {
            fk.schema.clone()
        } else {
            String::new()
        };
        entry.reference_table = fk.table.clone();
        entry.reference_fields = dialect.quote_ident(&fk.referenced);
        if let Ok(sql) = entry.sql(dialect, scope, &design.name, false) {
            design.constraints.push(sql);
            existing.push(entry);
        }
    }
}

/// Loads all tables, views, and functions/procedures from `scope` on a read-only metadata
/// session (`Sessions::run_rel`). Never executes write SQL or reads table row data.
pub async fn load_reverse_scope(
    r: &mut dyn Relational,
    scope: &Scope,
    include_system: bool,
) -> DbResult<Vec<ReverseSourceObject>> {
    let dialect = r.dialect();
    let supported_kinds = r.object_kinds();
    let mut out = Vec::new();

    let visible = |name: &str| include_system || !dialect.is_system_object(name);

    if supported_kinds.contains(&ObjectKind::Table) {
        let tables = r.list_objects(scope, ObjectKind::Table).await?;
        for obj in tables {
            if !visible(&obj.name) {
                continue;
            }
            let columns = r.table_columns(scope, &obj.name).await.unwrap_or_default();
            let fks = r.foreign_keys(scope, &obj.name).await.unwrap_or_default();
            match table_design::load(r, scope, &obj.name).await {
                Ok(mut snapshot) => {
                    reconcile_table_foreign_keys(
                        &mut snapshot.design,
                        scope,
                        &fks,
                        dialect.as_ref(),
                    );
                    match snapshot
                        .design
                        .create_sql(dialect.as_ref(), scope, &snapshot.design.name)
                    {
                        Ok(_) => out.push(ReverseSourceObject {
                            kind: ReverseObjectKind::Table,
                            name: obj.name,
                            columns,
                            table_design: Some(snapshot.design),
                            foreign_keys: fks,
                            definition_ddl: None,
                            parse_error: None,
                            conflict: false,
                            selected: true,
                        }),
                        Err(err) => out.push(ReverseSourceObject {
                            kind: ReverseObjectKind::Table,
                            name: obj.name,
                            columns,
                            table_design: None,
                            foreign_keys: Vec::new(),
                            definition_ddl: None,
                            parse_error: Some(err.to_string()),
                            conflict: true,
                            selected: false,
                        }),
                    }
                }
                Err(err) => out.push(ReverseSourceObject {
                    kind: ReverseObjectKind::Table,
                    name: obj.name,
                    columns,
                    table_design: None,
                    foreign_keys: Vec::new(),
                    definition_ddl: None,
                    parse_error: Some(err.to_string()),
                    conflict: true,
                    selected: false,
                }),
            }
        }
    }

    if supported_kinds.contains(&ObjectKind::View) {
        let views = r.list_objects(scope, ObjectKind::View).await?;
        for obj in views {
            if !visible(&obj.name) {
                continue;
            }
            match r.object_ddl(scope, ObjectKind::View, &obj.name).await {
                Ok(ddl) if !ddl.trim().is_empty() => out.push(ReverseSourceObject {
                    kind: ReverseObjectKind::View,
                    name: obj.name,
                    columns: Vec::new(),
                    table_design: None,
                    foreign_keys: Vec::new(),
                    definition_ddl: Some(ddl),
                    parse_error: None,
                    conflict: false,
                    selected: true,
                }),
                Ok(_) => out.push(ReverseSourceObject {
                    kind: ReverseObjectKind::View,
                    name: obj.name,
                    columns: Vec::new(),
                    table_design: None,
                    foreign_keys: Vec::new(),
                    definition_ddl: None,
                    parse_error: Some("Empty view definition.".to_string()),
                    conflict: true,
                    selected: false,
                }),
                Err(err) => out.push(ReverseSourceObject {
                    kind: ReverseObjectKind::View,
                    name: obj.name,
                    columns: Vec::new(),
                    table_design: None,
                    foreign_keys: Vec::new(),
                    definition_ddl: None,
                    parse_error: Some(err.to_string()),
                    conflict: true,
                    selected: false,
                }),
            }
        }
    }

    if supported_kinds.contains(&ObjectKind::Function) {
        let routines = r.list_objects(scope, ObjectKind::Function).await?;
        for obj in routines {
            if !visible(&obj.name) {
                continue;
            }
            match r.object_ddl(scope, ObjectKind::Function, &obj.name).await {
                Ok(ddl) if !ddl.trim().is_empty() => {
                    let kind = match classify_routine_kind(&ddl, dialect.lex()) {
                        ModelRoutineKind::Procedure => ReverseObjectKind::Procedure,
                        _ => ReverseObjectKind::Function,
                    };
                    out.push(ReverseSourceObject {
                        kind,
                        name: obj.name,
                        columns: Vec::new(),
                        table_design: None,
                        foreign_keys: Vec::new(),
                        definition_ddl: Some(ddl),
                        parse_error: None,
                        conflict: false,
                        selected: true,
                    });
                }
                Ok(_) => out.push(ReverseSourceObject {
                    kind: ReverseObjectKind::Function,
                    name: obj.name,
                    columns: Vec::new(),
                    table_design: None,
                    foreign_keys: Vec::new(),
                    definition_ddl: None,
                    parse_error: Some("Empty routine definition.".to_string()),
                    conflict: true,
                    selected: false,
                }),
                Err(err) => out.push(ReverseSourceObject {
                    kind: ReverseObjectKind::Function,
                    name: obj.name,
                    columns: Vec::new(),
                    table_design: None,
                    foreign_keys: Vec::new(),
                    definition_ddl: None,
                    parse_error: Some(err.to_string()),
                    conflict: true,
                    selected: false,
                }),
            }
        }
    }

    Ok(out)
}

/// Evaluates name conflicts against an existing target model (no conflicts for new models).
pub fn mark_conflicts(
    objects: &mut [ReverseSourceObject],
    existing_model: Option<&Model>,
    target_database: &str,
    target_schema: &str,
) {
    for obj in objects {
        let has_name_conflict = existing_model.is_some_and(|model| {
            model_has_object(model, target_database, target_schema, obj.kind, &obj.name)
        });
        obj.conflict = has_name_conflict || obj.parse_error.is_some();
    }
}

fn model_has_object(
    model: &Model,
    target_database: &str,
    target_schema: &str,
    kind: ReverseObjectKind,
    name: &str,
) -> bool {
    match &model.kind {
        ModelKind::Conceptual | ModelKind::Logical => {
            kind == ReverseObjectKind::Table
                && model
                    .entities
                    .iter()
                    .any(|e| e.name.eq_ignore_ascii_case(name))
        }
        ModelKind::Physical(_) => {
            let Some(db) = model
                .databases
                .iter()
                .find(|d| d.name.eq_ignore_ascii_case(target_database))
            else {
                return false;
            };
            let Some(schema) = db
                .schemas
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(target_schema))
            else {
                return false;
            };
            match kind {
                ReverseObjectKind::Table => schema
                    .tables
                    .iter()
                    .any(|t| t.name().eq_ignore_ascii_case(name)),
                ReverseObjectKind::View => schema
                    .views
                    .iter()
                    .any(|v| v.name.eq_ignore_ascii_case(name)),
                ReverseObjectKind::Function | ReverseObjectKind::Procedure => schema
                    .routines
                    .iter()
                    .any(|r| r.name.eq_ignore_ascii_case(name)),
            }
        }
    }
}

fn ensure_target_schema<'a>(
    model: &'a mut Model,
    target_database: &str,
    target_schema: &str,
) -> &'a mut ModelSchema {
    let db_name = if target_database.trim().is_empty() {
        "Database"
    } else {
        target_database.trim()
    };
    let db_ix = model
        .databases
        .iter()
        .position(|d| d.name.eq_ignore_ascii_case(db_name))
        .unwrap_or_else(|| {
            model.databases.push(ModelDatabase {
                id: Uuid::new_v4(),
                name: db_name.to_string(),
                schemas: Vec::new(),
            });
            model.databases.len() - 1
        });
    let db = &mut model.databases[db_ix];
    let schema_ix = db
        .schemas
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(target_schema))
        .unwrap_or_else(|| {
            db.schemas.push(ModelSchema::new(target_schema));
            db.schemas.len() - 1
        });
    &mut db.schemas[schema_ix]
}

/// Applies the reverse-engineered objects into `doc` (local document only) and optionally
/// adds them to a diagram with Sugiyama auto-layout.
pub fn apply_reverse_import(
    doc: &mut WorkspaceDoc,
    target_model: ReverseTargetModel,
    target_database: &str,
    target_schema: &str,
    objects: &[ReverseSourceObject],
    diagram_target: Option<ReverseDiagramTarget>,
) -> ReverseImportReport {
    let model_id = match target_model {
        ReverseTargetModel::New(model) => {
            let id = model.id;
            doc.models.push(model);
            id
        }
        ReverseTargetModel::Existing(id) => id,
    };

    let mut entries = Vec::with_capacity(objects.len());
    let mut imported_refs: Vec<ModelObjectRef> = Vec::new();
    let mut imported_table_fks: Vec<(String, Vec<ForeignKey>)> = Vec::new();

    if let Some(model) = doc.model_mut(model_id) {
        let is_physical = model.kind.is_physical();
        for obj in objects {
            if let Some(err) = &obj.parse_error {
                entries.push(ImportLogEntry {
                    kind: obj.kind,
                    name: obj.name.clone(),
                    status: ImportEntryStatus::Failed,
                    detail: Some(err.clone()),
                });
                continue;
            }
            if !obj.selected {
                let reason = if obj.conflict {
                    "Kept existing target object".to_string()
                } else {
                    "Not selected".to_string()
                };
                entries.push(ImportLogEntry {
                    kind: obj.kind,
                    name: obj.name.clone(),
                    status: ImportEntryStatus::Skipped,
                    detail: Some(reason),
                });
                continue;
            }

            if is_physical {
                let schema = ensure_target_schema(model, target_database, target_schema);
                match obj.kind {
                    ReverseObjectKind::Table => {
                        let Some(design) = &obj.table_design else {
                            entries.push(ImportLogEntry {
                                kind: obj.kind,
                                name: obj.name.clone(),
                                status: ImportEntryStatus::Failed,
                                detail: Some("Missing parsed table design".to_string()),
                            });
                            continue;
                        };
                        let id = if let Some(existing) = schema
                            .tables
                            .iter_mut()
                            .find(|t| t.name().eq_ignore_ascii_case(&obj.name))
                        {
                            existing.design = design.clone();
                            existing.id
                        } else {
                            let tbl = ModelTable::new(&obj.name, TableRole::Normal, design.clone());
                            let id = tbl.id;
                            schema.tables.push(tbl);
                            id
                        };
                        imported_refs.push(ModelObjectRef::Table(id));
                        entries.push(ImportLogEntry {
                            kind: obj.kind,
                            name: obj.name.clone(),
                            status: ImportEntryStatus::Imported,
                            detail: None,
                        });
                    }
                    ReverseObjectKind::View => {
                        let Some(ddl) = &obj.definition_ddl else {
                            entries.push(ImportLogEntry {
                                kind: obj.kind,
                                name: obj.name.clone(),
                                status: ImportEntryStatus::Failed,
                                detail: Some("Missing view DDL".to_string()),
                            });
                            continue;
                        };
                        let id = if let Some(existing) = schema
                            .views
                            .iter_mut()
                            .find(|v| v.name.eq_ignore_ascii_case(&obj.name))
                        {
                            existing.body = ddl.clone();
                            existing.raw = true;
                            existing.id
                        } else {
                            let view =
                                ModelDefinition::from_ddl(ModelRoutineKind::View, &obj.name, ddl);
                            let id = view.id;
                            schema.views.push(view);
                            id
                        };
                        imported_refs.push(ModelObjectRef::View(id));
                        entries.push(ImportLogEntry {
                            kind: obj.kind,
                            name: obj.name.clone(),
                            status: ImportEntryStatus::Imported,
                            detail: None,
                        });
                    }
                    ReverseObjectKind::Function | ReverseObjectKind::Procedure => {
                        let Some(ddl) = &obj.definition_ddl else {
                            entries.push(ImportLogEntry {
                                kind: obj.kind,
                                name: obj.name.clone(),
                                status: ImportEntryStatus::Failed,
                                detail: Some("Missing routine DDL".to_string()),
                            });
                            continue;
                        };
                        let rkind = if obj.kind == ReverseObjectKind::Procedure {
                            ModelRoutineKind::Procedure
                        } else {
                            ModelRoutineKind::Function
                        };
                        let id = if let Some(existing) = schema
                            .routines
                            .iter_mut()
                            .find(|r| r.name.eq_ignore_ascii_case(&obj.name))
                        {
                            existing.kind = rkind;
                            existing.body = ddl.clone();
                            existing.raw = true;
                            existing.id
                        } else {
                            let def = ModelDefinition::from_ddl(rkind, &obj.name, ddl);
                            let id = def.id;
                            schema.routines.push(def);
                            id
                        };
                        imported_refs.push(ModelObjectRef::Routine(id));
                        entries.push(ImportLogEntry {
                            kind: obj.kind,
                            name: obj.name.clone(),
                            status: ImportEntryStatus::Imported,
                            detail: None,
                        });
                    }
                }
            } else {
                // Logical / Conceptual target: import tables as entities and explicit FKs as relationships.
                if obj.kind != ReverseObjectKind::Table {
                    entries.push(ImportLogEntry {
                        kind: obj.kind,
                        name: obj.name.clone(),
                        status: ImportEntryStatus::Skipped,
                        detail: Some("Only physical models import views and routines".to_string()),
                    });
                    continue;
                }
                let attrs: Vec<EntityAttribute> = if !obj.columns.is_empty() {
                    obj.columns
                        .iter()
                        .map(|c| {
                            let mut attr = EntityAttribute::new(
                                &c.name,
                                LogicalType::parse_lossy(&c.type_name),
                                c.primary_key,
                            );
                            attr.nullable = c.nullable;
                            attr.comment = c.comment.clone().unwrap_or_default();
                            attr
                        })
                        .collect()
                } else if let Some(design) = &obj.table_design {
                    design
                        .columns
                        .iter()
                        .map(|c| {
                            EntityAttribute::new(
                                &c.name,
                                LogicalType::parse_lossy(&c.definition),
                                false,
                            )
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let id = if let Some(existing) = model
                    .entities
                    .iter_mut()
                    .find(|e| e.name.eq_ignore_ascii_case(&obj.name))
                {
                    existing.attributes = attrs;
                    existing.id
                } else {
                    let mut ent = ModelEntity::new(&obj.name);
                    ent.attributes = attrs;
                    let id = ent.id;
                    model.entities.push(ent);
                    id
                };
                imported_refs.push(ModelObjectRef::Entity(id));
                imported_table_fks.push((obj.name.clone(), obj.foreign_keys.clone()));
                entries.push(ImportLogEntry {
                    kind: obj.kind,
                    name: obj.name.clone(),
                    status: ImportEntryStatus::Imported,
                    detail: None,
                });
            }
        }

        if !is_physical {
            let mut seen_pairs: HashSet<(Uuid, Uuid)> = model
                .relationships
                .iter()
                .map(|r| (r.from_entity, r.to_entity))
                .collect();
            for (child_name, fks) in imported_table_fks {
                let Some(from_id) = model
                    .entities
                    .iter()
                    .find(|e| e.name.eq_ignore_ascii_case(&child_name))
                    .map(|e| e.id)
                else {
                    continue;
                };
                for fk in fks {
                    let Some(to_id) = model
                        .entities
                        .iter()
                        .find(|e| e.name.eq_ignore_ascii_case(&fk.table))
                        .map(|e| e.id)
                    else {
                        continue;
                    };
                    if seen_pairs.insert((from_id, to_id)) {
                        let rel = ModelRelationship::new(
                            format!("fk_{child_name}_{}", fk.column),
                            from_id,
                            to_id,
                        );
                        model.relationships.push(rel);
                    }
                }
            }
        }
    }

    let diagram_id = if let Some(target) = diagram_target {
        let diag_id = match target {
            ReverseDiagramTarget::New(name) => {
                let diag = DiagramDoc::new(name, Some(model_id));
                let id = diag.id;
                doc.diagrams.push(diag);
                id
            }
            ReverseDiagramTarget::Existing(id) => id,
        };
        let mut additions: Vec<(ModelObjectRef, naviduck_util::diagram::Size)> = Vec::new();
        if let Some(diagram) = doc.diagram(diag_id) {
            let existing_refs: HashSet<Uuid> = diagram
                .items
                .iter()
                .filter_map(DiagramItemDoc::referenced_object_id)
                .collect();
            for obj_ref in &imported_refs {
                if existing_refs.contains(&obj_ref.id()) {
                    continue;
                }
                let probe = match *obj_ref {
                    ModelObjectRef::Table(id) => DiagramItemDoc::Table {
                        id: 0,
                        model_id,
                        table_id: id,
                        rect: Rect::new(40.0, 40.0, 180.0, 96.0),
                        color: None,
                        bold_border: false,
                        style_override: None,
                        constrain_proportions: false,
                        locked: false,
                        z_index: 0,
                    },
                    ModelObjectRef::View(id) => DiagramItemDoc::View {
                        id: 0,
                        model_id,
                        view_id: id,
                        rect: Rect::new(40.0, 40.0, 180.0, 60.0),
                        color: None,
                        bold_border: false,
                        style_override: None,
                        constrain_proportions: false,
                        locked: false,
                        z_index: 0,
                    },
                    ModelObjectRef::Routine(id) => DiagramItemDoc::Function {
                        id: 0,
                        model_id,
                        routine_id: id,
                        rect: Rect::new(40.0, 40.0, 180.0, 60.0),
                        color: None,
                        bold_border: false,
                        style_override: None,
                        constrain_proportions: false,
                        locked: false,
                        z_index: 0,
                    },
                    ModelObjectRef::Entity(id) => DiagramItemDoc::Entity {
                        id: 0,
                        model_id,
                        entity_id: id,
                        rect: Rect::new(40.0, 40.0, 180.0, 96.0),
                        color: None,
                        bold_border: false,
                        style_override: None,
                        constrain_proportions: false,
                        locked: false,
                        z_index: 0,
                    },
                    ModelObjectRef::Relationship(_) => continue,
                };
                let sz = fitted_card_size(doc, diagram, &probe).unwrap_or(probe.rect().size());
                additions.push((*obj_ref, sz));
            }
        }
        if !additions.is_empty() {
            if let Some(diagram) = doc.diagram_mut(diag_id) {
                for (ix, (obj_ref, sz)) in additions.into_iter().enumerate() {
                    let id = diagram.alloc_id();
                    let rect = Rect::new(40.0 + (ix as f32) * 20.0, 40.0, sz.width, sz.height);
                    let item = match obj_ref {
                        ModelObjectRef::Table(tid) => DiagramItemDoc::Table {
                            id,
                            model_id,
                            table_id: tid,
                            rect,
                            color: None,
                            bold_border: false,
                            style_override: None,
                            constrain_proportions: false,
                            locked: false,
                            z_index: 0,
                        },
                        ModelObjectRef::View(vid) => DiagramItemDoc::View {
                            id,
                            model_id,
                            view_id: vid,
                            rect,
                            color: None,
                            bold_border: false,
                            style_override: None,
                            constrain_proportions: false,
                            locked: false,
                            z_index: 0,
                        },
                        ModelObjectRef::Routine(rid) => DiagramItemDoc::Function {
                            id,
                            model_id,
                            routine_id: rid,
                            rect,
                            color: None,
                            bold_border: false,
                            style_override: None,
                            constrain_proportions: false,
                            locked: false,
                            z_index: 0,
                        },
                        ModelObjectRef::Entity(eid) => DiagramItemDoc::Entity {
                            id,
                            model_id,
                            entity_id: eid,
                            rect,
                            color: None,
                            bold_border: false,
                            style_override: None,
                            constrain_proportions: false,
                            locked: false,
                            z_index: 0,
                        },
                        ModelObjectRef::Relationship(_) => continue,
                    };
                    diagram.items.push(item);
                }
            }
            let _ = apply_auto_layout(doc, diag_id, &AutoLayoutOptions::default());
        }
        Some(diag_id)
    } else {
        None
    };

    let imported_count = entries
        .iter()
        .filter(|e| e.status == ImportEntryStatus::Imported)
        .count();
    let skipped_count = entries
        .iter()
        .filter(|e| e.status == ImportEntryStatus::Skipped)
        .count();
    let failed_count = entries
        .iter()
        .filter(|e| e.status == ImportEntryStatus::Failed)
        .count();

    let _ = Point::new(0.0, 0.0);
    ReverseImportReport {
        model_id,
        diagram_id,
        entries,
        imported_count,
        skipped_count,
        failed_count,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use naviduck_db::{ColumnInfo, ConnectParams, ForeignKey, connect, runtime};
    use naviduck_schema::table_design::{DesignColumn, TableDesign};
    use naviduck_sqlite::{SqliteDialect, SqliteDriver};

    use super::*;
    use crate::document::model::{ModelingMethod, PhysicalSpec};

    fn make_col(name: &str, type_name: &str, pk: bool) -> ColumnInfo {
        ColumnInfo {
            name: name.into(),
            type_name: type_name.into(),
            nullable: !pk,
            primary_key: pk,
            default: None,
            comment: None,
        }
    }

    fn make_table(name: &str, cols: &[(&str, &str)], constraints: Vec<String>) -> TableDesign {
        let mut design = TableDesign::default();
        design.name = name.into();
        for (ix, (cname, def)) in cols.iter().enumerate() {
            let mut col = DesignColumn::new((ix + 1) as u64, *cname, *def);
            col.original = Some((*cname).into());
            design.columns.push(col);
        }
        design.constraints = constraints;
        design
    }

    #[test]
    fn classify_routine_kind_handles_leading_comments_and_keywords() {
        let d = SqliteDialect;
        assert_eq!(
            classify_routine_kind(
                "-- proc comment\nCREATE PROCEDURE p1() BEGIN SELECT 1; END",
                d.lex()
            ),
            ModelRoutineKind::Procedure
        );
        assert_eq!(
            classify_routine_kind("/* f */ CREATE FUNCTION f1() RETURNS INT", d.lex()),
            ModelRoutineKind::Function
        );
        assert_eq!(
            classify_routine_kind("CREATE OR REPLACE DEFINER=`u`@`%` PROCEDURE p2()", d.lex()),
            ModelRoutineKind::Procedure
        );
    }

    #[test]
    fn reconcile_foreign_keys_adds_missing_sqlite_inline_reference_without_duplicating() {
        let d = SqliteDialect;
        let scope = Scope::new("c1", "main", None);
        let mut design = make_table(
            "orders",
            &[
                ("id", "INTEGER"),
                ("user_id", "INTEGER REFERENCES users(id)"),
            ],
            vec![],
        );
        let fks = vec![ForeignKey {
            column: "user_id".into(),
            schema: String::new(),
            table: "users".into(),
            referenced: "id".into(),
        }];
        reconcile_table_foreign_keys(&mut design, &scope, &fks, &d);
        assert_eq!(design.constraints.len(), 1);
        assert!(design.constraints[0].contains("FOREIGN KEY"));
        assert!(design.constraints[0].contains("users"));

        // Running again must not duplicate the constraint.
        reconcile_table_foreign_keys(&mut design, &scope, &fks, &d);
        assert_eq!(design.constraints.len(), 1);
    }

    #[test]
    fn reverse_import_physical_handles_conflicts_skips_failures_and_diagrams() {
        let mut doc = WorkspaceDoc::new("ws");
        let mut model = Model::new_physical(
            "M1",
            PhysicalSpec {
                target_driver: "sqlite".into(),
                target_version: "3".into(),
                method: ModelingMethod::Relational,
            },
            None,
        );
        let existing_id = model.id;
        ensure_target_schema(&mut model, "main", "")
            .tables
            .push(ModelTable::new(
                "users",
                TableRole::Normal,
                make_table("users", &[("old", "TEXT")], vec![]),
            ));
        doc.models.push(model);

        let mut objects = vec![
            ReverseSourceObject {
                kind: ReverseObjectKind::Table,
                name: "users".into(),
                selected: true,
                conflict: false,
                parse_error: None,
                columns: vec![
                    make_col("id", "INTEGER", true),
                    make_col("email", "TEXT", false),
                ],
                table_design: Some(make_table(
                    "users",
                    &[("id", "INTEGER"), ("email", "TEXT")],
                    vec!["PRIMARY KEY (\"id\")".into()],
                )),
                foreign_keys: vec![],
                definition_ddl: None,
            },
            ReverseSourceObject {
                kind: ReverseObjectKind::Table,
                name: "orders".into(),
                selected: true,
                conflict: false,
                parse_error: None,
                columns: vec![
                    make_col("id", "INTEGER", true),
                    make_col("user_id", "INTEGER", false),
                ],
                table_design: Some(make_table(
                    "orders",
                    &[("id", "INTEGER"), ("user_id", "INTEGER")],
                    vec!["FOREIGN KEY (\"user_id\") REFERENCES \"users\" (\"id\")".into()],
                )),
                foreign_keys: vec![ForeignKey {
                    column: "user_id".into(),
                    schema: String::new(),
                    table: "users".into(),
                    referenced: "id".into(),
                }],
                definition_ddl: None,
            },
            ReverseSourceObject {
                kind: ReverseObjectKind::View,
                name: "v_broken".into(),
                selected: false,
                conflict: false,
                parse_error: Some("DDL unavailable".into()),
                columns: vec![],
                table_design: None,
                foreign_keys: vec![],
                definition_ddl: None,
            },
            ReverseSourceObject {
                kind: ReverseObjectKind::Function,
                name: "fn_skip".into(),
                selected: false,
                conflict: false,
                parse_error: None,
                columns: vec![],
                table_design: None,
                foreign_keys: vec![],
                definition_ddl: Some("CREATE FUNCTION fn_skip() RETURNS INT".into()),
            },
            ReverseSourceObject {
                kind: ReverseObjectKind::Procedure,
                name: "sp_ok".into(),
                selected: true,
                conflict: false,
                parse_error: None,
                columns: vec![],
                table_design: None,
                foreign_keys: vec![],
                definition_ddl: Some("CREATE PROCEDURE sp_ok() BEGIN SELECT 1; END".into()),
            },
        ];

        mark_conflicts(&mut objects, doc.model(existing_id), "main", "");
        assert!(objects[0].conflict);
        assert!(!objects[1].conflict);

        let report = apply_reverse_import(
            &mut doc,
            ReverseTargetModel::Existing(existing_id),
            "main",
            "",
            &objects,
            Some(ReverseDiagramTarget::New("ER 1".into())),
        );
        assert_eq!(report.imported_count, 3);
        assert_eq!(report.skipped_count, 1);
        assert_eq!(report.failed_count, 1);

        let m = doc.model(existing_id).unwrap();
        let schema = &m
            .databases
            .iter()
            .find(|d| d.name == "main")
            .unwrap()
            .schemas[0];
        assert_eq!(schema.tables.len(), 2);
        let updated_users = schema.tables.iter().find(|t| t.name() == "users").unwrap();
        assert_eq!(updated_users.design.columns.len(), 2);
        assert_eq!(schema.routines.len(), 1);
        assert_eq!(schema.routines[0].name, "sp_ok");

        let updated_orders = schema.tables.iter().find(|t| t.name() == "orders").unwrap();
        assert!(
            updated_orders
                .design
                .constraints
                .iter()
                .any(|c| c.contains("FOREIGN KEY")),
            "reverse-imported FK constraint preserved on orders table"
        );
        let diag = doc.diagram(report.diagram_id.unwrap()).unwrap();
        assert_eq!(diag.items.len(), 3);
    }

    #[test]
    fn reverse_import_logical_builds_entities_and_only_explicit_relationships() {
        let mut doc = WorkspaceDoc::new("ws");
        let model = Model::new_logical("Domain");
        let objects = vec![
            ReverseSourceObject {
                kind: ReverseObjectKind::Table,
                name: "users".into(),
                selected: true,
                conflict: false,
                parse_error: None,
                columns: vec![make_col("id", "INT", true)],
                table_design: Some(make_table(
                    "users",
                    &[("id", "INT")],
                    vec!["PRIMARY KEY (\"id\")".into()],
                )),
                foreign_keys: vec![],
                definition_ddl: None,
            },
            ReverseSourceObject {
                kind: ReverseObjectKind::Table,
                name: "orders".into(),
                selected: true,
                conflict: false,
                parse_error: None,
                columns: vec![
                    make_col("id", "INT", true),
                    make_col("user_id", "INT", false),
                ],
                table_design: Some(make_table(
                    "orders",
                    &[("id", "INT"), ("user_id", "INT")],
                    vec!["FOREIGN KEY (\"user_id\") REFERENCES \"users\" (\"id\")".into()],
                )),
                foreign_keys: vec![ForeignKey {
                    column: "user_id".into(),
                    schema: String::new(),
                    table: "users".into(),
                    referenced: "id".into(),
                }],
                definition_ddl: None,
            },
            // Same column name `user_id` without a FK constraint must NOT guess a relationship.
            ReverseSourceObject {
                kind: ReverseObjectKind::Table,
                name: "audit_log".into(),
                selected: true,
                conflict: false,
                parse_error: None,
                columns: vec![
                    make_col("id", "INT", true),
                    make_col("user_id", "INT", false),
                ],
                table_design: Some(make_table(
                    "audit_log",
                    &[("id", "INT"), ("user_id", "INT")],
                    vec![],
                )),
                foreign_keys: vec![],
                definition_ddl: None,
            },
        ];

        let report = apply_reverse_import(
            &mut doc,
            ReverseTargetModel::New(model),
            "main",
            "",
            &objects,
            Some(ReverseDiagramTarget::New("Logical".into())),
        );
        let m = doc.model(report.model_id).unwrap();
        assert_eq!(m.entities.len(), 3);
        assert_eq!(
            m.relationships.len(),
            1,
            "only explicit FKs become relationships"
        );
        assert_eq!(
            doc.diagram(report.diagram_id.unwrap()).unwrap().items.len(),
            3
        );
    }

    #[test]
    fn load_reverse_scope_reads_sqlite_tables_fks_and_views() {
        let dir = std::env::temp_dir().join(format!("naviduck-rev-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("rev.db");
        let objects = runtime::runtime().block_on(async {
            let mut session = connect(
                Arc::new(SqliteDriver::default()),
                ConnectParams {
                    file: Some(db_path),
                    create_new: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            let rel = session.relational().unwrap();
            rel.execute(
                "CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT NOT NULL);\
                 CREATE TABLE orders(id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users(id));\
                 CREATE VIEW active_orders AS SELECT id, user_id FROM orders;",
            )
            .await
            .unwrap();
            let scope = Scope::new("c1", "main", None);
            let loaded = load_reverse_scope(rel, &scope, false).await.unwrap();
            session.close().await.unwrap();
            loaded
        });
        assert_eq!(objects.len(), 3);
        let orders = objects.iter().find(|o| o.name == "orders").unwrap();
        assert_eq!(orders.kind, ReverseObjectKind::Table);
        let col_names: Vec<&str> = orders.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(col_names, vec!["id", "user_id"]);
        let td = orders.table_design.as_ref().unwrap();
        assert!(
            td.constraints.iter().any(|c| c.contains("FOREIGN KEY")),
            "inline SQLite REFERENCES reconciled into constraints: {:?}",
            td.constraints
        );
        let view = objects.iter().find(|o| o.name == "active_orders").unwrap();
        assert_eq!(view.kind, ReverseObjectKind::View);
        assert!(view.definition_ddl.as_ref().unwrap().contains("SELECT"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
