use std::collections::BTreeMap;
use std::fmt;

use naviduck_schema::table_design::TableDesign;
use naviduck_sql::definition::DefinitionKind;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelingMethod {
    #[default]
    Relational,
    Dimensional,
    DataVault,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicalSpec {
    #[serde(default)]
    pub method: ModelingMethod,
    pub target_driver: String,
    #[serde(default)]
    pub target_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelKind {
    Conceptual,
    Logical,
    Physical(PhysicalSpec),
}

impl ModelKind {
    pub fn is_physical(&self) -> bool {
        matches!(self, Self::Physical(_))
    }

    pub fn is_conceptual(&self) -> bool {
        matches!(self, Self::Conceptual)
    }

    pub fn is_logical(&self) -> bool {
        matches!(self, Self::Logical)
    }

    pub fn method(&self) -> Option<ModelingMethod> {
        match self {
            Self::Physical(spec) => Some(spec.method),
            _ => None,
        }
    }

    pub fn target_driver(&self) -> Option<&str> {
        match self {
            Self::Physical(spec) => Some(spec.target_driver.as_str()),
            _ => None,
        }
    }

    pub fn target_version(&self) -> Option<&str> {
        match self {
            Self::Physical(spec) => Some(spec.target_version.as_str()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableRole {
    #[default]
    Normal,
    Fact,
    Dimension,
    Bridge,
    Outrigger,
    Hub,
    Link,
    Satellite,
    PointInTime,
    Reference,
}

impl TableRole {
    pub fn for_method(method: ModelingMethod) -> &'static [Self] {
        match method {
            ModelingMethod::Relational => &[Self::Normal],
            ModelingMethod::Dimensional => &[
                Self::Fact,
                Self::Dimension,
                Self::Bridge,
                Self::Outrigger,
                Self::Normal,
            ],
            ModelingMethod::DataVault => &[
                Self::Hub,
                Self::Link,
                Self::Satellite,
                Self::PointInTime,
                Self::Reference,
                Self::Normal,
            ],
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Fact => "fact",
            Self::Dimension => "dimension",
            Self::Bridge => "bridge",
            Self::Outrigger => "outrigger",
            Self::Hub => "hub",
            Self::Link => "link",
            Self::Satellite => "satellite",
            Self::PointInTime => "point_in_time",
            Self::Reference => "reference",
        }
    }

    pub fn badge(self) -> Option<&'static str> {
        match self {
            Self::Normal => None,
            Self::Fact => Some("Fact"),
            Self::Dimension => Some("Dim"),
            Self::Bridge => Some("Bridge"),
            Self::Outrigger => Some("Outrigger"),
            Self::Hub => Some("Hub"),
            Self::Link => Some("Link"),
            Self::Satellite => Some("Sat"),
            Self::PointInTime => Some("PIT"),
            Self::Reference => Some("Ref"),
        }
    }

    pub fn ddl_comment_header(self) -> Option<&'static str> {
        match self {
            Self::Normal => None,
            Self::Fact => Some("-- Fact table"),
            Self::Dimension => Some("-- Dimension table"),
            Self::Bridge => Some("-- Bridge table"),
            Self::Outrigger => Some("-- Outrigger table"),
            Self::Hub => Some("-- Hub table"),
            Self::Link => Some("-- Link table"),
            Self::Satellite => Some("-- Satellite table"),
            Self::PointInTime => Some("-- Point-in-time table"),
            Self::Reference => Some("-- Reference table"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelTable {
    pub id: Uuid,
    #[serde(default)]
    pub role: TableRole,
    pub design: TableDesign,
}

impl ModelTable {
    pub fn new(name: impl Into<String>, role: TableRole, design: TableDesign) -> Self {
        let mut design = design;
        design.name = name.into();
        Self {
            id: Uuid::new_v4(),
            role,
            design,
        }
    }

    pub fn name(&self) -> &str {
        &self.design.name
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRoutineKind {
    View,
    Function,
    Procedure,
}

impl From<ModelRoutineKind> for DefinitionKind {
    fn from(value: ModelRoutineKind) -> Self {
        match value {
            ModelRoutineKind::View => Self::View,
            ModelRoutineKind::Function => Self::Function,
            ModelRoutineKind::Procedure => Self::Procedure,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDefinition {
    pub id: Uuid,
    pub kind: ModelRoutineKind,
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub raw: bool,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

impl ModelDefinition {
    pub fn new(kind: ModelRoutineKind, name: impl Into<String>) -> Self {
        let name = name.into();
        let body = match kind {
            ModelRoutineKind::View => "SELECT 1".to_string(),
            ModelRoutineKind::Function | ModelRoutineKind::Procedure => {
                "BEGIN\n  RETURN 1;\nEND".to_string()
            }
        };
        Self {
            id: Uuid::new_v4(),
            kind,
            name,
            body,
            raw: false,
            options: BTreeMap::new(),
        }
    }

    pub fn from_ddl(
        kind: ModelRoutineKind,
        name: impl Into<String>,
        ddl: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind,
            name: name.into(),
            body: ddl.into(),
            raw: true,
            options: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSchema {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub tables: Vec<ModelTable>,
    #[serde(default)]
    pub views: Vec<ModelDefinition>,
    #[serde(default)]
    pub routines: Vec<ModelDefinition>,
}

impl ModelSchema {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            tables: Vec::new(),
            views: Vec::new(),
            routines: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDatabase {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub schemas: Vec<ModelSchema>,
}

impl ModelDatabase {
    pub fn new(name: impl Into<String>, default_schema: Option<&str>) -> Self {
        let schema_name = default_schema.unwrap_or("").to_string();
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            schemas: vec![ModelSchema::new(schema_name)],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LogicalType {
    Integer,
    BigInt,
    Decimal {
        precision: Option<u32>,
        scale: Option<u32>,
    },
    Float,
    Double,
    Boolean,
    Char {
        length: Option<u32>,
    },
    VarChar {
        length: Option<u32>,
    },
    #[default]
    Text,
    Date,
    Time,
    DateTime,
    Timestamp,
    Binary,
    Blob,
    Json,
    Other {
        raw: String,
    },
}

impl LogicalType {
    pub const PRESETS: [&'static str; 16] = [
        "Integer",
        "BigInt",
        "Decimal(10,2)",
        "Float",
        "Double",
        "Boolean",
        "Char(32)",
        "VarChar(255)",
        "Text",
        "Date",
        "Time",
        "DateTime",
        "Timestamp",
        "Binary",
        "Blob",
        "Json",
    ];

    pub fn parse_lossy(raw: &str) -> Self {
        let s = raw.trim();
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
            "int" | "integer" | "smallint" | "tinyint" | "int2" | "int4" => Self::Integer,
            "bigint" | "int8" => Self::BigInt,
            "decimal" | "numeric" => Self::Decimal {
                precision: nums.first().copied(),
                scale: nums.get(1).copied(),
            },
            "float" | "real" => Self::Float,
            "double" | "double precision" => Self::Double,
            "bool" | "boolean" => Self::Boolean,
            "char" | "character" => Self::Char {
                length: nums.first().copied(),
            },
            "varchar" | "character varying" => Self::VarChar {
                length: nums.first().copied().or(Some(255)),
            },
            "text" => Self::Text,
            "date" => Self::Date,
            "time" => Self::Time,
            "datetime" => Self::DateTime,
            "timestamp" => Self::Timestamp,
            "binary" | "varbinary" => Self::Binary,
            "blob" | "bytea" => Self::Blob,
            "json" | "jsonb" => Self::Json,
            _ => Self::Other { raw: s.to_string() },
        }
    }
}

impl fmt::Display for LogicalType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integer => f.write_str("Integer"),
            Self::BigInt => f.write_str("BigInt"),
            Self::Decimal { precision, scale } => match (precision, scale) {
                (Some(p), Some(s)) => write!(f, "Decimal({p},{s})"),
                (Some(p), None) => write!(f, "Decimal({p})"),
                _ => f.write_str("Decimal"),
            },
            Self::Float => f.write_str("Float"),
            Self::Double => f.write_str("Double"),
            Self::Boolean => f.write_str("Boolean"),
            Self::Char { length } => match length {
                Some(n) => write!(f, "Char({n})"),
                None => f.write_str("Char"),
            },
            Self::VarChar { length } => match length {
                Some(n) => write!(f, "VarChar({n})"),
                None => f.write_str("VarChar"),
            },
            Self::Text => f.write_str("Text"),
            Self::Date => f.write_str("Date"),
            Self::Time => f.write_str("Time"),
            Self::DateTime => f.write_str("DateTime"),
            Self::Timestamp => f.write_str("Timestamp"),
            Self::Binary => f.write_str("Binary"),
            Self::Blob => f.write_str("Blob"),
            Self::Json => f.write_str("Json"),
            Self::Other { raw } => f.write_str(raw),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityAttribute {
    pub id: Uuid,
    pub name: String,
    pub logical_type: LogicalType,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub indexed: bool,
    #[serde(default = "default_true")]
    pub nullable: bool,
    #[serde(default)]
    pub comment: String,
}

fn default_true() -> bool {
    true
}

impl EntityAttribute {
    pub fn new(name: impl Into<String>, logical_type: LogicalType, primary_key: bool) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            logical_type,
            primary_key,
            indexed: false,
            nullable: !primary_key,
            comment: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntity {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub attributes: Vec<EntityAttribute>,
}

impl ModelEntity {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            display_name: String::new(),
            comment: String::new(),
            attributes: vec![EntityAttribute::new("id", LogicalType::Integer, true)],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cardinality {
    #[default]
    One,
    ZeroOrOne,
    OneOrMany,
    ZeroOrMany,
}

impl Cardinality {
    pub const ALL: [Self; 4] = [
        Self::One,
        Self::ZeroOrOne,
        Self::OneOrMany,
        Self::ZeroOrMany,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::One => "1",
            Self::ZeroOrOne => "0..1",
            Self::OneOrMany => "1..N",
            Self::ZeroOrMany => "0..N",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRelationship {
    pub id: Uuid,
    pub name: String,
    pub from_entity: Uuid,
    pub to_entity: Uuid,
    #[serde(default)]
    pub from_cardinality: Cardinality,
    #[serde(default = "default_many")]
    pub to_cardinality: Cardinality,
    #[serde(default = "default_true")]
    pub optional: bool,
    #[serde(default)]
    pub identifying: bool,
    #[serde(default)]
    pub comment: String,
}

fn default_many() -> Cardinality {
    Cardinality::ZeroOrMany
}

impl ModelRelationship {
    pub fn new(name: impl Into<String>, from_entity: Uuid, to_entity: Uuid) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            from_entity,
            to_entity,
            from_cardinality: Cardinality::One,
            to_cardinality: Cardinality::ZeroOrMany,
            optional: true,
            identifying: false,
            comment: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelObjectRef {
    Table(Uuid),
    View(Uuid),
    Routine(Uuid),
    Entity(Uuid),
    Relationship(Uuid),
}

impl ModelObjectRef {
    pub fn id(self) -> Uuid {
        match self {
            Self::Table(id)
            | Self::View(id)
            | Self::Routine(id)
            | Self::Entity(id)
            | Self::Relationship(id) => id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub id: Uuid,
    pub name: String,
    pub kind: ModelKind,
    #[serde(default)]
    pub databases: Vec<ModelDatabase>,
    #[serde(default)]
    pub entities: Vec<ModelEntity>,
    #[serde(default)]
    pub relationships: Vec<ModelRelationship>,
}

impl Model {
    pub fn new_conceptual(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            kind: ModelKind::Conceptual,
            databases: Vec::new(),
            entities: Vec::new(),
            relationships: Vec::new(),
        }
    }

    pub fn new_logical(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            kind: ModelKind::Logical,
            databases: Vec::new(),
            entities: Vec::new(),
            relationships: Vec::new(),
        }
    }

    pub fn new_physical(
        name: impl Into<String>,
        spec: PhysicalSpec,
        default_schema: Option<&str>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            kind: ModelKind::Physical(spec),
            databases: vec![ModelDatabase::new("Database", default_schema)],
            entities: Vec::new(),
            relationships: Vec::new(),
        }
    }

    pub fn find_table(&self, id: Uuid) -> Option<(&ModelDatabase, &ModelSchema, &ModelTable)> {
        for db in &self.databases {
            for schema in &db.schemas {
                if let Some(t) = schema.tables.iter().find(|t| t.id == id) {
                    return Some((db, schema, t));
                }
            }
        }
        None
    }

    pub fn find_table_mut(&mut self, id: Uuid) -> Option<&mut ModelTable> {
        for db in &mut self.databases {
            for schema in &mut db.schemas {
                if let Some(t) = schema.tables.iter_mut().find(|t| t.id == id) {
                    return Some(t);
                }
            }
        }
        None
    }

    pub fn find_view(&self, id: Uuid) -> Option<(&ModelDatabase, &ModelSchema, &ModelDefinition)> {
        for db in &self.databases {
            for schema in &db.schemas {
                if let Some(v) = schema.views.iter().find(|v| v.id == id) {
                    return Some((db, schema, v));
                }
            }
        }
        None
    }

    pub fn find_view_mut(&mut self, id: Uuid) -> Option<&mut ModelDefinition> {
        for db in &mut self.databases {
            for schema in &mut db.schemas {
                if let Some(v) = schema.views.iter_mut().find(|v| v.id == id) {
                    return Some(v);
                }
            }
        }
        None
    }

    pub fn find_routine(
        &self,
        id: Uuid,
    ) -> Option<(&ModelDatabase, &ModelSchema, &ModelDefinition)> {
        for db in &self.databases {
            for schema in &db.schemas {
                if let Some(r) = schema.routines.iter().find(|r| r.id == id) {
                    return Some((db, schema, r));
                }
            }
        }
        None
    }

    pub fn find_routine_mut(&mut self, id: Uuid) -> Option<&mut ModelDefinition> {
        for db in &mut self.databases {
            for schema in &mut db.schemas {
                if let Some(r) = schema.routines.iter_mut().find(|r| r.id == id) {
                    return Some(r);
                }
            }
        }
        None
    }

    pub fn find_entity(&self, id: Uuid) -> Option<&ModelEntity> {
        self.entities.iter().find(|e| e.id == id)
    }

    pub fn find_entity_mut(&mut self, id: Uuid) -> Option<&mut ModelEntity> {
        self.entities.iter_mut().find(|e| e.id == id)
    }

    pub fn find_relationship(&self, id: Uuid) -> Option<&ModelRelationship> {
        self.relationships.iter().find(|r| r.id == id)
    }

    pub fn find_relationship_mut(&mut self, id: Uuid) -> Option<&mut ModelRelationship> {
        self.relationships.iter_mut().find(|r| r.id == id)
    }

    pub fn object_name(&self, id: Uuid) -> Option<&str> {
        if let Some((_, _, t)) = self.find_table(id) {
            return Some(t.name());
        }
        if let Some((_, _, v)) = self.find_view(id) {
            return Some(&v.name);
        }
        if let Some((_, _, r)) = self.find_routine(id) {
            return Some(&r.name);
        }
        if let Some(e) = self.find_entity(id) {
            return Some(&e.name);
        }
        if let Some(rel) = self.find_relationship(id) {
            return Some(&rel.name);
        }
        None
    }

    pub fn remove_object(&mut self, object_id: Uuid) -> bool {
        let before_ent = self.entities.len();
        self.entities.retain(|e| e.id != object_id);
        if self.entities.len() != before_ent {
            self.relationships
                .retain(|r| r.from_entity != object_id && r.to_entity != object_id);
            return true;
        }
        let before_rel = self.relationships.len();
        self.relationships.retain(|r| r.id != object_id);
        if self.relationships.len() != before_rel {
            return true;
        }
        for db in &mut self.databases {
            for schema in &mut db.schemas {
                let b_t = schema.tables.len();
                schema.tables.retain(|t| t.id != object_id);
                if schema.tables.len() != b_t {
                    return true;
                }
                let b_v = schema.views.len();
                schema.views.retain(|v| v.id != object_id);
                if schema.views.len() != b_v {
                    return true;
                }
                let b_r = schema.routines.len();
                schema.routines.retain(|r| r.id != object_id);
                if schema.routines.len() != b_r {
                    return true;
                }
            }
        }
        false
    }
}
