//! Three-column model editor (`ModelWorkspaceModelDesignViewController`, 70-models-er.md §5):
//! left model tree (150pt) + search bar (28pt), middle object editor, right property/DDL pane (213pt).

mod entity;
mod routine;
mod table;

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div,
};
use naviduck_schema::table_design::TableDesign;
use naviduck_session::DriverRegistry;
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::dialogs::ask_name;
use crate::document::ddl::{definition_ddl_preview, entity_summary_preview, table_ddl_preview};
use crate::document::model::{
    Model, ModelDefinition, ModelEntity, ModelKind, ModelObjectRef, ModelRelationship,
    ModelRoutineKind, ModelTable, ModelingMethod, TableRole,
};
use crate::document::search::{SearchFilter, SearchMatchMode};
use crate::workspace_store::{WorkspaceStore, WorkspaceStoreEvent};

use entity::{EntityEditor, RelationshipEditor};
use routine::RoutineEditor;
use table::TableEditor;

pub(crate) fn role_label(role: TableRole) -> String {
    match role {
        TableRole::Normal => t!("er.model.role_normal").to_string(),
        TableRole::Fact => t!("er.model.role_fact").to_string(),
        TableRole::Dimension => t!("er.model.role_dimension").to_string(),
        TableRole::Bridge => t!("er.model.role_bridge").to_string(),
        TableRole::Outrigger => t!("er.model.role_outrigger").to_string(),
        TableRole::Hub => t!("er.model.role_hub").to_string(),
        TableRole::Link => t!("er.model.role_link").to_string(),
        TableRole::Satellite => t!("er.model.role_satellite").to_string(),
        TableRole::PointInTime => t!("er.model.role_point_in_time").to_string(),
        TableRole::Reference => t!("er.model.role_reference").to_string(),
    }
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = er_model, no_json)]
struct CreateTableWithRole {
    role: String,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = er_model, no_json)]
struct SetSearchMatchMode {
    mode: String,
}

gpui_kit::actions!(
    er_model,
    [
        TreeNewDatabase,
        TreeNewSchema,
        TreeNewTable,
        TreeNewView,
        TreeNewFunction,
        TreeNewEntity,
        TreeNewRelationship,
        TreeDesignSelected,
        TreeDeleteSelected,
        ToggleSearchIgnoreCase,
    ]
);

#[derive(Clone, PartialEq, Eq, Hash)]
enum TreeNodeKey {
    Model(Uuid),
    Database(Uuid),
    Schema(Uuid),
    Category(Uuid, &'static str),
    Object(ModelObjectRef),
}

struct TreeRow {
    key: TreeNodeKey,
    depth: usize,
    icon: &'static str,
    label: String,
    badge: Option<String>,
    expandable: bool,
    expanded: bool,
}

enum ActiveObjectEditor {
    None,
    Table(Uuid, Entity<TableEditor>),
    Entity(Uuid, Entity<EntityEditor>),
    Relationship(Uuid, Entity<RelationshipEditor>),
    View(Uuid, Entity<RoutineEditor>),
    Routine(Uuid, Entity<RoutineEditor>),
}

impl ActiveObjectEditor {
    fn object_ref(&self) -> Option<ModelObjectRef> {
        match self {
            Self::None => None,
            Self::Table(id, _) => Some(ModelObjectRef::Table(*id)),
            Self::Entity(id, _) => Some(ModelObjectRef::Entity(*id)),
            Self::Relationship(id, _) => Some(ModelObjectRef::Relationship(*id)),
            Self::View(id, _) => Some(ModelObjectRef::View(*id)),
            Self::Routine(id, _) => Some(ModelObjectRef::Routine(*id)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RightTab {
    General,
    Ddl,
}

pub struct ModelEditorView {
    store: Entity<WorkspaceStore>,
    pub model_id: Uuid,
    selected_tree: Option<TreeNodeKey>,
    selected_db: Option<Uuid>,
    selected_schema: Option<Uuid>,
    expanded: HashSet<TreeNodeKey>,
    search_input: Entity<InputState>,
    search: SearchFilter,
    active_editor: ActiveObjectEditor,
    right_tab: RightTab,
    ddl_editor: Entity<EditorState>,
    pub show_properties: bool,
    _subs: Vec<Subscription>,
}

impl ModelEditorView {
    pub fn new(
        store: Entity<WorkspaceStore>,
        model_id: Uuid,
        show_properties: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("er.workspace.search_placeholder").to_string())
        });
        let ddl_editor = cx.new(|cx| EditorState::new(window, cx).language("sql"));
        ddl_editor.update(cx, |s, cx| s.set_readonly(true, cx));

        let mut expanded = HashSet::new();
        expanded.insert(TreeNodeKey::Model(model_id));
        let (first_db, first_schema) = {
            let s = store.read(cx);
            if let Some(m) = s.doc.model(model_id) {
                for db in &m.databases {
                    expanded.insert(TreeNodeKey::Database(db.id));
                    for sc in &db.schemas {
                        expanded.insert(TreeNodeKey::Schema(sc.id));
                        expanded.insert(TreeNodeKey::Category(sc.id, "tables"));
                        expanded.insert(TreeNodeKey::Category(sc.id, "views"));
                        expanded.insert(TreeNodeKey::Category(sc.id, "functions"));
                    }
                }
                expanded.insert(TreeNodeKey::Category(model_id, "entities"));
                expanded.insert(TreeNodeKey::Category(model_id, "relationships"));
                let db_id = m.databases.first().map(|d| d.id);
                let sc_id = m
                    .databases
                    .first()
                    .and_then(|d| d.schemas.first())
                    .map(|sc| sc.id);
                (db_id, sc_id)
            } else {
                (None, None)
            }
        };

        let sub_search = cx.subscribe(
            &search_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.search.query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );

        let sub_store_obs = cx.observe_in(&store, window, |this, _, window, cx| {
            this.refresh_ddl_preview(window, cx);
            cx.notify();
        });

        let sub_store_ev = cx.subscribe_in(
            &store,
            window,
            |this, _, ev: &WorkspaceStoreEvent, window, cx| {
                if let WorkspaceStoreEvent::OpenModelObject {
                    model_id: mid,
                    target,
                } = ev
                    && *mid == this.model_id
                {
                    this.open_object(*target, window, cx);
                }
            },
        );

        Self {
            store,
            model_id,
            selected_tree: Some(TreeNodeKey::Model(model_id)),
            selected_db: first_db,
            selected_schema: first_schema,
            expanded,
            search_input,
            search: SearchFilter::default(),
            active_editor: ActiveObjectEditor::None,
            right_tab: RightTab::General,
            ddl_editor,
            show_properties,
            _subs: vec![sub_search, sub_store_obs, sub_store_ev],
        }
    }

    pub fn set_show_properties(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_properties = show;
        cx.notify();
    }

    fn model<'a>(&self, cx: &'a App) -> Option<&'a Model> {
        self.store.read(cx).doc.model(self.model_id)
    }

    fn dialect(&self, cx: &App) -> Option<Arc<dyn Dialect>> {
        let driver = self.model(cx)?.kind.target_driver()?;
        DriverRegistry::dialect(cx, driver)
    }

    fn target_schema_ids(&self, cx: &App) -> Option<(Uuid, Uuid)> {
        let m = self.model(cx)?;
        if let Some(sc_id) = self.selected_schema {
            for db in &m.databases {
                if db.schemas.iter().any(|sc| sc.id == sc_id) {
                    return Some((db.id, sc_id));
                }
            }
        }
        let db = self
            .selected_db
            .and_then(|id| m.databases.iter().find(|d| d.id == id))
            .or_else(|| m.databases.first())?;
        let sc = db.schemas.first()?;
        Some((db.id, sc.id))
    }

    pub fn open_object(
        &mut self,
        obj: ModelObjectRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_tree = Some(TreeNodeKey::Object(obj));
        if self.active_editor.object_ref() == Some(obj) {
            self.refresh_ddl_preview(window, cx);
            cx.notify();
            return;
        }
        let store = self.store.clone();
        let model_id = self.model_id;
        let dialect = self.dialect(cx);
        self.active_editor = match obj {
            ModelObjectRef::Table(id) => ActiveObjectEditor::Table(
                id,
                cx.new(|cx| TableEditor::new(store, model_id, id, dialect, window, cx)),
            ),
            ModelObjectRef::Entity(id) => ActiveObjectEditor::Entity(
                id,
                cx.new(|cx| EntityEditor::new(store, model_id, id, window, cx)),
            ),
            ModelObjectRef::Relationship(id) => ActiveObjectEditor::Relationship(
                id,
                cx.new(|cx| RelationshipEditor::new(store, model_id, id, window, cx)),
            ),
            ModelObjectRef::View(id) => ActiveObjectEditor::View(
                id,
                cx.new(|cx| RoutineEditor::new(store, model_id, id, true, dialect, window, cx)),
            ),
            ModelObjectRef::Routine(id) => ActiveObjectEditor::Routine(
                id,
                cx.new(|cx| RoutineEditor::new(store, model_id, id, false, dialect, window, cx)),
            ),
        };
        self.refresh_ddl_preview(window, cx);
        cx.notify();
    }

    fn refresh_ddl_preview(&mut self, window: &mut Window, cx: &mut App) {
        let preview = {
            let store = self.store.read(cx);
            let Some(model) = store.doc.model(self.model_id) else {
                return;
            };
            let dialect = model
                .kind
                .target_driver()
                .and_then(|d| DriverRegistry::dialect(cx, d));
            match self.active_editor.object_ref() {
                Some(ModelObjectRef::Table(id)) => {
                    match (model.find_table(id), dialect.as_deref()) {
                        (Some((db, sc, tbl)), Some(d)) => {
                            let sc_name = (!sc.name.is_empty()).then_some(sc.name.as_str());
                            table_ddl_preview(tbl, &db.name, sc_name, d)
                        }
                        _ => String::new(),
                    }
                }
                Some(ModelObjectRef::View(id)) => match (model.find_view(id), dialect.as_deref()) {
                    (Some((db, sc, v)), Some(d)) => {
                        let sc_name = (!sc.name.is_empty()).then_some(sc.name.as_str());
                        definition_ddl_preview(v, &db.name, sc_name, d)
                    }
                    _ => String::new(),
                },
                Some(ModelObjectRef::Routine(id)) => {
                    match (model.find_routine(id), dialect.as_deref()) {
                        (Some((db, sc, r)), Some(d)) => {
                            let sc_name = (!sc.name.is_empty()).then_some(sc.name.as_str());
                            definition_ddl_preview(r, &db.name, sc_name, d)
                        }
                        _ => String::new(),
                    }
                }
                Some(ModelObjectRef::Entity(id)) => model
                    .find_entity(id)
                    .map(|e| entity_summary_preview(e, model))
                    .unwrap_or_default(),
                Some(ModelObjectRef::Relationship(id)) => model
                    .find_relationship(id)
                    .map(|r| {
                        let from = model
                            .find_entity(r.from_entity)
                            .map_or("?", |e| e.name.as_str());
                        let to = model
                            .find_entity(r.to_entity)
                            .map_or("?", |e| e.name.as_str());
                        format!(
                            "RELATIONSHIP {} ({} [{}] <-> {} [{}])",
                            r.name,
                            from,
                            r.from_cardinality.label(),
                            to,
                            r.to_cardinality.label()
                        )
                    })
                    .unwrap_or_default(),
                None => String::new(),
            }
        };
        self.ddl_editor.update(cx, |ed, cx| {
            if ed.value() != preview {
                ed.set_value(preview, window, cx);
            }
        });
    }

    fn create_table(&mut self, role: TableRole, window: &mut Window, cx: &mut Context<Self>) {
        let Some((db_id, sc_id)) = self.target_schema_ids(cx) else {
            return;
        };
        let dialect = self.dialect(cx);
        let mut created_id = None;
        self.store.update(cx, |store, cx| {
            store.mutate(cx, |doc| {
                let Some(model) = doc.model_mut(self.model_id) else {
                    return false;
                };
                let Some(db) = model.databases.iter_mut().find(|d| d.id == db_id) else {
                    return false;
                };
                let Some(sc) = db.schemas.iter_mut().find(|s| s.id == sc_id) else {
                    return false;
                };
                let mut n = sc.tables.len() + 1;
                let mut name = format!("table_{n}");
                while sc
                    .tables
                    .iter()
                    .any(|t| t.name().eq_ignore_ascii_case(&name))
                {
                    n += 1;
                    name = format!("table_{n}");
                }
                let design = match dialect.as_deref() {
                    Some(d) => TableDesign::blank(d),
                    None => TableDesign::new(),
                };
                let tbl = ModelTable::new(name, role, design);
                created_id = Some(tbl.id);
                sc.tables.push(tbl);
                true
            });
        });
        if let Some(id) = created_id {
            self.expanded.insert(TreeNodeKey::Category(sc_id, "tables"));
            self.open_object(ModelObjectRef::Table(id), window, cx);
        }
    }

    fn create_routine(
        &mut self,
        kind: ModelRoutineKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((db_id, sc_id)) = self.target_schema_ids(cx) else {
            return;
        };
        let mut created = None;
        self.store.update(cx, |store, cx| {
            store.mutate(cx, |doc| {
                let Some(model) = doc.model_mut(self.model_id) else {
                    return false;
                };
                let Some(db) = model.databases.iter_mut().find(|d| d.id == db_id) else {
                    return false;
                };
                let Some(sc) = db.schemas.iter_mut().find(|s| s.id == sc_id) else {
                    return false;
                };
                let (prefix, list) = match kind {
                    ModelRoutineKind::View => ("view", &mut sc.views),
                    ModelRoutineKind::Function | ModelRoutineKind::Procedure => {
                        ("func", &mut sc.routines)
                    }
                };
                let mut n = list.len() + 1;
                let mut name = format!("{prefix}_{n}");
                while list.iter().any(|d| d.name.eq_ignore_ascii_case(&name)) {
                    n += 1;
                    name = format!("{prefix}_{n}");
                }
                let def = ModelDefinition::new(kind, name);
                let id = def.id;
                list.push(def);
                created = Some(if kind == ModelRoutineKind::View {
                    ModelObjectRef::View(id)
                } else {
                    ModelObjectRef::Routine(id)
                });
                true
            });
        });
        if let Some(obj) = created {
            let cat = if kind == ModelRoutineKind::View {
                "views"
            } else {
                "functions"
            };
            self.expanded.insert(TreeNodeKey::Category(sc_id, cat));
            self.open_object(obj, window, cx);
        }
    }

    fn create_entity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut created_id = None;
        self.store.update(cx, |store, cx| {
            store.mutate(cx, |doc| {
                let Some(model) = doc.model_mut(self.model_id) else {
                    return false;
                };
                let mut n = model.entities.len() + 1;
                let mut name = format!("Entity_{n}");
                while model
                    .entities
                    .iter()
                    .any(|e| e.name.eq_ignore_ascii_case(&name))
                {
                    n += 1;
                    name = format!("Entity_{n}");
                }
                let ent = ModelEntity::new(name);
                created_id = Some(ent.id);
                model.entities.push(ent);
                true
            });
        });
        if let Some(id) = created_id {
            self.expanded
                .insert(TreeNodeKey::Category(self.model_id, "entities"));
            self.open_object(ModelObjectRef::Entity(id), window, cx);
        }
    }

    fn create_relationship(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut created_id = None;
        self.store.update(cx, |store, cx| {
            store.mutate(cx, |doc| {
                let Some(model) = doc.model_mut(self.model_id) else {
                    return false;
                };
                let Some(first) = model.entities.first().map(|e| e.id) else {
                    return false;
                };
                let second = model.entities.get(1).map(|e| e.id).unwrap_or(first);
                let mut n = model.relationships.len() + 1;
                let mut name = format!("rel_{n}");
                while model
                    .relationships
                    .iter()
                    .any(|r| r.name.eq_ignore_ascii_case(&name))
                {
                    n += 1;
                    name = format!("rel_{n}");
                }
                let rel = ModelRelationship::new(name, first, second);
                created_id = Some(rel.id);
                model.relationships.push(rel);
                true
            });
        });
        if let Some(id) = created_id {
            self.expanded
                .insert(TreeNodeKey::Category(self.model_id, "relationships"));
            self.open_object(ModelObjectRef::Relationship(id), window, cx);
        }
    }

    fn create_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing: Vec<String> = self
            .model(cx)
            .map(|m| m.databases.iter().map(|d| d.name.clone()).collect())
            .unwrap_or_default();
        let default_schema = self
            .dialect(cx)
            .and_then(|d| d.default_schema().map(str::to_string));
        let store = self.store.clone();
        let model_id = self.model_id;
        let weak = cx.entity().downgrade();
        ask_name(
            t!("er.model.new_database").to_string(),
            t!("er.workspace.prop_name").to_string(),
            format!("Database_{}", existing.len() + 1),
            move |name| {
                if name.is_empty() {
                    return Err(t!("er.workspace.name_required").to_string());
                }
                if existing.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    return Err(t!("er.workspace.name_duplicate").to_string());
                }
                Ok(())
            },
            move |name, _, cx| {
                let mut new_db_id = None;
                let mut new_sc_id = None;
                store.update(cx, |st, cx| {
                    st.mutate(cx, |doc| {
                        let Some(model) = doc.model_mut(model_id) else {
                            return false;
                        };
                        let db = crate::document::model::ModelDatabase::new(
                            name,
                            default_schema.as_deref(),
                        );
                        new_db_id = Some(db.id);
                        new_sc_id = db.schemas.first().map(|s| s.id);
                        model.databases.push(db);
                        true
                    });
                });
                let _ = weak.update(cx, |this, cx| {
                    if let Some(db_id) = new_db_id {
                        this.expanded.insert(TreeNodeKey::Database(db_id));
                        this.selected_db = Some(db_id);
                    }
                    if let Some(sc_id) = new_sc_id {
                        this.expanded.insert(TreeNodeKey::Schema(sc_id));
                        this.selected_schema = Some(sc_id);
                    }
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    fn create_schema(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((db_id, _)) = self.target_schema_ids(cx) else {
            return;
        };
        let existing: Vec<String> = self
            .model(cx)
            .and_then(|m| m.databases.iter().find(|d| d.id == db_id))
            .map(|db| db.schemas.iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        let store = self.store.clone();
        let model_id = self.model_id;
        let weak = cx.entity().downgrade();
        ask_name(
            t!("er.model.new_schema").to_string(),
            t!("er.workspace.prop_name").to_string(),
            format!("schema_{}", existing.len() + 1),
            move |name| {
                if name.is_empty() {
                    return Err(t!("er.workspace.name_required").to_string());
                }
                if existing.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    return Err(t!("er.workspace.name_duplicate").to_string());
                }
                Ok(())
            },
            move |name, _, cx| {
                let mut new_sc_id = None;
                store.update(cx, |st, cx| {
                    st.mutate(cx, |doc| {
                        let Some(model) = doc.model_mut(model_id) else {
                            return false;
                        };
                        let Some(db) = model.databases.iter_mut().find(|d| d.id == db_id) else {
                            return false;
                        };
                        let sc = crate::document::model::ModelSchema::new(name);
                        new_sc_id = Some(sc.id);
                        db.schemas.push(sc);
                        true
                    });
                });
                let _ = weak.update(cx, |this, cx| {
                    if let Some(sc_id) = new_sc_id {
                        this.expanded.insert(TreeNodeKey::Schema(sc_id));
                        this.selected_schema = Some(sc_id);
                    }
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    fn delete_selected_object(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(TreeNodeKey::Object(obj)) = self.selected_tree else {
            return;
        };
        let obj_id = obj.id();
        let (obj_name, diagrams) = {
            let store = self.store.read(cx);
            let name = store
                .doc
                .model(self.model_id)
                .and_then(|m| m.object_name(obj_id))
                .unwrap_or("")
                .to_string();
            let diags = store.doc.diagrams_referencing(obj_id);
            (name, diags)
        };
        let mut body = t!("er.model.delete_object_body", name = obj_name).to_string();
        if !diagrams.is_empty() {
            body.push('\n');
            body.push_str(
                t!(
                    "er.model.delete_object_diagrams",
                    diagrams = diagrams.join(", ")
                )
                .as_ref(),
            );
        }
        let store = self.store.clone();
        let model_id = self.model_id;
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let store = store.clone();
            let weak = weak.clone();
            alert
                .title(t!("er.model.delete_object_title").to_string())
                .description(body.clone())
                .ok_text(t!("er.workspace.delete_btn").to_string())
                .cancel_text(t!("er.workspace.cancel").to_string())
                .on_ok(move |_, _, cx| {
                    store.update(cx, |st, cx| {
                        st.mutate(cx, |doc| doc.delete_model_object(model_id, obj_id));
                    });
                    let _ = weak.update(cx, |this, cx| {
                        if this.active_editor.object_ref().map(|o| o.id()) == Some(obj_id) {
                            this.active_editor = ActiveObjectEditor::None;
                        }
                        this.selected_tree = Some(TreeNodeKey::Model(model_id));
                        cx.notify();
                    });
                    true
                })
        });
    }

    fn build_tree_rows(&self, cx: &App) -> Vec<TreeRow> {
        let Some(model) = self.model(cx) else {
            return Vec::new();
        };
        let has_query = !self.search.query.trim().is_empty();
        let has_schemas = self.dialect(cx).is_some_and(|d| d.features().has_schemas);
        let mut rows = Vec::new();

        rows.push(TreeRow {
            key: TreeNodeKey::Model(model.id),
            depth: 0,
            icon: "boxes",
            label: model.name.clone(),
            badge: None,
            expandable: true,
            expanded: has_query || self.expanded.contains(&TreeNodeKey::Model(model.id)),
        });

        if !has_query && !self.expanded.contains(&TreeNodeKey::Model(model.id)) {
            return rows;
        }

        match &model.kind {
            ModelKind::Conceptual | ModelKind::Logical => {
                let ent_key = TreeNodeKey::Category(model.id, "entities");
                let ent_exp = has_query || self.expanded.contains(&ent_key);
                let matching_ents: Vec<&ModelEntity> = model
                    .entities
                    .iter()
                    .filter(|e| self.search.matches(&e.name))
                    .collect();
                if !has_query || !matching_ents.is_empty() {
                    rows.push(TreeRow {
                        key: ent_key,
                        depth: 1,
                        icon: "table",
                        label: t!("er.model.cat_entities").to_string(),
                        badge: None,
                        expandable: true,
                        expanded: ent_exp,
                    });
                    if ent_exp {
                        for e in matching_ents {
                            rows.push(TreeRow {
                                key: TreeNodeKey::Object(ModelObjectRef::Entity(e.id)),
                                depth: 2,
                                icon: "table",
                                label: e.name.clone(),
                                badge: None,
                                expandable: false,
                                expanded: false,
                            });
                        }
                    }
                }
                if model.kind.is_logical() {
                    let rel_key = TreeNodeKey::Category(model.id, "relationships");
                    let rel_exp = has_query || self.expanded.contains(&rel_key);
                    let matching_rels: Vec<&ModelRelationship> = model
                        .relationships
                        .iter()
                        .filter(|r| self.search.matches(&r.name))
                        .collect();
                    if !has_query || !matching_rels.is_empty() {
                        rows.push(TreeRow {
                            key: rel_key,
                            depth: 1,
                            icon: "git-branch",
                            label: t!("er.model.cat_relationships").to_string(),
                            badge: None,
                            expandable: true,
                            expanded: rel_exp,
                        });
                        if rel_exp {
                            for r in matching_rels {
                                rows.push(TreeRow {
                                    key: TreeNodeKey::Object(ModelObjectRef::Relationship(r.id)),
                                    depth: 2,
                                    icon: "git-branch",
                                    label: r.name.clone(),
                                    badge: None,
                                    expandable: false,
                                    expanded: false,
                                });
                            }
                        }
                    }
                }
            }
            ModelKind::Physical(_) => {
                for db in &model.databases {
                    let db_key = TreeNodeKey::Database(db.id);
                    let db_exp = has_query || self.expanded.contains(&db_key);
                    rows.push(TreeRow {
                        key: db_key,
                        depth: 1,
                        icon: "database",
                        label: db.name.clone(),
                        badge: None,
                        expandable: true,
                        expanded: db_exp,
                    });
                    if !db_exp {
                        continue;
                    }
                    for sc in &db.schemas {
                        let show_schema =
                            has_schemas || db.schemas.len() > 1 || !sc.name.is_empty();
                        let base_depth = if show_schema {
                            let sc_key = TreeNodeKey::Schema(sc.id);
                            let sc_exp = has_query || self.expanded.contains(&sc_key);
                            rows.push(TreeRow {
                                key: sc_key,
                                depth: 2,
                                icon: "folder",
                                label: if sc.name.is_empty() {
                                    "default".to_string()
                                } else {
                                    sc.name.clone()
                                },
                                badge: None,
                                expandable: true,
                                expanded: sc_exp,
                            });
                            if !sc_exp {
                                continue;
                            }
                            3
                        } else {
                            2
                        };

                        let t_key = TreeNodeKey::Category(sc.id, "tables");
                        let t_exp = has_query || self.expanded.contains(&t_key);
                        let matching_tables: Vec<&ModelTable> = sc
                            .tables
                            .iter()
                            .filter(|t| self.search.matches(t.name()))
                            .collect();
                        if !has_query || !matching_tables.is_empty() {
                            rows.push(TreeRow {
                                key: t_key,
                                depth: base_depth,
                                icon: "table",
                                label: t!("er.model.cat_tables").to_string(),
                                badge: None,
                                expandable: true,
                                expanded: t_exp,
                            });
                            if t_exp {
                                for tbl in matching_tables {
                                    rows.push(TreeRow {
                                        key: TreeNodeKey::Object(ModelObjectRef::Table(tbl.id)),
                                        depth: base_depth + 1,
                                        icon: "table",
                                        label: tbl.name().to_string(),
                                        badge: tbl.role.badge().map(str::to_string),
                                        expandable: false,
                                        expanded: false,
                                    });
                                }
                            }
                        }

                        let v_key = TreeNodeKey::Category(sc.id, "views");
                        let v_exp = has_query || self.expanded.contains(&v_key);
                        let matching_views: Vec<&ModelDefinition> = sc
                            .views
                            .iter()
                            .filter(|v| self.search.matches(&v.name))
                            .collect();
                        if !has_query || !matching_views.is_empty() {
                            rows.push(TreeRow {
                                key: v_key,
                                depth: base_depth,
                                icon: "eye",
                                label: t!("er.model.cat_views").to_string(),
                                badge: None,
                                expandable: true,
                                expanded: v_exp,
                            });
                            if v_exp {
                                for v in matching_views {
                                    rows.push(TreeRow {
                                        key: TreeNodeKey::Object(ModelObjectRef::View(v.id)),
                                        depth: base_depth + 1,
                                        icon: "eye",
                                        label: v.name.clone(),
                                        badge: None,
                                        expandable: false,
                                        expanded: false,
                                    });
                                }
                            }
                        }

                        let f_key = TreeNodeKey::Category(sc.id, "functions");
                        let f_exp = has_query || self.expanded.contains(&f_key);
                        let matching_funcs: Vec<&ModelDefinition> = sc
                            .routines
                            .iter()
                            .filter(|r| self.search.matches(&r.name))
                            .collect();
                        if !has_query || !matching_funcs.is_empty() {
                            rows.push(TreeRow {
                                key: f_key,
                                depth: base_depth,
                                icon: "square-function",
                                label: t!("er.model.cat_functions").to_string(),
                                badge: None,
                                expandable: true,
                                expanded: f_exp,
                            });
                            if f_exp {
                                for r in matching_funcs {
                                    rows.push(TreeRow {
                                        key: TreeNodeKey::Object(ModelObjectRef::Routine(r.id)),
                                        depth: base_depth + 1,
                                        icon: "square-function",
                                        label: r.name.clone(),
                                        badge: None,
                                        expandable: false,
                                        expanded: false,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        rows
    }

    fn show_tree_context_menu(
        &self,
        key: &TreeNodeKey,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.model(cx) else {
            return;
        };
        let has_schemas = self.dialect(cx).is_some_and(|d| d.features().has_schemas);
        let mut menu = NativeMenu::new();
        match &model.kind {
            ModelKind::Physical(spec) => {
                if spec.method == ModelingMethod::Relational {
                    menu = menu.menu(t!("er.model.new_table").to_string(), Box::new(TreeNewTable));
                } else {
                    let mut sub = NativeMenu::new();
                    for role in TableRole::for_method(spec.method) {
                        sub = sub.menu(
                            role_label(*role),
                            Box::new(CreateTableWithRole {
                                role: role.key().to_string(),
                            }),
                        );
                    }
                    menu = menu.submenu(t!("er.model.new_table").to_string(), sub);
                }
                menu = menu
                    .menu(t!("er.model.new_view").to_string(), Box::new(TreeNewView))
                    .menu(
                        t!("er.model.new_function").to_string(),
                        Box::new(TreeNewFunction),
                    )
                    .separator()
                    .menu(
                        t!("er.model.new_database").to_string(),
                        Box::new(TreeNewDatabase),
                    );
                if has_schemas {
                    menu = menu.menu(
                        t!("er.model.new_schema").to_string(),
                        Box::new(TreeNewSchema),
                    );
                }
            }
            ModelKind::Conceptual => {
                menu = menu.menu(
                    t!("er.model.new_entity").to_string(),
                    Box::new(TreeNewEntity),
                );
            }
            ModelKind::Logical => {
                menu = menu
                    .menu(
                        t!("er.model.new_entity").to_string(),
                        Box::new(TreeNewEntity),
                    )
                    .menu(
                        t!("er.model.new_relationship").to_string(),
                        Box::new(TreeNewRelationship),
                    );
            }
        }
        if matches!(key, TreeNodeKey::Object(_)) {
            menu = menu
                .separator()
                .menu(
                    t!("er.model.design").to_string(),
                    Box::new(TreeDesignSelected),
                )
                .menu(
                    t!("er.model.delete_object").to_string(),
                    Box::new(TreeDeleteSelected),
                );
        }
        menu.show(position, window, cx);
    }

    fn show_search_options_menu(
        &self,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        NativeMenu::new()
            .menu(
                format!(
                    "{}{}",
                    if self.search.ignore_case { "✓ " } else { "" },
                    t!("er.workspace.search_ignore_case")
                ),
                Box::new(ToggleSearchIgnoreCase),
            )
            .separator()
            .menu(
                format!(
                    "{}{}",
                    if self.search.mode == SearchMatchMode::Contains {
                        "✓ "
                    } else {
                        ""
                    },
                    t!("er.workspace.search_contains")
                ),
                Box::new(SetSearchMatchMode {
                    mode: "contains".into(),
                }),
            )
            .menu(
                format!(
                    "{}{}",
                    if self.search.mode == SearchMatchMode::StartsWith {
                        "✓ "
                    } else {
                        ""
                    },
                    t!("er.workspace.search_starts_with")
                ),
                Box::new(SetSearchMatchMode {
                    mode: "starts".into(),
                }),
            )
            .menu(
                format!(
                    "{}{}",
                    if self.search.mode == SearchMatchMode::WholeWord {
                        "✓ "
                    } else {
                        ""
                    },
                    t!("er.workspace.search_whole_word")
                ),
                Box::new(SetSearchMatchMode {
                    mode: "whole".into(),
                }),
            )
            .menu(
                format!(
                    "{}{}",
                    if self.search.mode == SearchMatchMode::EndsWith {
                        "✓ "
                    } else {
                        ""
                    },
                    t!("er.workspace.search_ends_with")
                ),
                Box::new(SetSearchMatchMode {
                    mode: "ends".into(),
                }),
            )
            .show(position, window, cx);
    }

    fn render_general_properties(&self, cx: &App) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let Some(model) = store.doc.model(self.model_id) else {
            return v_flex().into_any_element();
        };

        let mut pairs: Vec<(String, String)> = Vec::new();
        match self.active_editor.object_ref() {
            Some(obj) => {
                let id = obj.id();
                let name = model.object_name(id).unwrap_or("").to_string();
                pairs.push((t!("er.workspace.prop_name").to_string(), name));
                pairs.push((
                    t!("er.workspace.prop_model").to_string(),
                    model.name.clone(),
                ));
                match obj {
                    ModelObjectRef::Table(tid) => {
                        if let Some((db, sc, tbl)) = model.find_table(tid) {
                            pairs.push((
                                t!("er.workspace.prop_kind").to_string(),
                                t!("er.diagram.add_table").to_string(),
                            ));
                            pairs.push(("Database".to_string(), db.name.clone()));
                            if !sc.name.is_empty() {
                                pairs.push(("Schema".to_string(), sc.name.clone()));
                            }
                            if tbl.role != TableRole::Normal {
                                pairs.push((
                                    t!("er.model.table_role").to_string(),
                                    role_label(tbl.role),
                                ));
                            }
                            pairs.push((
                                t!("er.model.fields").to_string(),
                                tbl.design.columns.len().to_string(),
                            ));
                        }
                    }
                    ModelObjectRef::View(_) => {
                        pairs.push((
                            t!("er.workspace.prop_kind").to_string(),
                            t!("er.diagram.add_view").to_string(),
                        ));
                    }
                    ModelObjectRef::Routine(_) => {
                        pairs.push((
                            t!("er.workspace.prop_kind").to_string(),
                            t!("er.diagram.add_function").to_string(),
                        ));
                    }
                    ModelObjectRef::Entity(eid) => {
                        pairs.push((
                            t!("er.workspace.prop_kind").to_string(),
                            t!("er.diagram.add_entity").to_string(),
                        ));
                        if let Some(ent) = model.find_entity(eid) {
                            pairs.push((
                                t!("er.model.entity_attributes").to_string(),
                                ent.attributes.len().to_string(),
                            ));
                        }
                    }
                    ModelObjectRef::Relationship(_) => {
                        pairs.push((
                            t!("er.workspace.prop_kind").to_string(),
                            t!("er.diagram.add_relationship").to_string(),
                        ));
                    }
                }
                let placements: Vec<String> = store
                    .doc
                    .diagrams
                    .iter()
                    .filter_map(|d| {
                        d.items
                            .iter()
                            .find(|i| i.referenced_object_id() == Some(id))
                            .map(|i| {
                                let r = i.rect();
                                format!(
                                    "{} ({:.0},{:.0} {:.0}×{:.0})",
                                    d.name, r.x, r.y, r.width, r.height
                                )
                            })
                    })
                    .collect();
                if !placements.is_empty() {
                    pairs.push(("Diagrams".to_string(), placements.join("\n")));
                }
            }
            None => {
                pairs.push((t!("er.workspace.prop_name").to_string(), model.name.clone()));
                if let ModelKind::Physical(spec) = &model.kind {
                    pairs.push((
                        t!("er.workspace.prop_target").to_string(),
                        format!("{} {}", spec.target_driver, spec.target_version),
                    ));
                    pairs.push((
                        t!("er.workspace.prop_method").to_string(),
                        match spec.method {
                            ModelingMethod::Relational => {
                                t!("er.new_model.method_relational").to_string()
                            }
                            ModelingMethod::Dimensional => {
                                t!("er.new_model.method_dimensional").to_string()
                            }
                            ModelingMethod::DataVault => {
                                t!("er.new_model.method_data_vault").to_string()
                            }
                        },
                    ));
                }
            }
        }

        v_flex()
            .p_3()
            .gap_2()
            .children(pairs.into_iter().map(|(k, v)| {
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(k),
                    )
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .text_color(p.label)
                            .child(v),
                    )
            }))
            .into_any_element()
    }
}

impl Render for ModelEditorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let rows = self.build_tree_rows(cx);
        let model_kind = self.model(cx).map(|m| m.kind.clone());
        let has_obj_sel = matches!(self.selected_tree, Some(TreeNodeKey::Object(_)));

        let left_pane = v_flex()
            .w(tokens::model::MODEL_PANE_WIDTH.rems())
            .min_w(tokens::model::MODEL_PANE_WIDTH.rems())
            .h_full()
            .border_r_1()
            .border_color(p.separator)
            .bg(p.window_bg)
            .child(
                h_flex()
                    .h(tokens::model::SEARCH_BAR_HEIGHT.rems())
                    .px_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(p.separator)
                    .when_some(model_kind.as_ref(), |bar, kind| match kind {
                        ModelKind::Physical(spec) => {
                            let spec_method = spec.method;
                            bar.child(
                                Button::new("model-tree-new-table")
                                    .ghost()
                                    .xsmall()
                                    .icon(lucide("table"))
                                    .tooltip(t!("er.model.new_table").to_string())
                                    .on_click(cx.listener(
                                        move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                            if spec_method == ModelingMethod::Relational {
                                                this.create_table(TableRole::Normal, window, cx);
                                            } else {
                                                let mut menu = NativeMenu::new();
                                                for role in TableRole::for_method(spec_method) {
                                                    menu = menu.menu(
                                                        role_label(*role),
                                                        Box::new(CreateTableWithRole {
                                                            role: role.key().to_string(),
                                                        }),
                                                    );
                                                }
                                                menu.show(ev.position(), window, cx);
                                            }
                                        },
                                    )),
                            )
                            .child(
                                Button::new("model-tree-new-view")
                                    .ghost()
                                    .xsmall()
                                    .icon(lucide("eye"))
                                    .tooltip(t!("er.model.new_view").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_routine(ModelRoutineKind::View, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("model-tree-new-func")
                                    .ghost()
                                    .xsmall()
                                    .icon(lucide("square-function"))
                                    .tooltip(t!("er.model.new_function").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_routine(ModelRoutineKind::Function, window, cx);
                                    })),
                            )
                        }
                        ModelKind::Conceptual | ModelKind::Logical => {
                            let is_logical = kind.is_logical();
                            bar.child(
                                Button::new("model-tree-new-entity")
                                    .ghost()
                                    .xsmall()
                                    .icon(lucide("table"))
                                    .tooltip(t!("er.model.new_entity").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_entity(window, cx);
                                    })),
                            )
                            .when(is_logical, |bar| {
                                bar.child(
                                    Button::new("model-tree-new-rel")
                                        .ghost()
                                        .xsmall()
                                        .icon(lucide("git-branch"))
                                        .tooltip(t!("er.model.new_relationship").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_relationship(window, cx);
                                        })),
                                )
                            })
                        }
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("model-tree-delete")
                            .ghost()
                            .xsmall()
                            .disabled(!has_obj_sel)
                            .icon(lucide("trash"))
                            .tooltip(t!("er.model.delete_object").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.delete_selected_object(window, cx);
                            })),
                    ),
            )
            .child(v_flex().flex_1().min_h_0().overflow_y_scrollbar().children(
                rows.into_iter().enumerate().map(|(ix, row)| {
                    let is_sel = self.selected_tree.as_ref() == Some(&row.key);
                    let key_click = row.key.clone();
                    let key_ctx = row.key.clone();
                    // raw-px: tree row indentation scales by depth × 12pt
                    let indent = gpui_kit::px(4.0 + row.depth as f32 * 12.0);
                    h_flex()
                        .id(SharedString::from(format!("model-tree-row-{ix}")))
                        .h(tokens::navigator::ROW_HEIGHT.rems())
                        .pl(indent)
                        .pr_2()
                        .gap_1()
                        .items_center()
                        .bg(if is_sel { p.row_selected } else { p.window_bg })
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                this.selected_tree = Some(key_click.clone());
                                match &key_click {
                                    TreeNodeKey::Database(id) => {
                                        this.selected_db = Some(*id);
                                        if ev.click_count >= 2 || !this.expanded.remove(&key_click)
                                        {
                                            this.expanded.insert(key_click.clone());
                                        }
                                    }
                                    TreeNodeKey::Schema(id) => {
                                        this.selected_schema = Some(*id);
                                        if !this.expanded.remove(&key_click) {
                                            this.expanded.insert(key_click.clone());
                                        }
                                    }
                                    TreeNodeKey::Model(_) | TreeNodeKey::Category(_, _) => {
                                        if !this.expanded.remove(&key_click) {
                                            this.expanded.insert(key_click.clone());
                                        }
                                    }
                                    TreeNodeKey::Object(obj) => {
                                        if ev.click_count >= 2 {
                                            let obj = *obj;
                                            this.open_object(obj, window, cx);
                                            let mid = this.model_id;
                                            this.store.update(cx, |st, cx| {
                                                st.locate_in_diagram(mid, obj.id(), cx);
                                            });
                                        } else {
                                            this.open_object(*obj, window, cx);
                                        }
                                    }
                                }
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                this.selected_tree = Some(key_ctx.clone());
                                cx.stop_propagation();
                                this.show_tree_context_menu(&key_ctx, ev.position, window, cx);
                            }),
                        )
                        .when(row.expandable, |r| {
                            r.child(
                                lucide(if row.expanded {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                })
                                .size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary),
                            )
                        })
                        .child(
                            lucide(row.icon)
                                .size(tokens::navigator::ROW_ICON.rems())
                                .text_color(p.icon_blue),
                        )
                        .child(
                            truncated(
                                SharedString::from(format!("model-tree-lbl-{ix}")),
                                row.label,
                            )
                            .flex_1()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label),
                        )
                        .when_some(row.badge, |r, badge| {
                            r.child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.accent)
                                    .child(badge),
                            )
                        })
                }),
            ))
            .child(
                h_flex()
                    .h(tokens::model::SEARCH_BAR_HEIGHT.rems())
                    .px_1()
                    .gap_1()
                    .items_center()
                    .border_t_1()
                    .border_color(p.separator)
                    .child(Input::new(&self.search_input).small().flex_1().min_w_0())
                    .child(
                        Button::new("model-tree-search-opts")
                            .ghost()
                            .xsmall()
                            .icon(lucide("sliders-horizontal"))
                            .on_click(cx.listener(
                                |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                    this.show_search_options_menu(ev.position(), window, cx);
                                },
                            )),
                    ),
            );

        let center_pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(match &self.active_editor {
                ActiveObjectEditor::None => v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .text_size(tokens::font::SIZE_BODY.rems())
                    .text_color(p.label_secondary)
                    .child(t!("er.model.empty_editor").to_string())
                    .into_any_element(),
                ActiveObjectEditor::Table(_, ed) => ed.clone().into_any_element(),
                ActiveObjectEditor::Entity(_, ed) => ed.clone().into_any_element(),
                ActiveObjectEditor::Relationship(_, ed) => ed.clone().into_any_element(),
                ActiveObjectEditor::View(_, ed) | ActiveObjectEditor::Routine(_, ed) => {
                    ed.clone().into_any_element()
                }
            });

        let right_pane = self.show_properties.then(|| {
            v_flex()
                .w(tokens::model::PROPERTY_PANE_WIDTH.rems())
                .min_w(tokens::model::PROPERTY_PANE_WIDTH.rems())
                .h_full()
                .border_l_1()
                .border_color(p.separator)
                .bg(p.window_bg)
                .child(
                    TabBar::new("model-prop-tabs")
                        .small()
                        .selected_index(if self.right_tab == RightTab::General {
                            0
                        } else {
                            1
                        })
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            this.right_tab = if *ix == 0 {
                                RightTab::General
                            } else {
                                RightTab::Ddl
                            };
                            cx.notify();
                        }))
                        .child(Tab::new().label(t!("er.model.tab_general").to_string()))
                        .child(Tab::new().label(t!("er.model.tab_ddl").to_string())),
                )
                .child(div().flex_1().min_h_0().overflow_y_scrollbar().child(
                    if self.right_tab == RightTab::General {
                        self.render_general_properties(cx).into_any_element()
                    } else {
                        div()
                            .size_full()
                            .p_2()
                            .child(Editor::new(&self.ddl_editor).h_full().w_full())
                            .into_any_element()
                    },
                ))
        });

        h_flex()
            .id("model-editor-root")
            .size_full()
            .items_stretch()
            .bg(p.control_bg)
            .on_action(cx.listener(|this, _: &TreeNewDatabase, window, cx| {
                this.create_database(window, cx);
            }))
            .on_action(cx.listener(|this, _: &TreeNewSchema, window, cx| {
                this.create_schema(window, cx);
            }))
            .on_action(cx.listener(|this, _: &TreeNewTable, window, cx| {
                this.create_table(TableRole::Normal, window, cx);
            }))
            .on_action(cx.listener(|this, a: &CreateTableWithRole, window, cx| {
                let role = TableRole::for_method(ModelingMethod::Dimensional)
                    .iter()
                    .chain(TableRole::for_method(ModelingMethod::DataVault))
                    .find(|r| r.key() == a.role)
                    .copied()
                    .unwrap_or(TableRole::Normal);
                this.create_table(role, window, cx);
            }))
            .on_action(cx.listener(|this, _: &TreeNewView, window, cx| {
                this.create_routine(ModelRoutineKind::View, window, cx);
            }))
            .on_action(cx.listener(|this, _: &TreeNewFunction, window, cx| {
                this.create_routine(ModelRoutineKind::Function, window, cx);
            }))
            .on_action(cx.listener(|this, _: &TreeNewEntity, window, cx| {
                this.create_entity(window, cx);
            }))
            .on_action(cx.listener(|this, _: &TreeNewRelationship, window, cx| {
                this.create_relationship(window, cx);
            }))
            .on_action(cx.listener(|this, _: &TreeDesignSelected, window, cx| {
                if let Some(TreeNodeKey::Object(obj)) = this.selected_tree {
                    this.open_object(obj, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &TreeDeleteSelected, window, cx| {
                this.delete_selected_object(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSearchIgnoreCase, _, cx| {
                this.search.ignore_case = !this.search.ignore_case;
                cx.notify();
            }))
            .on_action(cx.listener(|this, a: &SetSearchMatchMode, _, cx| {
                this.search.mode = match a.mode.as_str() {
                    "starts" => SearchMatchMode::StartsWith,
                    "whole" => SearchMatchMode::WholeWord,
                    "ends" => SearchMatchMode::EndsWith,
                    _ => SearchMatchMode::Contains,
                };
                cx.notify();
            }))
            .child(left_pane)
            .child(center_pane)
            .children(right_pane)
    }
}
