//! Pure document schema, persistence, search, DDL preview and inline field inference
//! for `.nmodel` workspaces (70-models-er.md §3, §5, §6).

pub mod ddl;
pub mod diagram;
pub mod infer;
pub mod model;
pub mod search;
pub mod store;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use diagram::{
    DiagramConnectorDoc, DiagramDoc, DiagramGroupDoc, DiagramItemDoc, DiagramLayerDoc,
    RasterFormatDto, SymbolStyle,
};
pub use model::{
    Cardinality, EntityAttribute, LogicalType, Model, ModelDatabase, ModelDefinition, ModelEntity,
    ModelKind, ModelObjectRef, ModelRelationship, ModelSchema, ModelTable, ModelingMethod,
    PhysicalSpec, TableRole,
};

pub const NMODEL_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataDictionaryDoc {
    pub id: Uuid,
    pub name: String,
    #[serde(default = "default_dictionary_template")]
    pub template: String,
    #[serde(default)]
    pub config: serde_json::Value,
}

fn default_dictionary_template() -> String {
    "standard".to_string()
}

impl DataDictionaryDoc {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            template: default_dictionary_template(),
            config: serde_json::Value::Object(Default::default()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum AutosaveTabRef {
    Model(Uuid),
    Diagram(Uuid),
    Dictionary(Uuid),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutosaveMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<PathBuf>,
    #[serde(default)]
    pub is_external: bool,
    #[serde(default)]
    pub on_quit: bool,
    #[serde(default)]
    pub saved_at: String,
    #[serde(default)]
    pub saved_at_ms: i64,
    #[serde(default)]
    pub open_tabs: Vec<AutosaveTabRef>,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<AutosaveTabRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceDoc {
    pub version: u32,
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub models: Vec<Model>,
    #[serde(default)]
    pub diagrams: Vec<DiagramDoc>,
    #[serde(default)]
    pub dictionaries: Vec<DataDictionaryDoc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autosave: Option<AutosaveMeta>,
}

impl WorkspaceDoc {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            version: NMODEL_VERSION,
            id: Uuid::new_v4(),
            name: name.into(),
            updated_at: jiff::Timestamp::now().to_string(),
            models: Vec::new(),
            diagrams: Vec::new(),
            dictionaries: Vec::new(),
            autosave: None,
        }
    }

    pub fn model(&self, id: Uuid) -> Option<&Model> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn model_mut(&mut self, id: Uuid) -> Option<&mut Model> {
        self.models.iter_mut().find(|m| m.id == id)
    }

    pub fn diagram(&self, id: Uuid) -> Option<&DiagramDoc> {
        self.diagrams.iter().find(|d| d.id == id)
    }

    pub fn diagram_mut(&mut self, id: Uuid) -> Option<&mut DiagramDoc> {
        self.diagrams.iter_mut().find(|d| d.id == id)
    }

    pub fn dictionary(&self, id: Uuid) -> Option<&DataDictionaryDoc> {
        self.dictionaries.iter().find(|d| d.id == id)
    }

    pub fn model_name_available(&self, name: &str, ignore: Option<Uuid>) -> bool {
        let trimmed = name.trim();
        !trimmed.is_empty()
            && !self
                .models
                .iter()
                .any(|m| Some(m.id) != ignore && m.name.eq_ignore_ascii_case(trimmed))
    }

    pub fn diagram_name_available(&self, name: &str, ignore: Option<Uuid>) -> bool {
        let trimmed = name.trim();
        !trimmed.is_empty()
            && !self
                .diagrams
                .iter()
                .any(|d| Some(d.id) != ignore && d.name.eq_ignore_ascii_case(trimmed))
    }

    pub fn dictionary_name_available(&self, name: &str, ignore: Option<Uuid>) -> bool {
        let trimmed = name.trim();
        !trimmed.is_empty()
            && !self
                .dictionaries
                .iter()
                .any(|d| Some(d.id) != ignore && d.name.eq_ignore_ascii_case(trimmed))
    }

    pub fn next_model_name(&self, base: &str) -> String {
        next_unique_name(base, |cand| self.model_name_available(cand, None))
    }

    pub fn next_diagram_name(&self, base: &str) -> String {
        next_unique_name(base, |cand| self.diagram_name_available(cand, None))
    }

    pub fn next_dictionary_name(&self, base: &str) -> String {
        next_unique_name(base, |cand| self.dictionary_name_available(cand, None))
    }

    /// Names of diagrams that place an item referencing `object_id`.
    pub fn diagrams_referencing(&self, object_id: Uuid) -> Vec<String> {
        self.diagrams
            .iter()
            .filter(|d| {
                d.items
                    .iter()
                    .any(|item| item.referenced_object_id() == Some(object_id))
            })
            .map(|d| d.name.clone())
            .collect()
    }

    /// Removes `object_id` from its model and removes every diagram item/connector referencing it.
    pub fn delete_model_object(&mut self, model_id: Uuid, object_id: Uuid) -> bool {
        let Some(model) = self.model_mut(model_id) else {
            return false;
        };
        if !model.remove_object(object_id) {
            return false;
        }
        for diagram in &mut self.diagrams {
            diagram.remove_items_for_object(object_id);
        }
        true
    }
}

fn next_unique_name(base: &str, available: impl Fn(&str) -> bool) -> String {
    if available(base) {
        return base.to_string();
    }
    let prefix = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ');
    for n in 2..1000 {
        let cand = format!("{prefix} {n}");
        if available(&cand) {
            return cand;
        }
    }
    format!("{base}-{}", Uuid::new_v4().simple())
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_util::diagram::Rect;

    #[test]
    fn deleting_model_object_lists_and_cleans_referencing_diagrams() {
        let mut ws = WorkspaceDoc::new("demo");
        let mut model = Model::new_conceptual("m1");
        let e1 = ModelEntity::new("Customer");
        let e1_id = e1.id;
        model.entities.push(e1);
        let m_id = model.id;
        ws.models.push(model);

        let mut d1 = DiagramDoc::new("ER 1", Some(m_id));
        d1.items.push(DiagramItemDoc::Entity {
            id: 1,
            model_id: m_id,
            entity_id: e1_id,
            rect: Rect::new(20.0, 20.0, 180.0, 90.0),
            color: None,
            bold_border: false,
            style_override: None,
            constrain_proportions: false,
            locked: false,
            z_index: 0,
        });
        ws.diagrams.push(d1);
        ws.diagrams.push(DiagramDoc::new("ER 2", Some(m_id)));

        assert_eq!(ws.diagrams_referencing(e1_id), vec!["ER 1".to_string()]);
        assert!(ws.delete_model_object(m_id, e1_id));
        assert!(ws.diagrams_referencing(e1_id).is_empty());
        assert!(ws.diagrams[0].items.is_empty());
    }
}
