//! Model conversion engine (`F-MDL-003`, `F-MDL-004`, 70-models-er.md §5.3).
//!
//! Converts models across Conceptual, Logical, and Physical (and across target SQL dialects)
//! using `Dialect` capability methods without branching on `Dialect::id()`.

pub mod dialog;

use std::collections::{HashMap, HashSet};

use naviduck_model::object::{ObjectKind, Scope};
use naviduck_schema::table_design::{
    ColumnProperty, DesignColumn, DesignEntry, EntryKind, TableDesign, column_properties,
    edit_column, parse_entry, split_field_list,
};
use naviduck_sql::dialect::{Dialect, TypeArgs};
use uuid::Uuid;

use crate::document::WorkspaceDoc;
use crate::document::diagram::{
    ConnectorSourceKey, DiagramConnectorDoc, DiagramDoc, DiagramItemDoc,
};
use crate::document::model::{
    EntityAttribute, LogicalType, Model, ModelDatabase, ModelDefinition, ModelEntity, ModelKind,
    ModelRelationship, ModelRoutineKind, ModelSchema, ModelTable, PhysicalSpec, TableRole,
};

pub use dialog::open_convert_model_dialog;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConvertNoticeKind {
    ViewConvertedToEntity,
    RoutineRemovedNonPhysical,
    RoutineRemovedUnsupportedSource,
    RoutineRemovedUnsupportedTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvertNotice {
    pub name: String,
    pub kind: ConvertNoticeKind,
}

#[derive(Clone, Debug)]
pub struct ConvertResult {
    pub model: Model,
    pub diagrams: Vec<DiagramDoc>,
    pub notices: Vec<ConvertNotice>,
}

/// Converts `column_def` from `source_dialect` (if known) into the canonical [`LogicalType`].
pub fn logical_type_from_column_def(
    definition: &str,
    source_dialect: Option<&dyn Dialect>,
) -> LogicalType {
    let raw_type = match source_dialect {
        Some(d) => {
            let props = column_properties(definition, d);
            if props.length.is_empty() {
                props.data_type
            } else if props.scale.is_empty() {
                format!("{}({})", props.data_type, props.length)
            } else {
                format!("{}({},{})", props.data_type, props.length, props.scale)
            }
        }
        None => extract_raw_type_token(definition),
    };
    normalize_to_logical(&raw_type)
}

fn extract_raw_type_token(definition: &str) -> String {
    let trimmed = definition.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut depth = 0usize;
    for (idx, ch) in trimmed.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c.is_whitespace() && depth == 0 => return trimmed[..idx].to_string(),
            _ => {}
        }
    }
    trimmed.to_string()
}

fn normalize_to_logical(raw: &str) -> LogicalType {
    let s = raw.trim();
    if s.is_empty() {
        return LogicalType::Text;
    }
    let lower = s.to_ascii_lowercase();
    let (base, args) = match lower.split_once('(') {
        Some((b, rest)) => (b.trim(), rest.trim_end_matches(')').trim()),
        None => (lower.as_str(), ""),
    };
    let nums: Vec<u32> = args
        .split(',')
        .filter_map(|p| p.trim().parse::<u32>().ok())
        .collect();
    match base {
        "int" | "integer" | "smallint" | "tinyint" | "mediumint" | "int2" | "int4" => {
            LogicalType::Integer
        }
        "bigint" | "int8" | "int64" => LogicalType::BigInt,
        "decimal" | "numeric" | "number" | "dec" => LogicalType::Decimal {
            precision: nums.first().copied(),
            scale: nums.get(1).copied(),
        },
        "float" | "real" | "float4" => LogicalType::Float,
        "double" | "double precision" | "float8" => LogicalType::Double,
        "bool" | "boolean" => LogicalType::Boolean,
        "char" | "character" | "nchar" => LogicalType::Char {
            length: nums.first().copied(),
        },
        "varchar" | "varchar2" | "nvarchar" | "character varying" => LogicalType::VarChar {
            length: nums.first().copied().or(Some(255)),
        },
        "text" | "tinytext" | "mediumtext" | "longtext" | "clob" | "nclob" => LogicalType::Text,
        "date" => LogicalType::Date,
        "time" | "time without time zone" | "time with time zone" => LogicalType::Time,
        "datetime" | "datetime2" | "smalldatetime" => LogicalType::DateTime,
        "timestamp"
        | "timestamptz"
        | "timestamp without time zone"
        | "timestamp with time zone" => LogicalType::Timestamp,
        "binary" | "varbinary" | "raw" => LogicalType::Binary,
        "blob" | "tinyblob" | "mediumblob" | "longblob" | "bytea" => LogicalType::Blob,
        "json" | "jsonb" => LogicalType::Json,
        _ => LogicalType::Other { raw: s.to_string() },
    }
}

/// Converts a [`LogicalType`] into a target SQL dialect's column type spelling using capability
/// metadata (`Dialect::column_type`, `TypeArgs`, `default_column_type`).
pub fn sql_type_for_logical(ty: &LogicalType, dialect: &dyn Dialect) -> String {
    if let LogicalType::Other { raw } = ty {
        return raw.clone();
    }
    let candidates: &[&str] = match ty {
        LogicalType::Integer => &["INTEGER", "INT", "INT4"],
        LogicalType::BigInt => &["BIGINT", "INT8", "INTEGER", "INT"],
        LogicalType::Decimal { .. } => &["DECIMAL", "NUMERIC", "NUMBER"],
        LogicalType::Float => &["FLOAT", "REAL", "DOUBLE PRECISION"],
        LogicalType::Double => &["DOUBLE", "DOUBLE PRECISION", "REAL", "FLOAT"],
        LogicalType::Boolean => &["BOOLEAN", "BOOL", "TINYINT", "BIT", "INTEGER"],
        LogicalType::Char { .. } => &["CHAR", "CHARACTER", "NCHAR", "TEXT"],
        LogicalType::VarChar { .. } => &[
            "VARCHAR",
            "CHARACTER VARYING",
            "VARCHAR2",
            "NVARCHAR",
            "TEXT",
        ],
        LogicalType::Text => &["TEXT", "LONGTEXT", "CLOB", "VARCHAR"],
        LogicalType::Date => &["DATE", "DATETIME", "TIMESTAMP"],
        LogicalType::Time => &["TIME", "TIME WITHOUT TIME ZONE", "TEXT"],
        LogicalType::DateTime => &[
            "DATETIME",
            "TIMESTAMP",
            "TIMESTAMP WITHOUT TIME ZONE",
            "TEXT",
        ],
        LogicalType::Timestamp => &[
            "TIMESTAMP",
            "TIMESTAMP WITHOUT TIME ZONE",
            "DATETIME",
            "TEXT",
        ],
        LogicalType::Binary => &["VARBINARY", "BINARY", "BYTEA", "BLOB"],
        LogicalType::Blob => &["BLOB", "BYTEA", "LONGBLOB", "VARBINARY"],
        LogicalType::Json => &["JSON", "JSONB", "TEXT"],
        LogicalType::Other { .. } => &[],
    };

    for cand in candidates {
        if let Some(col_ty) = dialect.column_type(cand) {
            return match (ty, col_ty.args) {
                (LogicalType::Decimal { precision, scale }, TypeArgs::LengthAndScale) => {
                    let p = precision.unwrap_or(10);
                    let s = scale.unwrap_or(2);
                    format!("{}({p},{s})", col_ty.name)
                }
                (LogicalType::Decimal { precision, .. }, TypeArgs::Length) => {
                    let p = precision.unwrap_or(10);
                    format!("{}({p})", col_ty.name)
                }
                (
                    LogicalType::Char { length: Some(n) },
                    TypeArgs::Length | TypeArgs::LengthAndScale,
                ) => {
                    format!("{}({n})", col_ty.name)
                }
                (LogicalType::VarChar { length }, TypeArgs::Length | TypeArgs::LengthAndScale) => {
                    let n = length.unwrap_or(255);
                    format!("{}({n})", col_ty.name)
                }
                (LogicalType::Binary, TypeArgs::Length | TypeArgs::LengthAndScale) => {
                    format!("{}(255)", col_ty.name)
                }
                _ => col_ty.name.to_string(),
            };
        }
    }

    match ty {
        LogicalType::Integer => dialect.default_column_type().to_string(),
        LogicalType::BigInt => "BIGINT".to_string(),
        LogicalType::Decimal { precision, scale } => {
            format!(
                "DECIMAL({},{})",
                precision.unwrap_or(10),
                scale.unwrap_or(2)
            )
        }
        LogicalType::Float => "FLOAT".to_string(),
        LogicalType::Double => "DOUBLE PRECISION".to_string(),
        LogicalType::Boolean => "BOOLEAN".to_string(),
        LogicalType::Char { length } => match length {
            Some(n) => format!("CHAR({n})"),
            None => "CHAR(1)".to_string(),
        },
        LogicalType::VarChar { length } => format!("VARCHAR({})", length.unwrap_or(255)),
        LogicalType::Text => "TEXT".to_string(),
        LogicalType::Date => "DATE".to_string(),
        LogicalType::Time => "TIME".to_string(),
        LogicalType::DateTime => "DATETIME".to_string(),
        LogicalType::Timestamp => "TIMESTAMP".to_string(),
        LogicalType::Binary => "VARBINARY(255)".to_string(),
        LogicalType::Blob => "BLOB".to_string(),
        LogicalType::Json => "JSON".to_string(),
        LogicalType::Other { raw } => raw.clone(),
    }
}

/// Converts `source` model into `target_kind`, optionally cloning & remapping related diagrams
/// from `source_workspace` into `target_workspace`.
#[allow(clippy::too_many_arguments)]
pub fn convert_model(
    source_workspace: &WorkspaceDoc,
    target_workspace: &WorkspaceDoc,
    source: &Model,
    target_name: String,
    target_kind: ModelKind,
    source_dialect: Option<&dyn Dialect>,
    target_dialect: Option<&dyn Dialect>,
    convert_diagrams: bool,
) -> ConvertResult {
    let mut notices = Vec::new();
    let mut id_map: HashMap<Uuid, Uuid> = HashMap::new();

    let model = match (&source.kind, &target_kind) {
        (
            ModelKind::Conceptual | ModelKind::Logical,
            ModelKind::Conceptual | ModelKind::Logical,
        ) => convert_non_physical_to_non_physical(source, target_name, target_kind, &mut id_map),
        (ModelKind::Conceptual | ModelKind::Logical, ModelKind::Physical(spec)) => {
            convert_non_physical_to_physical(
                source,
                target_name,
                spec.clone(),
                target_dialect,
                &mut id_map,
            )
        }
        (ModelKind::Physical(_), ModelKind::Conceptual | ModelKind::Logical) => {
            convert_physical_to_non_physical(
                source,
                target_name,
                target_kind,
                source_dialect,
                &mut id_map,
                &mut notices,
            )
        }
        (ModelKind::Physical(_), ModelKind::Physical(spec)) => convert_physical_to_physical(
            source,
            target_name,
            spec.clone(),
            source_dialect,
            target_dialect,
            &mut id_map,
            &mut notices,
        ),
    };

    let diagrams = if convert_diagrams {
        convert_related_diagrams(source_workspace, target_workspace, source, &model, &id_map)
    } else {
        Vec::new()
    };

    ConvertResult {
        model,
        diagrams,
        notices,
    }
}

fn convert_non_physical_to_non_physical(
    source: &Model,
    target_name: String,
    target_kind: ModelKind,
    id_map: &mut HashMap<Uuid, Uuid>,
) -> Model {
    let mut entities = Vec::with_capacity(source.entities.len());
    for ent in &source.entities {
        let new_id = Uuid::new_v4();
        id_map.insert(ent.id, new_id);
        entities.push(ModelEntity {
            id: new_id,
            name: ent.name.clone(),
            display_name: ent.display_name.clone(),
            comment: ent.comment.clone(),
            attributes: ent
                .attributes
                .iter()
                .map(|a| EntityAttribute {
                    id: Uuid::new_v4(),
                    name: a.name.clone(),
                    logical_type: a.logical_type.clone(),
                    primary_key: a.primary_key,
                    indexed: a.indexed,
                    nullable: a.nullable,
                    comment: a.comment.clone(),
                })
                .collect(),
        });
    }
    let mut relationships = Vec::with_capacity(source.relationships.len());
    for rel in &source.relationships {
        let (Some(&from_entity), Some(&to_entity)) =
            (id_map.get(&rel.from_entity), id_map.get(&rel.to_entity))
        else {
            continue;
        };
        let new_id = Uuid::new_v4();
        id_map.insert(rel.id, new_id);
        relationships.push(ModelRelationship {
            id: new_id,
            name: rel.name.clone(),
            from_entity,
            to_entity,
            from_cardinality: rel.from_cardinality,
            to_cardinality: rel.to_cardinality,
            optional: rel.optional,
            identifying: rel.identifying,
            comment: rel.comment.clone(),
        });
    }
    Model {
        id: Uuid::new_v4(),
        name: target_name,
        kind: target_kind,
        databases: Vec::new(),
        entities,
        relationships,
    }
}

fn convert_non_physical_to_physical(
    source: &Model,
    target_name: String,
    spec: PhysicalSpec,
    target_dialect: Option<&dyn Dialect>,
    id_map: &mut HashMap<Uuid, Uuid>,
) -> Model {
    let default_schema = target_dialect
        .and_then(|d| d.default_schema())
        .unwrap_or("");
    let mut schema = ModelSchema::new(default_schema);
    let scope = Scope::new(
        "",
        "Database",
        (!default_schema.is_empty()).then(|| default_schema.to_string()),
    );

    let mut entity_pk_map: HashMap<Uuid, (String, Vec<(String, String)>)> = HashMap::new();
    for ent in &source.entities {
        let mut design = TableDesign::default();
        design.name = ent.name.clone();
        if target_dialect.is_some_and(|d| d.features().separate_comments) {
            design.comment = ent.comment.clone();
        }
        let mut pk_cols = Vec::new();
        let mut pk_typed = Vec::new();
        for (ix, attr) in ent.attributes.iter().enumerate() {
            let sql_type = match target_dialect {
                Some(d) => sql_type_for_logical(&attr.logical_type, d),
                None => attr.logical_type.to_string(),
            };
            let not_null = !attr.nullable || attr.primary_key;
            let mut def = if not_null {
                format!("{sql_type} NOT NULL")
            } else {
                sql_type.clone()
            };
            let mut col_comment = String::new();
            if let Some(d) = target_dialect {
                if d.features().separate_comments {
                    col_comment = attr.comment.clone();
                } else if d.features().column_comment_inline
                    && !attr.comment.is_empty()
                    && let Ok(updated) =
                        edit_column(&def, ColumnProperty::Comment, &attr.comment, d)
                {
                    def = updated;
                }
            }
            if attr.primary_key {
                pk_cols.push(match target_dialect {
                    Some(d) => d.quote_ident(&attr.name),
                    None => format!("\"{}\"", attr.name),
                });
                pk_typed.push((attr.name.clone(), sql_type));
            }
            let mut col = DesignColumn::new((ix + 1) as u64, &attr.name, def);
            col.comment = col_comment;
            design.columns.push(col);
        }
        if design.columns.is_empty() {
            let def_type = target_dialect
                .map(|d| d.default_column_type())
                .unwrap_or("INTEGER");
            design
                .columns
                .push(DesignColumn::new(1, "id", format!("{def_type} NOT NULL")));
            pk_cols.push(match target_dialect {
                Some(d) => d.quote_ident("id"),
                None => "\"id\"".into(),
            });
        }
        if !pk_cols.is_empty() {
            design
                .constraints
                .push(format!("PRIMARY KEY ({})", pk_cols.join(", ")));
        }
        for attr in &ent.attributes {
            if attr.indexed
                && !attr.primary_key
                && let Some(d) = target_dialect
            {
                let mut entry = DesignEntry::new(EntryKind::Index);
                entry.name = format!("idx_{}_{}", ent.name, attr.name);
                entry.fields = d.quote_ident(&attr.name);
                if d.features().standalone_indexes {
                    if let Ok(sql) = entry.sql(d, &scope, &ent.name, true) {
                        design.indexes.push(sql);
                    }
                } else if let Ok(sql) = entry.sql(d, &scope, &ent.name, false) {
                    design.constraints.push(sql);
                }
            }
        }
        let tbl = ModelTable::new(&ent.name, TableRole::Normal, design);
        id_map.insert(ent.id, tbl.id);
        entity_pk_map.insert(ent.id, (ent.name.clone(), pk_typed));
        schema.tables.push(tbl);
    }

    // Materialize relationships into foreign keys on the child (`to_entity`) table.
    if let Some(d) = target_dialect {
        for rel in &source.relationships {
            let (Some(&child_table_id), Some((parent_name, parent_pks))) = (
                id_map.get(&rel.to_entity),
                entity_pk_map.get(&rel.from_entity),
            ) else {
                continue;
            };
            if parent_pks.is_empty() {
                continue;
            }
            let Some(child_table) = schema.tables.iter_mut().find(|t| t.id == child_table_id)
            else {
                continue;
            };
            let mut local_cols = Vec::new();
            let mut ref_cols = Vec::new();
            for (pk_name, pk_type) in parent_pks {
                let candidate = format!("{}_{}", parent_name.to_lowercase(), pk_name);
                let col_name = if child_table
                    .design
                    .columns
                    .iter()
                    .any(|c| c.name.eq_ignore_ascii_case(&candidate))
                {
                    candidate
                } else if child_table
                    .design
                    .columns
                    .iter()
                    .any(|c| c.name.eq_ignore_ascii_case(pk_name))
                    && child_table_id != *id_map.get(&rel.from_entity).unwrap_or(&child_table_id)
                {
                    pk_name.clone()
                } else {
                    let next_id = child_table
                        .design
                        .columns
                        .iter()
                        .map(|c| c.id)
                        .max()
                        .unwrap_or(0)
                        + 1;
                    let def = if rel.optional {
                        pk_type.clone()
                    } else {
                        format!("{pk_type} NOT NULL")
                    };
                    child_table
                        .design
                        .columns
                        .push(DesignColumn::new(next_id, &candidate, def));
                    candidate
                };
                local_cols.push(d.quote_ident(&col_name));
                ref_cols.push(d.quote_ident(pk_name));
            }
            let mut fk = DesignEntry::new(EntryKind::ForeignKey);
            if !rel.name.trim().is_empty() {
                fk.name = rel.name.trim().to_string();
            }
            fk.fields = local_cols.join(", ");
            fk.reference_table = parent_name.clone();
            fk.reference_fields = ref_cols.join(", ");
            if let Ok(sql) = fk.sql(d, &scope, &child_table.design.name, false) {
                child_table.design.constraints.push(sql);
            }
        }
    }

    let db = ModelDatabase {
        id: Uuid::new_v4(),
        name: "Database".into(),
        schemas: vec![schema],
    };
    Model {
        id: Uuid::new_v4(),
        name: target_name,
        kind: ModelKind::Physical(spec),
        databases: vec![db],
        entities: Vec::new(),
        relationships: Vec::new(),
    }
}

fn convert_physical_to_non_physical(
    source: &Model,
    target_name: String,
    target_kind: ModelKind,
    source_dialect: Option<&dyn Dialect>,
    id_map: &mut HashMap<Uuid, Uuid>,
    notices: &mut Vec<ConvertNotice>,
) -> Model {
    let mut entities = Vec::new();
    let mut relationships = Vec::new();
    let mut table_name_to_entity: HashMap<String, Uuid> = HashMap::new();
    let mut pending_fks: Vec<(Uuid, DesignEntry)> = Vec::new();

    for db in &source.databases {
        for schema in &db.schemas {
            for tbl in &schema.tables {
                let ent_id = Uuid::new_v4();
                id_map.insert(tbl.id, ent_id);
                table_name_to_entity.insert(tbl.design.name.to_ascii_lowercase(), ent_id);

                let pk_cols = primary_key_column_set(&tbl.design, source_dialect);
                let idx_cols = indexed_column_set(&tbl.design, source_dialect);

                let attributes = tbl
                    .design
                    .columns
                    .iter()
                    .map(|col| {
                        let props = source_dialect.map(|d| column_properties(&col.definition, d));
                        let pk = pk_cols.contains(&col.name.to_ascii_lowercase())
                            || props.as_ref().is_some_and(|p| p.primary_key);
                        let nullable = props.as_ref().map_or(
                            !col.definition.to_ascii_uppercase().contains("NOT NULL") && !pk,
                            |p| !p.not_null && !pk,
                        );
                        let comment = if !col.comment.is_empty() {
                            col.comment.clone()
                        } else {
                            props.map(|p| p.comment).unwrap_or_default()
                        };
                        let mut attr = EntityAttribute::new(
                            &col.name,
                            logical_type_from_column_def(&col.definition, source_dialect),
                            pk,
                        );
                        attr.nullable = nullable;
                        attr.indexed = idx_cols.contains(&col.name.to_ascii_lowercase());
                        attr.comment = comment;
                        attr
                    })
                    .collect();

                entities.push(ModelEntity {
                    id: ent_id,
                    name: tbl.design.name.clone(),
                    display_name: String::new(),
                    comment: tbl.design.comment.clone(),
                    attributes,
                });

                if let Some(d) = source_dialect {
                    for c in &tbl.design.constraints {
                        if let Some(entry) = parse_entry(c, d)
                            && entry.kind == EntryKind::ForeignKey
                        {
                            pending_fks.push((ent_id, entry));
                        }
                    }
                }
            }

            // Physical views convert to entities (70-models-er.md §5.3).
            for view in &schema.views {
                let ent_id = Uuid::new_v4();
                id_map.insert(view.id, ent_id);
                let mut ent = ModelEntity::new(&view.name);
                ent.comment = view.body.clone();
                entities.push(ent);
                notices.push(ConvertNotice {
                    name: view.name.clone(),
                    kind: ConvertNoticeKind::ViewConvertedToEntity,
                });
            }

            // Routines are removed when converting physical -> conceptual/logical.
            for routine in &schema.routines {
                notices.push(ConvertNotice {
                    name: routine.name.clone(),
                    kind: ConvertNoticeKind::RoutineRemovedNonPhysical,
                });
            }
        }
    }

    let mut seen_rel = HashSet::new();
    for (child_entity, entry) in pending_fks {
        let Some(&parent_entity) =
            table_name_to_entity.get(&entry.reference_table.to_ascii_lowercase())
        else {
            continue;
        };
        if seen_rel.insert((parent_entity, child_entity)) {
            let name = if entry.name.is_empty() {
                format!("fk_{}", entry.reference_table)
            } else {
                entry.name
            };
            relationships.push(ModelRelationship::new(name, parent_entity, child_entity));
        }
    }

    Model {
        id: Uuid::new_v4(),
        name: target_name,
        kind: target_kind,
        databases: Vec::new(),
        entities,
        relationships,
    }
}

fn convert_physical_to_physical(
    source: &Model,
    target_name: String,
    spec: PhysicalSpec,
    source_dialect: Option<&dyn Dialect>,
    target_dialect: Option<&dyn Dialect>,
    id_map: &mut HashMap<Uuid, Uuid>,
    notices: &mut Vec<ConvertNotice>,
) -> Model {
    let source_supports_routines =
        source_dialect.is_none_or(|d| d.object_kinds().contains(&ObjectKind::Function));
    let target_supports_routines =
        target_dialect.is_none_or(|d| d.object_kinds().contains(&ObjectKind::Function));

    let mut databases = Vec::with_capacity(source.databases.len());
    for db in &source.databases {
        let mut new_schemas = Vec::with_capacity(db.schemas.len());
        for schema in &db.schemas {
            let target_schema_name = if target_dialect.is_some_and(|d| !d.features().has_schemas) {
                String::new()
            } else if schema.name.is_empty() {
                target_dialect
                    .and_then(|d| d.default_schema())
                    .unwrap_or("")
                    .to_string()
            } else {
                schema.name.clone()
            };
            let scope = Scope::new(
                "",
                &db.name,
                (!target_schema_name.is_empty()).then(|| target_schema_name.clone()),
            );

            let mut new_tables = Vec::with_capacity(schema.tables.len());
            for tbl in &schema.tables {
                let converted_design =
                    convert_table_design(&tbl.design, &scope, source_dialect, target_dialect);
                let new_tbl = ModelTable::new(&tbl.design.name, tbl.role, converted_design);
                id_map.insert(tbl.id, new_tbl.id);
                new_tables.push(new_tbl);
            }

            // View definitions are preserved without SQL rewriting (§5.3).
            let mut new_views = Vec::with_capacity(schema.views.len());
            for view in &schema.views {
                let new_view = ModelDefinition {
                    id: Uuid::new_v4(),
                    kind: ModelRoutineKind::View,
                    name: view.name.clone(),
                    body: view.body.clone(),
                    raw: view.raw,
                    options: view.options.clone(),
                };
                id_map.insert(view.id, new_view.id);
                new_views.push(new_view);
            }

            // Routines are preserved verbatim unless source or target dialect omits Function support.
            let mut new_routines = Vec::new();
            for routine in &schema.routines {
                if !source_supports_routines {
                    notices.push(ConvertNotice {
                        name: routine.name.clone(),
                        kind: ConvertNoticeKind::RoutineRemovedUnsupportedSource,
                    });
                    continue;
                }
                if !target_supports_routines {
                    notices.push(ConvertNotice {
                        name: routine.name.clone(),
                        kind: ConvertNoticeKind::RoutineRemovedUnsupportedTarget,
                    });
                    continue;
                }
                let new_routine = ModelDefinition {
                    id: Uuid::new_v4(),
                    kind: routine.kind,
                    name: routine.name.clone(),
                    body: routine.body.clone(),
                    raw: routine.raw,
                    options: routine.options.clone(),
                };
                id_map.insert(routine.id, new_routine.id);
                new_routines.push(new_routine);
            }

            new_schemas.push(ModelSchema {
                id: Uuid::new_v4(),
                name: target_schema_name,
                tables: new_tables,
                views: new_views,
                routines: new_routines,
            });
        }
        databases.push(ModelDatabase {
            id: Uuid::new_v4(),
            name: db.name.clone(),
            schemas: new_schemas,
        });
    }

    if databases.is_empty() {
        databases.push(ModelDatabase::new(
            "Database",
            target_dialect.and_then(|d| d.default_schema()),
        ));
    }

    Model {
        id: Uuid::new_v4(),
        name: target_name,
        kind: ModelKind::Physical(spec),
        databases,
        entities: Vec::new(),
        relationships: Vec::new(),
    }
}

fn convert_table_design(
    design: &TableDesign,
    target_scope: &Scope,
    source_dialect: Option<&dyn Dialect>,
    target_dialect: Option<&dyn Dialect>,
) -> TableDesign {
    let Some(target) = target_dialect else {
        return design.clone();
    };
    let same_dialect = source_dialect.is_some_and(|s| s.id() == target.id());
    if same_dialect {
        return design.clone();
    }

    let mut out = TableDesign::default();
    out.name = design.name.clone();
    out.columns = Vec::with_capacity(design.columns.len());
    if target.features().separate_comments {
        out.comment = design.comment.clone();
    }
    out.unlogged = target.features().supports_unlogged && design.unlogged;

    for col in &design.columns {
        let props = source_dialect.map(|s| column_properties(&col.definition, s));
        let logical = logical_type_from_column_def(&col.definition, source_dialect);
        let mapped_type = sql_type_for_logical(&logical, target);

        let not_null = props
            .as_ref()
            .map(|p| p.not_null)
            .unwrap_or_else(|| col.definition.to_ascii_uppercase().contains("NOT NULL"));
        let mut def = if not_null {
            format!("{mapped_type} NOT NULL")
        } else {
            mapped_type
        };

        if let Some(p) = &props {
            if !p.default.is_empty()
                && let Ok(updated) = edit_column(&def, ColumnProperty::Default, &p.default, target)
            {
                def = updated;
            }
            if p.auto_increment {
                if target.features().supports_identity {
                    if let Ok(updated) =
                        edit_column(&def, ColumnProperty::Identity, "BY DEFAULT", target)
                    {
                        def = updated;
                    }
                } else if (!target.features().autoincrement_needs_integer_key
                    || logical == LogicalType::Integer)
                    && let Ok(updated) =
                        edit_column(&def, ColumnProperty::AutoIncrement, "1", target)
                {
                    def = updated;
                }
            }
        }

        let comment_text = if !col.comment.is_empty() {
            col.comment.clone()
        } else {
            props.map(|p| p.comment).unwrap_or_default()
        };
        let mut new_col = DesignColumn::new(col.id, &col.name, def);
        if target.features().separate_comments {
            new_col.comment = comment_text;
        } else if target.features().column_comment_inline
            && !comment_text.is_empty()
            && let Ok(updated) = edit_column(
                &new_col.definition,
                ColumnProperty::Comment,
                &comment_text,
                target,
            )
        {
            new_col.definition = updated;
        }
        out.columns.push(new_col);
    }

    let parse_d = source_dialect.unwrap_or(target);
    for c in &design.constraints {
        if let Some(mut entry) = parse_entry(c, parse_d) {
            if entry.kind == EntryKind::Exclude && !target.features().supports_exclude {
                continue;
            }
            let requote_list = |list: &str| -> String {
                split_field_list(list, parse_d)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|f| target.quote_ident(strip_ident_quotes(&f)))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if !entry.fields.is_empty() {
                entry.fields = requote_list(&entry.fields);
            }
            if !entry.reference_fields.is_empty() {
                entry.reference_fields = requote_list(&entry.reference_fields);
            }
            if !target.features().fk_reference_schema {
                entry.reference_schema.clear();
            }
            if !target.features().supports_index_method {
                entry.method.clear();
            }
            let standalone = entry.kind == EntryKind::Index && target.features().standalone_indexes;
            if let Ok(sql) = entry.sql(target, target_scope, &design.name, standalone) {
                if standalone {
                    out.indexes.push(sql);
                } else {
                    out.constraints.push(sql);
                }
            }
        }
    }
    for idx in &design.indexes {
        if let Some(mut entry) = parse_entry(idx, parse_d) {
            let fields = split_field_list(&entry.fields, parse_d)
                .unwrap_or_default()
                .into_iter()
                .map(|f| target.quote_ident(strip_ident_quotes(&f)))
                .collect::<Vec<_>>()
                .join(", ");
            if !fields.is_empty() {
                entry.fields = fields;
            }
            if !target.features().supports_index_method {
                entry.method.clear();
            }
            if !target.features().supports_index_comment {
                entry.comment.clear();
            }
            let standalone = target.features().standalone_indexes;
            if let Ok(sql) = entry.sql(target, target_scope, &design.name, standalone) {
                if standalone {
                    out.indexes.push(sql);
                } else {
                    out.constraints.push(sql);
                }
            }
        }
    }

    out
}

fn strip_ident_quotes(s: &str) -> &str {
    let t = s.trim();
    for (open, close) in [('`', '`'), ('"', '"'), ('[', ']')] {
        if let Some(inner) = t.strip_prefix(open).and_then(|r| r.strip_suffix(close)) {
            return inner;
        }
    }
    t
}

fn primary_key_column_set(design: &TableDesign, dialect: Option<&dyn Dialect>) -> HashSet<String> {
    let mut set = HashSet::new();
    let Some(d) = dialect else {
        return set;
    };
    for c in &design.constraints {
        if let Some(entry) = parse_entry(c, d)
            && entry.kind == EntryKind::Primary
            && let Ok(fields) = split_field_list(&entry.fields, d)
        {
            for f in fields {
                set.insert(strip_ident_quotes(&f).to_ascii_lowercase());
            }
        }
    }
    set
}

fn indexed_column_set(design: &TableDesign, dialect: Option<&dyn Dialect>) -> HashSet<String> {
    let mut set = HashSet::new();
    let Some(d) = dialect else {
        return set;
    };
    for raw in design.constraints.iter().chain(design.indexes.iter()) {
        if let Some(entry) = parse_entry(raw, d)
            && matches!(entry.kind, EntryKind::Index | EntryKind::Unique)
            && let Ok(fields) = split_field_list(&entry.fields, d)
        {
            for f in fields {
                set.insert(strip_ident_quotes(&f).to_ascii_lowercase());
            }
        }
    }
    set
}

fn convert_related_diagrams(
    source_workspace: &WorkspaceDoc,
    target_workspace: &WorkspaceDoc,
    source_model: &Model,
    target_model: &Model,
    id_map: &HashMap<Uuid, Uuid>,
) -> Vec<DiagramDoc> {
    let mut source_object_ids: HashSet<Uuid> = HashSet::new();
    for e in &source_model.entities {
        source_object_ids.insert(e.id);
    }
    for db in &source_model.databases {
        for s in &db.schemas {
            for t in &s.tables {
                source_object_ids.insert(t.id);
            }
            for v in &s.views {
                source_object_ids.insert(v.id);
            }
            for r in &s.routines {
                source_object_ids.insert(r.id);
            }
        }
    }

    let mut scratch_ws = target_workspace.clone();
    let mut out = Vec::new();
    for diag in &source_workspace.diagrams {
        let touches_model = diag.default_model_id == Some(source_model.id)
            || diag.items.iter().any(|item| {
                item.referenced_object_id()
                    .is_some_and(|id| source_object_ids.contains(&id))
            });
        if !touches_model {
            continue;
        }

        let name = scratch_ws.next_diagram_name(&diag.name);
        let mut cloned = diag.clone();
        cloned.id = Uuid::new_v4();
        cloned.name = name;
        cloned.default_model_id = Some(target_model.id);

        let mut kept_item_ids: HashSet<u64> = HashSet::new();
        let mut remapped_items = Vec::with_capacity(cloned.items.len());
        for item in cloned.items {
            if let Some(next) = remap_diagram_item(item, source_model.id, target_model, id_map) {
                kept_item_ids.insert(next.id());
                remapped_items.push(next);
            }
        }
        // Clean dangling connector shapes whose bound items were removed.
        remapped_items.retain(|item| match item {
            DiagramItemDoc::Shape {
                act_as_connector: true,
                from_item,
                to_item,
                ..
            } => {
                from_item.is_none_or(|id| kept_item_ids.contains(&id))
                    && to_item.is_none_or(|id| kept_item_ids.contains(&id))
            }
            _ => true,
        });
        cloned.items = remapped_items;

        let mut remapped_connectors: Vec<DiagramConnectorDoc> = Vec::new();
        for mut conn in cloned.connectors {
            let keep = match &mut conn.source {
                ConnectorSourceKey::ForeignKey {
                    from_table,
                    to_table,
                    ..
                } => {
                    if let (Some(&f), Some(&t)) = (id_map.get(from_table), id_map.get(to_table)) {
                        *from_table = f;
                        *to_table = t;
                        true
                    } else {
                        false
                    }
                }
                ConnectorSourceKey::Relationship { relationship_id } => {
                    if let Some(&mapped) = id_map.get(relationship_id) {
                        *relationship_id = mapped;
                        true
                    } else {
                        false
                    }
                }
            };
            if keep {
                remapped_connectors.push(conn);
            }
        }
        cloned.connectors = remapped_connectors;

        for group in &mut cloned.groups {
            group.member_ids.retain(|id| kept_item_ids.contains(id));
        }
        cloned.groups.retain(|g| g.member_ids.len() >= 2);

        scratch_ws.diagrams.push(cloned.clone());
        out.push(cloned);
    }
    out
}

fn remap_diagram_item(
    item: DiagramItemDoc,
    source_model_id: Uuid,
    target_model: &Model,
    id_map: &HashMap<Uuid, Uuid>,
) -> Option<DiagramItemDoc> {
    let target_is_physical = target_model.kind.is_physical();
    match item {
        DiagramItemDoc::Table {
            id,
            model_id,
            table_id,
            rect,
            color,
            bold_border,
            style_override,
            constrain_proportions,
            locked,
            z_index,
        } => {
            if model_id != source_model_id {
                return Some(DiagramItemDoc::Table {
                    id,
                    model_id,
                    table_id,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                });
            }
            let mapped = *id_map.get(&table_id)?;
            if target_is_physical {
                Some(DiagramItemDoc::Table {
                    id,
                    model_id: target_model.id,
                    table_id: mapped,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                })
            } else {
                Some(DiagramItemDoc::Entity {
                    id,
                    model_id: target_model.id,
                    entity_id: mapped,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                })
            }
        }
        DiagramItemDoc::View {
            id,
            model_id,
            view_id,
            rect,
            color,
            bold_border,
            style_override,
            constrain_proportions,
            locked,
            z_index,
        } => {
            if model_id != source_model_id {
                return Some(DiagramItemDoc::View {
                    id,
                    model_id,
                    view_id,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                });
            }
            let mapped = *id_map.get(&view_id)?;
            if target_is_physical {
                Some(DiagramItemDoc::View {
                    id,
                    model_id: target_model.id,
                    view_id: mapped,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                })
            } else {
                Some(DiagramItemDoc::Entity {
                    id,
                    model_id: target_model.id,
                    entity_id: mapped,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                })
            }
        }
        DiagramItemDoc::Function {
            id,
            model_id,
            routine_id,
            rect,
            color,
            bold_border,
            style_override,
            constrain_proportions,
            locked,
            z_index,
        } => {
            if model_id != source_model_id {
                return Some(DiagramItemDoc::Function {
                    id,
                    model_id,
                    routine_id,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                });
            }
            let mapped = *id_map.get(&routine_id)?;
            Some(DiagramItemDoc::Function {
                id,
                model_id: target_model.id,
                routine_id: mapped,
                rect,
                color,
                bold_border,
                style_override,
                constrain_proportions,
                locked,
                z_index,
            })
        }
        DiagramItemDoc::Entity {
            id,
            model_id,
            entity_id,
            rect,
            color,
            bold_border,
            style_override,
            constrain_proportions,
            locked,
            z_index,
        } => {
            if model_id != source_model_id {
                return Some(DiagramItemDoc::Entity {
                    id,
                    model_id,
                    entity_id,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                });
            }
            let mapped = *id_map.get(&entity_id)?;
            if target_is_physical {
                Some(DiagramItemDoc::Table {
                    id,
                    model_id: target_model.id,
                    table_id: mapped,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                })
            } else {
                Some(DiagramItemDoc::Entity {
                    id,
                    model_id: target_model.id,
                    entity_id: mapped,
                    rect,
                    color,
                    bold_border,
                    style_override,
                    constrain_proportions,
                    locked,
                    z_index,
                })
            }
        }
        other => Some(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::model::ModelingMethod;
    use naviduck_util::diagram::Rect;

    #[test]
    fn converts_logical_types_across_mysql_postgres_and_sqlite() {
        let mysql = naviduck_mysql::MysqlDialect;
        let pg = naviduck_postgres::PostgresDialect;
        let sqlite = naviduck_sqlite::SqliteDialect;

        assert_eq!(
            logical_type_from_column_def("DECIMAL(12, 4) NOT NULL", Some(&mysql)),
            LogicalType::Decimal {
                precision: Some(12),
                scale: Some(4),
            }
        );
        assert_eq!(
            logical_type_from_column_def("character varying(120)", Some(&pg)),
            LogicalType::VarChar { length: Some(120) }
        );
        assert_eq!(
            logical_type_from_column_def("CITEXT", Some(&pg)),
            LogicalType::Other {
                raw: "CITEXT".into()
            }
        );

        assert_eq!(
            sql_type_for_logical(&LogicalType::VarChar { length: Some(64) }, &pg),
            "character varying(64)"
        );
        assert_eq!(
            sql_type_for_logical(
                &LogicalType::Decimal {
                    precision: Some(10),
                    scale: Some(2),
                },
                &pg
            ),
            "numeric(10,2)"
        );
        assert_eq!(sql_type_for_logical(&LogicalType::Json, &sqlite), "JSON");
        assert_eq!(sql_type_for_logical(&LogicalType::Json, &pg), "json");
        assert_eq!(
            sql_type_for_logical(
                &LogicalType::Other {
                    raw: "CITEXT".into()
                },
                &mysql
            ),
            "CITEXT"
        );
    }

    #[test]
    fn physical_mysql_to_sqlite_removes_routines_preserves_views_and_remaps_diagrams() {
        let mysql = naviduck_mysql::MysqlDialect;
        let sqlite = naviduck_sqlite::SqliteDialect;

        let mut ws = WorkspaceDoc::new("Shop");
        let mut src = Model::new_physical(
            "ShopMy",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "mysql".into(),
                target_version: "8.4".into(),
            },
            None,
        );
        let mut design = TableDesign::blank(&mysql);
        design.name = "orders".into();
        design
            .columns
            .push(DesignColumn::new(2, "total", "DECIMAL(10,2) NOT NULL"));
        let tbl = ModelTable::new("orders", TableRole::Normal, design);
        let tbl_id = tbl.id;
        let view = ModelDefinition::from_ddl(
            ModelRoutineKind::View,
            "v_orders",
            "CREATE VIEW `v_orders` AS SELECT * FROM `orders`",
        );
        let view_id = view.id;
        let func = ModelDefinition::from_ddl(
            ModelRoutineKind::Function,
            "fn_calc",
            "CREATE FUNCTION `fn_calc`() RETURNS INT RETURN 1",
        );
        let func_id = func.id;
        src.databases[0].schemas[0].tables.push(tbl);
        src.databases[0].schemas[0].views.push(view);
        src.databases[0].schemas[0].routines.push(func);
        let src_id = src.id;
        ws.models.push(src.clone());

        let mut diag = DiagramDoc::new("Main ER", Some(src_id));
        diag.items.push(DiagramItemDoc::Table {
            id: 1,
            model_id: src_id,
            table_id: tbl_id,
            rect: Rect::new(20.0, 20.0, 180.0, 90.0),
            color: None,
            bold_border: false,
            style_override: None,
            constrain_proportions: false,
            locked: false,
            z_index: 0,
        });
        diag.items.push(DiagramItemDoc::Function {
            id: 2,
            model_id: src_id,
            routine_id: func_id,
            rect: Rect::new(240.0, 20.0, 180.0, 60.0),
            color: None,
            bold_border: false,
            style_override: None,
            constrain_proportions: false,
            locked: false,
            z_index: 0,
        });
        ws.diagrams.push(diag);

        let res = convert_model(
            &ws,
            &ws,
            &src,
            "ShopSqlite".into(),
            ModelKind::Physical(PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "sqlite".into(),
                target_version: "3".into(),
            }),
            Some(&mysql),
            Some(&sqlite),
            true,
        );

        let s = &res.model.databases[0].schemas[0];
        assert_eq!(s.tables.len(), 1);
        assert_eq!(s.views.len(), 1);
        assert_ne!(s.views[0].id, view_id);
        assert_eq!(
            s.views[0].body,
            "CREATE VIEW `v_orders` AS SELECT * FROM `orders`"
        );
        assert!(s.routines.is_empty());
        assert_eq!(res.notices.len(), 1);
        assert_eq!(
            res.notices[0].kind,
            ConvertNoticeKind::RoutineRemovedUnsupportedTarget
        );
        assert_eq!(res.diagrams.len(), 1);
        assert_eq!(res.diagrams[0].items.len(), 1);
        assert_eq!(
            res.diagrams[0].items[0].referenced_object_id(),
            Some(s.tables[0].id)
        );
    }

    #[test]
    fn physical_to_logical_converts_views_to_entities_and_drops_routines() {
        let pg = naviduck_postgres::PostgresDialect;
        let mut ws = WorkspaceDoc::new("Warehouse");
        let mut src = Model::new_physical(
            "WH",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "postgres".into(),
                target_version: "16".into(),
            },
            Some("public"),
        );
        let mut design = TableDesign::blank(&pg);
        design.name = "customers".into();
        let tbl = ModelTable::new("customers", TableRole::Normal, design);
        let tbl_id = tbl.id;
        let view = ModelDefinition::new(ModelRoutineKind::View, "active_customers");
        let view_id = view.id;
        let proc_def = ModelDefinition::new(ModelRoutineKind::Procedure, "rebuild_stats");
        src.databases[0].schemas[0].tables.push(tbl);
        src.databases[0].schemas[0].views.push(view);
        src.databases[0].schemas[0].routines.push(proc_def);
        let src_id = src.id;
        ws.models.push(src.clone());

        let mut diag = DiagramDoc::new("Overview", Some(src_id));
        diag.items.push(DiagramItemDoc::Table {
            id: 1,
            model_id: src_id,
            table_id: tbl_id,
            rect: Rect::new(10.0, 10.0, 180.0, 80.0),
            color: None,
            bold_border: false,
            style_override: None,
            constrain_proportions: false,
            locked: false,
            z_index: 0,
        });
        diag.items.push(DiagramItemDoc::View {
            id: 2,
            model_id: src_id,
            view_id,
            rect: Rect::new(220.0, 10.0, 180.0, 60.0),
            color: None,
            bold_border: false,
            style_override: None,
            constrain_proportions: false,
            locked: false,
            z_index: 0,
        });
        ws.diagrams.push(diag);

        let res = convert_model(
            &ws,
            &ws,
            &src,
            "WH Logical".into(),
            ModelKind::Logical,
            Some(&pg),
            None,
            true,
        );
        assert_eq!(res.model.entities.len(), 2);
        assert!(res.model.entities.iter().any(|e| e.name == "customers"));
        assert!(
            res.model
                .entities
                .iter()
                .any(|e| e.name == "active_customers")
        );
        assert_eq!(res.notices.len(), 2);
        assert_eq!(res.diagrams.len(), 1);
        assert!(
            res.diagrams[0]
                .items
                .iter()
                .all(|it| matches!(it, DiagramItemDoc::Entity { .. }))
        );
    }
}
