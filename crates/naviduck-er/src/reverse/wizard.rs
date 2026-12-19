//! Three-step Reverse Database to Model wizard (`ModelImportWindowController`, 800×600pt,
//! `F-MDL-005`, 70-models-er.md §7).

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gpui_kit::base::{Selectable as _, TestSupportExt as _};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div, img,
};
use naviduck_app_state::actions::{ManageConnections, OpenConnectionId};
use naviduck_app_state::settings::Settings;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::driver::Family;
use naviduck_model::connection::Connection;
use naviduck_model::object::Scope;
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::{ConnState, Sessions, SessionsEvent};
use naviduck_ui::assets::{embedded_image, lucide};
use naviduck_ui::skin::{FormRow, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::dialogs::{DriverChoice, relational_drivers};
use crate::document::WorkspaceDoc;
use crate::document::model::{Model, ModelingMethod, PhysicalSpec};
use crate::workspace::{
    ModelWorkspacePanel, WorkspaceItemRef, active_workspace_panel, open_workspace_panels,
};
use crate::workspace_store::WorkspaceStore;

use super::{
    ImportEntryStatus, ImportLogEntry, ReverseDiagramTarget, ReverseObjectKind,
    ReverseSourceObject, ReverseTargetModel, apply_reverse_import, load_reverse_scope,
    mark_conflicts,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum WizardStep {
    SourceTarget = 0,
    SelectObjects = 1,
    Import = 2,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetMode {
    NewModel,
    ExistingModel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NewModelLevel {
    Physical,
    Logical,
    Conceptual,
}

#[derive(Clone)]
struct ExistingModelChoice {
    panel: Entity<ModelWorkspacePanel>,
    workspace_name: String,
    model_id: Uuid,
    model_name: String,
    is_physical: bool,
    databases: Vec<(String, Vec<String>)>,
}

#[derive(Clone)]
struct DiagramChoice {
    id: Option<Uuid>,
    label: SharedString,
}

#[derive(Clone, PartialEq, Eq)]
enum ImportPhase {
    Ready,
    Running,
    Done,
}

pub type WorkspaceOpenedCb = Rc<dyn Fn(Entity<ModelWorkspacePanel>, &mut Window, &mut App)>;

fn clamped_wizard_width(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let max_w = window.viewport_size().width - tokens::transfer::WIZARD_MARGIN.to_pixels(rem);
    tokens::model::IMPORT_WIDTH
        .to_pixels(rem)
        .min(max_w.max(tokens::form::FIELD_WIDTH.to_pixels(rem)))
}

fn clamped_wizard_body_height(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let chrome = tokens::model::WIZARD_HEADER_HEIGHT.to_pixels(rem)
        + tokens::model::WIZARD_FOOTER_HEIGHT.to_pixels(rem)
        + tokens::transfer::WIZARD_MARGIN.to_pixels(rem) * 2.;
    let max_h = (window.viewport_size().height - chrome)
        .max(tokens::transfer::PREVIEW_HEIGHT.to_pixels(rem));
    tokens::model::IMPORT_BODY_HEIGHT.to_pixels(rem).min(max_h)
}

fn kind_group_label(kind: ReverseObjectKind) -> String {
    match kind {
        ReverseObjectKind::Table => t!("er.model.cat_tables").to_string(),
        ReverseObjectKind::View => t!("er.model.cat_views").to_string(),
        ReverseObjectKind::Function => t!("er.reverse.functions").to_string(),
        ReverseObjectKind::Procedure => t!("er.reverse.procedures").to_string(),
    }
}

fn kind_icon(kind: ReverseObjectKind) -> &'static str {
    match kind {
        ReverseObjectKind::Table => "table",
        ReverseObjectKind::View => "eye",
        ReverseObjectKind::Function | ReverseObjectKind::Procedure => "square-function",
    }
}

fn relational_connections(cx: &App) -> Vec<Connection> {
    ConnectionStore::global(cx)
        .read(cx)
        .connections()
        .iter()
        .filter(|c| {
            DriverRegistry::get(cx, &c.driver)
                .is_some_and(|d| d.info().family == Family::Relational)
        })
        .cloned()
        .collect()
}

fn collect_existing_models(cx: &App) -> Vec<ExistingModelChoice> {
    let mut out = Vec::new();
    for panel in open_workspace_panels(cx) {
        let store = panel.read(cx).store().read(cx);
        let ws_name = store.doc.name.clone();
        for model in &store.doc.models {
            let databases = model
                .databases
                .iter()
                .map(|db| {
                    let schemas = db.schemas.iter().map(|s| s.name.clone()).collect();
                    (db.name.clone(), schemas)
                })
                .collect();
            out.push(ExistingModelChoice {
                panel: panel.clone(),
                workspace_name: ws_name.clone(),
                model_id: model.id,
                model_name: model.name.clone(),
                is_physical: model.kind.is_physical(),
                databases,
            });
        }
    }
    out
}

/// Opens the 3-step Reverse Database to Model wizard (`800×600pt`).
pub fn open_reverse_database_dialog(
    preselected_scope: Option<Scope>,
    on_workspace_created: impl Fn(Entity<ModelWorkspacePanel>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let cb: WorkspaceOpenedCb = Rc::new(on_workspace_created);
    let view = cx.new(|cx| ReverseDatabaseDialog::new(preselected_scope, cb, window, cx));
    let watch = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let busy = watch.read(cx).import_phase == ImportPhase::Running;
        dialog
            .w(clamped_wizard_width(window))
            .title(t!("er.reverse.title").to_string())
            .close_button(!busy)
            .keyboard(!busy)
            .child(view.clone())
    });
}

pub struct ReverseDatabaseDialog {
    step: WizardStep,
    on_workspace_created: WorkspaceOpenedCb,

    // Source
    connections: Vec<Connection>,
    selected_conn_idx: Option<usize>,
    conn_select: Entity<SelectState<Vec<SharedString>>>,
    databases: Vec<String>,
    selected_db: Option<String>,
    db_select: Entity<SelectState<Vec<SharedString>>>,
    schemas: Vec<String>,
    selected_schema: Option<String>,
    schema_select: Entity<SelectState<Vec<SharedString>>>,
    schemas_loading: bool,
    source_error: Option<String>,
    has_schemas: bool,

    // Target
    target_mode: TargetMode,
    active_workspace: Option<Entity<ModelWorkspacePanel>>,
    existing_models: Vec<ExistingModelChoice>,
    selected_existing_idx: usize,
    existing_model_select: Entity<SelectState<Vec<SharedString>>>,
    existing_db_input: Entity<InputState>,
    existing_schema_input: Entity<InputState>,

    new_level: NewModelLevel,
    new_method: ModelingMethod,
    new_name_input: Entity<InputState>,
    new_name_edited: bool,
    new_db_input: Entity<InputState>,
    new_schema_input: Entity<InputState>,
    drivers: Vec<DriverChoice>,
    selected_driver_idx: usize,
    method_select: Entity<SelectState<Vec<SharedString>>>,
    driver_select: Entity<SelectState<Vec<SharedString>>>,
    version_select: Entity<SelectState<Vec<SharedString>>>,

    // Step 2: Objects
    objects: Vec<ReverseSourceObject>,
    objects_loading: bool,
    objects_error: Option<String>,
    loaded_scope: Option<Scope>,
    collapsed_groups: HashSet<usize>,
    expanded_tables: HashSet<usize>,
    search_input: Entity<InputState>,
    search_query: String,
    import_to_diagram: bool,
    diagram_choices: Vec<DiagramChoice>,
    selected_diagram_idx: usize,
    diagram_select: Entity<SelectState<Vec<SharedString>>>,

    // Step 3: Import
    import_phase: ImportPhase,
    logs: Vec<ImportLogEntry>,
    target_summary: Option<(Entity<ModelWorkspacePanel>, Uuid, Option<Uuid>)>,
    confirm_close: bool,

    load_task: Option<Task<()>>,
    schema_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl ReverseDatabaseDialog {
    fn new(
        preselected_scope: Option<Scope>,
        on_workspace_created: WorkspaceOpenedCb,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let connections = relational_connections(cx);
        let active_workspace = active_workspace_panel(cx);
        let existing_models = collect_existing_models(cx);
        let drivers = relational_drivers(cx);

        let selected_conn_idx = preselected_scope
            .as_ref()
            .and_then(|s| connections.iter().position(|c| c.id == s.connection))
            .or_else(|| {
                connections
                    .iter()
                    .position(|c| Sessions::global(cx).read(cx).state(&c.id).is_open())
            })
            .or_else(|| (!connections.is_empty()).then_some(0));

        let conn_labels: Vec<SharedString> = connections
            .iter()
            .map(|c| SharedString::from(c.name.clone()))
            .collect();
        let conn_sel_path = selected_conn_idx.map(|i| IndexPath::default().row(i));
        let conn_select = cx.new(|cx| SelectState::new(conn_labels, conn_sel_path, window, cx));

        let db_select = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let schema_select = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));

        let existing_labels: Vec<SharedString> = existing_models
            .iter()
            .map(|m| SharedString::from(format!("{} / {}", m.workspace_name, m.model_name)))
            .collect();
        let existing_sel = (!existing_labels.is_empty()).then_some(IndexPath::default().row(0));
        let existing_model_select =
            cx.new(|cx| SelectState::new(existing_labels, existing_sel, window, cx));

        let existing_db_input = cx.new(|cx| InputState::new(window, cx).default_value("Database"));
        let existing_schema_input = cx.new(|cx| InputState::new(window, cx));

        let new_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(t!("er.new_model.default_model_name").to_string())
        });
        let new_db_input = cx.new(|cx| InputState::new(window, cx).default_value("Database"));
        let new_schema_input = cx.new(|cx| InputState::new(window, cx));

        let method_labels: Vec<SharedString> = vec![
            t!("er.new_model.method_relational").to_string().into(),
            t!("er.new_model.method_dimensional").to_string().into(),
            t!("er.new_model.method_data_vault").to_string().into(),
        ];
        let method_select = cx.new(|cx| {
            SelectState::new(method_labels, Some(IndexPath::default().row(0)), window, cx)
        });
        let driver_labels: Vec<SharedString> = drivers.iter().map(|d| d.name.clone()).collect();
        let driver_sel = (!driver_labels.is_empty()).then_some(IndexPath::default().row(0));
        let driver_select = cx.new(|cx| SelectState::new(driver_labels, driver_sel, window, cx));
        let init_vers: Vec<SharedString> = drivers
            .first()
            .map(|d| d.versions.iter().cloned().map(SharedString::from).collect())
            .unwrap_or_default();
        let init_ver_sel = (!init_vers.is_empty()).then_some(IndexPath::default().row(0));
        let version_select = cx.new(|cx| SelectState::new(init_vers, init_ver_sel, window, cx));

        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("er.workspace.search_placeholder").to_string())
        });
        let diagram_select = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));

        let mut subs = Vec::new();
        subs.push(
            cx.subscribe_in(&conn_select, window, |this, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.connections.len()
                {
                    this.select_connection(ix.row, None, None, window, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&db_select, window, |this, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some(db) = this.databases.get(ix.row).cloned()
                {
                    this.select_database(db, None, window, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&schema_select, window, |this, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some(schema) = this.schemas.get(ix.row).cloned()
                {
                    this.selected_schema = Some(schema.clone());
                    this.new_schema_input
                        .update(cx, |s, cx| s.set_value(schema, window, cx));
                    cx.notify();
                }
            }),
        );
        subs.push(cx.subscribe_in(
            &existing_model_select,
            window,
            |this, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.existing_models.len()
                {
                    this.selected_existing_idx = ix.row;
                    this.sync_existing_model_defaults(window, cx);
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(&method_select, |this, state, ev, cx| {
            if let SelectEvent::Confirm(_) = ev
                && let Some(ix) = state.read(cx).selected_index(cx)
            {
                this.new_method = match ix.row {
                    1 => ModelingMethod::Dimensional,
                    2 => ModelingMethod::DataVault,
                    _ => ModelingMethod::Relational,
                };
                cx.notify();
            }
        }));
        subs.push(
            cx.subscribe_in(&driver_select, window, |this, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.drivers.len()
                {
                    this.selected_driver_idx = ix.row;
                    this.sync_driver_versions(window, cx);
                    cx.notify();
                }
            }),
        );
        subs.push(cx.subscribe(&new_name_input, |this, _, ev, cx| {
            if let InputEvent::Change = ev {
                this.new_name_edited = true;
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&search_input, |this, state, ev, cx| {
            if let InputEvent::Change = ev {
                this.search_query = state.read(cx).value().to_string();
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&diagram_select, |this, state, ev, cx| {
            if let SelectEvent::Confirm(_) = ev
                && let Some(ix) = state.read(cx).selected_index(cx)
                && ix.row < this.diagram_choices.len()
            {
                this.selected_diagram_idx = ix.row;
                cx.notify();
            }
        }));
        subs.push(cx.subscribe_in(
            &Sessions::global(cx),
            window,
            |this, _, ev: &SessionsEvent, window, cx| {
                let Some(sel_conn) = this.selected_connection() else {
                    return;
                };
                let conn_id = sel_conn.id.clone();
                match ev {
                    SessionsEvent::Opened(id) if *id == conn_id => {
                        this.source_error = None;
                        this.sync_open_connection(None, None, window, cx);
                    }
                    SessionsEvent::Failed(id, msg) if *id == conn_id => {
                        this.source_error = Some(msg.clone());
                        this.databases.clear();
                        this.schemas.clear();
                        cx.notify();
                    }
                    SessionsEvent::Closed(id) if *id == conn_id => {
                        this.databases.clear();
                        this.schemas.clear();
                        cx.notify();
                    }
                    _ => {}
                }
            },
        ));

        let mut dialog = Self {
            step: WizardStep::SourceTarget,
            on_workspace_created,
            connections,
            selected_conn_idx,
            conn_select,
            databases: Vec::new(),
            selected_db: None,
            db_select,
            schemas: Vec::new(),
            selected_schema: None,
            schema_select,
            schemas_loading: false,
            source_error: None,
            has_schemas: false,
            target_mode: TargetMode::NewModel,
            active_workspace,
            existing_models,
            selected_existing_idx: 0,
            existing_model_select,
            existing_db_input,
            existing_schema_input,
            new_level: NewModelLevel::Physical,
            new_method: ModelingMethod::Relational,
            new_name_input,
            new_name_edited: false,
            new_db_input,
            new_schema_input,
            drivers,
            selected_driver_idx: 0,
            method_select,
            driver_select,
            version_select,
            objects: Vec::new(),
            objects_loading: false,
            objects_error: None,
            loaded_scope: None,
            collapsed_groups: HashSet::new(),
            expanded_tables: HashSet::new(),
            search_input,
            search_query: String::new(),
            import_to_diagram: true,
            diagram_choices: Vec::new(),
            selected_diagram_idx: 0,
            diagram_select,
            import_phase: ImportPhase::Ready,
            logs: Vec::new(),
            target_summary: None,
            confirm_close: false,
            load_task: None,
            schema_task: None,
            _subs: subs,
        };

        if let Some(ix) = selected_conn_idx {
            let init_db = preselected_scope
                .as_ref()
                .map(|s| s.database.clone())
                .filter(|d| !d.is_empty());
            let init_schema = preselected_scope.as_ref().and_then(|s| s.schema.clone());
            dialog.select_connection(ix, init_db, init_schema, window, cx);
        }
        dialog.sync_existing_model_defaults(window, cx);
        dialog.refresh_diagram_choices(window, cx);
        dialog
    }

    fn selected_connection(&self) -> Option<&Connection> {
        self.selected_conn_idx
            .and_then(|ix| self.connections.get(ix))
    }

    fn source_scope(&self) -> Option<Scope> {
        let conn = self.selected_connection()?;
        let db = self.selected_db.clone().filter(|d| !d.is_empty())?;
        if self.has_schemas && self.selected_schema.is_none() {
            return None;
        }
        Some(Scope::new(
            conn.id.clone(),
            db,
            self.selected_schema.clone(),
        ))
    }

    fn select_connection(
        &mut self,
        idx: usize,
        preferred_db: Option<String>,
        preferred_schema: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(conn) = self.connections.get(idx).cloned() else {
            return;
        };
        self.selected_conn_idx = Some(idx);
        self.source_error = None;
        self.databases.clear();
        self.selected_db = None;
        self.schemas.clear();
        self.selected_schema = None;
        self.loaded_scope = None;
        self.objects.clear();

        if let Some(d_ix) = self.drivers.iter().position(|d| d.id == conn.driver) {
            self.selected_driver_idx = d_ix;
            self.driver_select.update(cx, |s, cx| {
                s.set_selected_index(Some(IndexPath::default().row(d_ix)), window, cx);
            });
            self.sync_driver_versions(window, cx);
        }

        let state = Sessions::global(cx).read(cx).state(&conn.id).clone();
        match state {
            ConnState::Open { .. } => {
                self.sync_open_connection(preferred_db, preferred_schema, window, cx);
            }
            ConnState::Opening => {
                cx.notify();
            }
            ConnState::Closed | ConnState::Failed(_) => {
                window.dispatch_action(Box::new(OpenConnectionId { id: conn.id.into() }), cx);
                cx.notify();
            }
        }
    }

    fn sync_open_connection(
        &mut self,
        preferred_db: Option<String>,
        preferred_schema: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let sessions = Sessions::global(cx).read(cx);
        let dialect = sessions.dialect(&conn.id);
        self.has_schemas = dialect.as_ref().is_some_and(|d| d.features().has_schemas);
        let show_system = Settings::global(cx).show_system_objects;
        let dbs = match sessions.state(&conn.id) {
            ConnState::Open { databases, .. } => databases
                .iter()
                .filter(|db| {
                    show_system || !dialect.as_ref().is_some_and(|d| d.is_system_database(db))
                })
                .cloned()
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        self.databases = dbs;
        let db_labels: Vec<SharedString> = self
            .databases
            .iter()
            .map(|d| SharedString::from(d.clone()))
            .collect();
        let chosen_db = preferred_db
            .and_then(|p| self.databases.iter().position(|d| d == &p))
            .or_else(|| {
                conn.general
                    .database
                    .as_deref()
                    .and_then(|p| self.databases.iter().position(|d| d == p))
            })
            .or_else(|| (!self.databases.is_empty()).then_some(0));
        self.db_select.update(cx, |s, cx| {
            s.set_items(db_labels, window, cx);
            s.set_selected_index(chosen_db.map(|i| IndexPath::default().row(i)), window, cx);
        });
        if let Some(ix) = chosen_db {
            let db = self.databases[ix].clone();
            self.select_database(db, preferred_schema, window, cx);
        } else {
            cx.notify();
        }
    }

    fn select_database(
        &mut self,
        db: String,
        preferred_schema: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_db = Some(db.clone());
        self.schemas.clear();
        self.selected_schema = None;
        self.loaded_scope = None;
        self.objects.clear();
        if !self.new_name_edited {
            let candidate = self.dedup_new_model_name(&db, cx);
            self.new_name_input
                .update(cx, |s, cx| s.set_value(candidate, window, cx));
        }
        self.new_db_input
            .update(cx, |s, cx| s.set_value(db.clone(), window, cx));

        let Some(conn) = self.selected_connection().cloned() else {
            cx.notify();
            return;
        };
        let dialect = Sessions::global(cx).read(cx).dialect(&conn.id);
        let default_schema = dialect
            .as_ref()
            .and_then(|d| d.default_schema().map(str::to_string));
        if !self.has_schemas {
            self.new_schema_input
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            cx.notify();
            return;
        }
        self.schemas_loading = true;
        let show_system = Settings::global(cx).show_system_objects;
        let Some(job) = Sessions::global(cx)
            .read(cx)
            .run_rel(&conn.id, Some(&db), |r| r.list_schemas())
        else {
            self.schemas_loading = false;
            cx.notify();
            return;
        };
        let conn_id = conn.id.clone();
        self.schema_task = Some(cx.spawn_in(window, async move |this, cx| {
            let res = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.schemas_loading = false;
                if this.selected_connection().map(|c| c.id.as_str()) != Some(conn_id.as_str())
                    || this.selected_db.as_deref() != Some(db.as_str())
                {
                    return;
                }
                match res {
                    Ok(Ok(mut list)) => {
                        if !show_system
                            && let Some(d) = Sessions::global(cx).read(cx).dialect(&conn_id)
                        {
                            list.retain(|s| !d.is_system_schema(s));
                        }
                        this.schemas = list;
                        let labels: Vec<SharedString> = this
                            .schemas
                            .iter()
                            .map(|s| SharedString::from(s.clone()))
                            .collect();
                        let chosen = preferred_schema
                            .as_deref()
                            .and_then(|p| this.schemas.iter().position(|s| s == p))
                            .or_else(|| {
                                default_schema
                                    .as_deref()
                                    .and_then(|p| this.schemas.iter().position(|s| s == p))
                            })
                            .or_else(|| (!this.schemas.is_empty()).then_some(0));
                        this.schema_select.update(cx, |s, cx| {
                            s.set_items(labels, window, cx);
                            s.set_selected_index(
                                chosen.map(|i| IndexPath::default().row(i)),
                                window,
                                cx,
                            );
                        });
                        this.selected_schema = chosen.and_then(|i| this.schemas.get(i).cloned());
                        if let Some(sc) = &this.selected_schema {
                            this.new_schema_input
                                .update(cx, |s, cx| s.set_value(sc.clone(), window, cx));
                        }
                    }
                    Ok(Err(err)) => {
                        this.source_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.source_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn sync_driver_versions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let versions: Vec<SharedString> = self
            .drivers
            .get(self.selected_driver_idx)
            .map(|d| d.versions.iter().cloned().map(SharedString::from).collect())
            .unwrap_or_default();
        let sel = (!versions.is_empty()).then_some(IndexPath::default().row(0));
        self.version_select.update(cx, |vs, cx| {
            vs.set_items(versions, window, cx);
            vs.set_selected_index(sel, window, cx);
        });
    }

    fn sync_existing_model_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = self
            .existing_models
            .get(self.selected_existing_idx)
            .cloned()
        else {
            return;
        };
        if let Some((db, schemas)) = choice.databases.first() {
            self.existing_db_input
                .update(cx, |s, cx| s.set_value(db.clone(), window, cx));
            let schema = schemas.first().cloned().unwrap_or_default();
            self.existing_schema_input
                .update(cx, |s, cx| s.set_value(schema, window, cx));
        }
        self.refresh_diagram_choices(window, cx);
    }

    fn target_workspace_panel(&self) -> Option<Entity<ModelWorkspacePanel>> {
        match self.target_mode {
            TargetMode::NewModel => self.active_workspace.clone(),
            TargetMode::ExistingModel => self
                .existing_models
                .get(self.selected_existing_idx)
                .map(|m| m.panel.clone()),
        }
    }

    fn refresh_diagram_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut choices = vec![DiagramChoice {
            id: None,
            label: t!("er.reverse.new_diagram_choice").to_string().into(),
        }];
        if let Some(panel) = self.target_workspace_panel() {
            let doc = &panel.read(cx).store().read(cx).doc;
            for d in &doc.diagrams {
                choices.push(DiagramChoice {
                    id: Some(d.id),
                    label: SharedString::from(d.name.clone()),
                });
            }
        }
        let labels: Vec<SharedString> = choices.iter().map(|c| c.label.clone()).collect();
        self.diagram_choices = choices;
        self.selected_diagram_idx = 0;
        self.diagram_select.update(cx, |s, cx| {
            s.set_items(labels, window, cx);
            s.set_selected_index(Some(IndexPath::default().row(0)), window, cx);
        });
    }

    fn dedup_new_model_name(&self, base: &str, cx: &App) -> String {
        let base = if base.trim().is_empty() {
            t!("er.new_model.default_model_name").to_string()
        } else {
            base.trim().to_string()
        };
        let Some(panel) = &self.active_workspace else {
            return base;
        };
        let doc = &panel.read(cx).store().read(cx).doc;
        if doc.model_name_available(&base, None) {
            return base;
        }
        for i in 2..=999 {
            let candidate = format!("{base}_{i}");
            if doc.model_name_available(&candidate, None) {
                return candidate;
            }
        }
        base
    }

    fn target_db_and_schema(&self, cx: &App) -> (String, String) {
        match self.target_mode {
            TargetMode::NewModel => {
                let db = self.new_db_input.read(cx).value().trim().to_string();
                let db = if db.is_empty() {
                    "Database".to_string()
                } else {
                    db
                };
                let schema = self.new_schema_input.read(cx).value().trim().to_string();
                (db, schema)
            }
            TargetMode::ExistingModel => {
                let db = self.existing_db_input.read(cx).value().trim().to_string();
                let db = if db.is_empty() {
                    "Database".to_string()
                } else {
                    db
                };
                let schema = self
                    .existing_schema_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_string();
                (db, schema)
            }
        }
    }

    fn step1_error(&self, cx: &App) -> Option<String> {
        let Some(conn) = self.selected_connection() else {
            return Some(t!("er.reverse.err_no_connection").to_string());
        };
        match Sessions::global(cx).read(cx).state(&conn.id) {
            ConnState::Open { .. } => {}
            ConnState::Opening => return Some(t!("er.reverse.connecting").to_string()),
            ConnState::Failed(msg) => return Some(msg.clone()),
            ConnState::Closed => return Some(t!("er.reverse.err_not_open").to_string()),
        }
        if self.selected_db.as_deref().is_none_or(str::is_empty) {
            return Some(t!("er.reverse.err_no_database").to_string());
        }
        if self.schemas_loading {
            return Some(t!("er.reverse.loading_schemas").to_string());
        }
        if self.has_schemas && self.selected_schema.is_none() {
            return Some(t!("er.reverse.err_no_schema").to_string());
        }
        match self.target_mode {
            TargetMode::NewModel => {
                let name = self.new_name_input.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return Some(t!("er.workspace.name_required").to_string());
                }
                if let Some(panel) = &self.active_workspace
                    && !panel
                        .read(cx)
                        .store()
                        .read(cx)
                        .doc
                        .model_name_available(&name, None)
                {
                    return Some(t!("er.workspace.name_duplicate").to_string());
                }
                if self.new_level == NewModelLevel::Physical && self.drivers.is_empty() {
                    return Some(t!("er.new_model.database_required").to_string());
                }
            }
            TargetMode::ExistingModel => {
                if self
                    .existing_models
                    .get(self.selected_existing_idx)
                    .is_none()
                {
                    return Some(t!("er.reverse.err_no_target_model").to_string());
                }
            }
        }
        None
    }

    fn begin_step2(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.source_scope() else {
            return;
        };
        self.step = WizardStep::SelectObjects;
        self.refresh_diagram_choices(window, cx);
        if self.loaded_scope.as_ref() == Some(&scope) && !self.objects.is_empty() {
            self.recompute_conflicts(cx);
            cx.notify();
            return;
        }
        self.load_source_objects(scope, window, cx);
    }

    fn load_source_objects(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        self.objects_loading = true;
        self.objects_error = None;
        self.objects.clear();
        let include_system = Settings::global(cx).show_system_objects;
        let load_scope = scope.clone();
        let Some(job) = Sessions::global(cx).read(cx).run_rel(
            &scope.connection,
            Some(&scope.database),
            move |r| {
                Box::pin(async move { load_reverse_scope(r, &load_scope, include_system).await })
            },
        ) else {
            self.objects_loading = false;
            self.objects_error = Some(t!("er.reverse.err_not_open").to_string());
            cx.notify();
            return;
        };
        self.load_task = Some(cx.spawn_in(window, async move |this, cx| {
            let res = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.objects_loading = false;
                match res {
                    Ok(Ok(list)) => {
                        this.loaded_scope = Some(scope);
                        this.objects = list;
                        this.recompute_conflicts(cx);
                    }
                    Ok(Err(err)) => {
                        this.objects_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.objects_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn recompute_conflicts(&mut self, cx: &App) {
        let (target_db, target_schema) = self.target_db_and_schema(cx);
        let existing_model = match self.target_mode {
            TargetMode::NewModel => None,
            TargetMode::ExistingModel => self
                .existing_models
                .get(self.selected_existing_idx)
                .and_then(|c| {
                    c.panel
                        .read(cx)
                        .store()
                        .read(cx)
                        .doc
                        .model(c.model_id)
                        .cloned()
                }),
        };
        mark_conflicts(
            &mut self.objects,
            existing_model.as_ref(),
            &target_db,
            &target_schema,
        );
        // Logical/conceptual models only import tables as entities; deselect views/routines.
        let is_physical = match self.target_mode {
            TargetMode::NewModel => self.new_level == NewModelLevel::Physical,
            TargetMode::ExistingModel => self
                .existing_models
                .get(self.selected_existing_idx)
                .is_some_and(|m| m.is_physical),
        };
        if !is_physical {
            for obj in &mut self.objects {
                if obj.kind != ReverseObjectKind::Table {
                    obj.selected = false;
                }
            }
        }
    }

    fn build_new_model(&self, cx: &App) -> Option<Model> {
        let name = self.new_name_input.read(cx).value().trim().to_string();
        let (db_name, schema_name) = self.target_db_and_schema(cx);
        match self.new_level {
            NewModelLevel::Conceptual => Some(Model::new_conceptual(name)),
            NewModelLevel::Logical => Some(Model::new_logical(name)),
            NewModelLevel::Physical => {
                let driver = self.drivers.get(self.selected_driver_idx)?;
                let version = self
                    .version_select
                    .read(cx)
                    .selected_value()
                    .map(|v| v.to_string())
                    .or_else(|| driver.versions.first().cloned())
                    .unwrap_or_default();
                let mut model = Model::new_physical(
                    name,
                    PhysicalSpec {
                        method: self.new_method,
                        target_driver: driver.id.clone(),
                        target_version: version,
                    },
                    (!schema_name.is_empty()).then_some(schema_name.as_str()),
                );
                if let Some(db) = model.databases.first_mut() {
                    db.name = db_name;
                }
                Some(model)
            }
        }
    }

    fn run_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.import_phase != ImportPhase::Ready {
            return;
        }
        self.import_phase = ImportPhase::Running;
        let (target_db, target_schema) = self.target_db_and_schema(cx);
        let objects = self.objects.clone();

        let (panel, is_new_panel, target_model) = match self.target_mode {
            TargetMode::NewModel => {
                let Some(model) = self.build_new_model(cx) else {
                    self.import_phase = ImportPhase::Ready;
                    return;
                };
                if let Some(existing_panel) = &self.active_workspace {
                    (
                        existing_panel.clone(),
                        false,
                        ReverseTargetModel::New(model),
                    )
                } else {
                    let ws_name = self
                        .selected_db
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| t!("er.list.untitled_workspace").to_string());
                    let doc = WorkspaceDoc::new(ws_name);
                    let store = cx.new(|_| WorkspaceStore::new(doc, None, false));
                    let panel = ModelWorkspacePanel::with_store(store, window, cx);
                    (panel, true, ReverseTargetModel::New(model))
                }
            }
            TargetMode::ExistingModel => {
                let Some(choice) = self.existing_models.get(self.selected_existing_idx) else {
                    self.import_phase = ImportPhase::Ready;
                    return;
                };
                (
                    choice.panel.clone(),
                    false,
                    ReverseTargetModel::Existing(choice.model_id),
                )
            }
        };

        let diagram_target =
            if self.import_to_diagram {
                match self
                    .diagram_choices
                    .get(self.selected_diagram_idx)
                    .and_then(|c| c.id)
                {
                    Some(id) => Some(ReverseDiagramTarget::Existing(id)),
                    None => {
                        let base =
                            panel.read(cx).store().read(cx).doc.next_diagram_name(
                                t!("er.new_model.default_diagram_name").as_ref(),
                            );
                        Some(ReverseDiagramTarget::New(base))
                    }
                }
            } else {
                None
            };

        let store = panel.read(cx).store().clone();
        let mut report_out: Option<super::ReverseImportReport> = None;
        store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let report = apply_reverse_import(
                    doc,
                    target_model,
                    &target_db,
                    &target_schema,
                    &objects,
                    diagram_target,
                );
                report_out = Some(report);
                true
            });
        });

        let Some(report) = report_out else {
            self.import_phase = ImportPhase::Ready;
            return;
        };

        self.logs = report.entries;
        self.import_phase = ImportPhase::Done;
        self.target_summary = Some((panel.clone(), report.model_id, report.diagram_id));

        if is_new_panel {
            (self.on_workspace_created)(panel.clone(), window, cx);
        }
        panel.update(cx, |ws, cx| {
            ws.open_item(WorkspaceItemRef::Model(report.model_id), window, cx);
            if let Some(did) = report.diagram_id {
                ws.open_item(WorkspaceItemRef::Diagram(did), window, cx);
            }
        });
        cx.notify();
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.import_phase == ImportPhase::Running {
            self.confirm_close = true;
            cx.notify();
            return;
        }
        window.close_dialog(cx);
    }

    fn filtered_groups(&self) -> Vec<(ReverseObjectKind, Vec<usize>)> {
        let q = self.search_query.trim().to_ascii_lowercase();
        let mut grouped: BTreeMap<u8, (ReverseObjectKind, Vec<usize>)> = BTreeMap::new();
        for (ix, obj) in self.objects.iter().enumerate() {
            let matches = q.is_empty()
                || obj.name.to_ascii_lowercase().contains(&q)
                || obj
                    .columns
                    .iter()
                    .any(|c| c.name.to_ascii_lowercase().contains(&q));
            if !matches {
                continue;
            }
            let order = match obj.kind {
                ReverseObjectKind::Table => 0,
                ReverseObjectKind::View => 1,
                ReverseObjectKind::Function => 2,
                ReverseObjectKind::Procedure => 3,
            };
            grouped
                .entry(order)
                .or_insert_with(|| (obj.kind, Vec::new()))
                .1
                .push(ix);
        }
        grouped.into_values().collect()
    }

    fn render_header(&self, cx: &App) -> impl IntoElement {
        let p = palette(cx);
        let source_conn = self.selected_connection();
        let source_name = match (source_conn, &self.selected_db, &self.selected_schema) {
            (Some(c), Some(db), Some(sc)) => format!("{} — {db}.{sc}", c.name),
            (Some(c), Some(db), None) => format!("{} — {db}", c.name),
            (Some(c), None, _) => c.name.clone(),
            (None, _, _) => t!("er.reverse.no_source").to_string(),
        };
        let target_name = match self.target_mode {
            TargetMode::NewModel => {
                let n = self.new_name_input.read(cx).value().trim().to_string();
                if n.is_empty() {
                    t!("er.new_model.default_model_name").to_string()
                } else {
                    n
                }
            }
            TargetMode::ExistingModel => self
                .existing_models
                .get(self.selected_existing_idx)
                .map(|m| m.model_name.clone())
                .unwrap_or_else(|| "—".to_string()),
        };
        let step_label = match self.step {
            WizardStep::SourceTarget => t!("er.reverse.step1_title").to_string(),
            WizardStep::SelectObjects => t!("er.reverse.step2_title").to_string(),
            WizardStep::Import => t!("er.reverse.step3_title").to_string(),
        };
        let src_icon = source_conn
            .and_then(|c| DriverRegistry::get(cx, &c.driver))
            .map(|d| d.info().icon.clone());

        h_flex()
            .w_full()
            .h(tokens::model::WIZARD_HEADER_HEIGHT.rems())
            .px_4()
            .gap_3()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(p.separator)
            .bg(p.fill_tertiary)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(match src_icon {
                        Some(path) if !path.is_empty() => img(embedded_image(path))
                            .size(tokens::toolbar::ITEM_ICON.rems())
                            .into_any_element(),
                        _ => lucide("database")
                            .size(tokens::toolbar::ITEM_ICON.rems())
                            .text_color(p.icon_blue)
                            .into_any_element(),
                    })
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("er.reverse.source_header").to_string()),
                            )
                            .child(
                                truncated("rev-hdr-source", source_name)
                                    .text_size(tokens::font::SIZE_BODY.rems())
                                    .text_color(p.label),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap_1()
                    .child(
                        lucide("arrow-right")
                            .size(tokens::navigator::ROW_ICON.rems())
                            .text_color(p.label_secondary),
                    )
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(step_label),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .justify_end()
                    .items_center()
                    .child(
                        v_flex()
                            .min_w_0()
                            .items_end()
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("er.reverse.target_header").to_string()),
                            )
                            .child(
                                truncated("rev-hdr-target", target_name)
                                    .text_size(tokens::font::SIZE_BODY.rems())
                                    .text_color(p.label),
                            ),
                    )
                    .child(
                        lucide("boxes")
                            .size(tokens::toolbar::ITEM_ICON.rems())
                            .text_color(p.icon_purple),
                    ),
            )
    }

    fn render_step1(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let sel_conn = self.selected_connection();
        let conn_state = sel_conn.map(|c| Sessions::global(cx).read(cx).state(&c.id).clone());
        let driver_name = sel_conn
            .and_then(|c| DriverRegistry::get(cx, &c.driver))
            .map(|d| d.info().name.clone())
            .unwrap_or_else(|| "—".to_string());
        let info_text = match conn_state {
            Some(ConnState::Open { ref version, .. }) => format!("{driver_name} ({version})"),
            Some(ConnState::Opening) => {
                format!("{driver_name} — {}", t!("er.reverse.connecting"))
            }
            _ => driver_name,
        };
        let is_opening = matches!(conn_state, Some(ConnState::Opening));
        let can_pick_existing = !self.existing_models.is_empty();

        h_flex()
            .w_full()
            .h(tokens::model::IMPORT_BODY_HEIGHT.rems())
            .min_h_0()
            .items_stretch()
            .gap_4()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .p_3()
                    .gap(tokens::form::ROW_GAP.rems())
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .child(heading(t!("er.reverse.source_section").to_string()))
                    .child(
                        FormRow::new(
                            t!("er.reverse.connection").to_string(),
                            Select::new(&self.conn_select).w_full().min_w_0(),
                        )
                        .hug_label(),
                    )
                    .child(
                        FormRow::new(
                            t!("er.reverse.database").to_string(),
                            Select::new(&self.db_select)
                                .disabled(self.databases.is_empty())
                                .w_full()
                                .min_w_0(),
                        )
                        .hug_label(),
                    )
                    .when(self.has_schemas, |col| {
                        col.child(
                            FormRow::new(
                                t!("er.reverse.schema").to_string(),
                                Select::new(&self.schema_select)
                                    .disabled(self.schemas.is_empty())
                                    .w_full()
                                    .min_w_0(),
                            )
                            .hug_label(),
                        )
                    })
                    .child(
                        FormRow::new(
                            t!("er.reverse.information").to_string(),
                            div()
                                .min_w_0()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(truncated("rev-source-info", info_text)),
                        )
                        .hug_label(),
                    )
                    .when(is_opening || self.schemas_loading, |col| {
                        col.child(Progress::new("rev-schemas-loading").value(50.0))
                    })
                    .when_some(self.source_error.as_ref(), |col, err| {
                        col.child(Alert::error("rev-source-error", err.clone()))
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .p_3()
                    .gap(tokens::form::ROW_GAP.rems())
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .overflow_y_scrollbar()
                    .child(heading(t!("er.reverse.target_section").to_string()))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("rev-target-new")
                                    .small()
                                    .outline()
                                    .selected(self.target_mode == TargetMode::NewModel)
                                    .label(t!("er.reverse.new_model").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.target_mode = TargetMode::NewModel;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("rev-target-existing")
                                    .small()
                                    .outline()
                                    .disabled(!can_pick_existing)
                                    .selected(self.target_mode == TargetMode::ExistingModel)
                                    .label(t!("er.reverse.existing_model").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.target_mode = TargetMode::ExistingModel;
                                        this.refresh_diagram_choices(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.target_mode == TargetMode::NewModel, |col| {
                        let levels = [
                            (
                                "rev-level-physical",
                                NewModelLevel::Physical,
                                t!("er.new_model.physical").to_string(),
                            ),
                            (
                                "rev-level-logical",
                                NewModelLevel::Logical,
                                t!("er.new_model.logical").to_string(),
                            ),
                            (
                                "rev-level-conceptual",
                                NewModelLevel::Conceptual,
                                t!("er.new_model.conceptual").to_string(),
                            ),
                        ];
                        col.child(
                            FormRow::new(
                                t!("er.new_model.name").to_string(),
                                Input::new(&self.new_name_input)
                                    .id("rev-new-model-name")
                                    .small()
                                    .w_full()
                                    .min_w_0(),
                            )
                            .hug_label(),
                        )
                        .child(
                            FormRow::new(
                                t!("er.new_model.type").to_string(),
                                h_flex().gap_1().children(levels.into_iter().map(
                                    |(id, lvl, label)| {
                                        Button::new(id)
                                            .xsmall()
                                            .outline()
                                            .selected(self.new_level == lvl)
                                            .label(label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.new_level = lvl;
                                                cx.notify();
                                            }))
                                    },
                                )),
                            )
                            .hug_label(),
                        )
                        .when(
                            self.new_level == NewModelLevel::Physical,
                            |phys| {
                                phys.child(
                                    FormRow::new(
                                        t!("er.new_model.method").to_string(),
                                        Select::new(&self.method_select).w_full().min_w_0(),
                                    )
                                    .hug_label(),
                                )
                                .child(
                                    FormRow::new(
                                        t!("er.new_model.database").to_string(),
                                        Select::new(&self.driver_select).w_full().min_w_0(),
                                    )
                                    .hug_label(),
                                )
                                .child(
                                    FormRow::new(
                                        t!("er.new_model.version").to_string(),
                                        Select::new(&self.version_select).w_full().min_w_0(),
                                    )
                                    .hug_label(),
                                )
                                .child(
                                    FormRow::new(
                                        t!("er.reverse.target_database").to_string(),
                                        Input::new(&self.new_db_input).small().w_full().min_w_0(),
                                    )
                                    .hug_label(),
                                )
                                .child(
                                    FormRow::new(
                                        t!("er.reverse.target_schema").to_string(),
                                        Input::new(&self.new_schema_input)
                                            .small()
                                            .w_full()
                                            .min_w_0(),
                                    )
                                    .hug_label(),
                                )
                            },
                        )
                    })
                    .when(self.target_mode == TargetMode::ExistingModel, |col| {
                        let is_phys = self
                            .existing_models
                            .get(self.selected_existing_idx)
                            .is_some_and(|m| m.is_physical);
                        col.child(
                            FormRow::new(
                                t!("er.reverse.target_model").to_string(),
                                Select::new(&self.existing_model_select).w_full().min_w_0(),
                            )
                            .hug_label(),
                        )
                        .when(is_phys, |phys| {
                            phys.child(
                                FormRow::new(
                                    t!("er.reverse.target_database").to_string(),
                                    Input::new(&self.existing_db_input)
                                        .small()
                                        .w_full()
                                        .min_w_0(),
                                )
                                .hug_label(),
                            )
                            .child(
                                FormRow::new(
                                    t!("er.reverse.target_schema").to_string(),
                                    Input::new(&self.existing_schema_input)
                                        .small()
                                        .w_full()
                                        .min_w_0(),
                                )
                                .hug_label(),
                            )
                        })
                    }),
            )
    }

    fn render_step2(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body_h = clamped_wizard_body_height(window);
        if self.objects_loading {
            return v_flex()
                .w_full()
                .h(body_h)
                .items_center()
                .justify_center()
                .gap_2()
                .child(Progress::new("rev-objects-loading").value(50.0))
                .child(
                    div()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.label_secondary)
                        .child(t!("er.reverse.loading_objects").to_string()),
                )
                .into_any_element();
        }
        if let Some(err) = &self.objects_error {
            return v_flex()
                .w_full()
                .h(body_h)
                .items_center()
                .justify_center()
                .gap_3()
                .child(Alert::error("rev-objects-error", err.clone()))
                .child(
                    Button::new("rev-objects-retry")
                        .outline()
                        .label(t!("er.reverse.retry").to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(scope) = this.source_scope() {
                                this.load_source_objects(scope, window, cx);
                            }
                        })),
                )
                .into_any_element();
        }

        let groups = self.filtered_groups();
        let selected_count = self.objects.iter().filter(|o| o.selected).count();
        let total_count = self.objects.len();

        v_flex()
            .w_full()
            .h(body_h)
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("rev-select-all")
                                    .xsmall()
                                    .outline()
                                    .label(t!("er.reverse.select_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        for o in &mut this.objects {
                                            if o.parse_error.is_none() {
                                                o.selected = true;
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("rev-deselect-all")
                                    .xsmall()
                                    .outline()
                                    .label(t!("er.reverse.deselect_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        for o in &mut this.objects {
                                            o.selected = false;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(
                                t!(
                                    "er.reverse.selected_count",
                                    selected = selected_count,
                                    total = total_count
                                )
                                .to_string(),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .bg(p.control_bg)
                    .child(
                        h_flex()
                            .h(tokens::model::IMPORT_TREE_HEADER_HEIGHT.rems())
                            .px_2()
                            .items_center()
                            .border_b_1()
                            .border_color(p.separator)
                            .bg(p.fill_tertiary)
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(div().flex_1().child(t!("er.reverse.col_name").to_string()))
                            .child(
                                div()
                                    .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                    .flex_shrink_0()
                                    .child(t!("er.reverse.col_conflict").to_string()),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("rev-object-tree")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .when(groups.is_empty(), |list| {
                                list.child(
                                    div()
                                        .p_3()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(p.label_secondary)
                                        .child(t!("er.reverse.no_objects").to_string()),
                                )
                            })
                            .children(groups.into_iter().enumerate().map(|(g_ix, (kind, indices))| {
                                let group_collapsed = self.collapsed_groups.contains(&g_ix);
                                let selectable_indices: Vec<usize> = indices
                                    .iter()
                                    .copied()
                                    .filter(|&i| self.objects[i].parse_error.is_none())
                                    .collect();
                                let all_checked = !selectable_indices.is_empty()
                                    && selectable_indices.iter().all(|&i| self.objects[i].selected);
                                v_flex()
                                    .w_full()
                                    .child(
                                        h_flex()
                                            .id(("rev-group", g_ix))
                                            .h(tokens::model::IMPORT_TREE_ROW_HEIGHT.rems())
                                            .px_2()
                                            .gap_1()
                                            .items_center()
                                            .bg(p.fill_tertiary)
                                            .child(
                                                div()
                                                    .id(("rev-group-exp", g_ix))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if !this.collapsed_groups.remove(&g_ix) {
                                                            this.collapsed_groups.insert(g_ix);
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        lucide(if group_collapsed {
                                                            "chevron-right"
                                                        } else {
                                                            "arrow-down"
                                                        })
                                                        .size(tokens::font::SIZE_SMALL.rems()),
                                                    ),
                                            )
                                            .child(
                                                Checkbox::new(("rev-group-chk", g_ix))
                                                    .checked(all_checked)
                                                    .disabled(selectable_indices.is_empty())
                                                    .on_click(cx.listener(
                                                        move |this, checked, _, cx| {
                                                            for &idx in &selectable_indices {
                                                                this.objects[idx].selected =
                                                                    *checked;
                                                            }
                                                            cx.notify();
                                                        },
                                                    )),
                                            )
                                            .child(
                                                lucide(kind_icon(kind))
                                                    .size(tokens::font::SIZE_SMALL.rems())
                                                    .text_color(p.label_secondary),
                                            )
                                            .child(
                                                div()
                                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                                    .text_color(p.label)
                                                    .child(format!(
                                                        "{} ({})",
                                                        kind_group_label(kind),
                                                        indices.len()
                                                    )),
                                            ),
                                    )
                                    .when(!group_collapsed, |grp| {
                                        grp.children(indices.into_iter().map(|obj_ix| {
                                            let obj = &self.objects[obj_ix];
                                            let has_cols = !obj.columns.is_empty();
                                            let expanded = self.expanded_tables.contains(&obj_ix);
                                            let disabled = obj.parse_error.is_some();
                                            let conflict_text = if let Some(err) = &obj.parse_error
                                            {
                                                t!("er.reverse.parse_failed", error = err)
                                                    .to_string()
                                            } else if obj.conflict {
                                                t!("er.reverse.conflict_overwrite").to_string()
                                            } else {
                                                String::new()
                                            };
                                            let conflict_col = if obj.parse_error.is_some() {
                                                p.danger
                                            } else if obj.conflict {
                                                p.icon_orange
                                            } else {
                                                p.label_secondary
                                            };
                                            let cols = obj.columns.clone();
                                            v_flex()
                                                .w_full()
                                                .child(
                                                    h_flex()
                                                        .id(("rev-obj-row", obj_ix))
                                                        .h(tokens::model::IMPORT_TREE_ROW_HEIGHT
                                                            .rems())
                                                        .px_2()
                                                        .pl(tokens::navigator::ROW_INDENT.rems())
                                                        .gap_1()
                                                        .items_center()
                                                        .child(if has_cols {
                                                            Button::new(("rev-obj-exp", obj_ix))
                                                                .ghost()
                                                                .xsmall()
                                                                .icon(lucide(if expanded {
                                                                    "arrow-down"
                                                                } else {
                                                                    "chevron-right"
                                                                }))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        if !this
                                                                            .expanded_tables
                                                                            .remove(&obj_ix)
                                                                        {
                                                                            this.expanded_tables
                                                                                .insert(obj_ix);
                                                                        }
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .into_any_element()
                                                        } else {
                                                            div()
                                                                .w(tokens::font::SIZE_SMALL.rems())
                                                                .into_any_element()
                                                        })
                                                        .child(
                                                            Checkbox::new(("rev-obj-chk", obj_ix))
                                                                .checked(obj.selected)
                                                                .disabled(disabled)
                                                                .on_click(cx.listener(
                                                                    move |this, checked, _, cx| {
                                                                        this.objects[obj_ix]
                                                                            .selected = *checked;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(
                                                                    tokens::font::SIZE_SMALL.rems(),
                                                                )
                                                                .child(truncated(
                                                                    ("rev-obj-name", obj_ix),
                                                                    obj.name.clone(),
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(tokens::list::DETAIL_COLUMN_WIDTH
                                                                    .rems())
                                                                .flex_shrink_0()
                                                                .min_w_0()
                                                                .text_size(
                                                                    tokens::font::SIZE_SMALL.rems(),
                                                                )
                                                                .text_color(conflict_col)
                                                                .child(truncated(
                                                                    ("rev-obj-conflict", obj_ix),
                                                                    conflict_text,
                                                                )),
                                                        ),
                                                )
                                                .when(expanded, |tbl| {
                                                    tbl.children(cols.into_iter().enumerate().map(
                                                        |(c_ix, col)| {
                                                            h_flex()
                                                                .h(tokens::model::IMPORT_TREE_ROW_HEIGHT
                                                                    .rems())
                                                                .px_2()
                                                                .pl(tokens::navigator::ROW_INDENT
                                                                    .rems()
                                                                    * 2.5)
                                                                .gap_1()
                                                                .items_center()
                                                                .text_size(
                                                                    tokens::font::SIZE_SMALL.rems(),
                                                                )
                                                                .text_color(p.label_secondary)
                                                                .child(
                                                                    lucide(if col.primary_key {
                                                                        "key"
                                                                    } else {
                                                                        "columns-3"
                                                                    })
                                                                    .size(tokens::font::SIZE_SMALL
                                                                        .rems()),
                                                                )
                                                                .child(truncated(
                                                                    (
                                                                        "rev-col-name",
                                                                        obj_ix * 1000 + c_ix,
                                                                    ),
                                                                    format!(
                                                                        "{}  {}",
                                                                        col.name, col.type_name
                                                                    ),
                                                                ))
                                                        },
                                                    ))
                                                })
                                        }))
                                    })
                            }))
                    )
                    .child(
                        h_flex()
                            .h(tokens::model::SEARCH_BAR_HEIGHT.rems())
                            .px_2()
                            .items_center()
                            .border_t_1()
                            .border_color(p.separator)
                            .child(
                                Input::new(&self.search_input)
                                    .id("rev-object-search")
                                    .small()
                                    .w_full()
                                    .min_w_0(),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        Checkbox::new("rev-import-to-diagram")
                            .checked(self.import_to_diagram)
                            .label(t!("er.reverse.import_to_diagram").to_string())
                            .on_click(cx.listener(|this, checked, _, cx| {
                                this.import_to_diagram = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        div().w(tokens::form::POPUP_WIDTH_MEDIUM.rems()).child(
                            Select::new(&self.diagram_select)
                                .disabled(!self.import_to_diagram)
                                .w_full()
                                .min_w_0(),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_step3(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body_h = clamped_wizard_body_height(window);
        let selected_count = self.objects.iter().filter(|o| o.selected).count();
        let imported = self
            .logs
            .iter()
            .filter(|e| e.status == ImportEntryStatus::Imported)
            .count();
        let skipped = self
            .logs
            .iter()
            .filter(|e| e.status == ImportEntryStatus::Skipped)
            .count();
        let failed = self
            .logs
            .iter()
            .filter(|e| e.status == ImportEntryStatus::Failed)
            .count();

        v_flex()
            .w_full()
            .h(body_h)
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(heading(t!("er.reverse.message_log").to_string()))
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(match self.import_phase {
                                ImportPhase::Ready => {
                                    t!("er.reverse.ready_summary", count = selected_count)
                                        .to_string()
                                }
                                ImportPhase::Running => t!("er.reverse.running").to_string(),
                                ImportPhase::Done => t!(
                                    "er.reverse.done_summary",
                                    imported = imported,
                                    skipped = skipped,
                                    failed = failed
                                )
                                .to_string(),
                            }),
                    ),
            )
            .child(
                v_flex()
                    .id("rev-message-log")
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .gap_1()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .bg(p.control_bg)
                    .overflow_y_scrollbar()
                    .when(self.logs.is_empty(), |log| {
                        log.child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("er.reverse.click_start_hint").to_string()),
                        )
                    })
                    .children(self.logs.iter().enumerate().map(|(ix, entry)| {
                        let (status_text, color) = match entry.status {
                            ImportEntryStatus::Imported => {
                                (t!("er.reverse.status_imported").to_string(), p.success)
                            }
                            ImportEntryStatus::Skipped => (
                                t!("er.reverse.status_skipped").to_string(),
                                p.label_secondary,
                            ),
                            ImportEntryStatus::Failed => {
                                (t!("er.reverse.status_failed").to_string(), p.danger)
                            }
                        };
                        let line = match &entry.detail {
                            Some(d) => format!(
                                "[{status_text}] {} {} — {d}",
                                kind_group_label(entry.kind),
                                entry.name
                            ),
                            None => format!(
                                "[{status_text}] {} {}",
                                kind_group_label(entry.kind),
                                entry.name
                            ),
                        };
                        div()
                            .id(("rev-log-row", ix))
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(color)
                            .child(line)
                    })),
            )
            .when(self.confirm_close, |col| {
                col.child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .p_2()
                        .rounded_sm()
                        .border_1()
                        .border_color(p.separator)
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label)
                                .child(t!("er.reverse.confirm_close_running").to_string()),
                        )
                        .child(
                            Button::new("rev-force-close")
                                .xsmall()
                                .danger()
                                .label(t!("er.reverse.close").to_string())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
            })
            .into_any_element()
    }
}

impl Render for ReverseDatabaseDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let step1_err = self.step1_error(cx);
        let has_selected = self.objects.iter().any(|o| o.selected);

        v_flex()
            .id("reverse-database-dialog")
            .test_support()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(self.render_header(cx))
            .child(match self.step {
                WizardStep::SourceTarget => self.render_step1(cx).into_any_element(),
                WizardStep::SelectObjects => self.render_step2(window, cx).into_any_element(),
                WizardStep::Import => self.render_step3(window, cx).into_any_element(),
            })
            .when(self.step == WizardStep::SourceTarget, |col| {
                col.when_some(step1_err.as_ref(), |c, err| {
                    c.child(
                        div()
                            .id("rev-step1-validation")
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(err.clone()),
                    )
                })
            })
            .child(
                h_flex()
                    .w_full()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.separator)
                    .justify_between()
                    .items_center()
                    .child(
                        Button::new("rev-manage-conns")
                            .outline()
                            .label(t!("er.reverse.manage_connections").to_string())
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ManageConnections), cx);
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .when(self.step != WizardStep::SourceTarget, |row| {
                                row.child(
                                    Button::new("rev-back")
                                        .label(t!("er.reverse.back").to_string())
                                        .disabled(self.import_phase != ImportPhase::Ready)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.step = match this.step {
                                                WizardStep::SelectObjects => {
                                                    WizardStep::SourceTarget
                                                }
                                                WizardStep::Import => WizardStep::SelectObjects,
                                                WizardStep::SourceTarget => {
                                                    WizardStep::SourceTarget
                                                }
                                            };
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(self.step == WizardStep::SourceTarget, |row| {
                                row.child(
                                    Button::new("rev-cancel")
                                        .label(t!("er.workspace.cancel").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.request_close(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("rev-next")
                                        .primary()
                                        .disabled(step1_err.is_some())
                                        .label(t!("er.reverse.next").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.begin_step2(window, cx);
                                        })),
                                )
                            })
                            .when(self.step == WizardStep::SelectObjects, |row| {
                                row.child(
                                    Button::new("rev-cancel")
                                        .label(t!("er.workspace.cancel").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.request_close(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("rev-next-import")
                                        .primary()
                                        .disabled(self.objects_loading || !has_selected)
                                        .label(t!("er.reverse.next").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.step = WizardStep::Import;
                                            this.import_phase = ImportPhase::Ready;
                                            this.logs.clear();
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(self.step == WizardStep::Import, |row| {
                                row.when(self.import_phase == ImportPhase::Ready, |r| {
                                    r.child(
                                        Button::new("rev-start")
                                            .primary()
                                            .label(t!("er.reverse.start").to_string())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.run_import(window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("rev-close")
                                        .when(self.import_phase == ImportPhase::Done, |b| {
                                            b.primary()
                                        })
                                        .label(t!("er.reverse.close").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.request_close(window, cx);
                                        })),
                                )
                            }),
                    ),
            )
    }
}
