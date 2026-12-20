//! Shared 4-step Synchronization & Comparison wizard (`ModelSynchronizationWindowController`,
//! 816×690pt, min 655×593pt, rowH 32pt; `F-MDL-006`, `F-MDL-007`, `F-MDL-008`;
//! 70-models-er.md §8.2, §9, §10).

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div,
};
use naviduck_app_state::actions::{OpenConnectionId, OpenQueryDraft};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_db::driver::Family;
use naviduck_model::connection::Connection;
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::{ConnState, Sessions, SessionsEvent};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::document::WorkspaceDoc;
use crate::document::model::Model;
use crate::document::store::{list_internal_workspaces, load_workspace};
use crate::workspace::{ModelWorkspacePanel, active_workspace_panel, open_workspace_panels};

use super::{
    BaselineChange, CatalogSnapshot, CompareOptions, ComparePlan, DiffItem, DiffOp, ExecuteReport,
    ExecutionLogEntry, IdentifierCase, ModelApplyLogEntry, SubDiffOp, SyncMode, SyncObjectKind,
    apply_diff_items_to_workspace, diff_snapshots, diff_workspaces, load_occupied_tables,
    rebuild_deployment_steps, verify_and_execute_deployment,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum WizardStep {
    General = 0,
    Comparing = 1,
    CompareResult = 2,
    Deployment = 3,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GroupByMode {
    ObjectType,
    Operation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterMode {
    All,
    WithDifference,
    ToAdd,
    ToUpdate,
    ToDelete,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LowerTab {
    DdlComparison,
    Script,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RefWorkspaceSource {
    Existing,
    External,
}

#[derive(Clone)]
struct ExistingWorkspaceOption {
    label: String,
    path: Option<PathBuf>,
    open_panel: Option<Entity<ModelWorkspacePanel>>,
}

fn clamped_sync_width(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let max_w = window.viewport_size().width - tokens::transfer::WIZARD_MARGIN.to_pixels(rem);
    tokens::model::SYNC_WIDTH
        .to_pixels(rem)
        .min(max_w.max(tokens::form::FIELD_WIDTH.to_pixels(rem)))
}

fn clamped_sync_body_height(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let chrome = tokens::model::WIZARD_HEADER_HEIGHT.to_pixels(rem)
        + tokens::model::WIZARD_FOOTER_HEIGHT.to_pixels(rem)
        + tokens::transfer::WIZARD_MARGIN.to_pixels(rem) * 2.0;
    let max_h = (window.viewport_size().height - chrome)
        .max(tokens::transfer::PREVIEW_HEIGHT.to_pixels(rem));
    tokens::model::SYNC_BODY_HEIGHT.to_pixels(rem).min(max_h)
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

/// Opens the Synchronization / Comparison wizard in `mode` for the active workspace.
pub fn open_sync_compare_dialog(
    mode: SyncMode,
    panel: Option<Entity<ModelWorkspacePanel>>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(panel) = panel.or_else(|| active_workspace_panel(cx)) else {
        window.push_notification(t!("er.sync.err_no_workspace").to_string(), cx);
        return;
    };
    if mode != SyncMode::CompareWorkspaces
        && !panel
            .read(cx)
            .store()
            .read(cx)
            .doc
            .models
            .iter()
            .any(|m| m.kind.is_physical())
    {
        window.push_notification(t!("er.sync.err_no_physical_models").to_string(), cx);
        return;
    }

    let view = cx.new(|cx| SyncCompareDialog::new(mode, panel, window, cx));
    let watch = view.clone();
    let title = match mode {
        SyncMode::ModelToDatabase => t!("er.sync.title_model_to_db").to_string(),
        SyncMode::DatabaseToModel => t!("er.sync.title_db_to_model").to_string(),
        SyncMode::CompareWorkspaces => t!("er.sync.title_compare_ws").to_string(),
    };
    window.open_dialog(cx, move |dialog, window, cx| {
        let busy = watch.read(cx).step == WizardStep::Comparing || watch.read(cx).deploy_running;
        dialog
            .w(clamped_sync_width(window))
            .title(title.clone())
            .close_button(!busy)
            .keyboard(!busy)
            .child(view.clone())
    });
}

struct SyncCompareDialog {
    mode: SyncMode,
    panel: Entity<ModelWorkspacePanel>,
    step: WizardStep,
    options: CompareOptions,

    // Model selector (for ModelToDatabase / DatabaseToModel)
    physical_models: Vec<Model>,
    selected_model_idx: usize,
    model_select: Entity<SelectState<Vec<SharedString>>>,
    model_dbs: Vec<String>,
    selected_model_db_idx: usize,
    model_db_select: Entity<SelectState<Vec<SharedString>>>,
    model_schemas: Vec<String>,
    selected_model_schema_idx: usize,
    model_schema_select: Entity<SelectState<Vec<SharedString>>>,

    // Connection selector (for ModelToDatabase / DatabaseToModel)
    connections: Vec<Connection>,
    selected_conn_idx: Option<usize>,
    conn_select: Entity<SelectState<Vec<SharedString>>>,
    db_list: Vec<String>,
    selected_db: Option<String>,
    db_select: Entity<SelectState<Vec<SharedString>>>,
    schema_list: Vec<String>,
    selected_schema: Option<String>,
    schema_select: Entity<SelectState<Vec<SharedString>>>,
    has_schemas: bool,
    schemas_loading: bool,

    // Workspace comparison selectors (CompareWorkspaces)
    ref_ws_source: RefWorkspaceSource,
    existing_workspaces: Vec<ExistingWorkspaceOption>,
    selected_ref_ws_idx: usize,
    ref_ws_select: Entity<SelectState<Vec<SharedString>>>,
    external_ws_input: Entity<InputState>,

    // Step 1 error / async state
    general_error: Option<String>,
    waiting_conn_id: Option<String>,

    // Step 2 compare task
    compare_gen: u64,
    compare_error: Option<String>,
    _compare_task: Option<Task<()>>,

    // Step 3 compare results
    plan: ComparePlan,
    group_by: GroupByMode,
    filter: FilterMode,
    group_select: Entity<SelectState<Vec<SharedString>>>,
    filter_select: Entity<SelectState<Vec<SharedString>>>,
    collapsed_groups: HashSet<String>,
    expanded_tables: HashSet<String>,
    selected_item_key: Option<String>,
    lower_tab: LowerTab,
    loaded_scope: Option<Scope>,
    loaded_dialect: Option<Arc<dyn Dialect>>,
    reference_ws_doc: Option<WorkspaceDoc>,

    // Step 4 deployment / apply logs
    continue_on_error: bool,
    include_queries_in_log: bool,
    deploy_running: bool,
    deploy_done: bool,
    baseline_changes: Vec<BaselineChange>,
    exec_logs: Vec<ExecutionLogEntry>,
    exec_summary: Option<(usize, usize, bool, bool)>,
    apply_logs: Vec<ModelApplyLogEntry>,
    apply_summary: Option<(usize, usize, usize)>,
    apply_removed_diagrams: BTreeMap<String, Vec<String>>,

    _subs: Vec<Subscription>,
}

impl SyncCompareDialog {
    fn new(
        mode: SyncMode,
        panel: Entity<ModelWorkspacePanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let doc = panel.read(cx).store().read(cx).doc.clone();
        let physical_models: Vec<Model> = doc
            .models
            .iter()
            .filter(|m| m.kind.is_physical())
            .cloned()
            .collect();
        let active_model_id = panel
            .read(cx)
            .active_model_editor()
            .map(|m| m.read(cx).model_id);
        let selected_model_idx = active_model_id
            .and_then(|id| physical_models.iter().position(|m| m.id == id))
            .unwrap_or(0);
        let model_labels: Vec<SharedString> = physical_models
            .iter()
            .map(|m| m.name.clone().into())
            .collect();
        let model_select = cx.new(|cx| {
            SelectState::new(
                model_labels.clone(),
                (!model_labels.is_empty()).then_some(IndexPath::default().row(selected_model_idx)),
                window,
                cx,
            )
        });
        let model_db_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let model_schema_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));

        let connections = relational_connections(cx);
        let conn_labels: Vec<SharedString> =
            connections.iter().map(|c| c.name.clone().into()).collect();
        let selected_conn_idx = (!connections.is_empty()).then_some(0);
        let conn_select = cx.new(|cx| {
            SelectState::new(
                conn_labels,
                selected_conn_idx.map(|r| IndexPath::default().row(r)),
                window,
                cx,
            )
        });
        let db_select = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let schema_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));

        let existing_workspaces = collect_reference_workspaces(&panel, cx);
        let ref_ws_labels: Vec<SharedString> = existing_workspaces
            .iter()
            .map(|w| w.label.clone().into())
            .collect();
        let ref_ws_select = cx.new(|cx| {
            SelectState::new(
                ref_ws_labels.clone(),
                (!ref_ws_labels.is_empty()).then_some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });
        let external_ws_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("er.sync.external_ws_placeholder").to_string())
        });

        let group_labels: Vec<SharedString> = vec![
            t!("er.sync.group_by_type").to_string().into(),
            t!("er.sync.group_by_op").to_string().into(),
        ];
        let group_select = cx.new(|cx| {
            SelectState::new(group_labels, Some(IndexPath::default().row(0)), window, cx)
        });
        let filter_labels: Vec<SharedString> = vec![
            t!("er.sync.filter_all").to_string().into(),
            t!("er.sync.filter_diff").to_string().into(),
            t!("er.sync.filter_add").to_string().into(),
            t!("er.sync.filter_update").to_string().into(),
            t!("er.sync.filter_delete").to_string().into(),
        ];
        let filter_select = cx.new(|cx| {
            SelectState::new(filter_labels, Some(IndexPath::default().row(0)), window, cx)
        });

        let mut this = Self {
            mode,
            panel,
            step: WizardStep::General,
            options: CompareOptions::default(),
            physical_models,
            selected_model_idx,
            model_select,
            model_dbs: Vec::new(),
            selected_model_db_idx: 0,
            model_db_select,
            model_schemas: Vec::new(),
            selected_model_schema_idx: 0,
            model_schema_select,
            connections,
            selected_conn_idx,
            conn_select,
            db_list: Vec::new(),
            selected_db: None,
            db_select,
            schema_list: Vec::new(),
            selected_schema: None,
            schema_select,
            has_schemas: false,
            schemas_loading: false,
            ref_ws_source: RefWorkspaceSource::Existing,
            existing_workspaces,
            selected_ref_ws_idx: 0,
            ref_ws_select,
            external_ws_input,
            general_error: None,
            waiting_conn_id: None,
            compare_gen: 0,
            compare_error: None,
            _compare_task: None,
            plan: ComparePlan {
                items: Vec::new(),
                steps: Vec::new(),
            },
            group_by: GroupByMode::ObjectType,
            filter: FilterMode::All,
            group_select,
            filter_select,
            collapsed_groups: HashSet::new(),
            expanded_tables: HashSet::new(),
            selected_item_key: None,
            lower_tab: LowerTab::DdlComparison,
            loaded_scope: None,
            loaded_dialect: None,
            reference_ws_doc: None,
            continue_on_error: false,
            include_queries_in_log: true,
            deploy_running: false,
            deploy_done: false,
            baseline_changes: Vec::new(),
            exec_logs: Vec::new(),
            exec_summary: None,
            apply_logs: Vec::new(),
            apply_summary: None,
            apply_removed_diagrams: BTreeMap::new(),
            _subs: Vec::new(),
        };

        this.reload_model_selectors(window, cx);
        if mode != SyncMode::CompareWorkspaces {
            this.sync_connection_state(window, cx);
        }

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &this.model_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.physical_models.len()
                {
                    this.selected_model_idx = ix.row;
                    this.reload_model_selectors(window, cx);
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &this.model_db_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.model_dbs.len()
                {
                    this.selected_model_db_idx = ix.row;
                    this.reload_model_schemas(window, cx);
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(
            &this.model_schema_select,
            |this: &mut Self, state, ev, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.model_schemas.len()
                {
                    this.selected_model_schema_idx = ix.row;
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &this.conn_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.connections.len()
                {
                    this.selected_conn_idx = Some(ix.row);
                    this.general_error = None;
                    this.sync_connection_state(window, cx);
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &this.db_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some(db) = this.db_list.get(ix.row).cloned()
                {
                    this.selected_db = Some(db);
                    this.general_error = None;
                    this.load_schemas(window, cx);
                    cx.notify();
                }
            },
        ));
        subs.push(
            cx.subscribe(&this.schema_select, |this: &mut Self, state, ev, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some(sch) = this.schema_list.get(ix.row).cloned()
                {
                    this.selected_schema = Some(sch);
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&this.ref_ws_select, |this: &mut Self, state, ev, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.existing_workspaces.len()
                {
                    this.selected_ref_ws_idx = ix.row;
                    this.general_error = None;
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&this.group_select, |this: &mut Self, state, ev, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                {
                    this.group_by = if ix.row == 1 {
                        GroupByMode::Operation
                    } else {
                        GroupByMode::ObjectType
                    };
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&this.filter_select, |this: &mut Self, state, ev, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                {
                    this.filter = match ix.row {
                        1 => FilterMode::WithDifference,
                        2 => FilterMode::ToAdd,
                        3 => FilterMode::ToUpdate,
                        4 => FilterMode::ToDelete,
                        _ => FilterMode::All,
                    };
                    cx.notify();
                }
            }),
        );

        let sessions = Sessions::global(cx);
        subs.push(cx.subscribe_in(
            &sessions,
            window,
            |this: &mut Self, _, ev: &SessionsEvent, window, cx| match ev {
                SessionsEvent::Opened(id) => {
                    if this.selected_connection().is_some_and(|c| &c.id == id) {
                        this.sync_connection_state(window, cx);
                        if this.waiting_conn_id.as_ref() == Some(id) {
                            this.waiting_conn_id = None;
                            this.start_compare(window, cx);
                        }
                        cx.notify();
                    }
                }
                SessionsEvent::Failed(id, error) if this.waiting_conn_id.as_ref() == Some(id) => {
                    this.waiting_conn_id = None;
                    this.general_error = Some(error.clone());
                    cx.notify();
                }
                _ => {}
            },
        ));

        this._subs = subs;
        this
    }

    fn selected_connection(&self) -> Option<&Connection> {
        self.selected_conn_idx.and_then(|i| self.connections.get(i))
    }

    fn active_dialect(&self, cx: &App) -> Option<Arc<dyn Dialect>> {
        if let Some(d) = &self.loaded_dialect {
            return Some(d.clone());
        }
        match self.mode {
            SyncMode::ModelToDatabase | SyncMode::DatabaseToModel => self
                .selected_connection()
                .and_then(|c| DriverRegistry::dialect(cx, &c.driver))
                .or_else(|| {
                    self.physical_models
                        .get(self.selected_model_idx)
                        .and_then(|m| m.kind.target_driver())
                        .and_then(|id| DriverRegistry::dialect(cx, id))
                }),
            SyncMode::CompareWorkspaces => self
                .panel
                .read(cx)
                .store()
                .read(cx)
                .doc
                .models
                .iter()
                .find_map(|m| m.kind.target_driver())
                .and_then(|id| DriverRegistry::dialect(cx, id)),
        }
    }

    fn reload_model_selectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model_dbs = self
            .physical_models
            .get(self.selected_model_idx)
            .map(|m| m.databases.iter().map(|d| d.name.clone()).collect())
            .unwrap_or_default();
        self.selected_model_db_idx = 0;
        let db_labels: Vec<SharedString> = self
            .model_dbs
            .iter()
            .cloned()
            .map(SharedString::from)
            .collect();
        let db_sel = (!db_labels.is_empty()).then_some(IndexPath::default().row(0));
        self.model_db_select.update(cx, |s, cx| {
            s.set_items(db_labels, window, cx);
            s.set_selected_index(db_sel, window, cx);
        });
        self.reload_model_schemas(window, cx);
    }

    fn reload_model_schemas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model_schemas = self
            .physical_models
            .get(self.selected_model_idx)
            .and_then(|m| m.databases.get(self.selected_model_db_idx))
            .map(|d| d.schemas.iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        self.selected_model_schema_idx = 0;
        let labels: Vec<SharedString> = self
            .model_schemas
            .iter()
            .map(|s| {
                if s.is_empty() {
                    SharedString::from("(default)")
                } else {
                    SharedString::from(s.clone())
                }
            })
            .collect();
        let sel = (!labels.is_empty()).then_some(IndexPath::default().row(0));
        self.model_schema_select.update(cx, |s, cx| {
            s.set_items(labels, window, cx);
            s.set_selected_index(sel, window, cx);
        });
    }

    fn sync_connection_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conn) = self.selected_connection().cloned() else {
            self.db_list.clear();
            self.selected_db = None;
            self.schema_list.clear();
            self.selected_schema = None;
            self.has_schemas = false;
            return;
        };
        let dialect = DriverRegistry::dialect(cx, &conn.driver);
        self.has_schemas = dialect.as_ref().is_some_and(|d| d.features().has_schemas);
        let state = Sessions::global(cx).read(cx).state(&conn.id).clone();
        match state {
            ConnState::Open { databases, .. } => {
                self.db_list = databases;
                if self
                    .selected_db
                    .as_ref()
                    .is_none_or(|cur| !self.db_list.contains(cur))
                {
                    self.selected_db = self.db_list.first().cloned();
                }
                let labels: Vec<SharedString> = self
                    .db_list
                    .iter()
                    .cloned()
                    .map(SharedString::from)
                    .collect();
                let sel = self
                    .selected_db
                    .as_ref()
                    .and_then(|d| self.db_list.iter().position(|x| x == d))
                    .map(|r| IndexPath::default().row(r));
                self.db_select.update(cx, |s, cx| {
                    s.set_items(labels, window, cx);
                    s.set_selected_index(sel, window, cx);
                });
                self.load_schemas(window, cx);
            }
            _ => {
                self.db_list.clear();
                self.selected_db = None;
                self.schema_list.clear();
                self.selected_schema = None;
                self.db_select.update(cx, |s, cx| {
                    s.set_items(Vec::<SharedString>::new(), window, cx)
                });
                self.schema_select.update(cx, |s, cx| {
                    s.set_items(Vec::<SharedString>::new(), window, cx)
                });
            }
        }
    }

    fn load_schemas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_schemas {
            self.schema_list.clear();
            self.selected_schema = None;
            self.schemas_loading = false;
            return;
        }
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let Some(db) = self.selected_db.clone() else {
            return;
        };
        let Some(job) = Sessions::global(cx)
            .read(cx)
            .run_rel(&conn.id, Some(&db), move |r| {
                Box::pin(async move { r.list_schemas().await })
            })
        else {
            return;
        };
        self.schemas_loading = true;
        cx.spawn_in(window, async move |this, cx| {
            let res = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.schemas_loading = false;
                if let Ok(Ok(list)) = res {
                    this.schema_list = list;
                    if this
                        .selected_schema
                        .as_ref()
                        .is_none_or(|cur| !this.schema_list.contains(cur))
                    {
                        this.selected_schema = this
                            .schema_list
                            .iter()
                            .find(|s| s == &"public")
                            .cloned()
                            .or_else(|| this.schema_list.first().cloned());
                    }
                    let labels: Vec<SharedString> = this
                        .schema_list
                        .iter()
                        .cloned()
                        .map(SharedString::from)
                        .collect();
                    let sel = this
                        .selected_schema
                        .as_ref()
                        .and_then(|s| this.schema_list.iter().position(|x| x == s))
                        .map(|r| IndexPath::default().row(r));
                    this.schema_select.update(cx, |s, cx| {
                        s.set_items(labels, window, cx);
                        s.set_selected_index(sel, window, cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_options_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialect = self.active_dialect(cx);
        let initial = self.options.clone();
        let parent_view = cx.entity().downgrade();
        let opts_view = cx.new(|cx| CompareOptionsDialog::new(initial, dialect, window, cx));
        let watch = opts_view.clone();
        window.open_dialog(cx, move |dialog, window, _| {
            let parent_view = parent_view.clone();
            let watch_ok = watch.clone();
            let footer = h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("sync-opt-cancel")
                        .outline()
                        .label(t!("er.workspace.cancel").to_string())
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    Button::new("sync-opt-ok")
                        .primary()
                        .label(t!("er.workspace.ok").to_string())
                        .on_click(move |_, window, cx| {
                            let next = watch_ok.read(cx).opts.clone();
                            let _ = parent_view.update(cx, |this, cx| {
                                this.options = next;
                                cx.notify();
                            });
                            window.close_dialog(cx);
                        }),
                );
            dialog
                .w(tokens::model::SYNC_OPTIONS_WIDTH.to_pixels(window.rem_size()))
                .title(t!("er.sync.options_title").to_string())
                .footer(footer)
                .child(opts_view.clone())
        });
    }

    fn browse_external_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.external_ws_input.update(cx, |inp, cx| {
                    inp.set_value(path.to_string_lossy().to_string(), window, cx);
                });
                this.general_error = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn start_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.general_error = None;
        self.compare_error = None;
        self.baseline_changes.clear();
        self.exec_logs.clear();
        self.exec_summary = None;
        self.apply_logs.clear();
        self.apply_summary = None;
        self.apply_removed_diagrams.clear();
        self.deploy_done = false;

        if self.mode == SyncMode::CompareWorkspaces {
            let ref_doc = match self.ref_ws_source {
                RefWorkspaceSource::Existing => {
                    let Some(choice) = self.existing_workspaces.get(self.selected_ref_ws_idx)
                    else {
                        self.general_error = Some(t!("er.sync.err_no_ref_ws").to_string());
                        cx.notify();
                        return;
                    };
                    if let Some(panel) = &choice.open_panel {
                        panel.read(cx).store().read(cx).doc.clone()
                    } else if let Some(path) = &choice.path {
                        match load_workspace(path) {
                            Ok(doc) => doc,
                            Err(err) => {
                                self.general_error = Some(err.to_string());
                                cx.notify();
                                return;
                            }
                        }
                    } else {
                        return;
                    }
                }
                RefWorkspaceSource::External => {
                    let raw = self.external_ws_input.read(cx).value().trim().to_string();
                    if raw.is_empty() {
                        self.general_error = Some(t!("er.sync.err_no_ref_ws").to_string());
                        cx.notify();
                        return;
                    }
                    match load_workspace(&PathBuf::from(raw)) {
                        Ok(doc) => doc,
                        Err(err) => {
                            self.general_error = Some(err.to_string());
                            cx.notify();
                            return;
                        }
                    }
                }
            };

            let current_doc = self.panel.read(cx).store().read(cx).doc.clone();
            let plan = diff_workspaces(&ref_doc, &current_doc, &self.options, |drv| {
                DriverRegistry::dialect(cx, drv)
            });
            self.reference_ws_doc = Some(ref_doc);
            self.plan = plan;
            self.selected_item_key = self.plan.items.first().map(|i| i.key.clone());
            self.step = WizardStep::CompareResult;
            cx.notify();
            return;
        }

        let Some(conn) = self.selected_connection().cloned() else {
            self.general_error = Some(t!("er.reverse.err_no_connection").to_string());
            cx.notify();
            return;
        };
        if !Sessions::global(cx).read(cx).state(&conn.id).is_open() {
            self.waiting_conn_id = Some(conn.id.clone());
            window.dispatch_action(Box::new(OpenConnectionId { id: conn.id.into() }), cx);
            cx.notify();
            return;
        }
        let Some(db) = self.selected_db.clone() else {
            self.general_error = Some(t!("er.reverse.err_no_database").to_string());
            cx.notify();
            return;
        };
        if self.has_schemas && self.selected_schema.is_none() {
            self.general_error = Some(t!("er.reverse.err_no_schema").to_string());
            cx.notify();
            return;
        }
        let Some(model) = self.physical_models.get(self.selected_model_idx).cloned() else {
            self.general_error = Some(t!("er.sync.err_no_physical_models").to_string());
            cx.notify();
            return;
        };

        let model_db = self
            .model_dbs
            .get(self.selected_model_db_idx)
            .cloned()
            .unwrap_or_default();
        let model_schema = self
            .model_schemas
            .get(self.selected_model_schema_idx)
            .cloned()
            .unwrap_or_default();
        let scope = Scope::new(&conn.id, db, self.selected_schema.clone());
        let dialect = DriverRegistry::dialect(cx, &conn.driver);
        let model_snap =
            CatalogSnapshot::from_model(&model, &model_db, &model_schema, dialect.as_deref());

        let scope_for_job = scope.clone();
        let db_for_rel = scope.database.clone();
        let Some(job) =
            Sessions::global(cx)
                .read(cx)
                .run_rel(&conn.id, Some(&db_for_rel), move |r| {
                    Box::pin(async move {
                        let live = CatalogSnapshot::load_live(r, &scope_for_job, false).await?;
                        let occupied = load_occupied_tables(r, &scope_for_job).await;
                        Ok::<_, naviduck_db::DbError>((live, occupied))
                    })
                })
        else {
            self.general_error = Some(t!("er.reverse.err_not_open").to_string());
            cx.notify();
            return;
        };

        self.compare_gen = self.compare_gen.wrapping_add(1);
        let compare_gen_id = self.compare_gen;
        self.step = WizardStep::Comparing;
        self.loaded_scope = Some(scope.clone());
        self.loaded_dialect = dialect.clone();

        let mode = self.mode;
        let opts = self.options.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let res = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.compare_gen != compare_gen_id || this.step != WizardStep::Comparing {
                    return;
                }
                match res {
                    Ok(Ok((live_snap, occupied))) => {
                        let plan = match mode {
                            SyncMode::ModelToDatabase => diff_snapshots(
                                mode,
                                &model_snap,
                                &live_snap,
                                &scope,
                                dialect.as_deref(),
                                &opts,
                                &occupied,
                            ),
                            SyncMode::DatabaseToModel => diff_snapshots(
                                mode,
                                &live_snap,
                                &model_snap,
                                &scope,
                                dialect.as_deref(),
                                &opts,
                                &occupied,
                            ),
                            SyncMode::CompareWorkspaces => return,
                        };
                        this.plan = plan;
                        this.selected_item_key = this.plan.items.first().map(|i| i.key.clone());
                        this.step = WizardStep::CompareResult;
                    }
                    Ok(Err(err)) => {
                        this.compare_error = Some(err.to_string());
                    }
                    Err(_) => {
                        this.compare_error = Some(t!("er.sync.err_compare_failed").to_string());
                    }
                }
                cx.notify();
            });
        });
        self._compare_task = Some(task);
        cx.notify();
    }

    fn toggle_item_checked(&mut self, key: &str, checked: bool, cx: &mut Context<Self>) {
        if let Some(item) = self.plan.items.iter_mut().find(|i| i.key == key) {
            if item.op == DiffOp::Same || item.parse_error.is_some() {
                return;
            }
            item.selected = checked;
            self.plan.steps =
                rebuild_deployment_steps(&self.plan.items, self.loaded_dialect.as_deref());
            cx.notify();
        }
    }

    fn filtered_items(&self) -> Vec<&DiffItem> {
        self.plan
            .items
            .iter()
            .filter(|it| match self.filter {
                FilterMode::All => true,
                FilterMode::WithDifference => it.op != DiffOp::Same,
                FilterMode::ToAdd => it.op == DiffOp::Create,
                FilterMode::ToUpdate => it.op == DiffOp::Modify,
                FilterMode::ToDelete => it.op == DiffOp::Delete,
            })
            .collect()
    }

    fn selected_item(&self) -> Option<&DiffItem> {
        self.selected_item_key
            .as_ref()
            .and_then(|k| self.plan.items.iter().find(|i| &i.key == k))
            .or_else(|| self.plan.items.first())
    }

    fn move_step(&mut self, ix: usize, delta: isize, cx: &mut Context<Self>) {
        let len = self.plan.steps.len();
        let next = ix as isize + delta;
        if next < 0 || next as usize >= len {
            return;
        }
        self.plan.steps.swap(ix, next as usize);
        cx.notify();
    }

    fn open_script_in_query_editor(&self, window: &mut Window, cx: &mut App) {
        let sql = self.full_deployment_sql();
        let scope = self.loaded_scope.clone();
        window.dispatch_action(
            Box::new(OpenQueryDraft {
                connection: scope
                    .as_ref()
                    .map(|s| s.connection.clone())
                    .unwrap_or_default()
                    .into(),
                database: scope
                    .as_ref()
                    .map(|s| s.database.clone())
                    .unwrap_or_default()
                    .into(),
                schema: scope
                    .as_ref()
                    .and_then(|s| s.schema.clone().map(Into::into)),
                sql: sql.into(),
            }),
            cx,
        );
    }

    fn full_deployment_sql(&self) -> String {
        if self.plan.steps.is_empty() {
            return String::new();
        }
        self.plan
            .steps
            .iter()
            .map(|s| format!("{};", s.sql.trim().trim_end_matches(';')))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn start_deployment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.loaded_scope.clone() else {
            return;
        };
        let items = self.plan.items.clone();
        let steps = self.plan.steps.clone();
        let opts = self.options.clone();
        let continue_on_error = self.continue_on_error;
        let conn_id = scope.connection.clone();

        let db_for_op = scope.database.clone();
        let Some(job) =
            Sessions::global(cx)
                .read(cx)
                .run_operation_rel(&conn_id, Some(&db_for_op), move |r| {
                    Box::pin(async move {
                        verify_and_execute_deployment(
                            r,
                            &scope,
                            &items,
                            &steps,
                            &opts,
                            continue_on_error,
                        )
                        .await
                    })
                })
        else {
            self.general_error = Some(t!("er.reverse.err_not_open").to_string());
            cx.notify();
            return;
        };

        self.deploy_running = true;
        self.baseline_changes.clear();
        self.exec_logs.clear();
        self.exec_summary = None;

        cx.spawn_in(window, async move |this, cx| {
            let res = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.deploy_running = false;
                match res {
                    Ok(Ok(ExecuteReport::ConcurrentBaselineMismatch(changes))) => {
                        this.baseline_changes = changes;
                    }
                    Ok(Ok(ExecuteReport::Completed {
                        logs,
                        succeeded,
                        failed,
                        rolled_back,
                        stopped_early,
                    })) => {
                        this.exec_logs = logs;
                        this.exec_summary = Some((succeeded, failed, rolled_back, stopped_early));
                        this.deploy_done = true;
                        if succeeded > 0 {
                            Workspace::global(cx).update(cx, |ws, cx| {
                                ws.database_changed(conn_id.clone(), cx);
                            });
                        }
                    }
                    Ok(Err(err)) => {
                        this.exec_logs.push(ExecutionLogEntry {
                            sql: String::new(),
                            duration_ms: 0,
                            success: false,
                            error: Some(err.to_string()),
                        });
                        this.exec_summary = Some((0, 1, false, true));
                        this.deploy_done = true;
                    }
                    Err(_) => {
                        this.exec_logs.push(ExecutionLogEntry {
                            sql: String::new(),
                            duration_ms: 0,
                            success: false,
                            error: Some(t!("er.sync.err_deploy_failed").to_string()),
                        });
                        this.exec_summary = Some((0, 1, false, true));
                        this.deploy_done = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_to_current_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let checked_count = self
            .plan
            .items
            .iter()
            .filter(|i| i.selected && i.op != DiffOp::Same && i.parse_error.is_none())
            .count();
        if checked_count == 0 {
            return;
        }
        let this_entity = cx.entity().downgrade();
        let confirm_apply = move |cx: &mut App| {
            let _ = this_entity.update(cx, |this, cx| {
                let fixed_model_id = if this.mode == SyncMode::DatabaseToModel {
                    this.physical_models
                        .get(this.selected_model_idx)
                        .map(|m| m.id)
                } else {
                    None
                };
                let case_sensitive = this
                    .options
                    .is_case_sensitive(this.loaded_dialect.as_deref());
                let items = this.plan.items.clone();
                let ref_ws = this.reference_ws_doc.clone();
                let mut report_out = None;
                let store = this.panel.read(cx).store().clone();
                store.update(cx, |store, cx| {
                    store.mutate(cx, |doc| {
                        let report = apply_diff_items_to_workspace(
                            doc,
                            ref_ws.as_ref(),
                            fixed_model_id,
                            &items,
                            case_sensitive,
                        );
                        let changed = report.applied_count > 0;
                        report_out = Some(report);
                        changed
                    });
                });
                if let Some(report) = report_out {
                    this.apply_logs = report.entries;
                    this.apply_summary = Some((
                        report.applied_count,
                        report.skipped_count,
                        report.failed_count,
                    ));
                    this.apply_removed_diagrams = report.removed_from_diagrams;
                    this.deploy_done = true;
                }
                cx.notify();
            });
        };

        if self.mode == SyncMode::CompareWorkspaces {
            let confirm_apply = Rc::new(confirm_apply);
            window.open_alert_dialog(cx, move |alert, _, _| {
                let confirm_apply = confirm_apply.clone();
                alert
                    .title(t!("er.sync.confirm_apply_title").to_string())
                    .description(
                        t!("er.sync.confirm_apply_body", count = checked_count).to_string(),
                    )
                    .ok_text(t!("er.sync.apply_changes").to_string())
                    .cancel_text(t!("er.workspace.cancel").to_string())
                    .on_ok(move |_, _, cx| {
                        confirm_apply(cx);
                        true
                    })
            });
        } else {
            confirm_apply(cx);
        }
    }

    fn render_header(&self, p: &naviduck_ui::tokens::Palette) -> impl IntoElement {
        let step_titles = match self.mode {
            SyncMode::ModelToDatabase => vec![
                t!("er.sync.step_general").to_string(),
                t!("er.sync.step_compare").to_string(),
                t!("er.sync.step_results").to_string(),
                t!("er.sync.step_deploy").to_string(),
            ],
            SyncMode::DatabaseToModel | SyncMode::CompareWorkspaces => vec![
                t!("er.sync.step_general").to_string(),
                t!("er.sync.step_compare").to_string(),
                t!("er.sync.step_results").to_string(),
            ],
        };
        let cur = self.step as usize;
        h_flex()
            .h(tokens::model::WIZARD_HEADER_HEIGHT.rems())
            .px_4()
            .gap_4()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(p.separator)
            .bg(p.fill_tertiary)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(lucide("arrow-left-right").text_color(p.icon_blue))
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .text_color(p.label)
                            .child(match self.mode {
                                SyncMode::ModelToDatabase => {
                                    t!("er.sync.title_model_to_db").to_string()
                                }
                                SyncMode::DatabaseToModel => {
                                    t!("er.sync.title_db_to_model").to_string()
                                }
                                SyncMode::CompareWorkspaces => {
                                    t!("er.sync.title_compare_ws").to_string()
                                }
                            }),
                    ),
            )
            .child(h_flex().gap_3().items_center().children(
                step_titles.into_iter().enumerate().map(|(ix, lbl)| {
                    let active = ix == cur;
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(if active { p.accent } else { p.separator })
                                .bg(if active { p.selection } else { p.fill_tertiary })
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(if active {
                                    p.selection_text
                                } else {
                                    p.label_secondary
                                })
                                .child(format!("{}", ix + 1)),
                        )
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(if active { p.label } else { p.label_secondary })
                                .child(lbl),
                        )
                }),
            ))
    }

    fn render_step1(
        &mut self,
        p: &naviduck_ui::tokens::Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if self.mode == SyncMode::CompareWorkspaces {
            let cur_ws_name = self.panel.read(cx).store().read(cx).doc.name.clone();
            let selected_radio = if self.ref_ws_source == RefWorkspaceSource::Existing {
                0
            } else {
                1
            };
            return v_flex()
                .flex_1()
                .gap_3()
                .child(
                    v_flex()
                        .p_3()
                        .gap_3()
                        .rounded_md()
                        .border_1()
                        .border_color(p.separator)
                        .bg(p.control_bg)
                        .child(heading(t!("er.sync.reference_ws_section").to_string()))
                        .child(
                            RadioGroup::horizontal("sync-ref-ws-mode")
                                .selected_index(Some(selected_radio))
                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                    this.ref_ws_source = if *ix == 1 {
                                        RefWorkspaceSource::External
                                    } else {
                                        RefWorkspaceSource::Existing
                                    };
                                    this.general_error = None;
                                    cx.notify();
                                }))
                                .child(t!("er.sync.existing_ws").to_string())
                                .child(t!("er.sync.external_ws").to_string()),
                        )
                        .when(self.ref_ws_source == RefWorkspaceSource::Existing, |col| {
                            col.child(
                                FormRow::new(
                                    t!("er.sync.reference_ws").to_string(),
                                    Select::new(&self.ref_ws_select)
                                        .id("sync-ref-ws-select")
                                        .small()
                                        .w_full(),
                                )
                                .hug_label(),
                            )
                        })
                        .when(self.ref_ws_source == RefWorkspaceSource::External, |col| {
                            col.child(
                                FormRow::new(
                                    t!("er.sync.external_ws_path").to_string(),
                                    h_flex()
                                        .gap_2()
                                        .w_full()
                                        .min_w_0()
                                        .child(
                                            Input::new(&self.external_ws_input)
                                                .id("sync-ref-ws-path")
                                                .small()
                                                .flex_1()
                                                .min_w_0(),
                                        )
                                        .child(
                                            Button::new("sync-ref-ws-browse")
                                                .xsmall()
                                                .outline()
                                                .label("…")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.browse_external_workspace(window, cx);
                                                })),
                                        ),
                                )
                                .hug_label(),
                            )
                        }),
                )
                .child(
                    v_flex()
                        .p_3()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.separator)
                        .bg(p.control_bg)
                        .child(heading(t!("er.sync.target_ws_section").to_string()))
                        .child(
                            FormRow::new(
                                t!("er.sync.current_ws").to_string(),
                                div()
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_BODY.rems())
                                    .text_color(p.label)
                                    .child(truncated("sync-cur-ws-name", cur_ws_name)),
                            )
                            .hug_label(),
                        ),
                )
                .when_some(self.general_error.as_ref(), |col, err| {
                    col.child(Alert::error("sync-general-err", err.clone()))
                })
                .into_any_element();
        }

        let model_card = v_flex()
            .flex_1()
            .min_w_0()
            .p_3()
            .gap_3()
            .rounded_md()
            .border_1()
            .border_color(p.separator)
            .bg(p.control_bg)
            .child(heading(if self.mode == SyncMode::ModelToDatabase {
                t!("er.reverse.source_section").to_string()
            } else {
                t!("er.reverse.target_section").to_string()
            }))
            .child(
                FormRow::new(
                    t!("er.reverse.target_model").to_string(),
                    Select::new(&self.model_select)
                        .id("sync-model-select")
                        .small()
                        .w_full(),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("er.reverse.database").to_string(),
                    Select::new(&self.model_db_select)
                        .id("sync-model-db")
                        .small()
                        .w_full(),
                )
                .hug_label(),
            )
            .when(self.model_schemas.iter().any(|s| !s.is_empty()), |col| {
                col.child(
                    FormRow::new(
                        t!("er.reverse.schema").to_string(),
                        Select::new(&self.model_schema_select)
                            .id("sync-model-schema")
                            .small()
                            .w_full(),
                    )
                    .hug_label(),
                )
            });

        let db_card = v_flex()
            .flex_1()
            .min_w_0()
            .p_3()
            .gap_3()
            .rounded_md()
            .border_1()
            .border_color(p.separator)
            .bg(p.control_bg)
            .child(heading(if self.mode == SyncMode::ModelToDatabase {
                t!("er.reverse.target_section").to_string()
            } else {
                t!("er.reverse.source_section").to_string()
            }))
            .child(
                FormRow::new(
                    t!("er.reverse.connection").to_string(),
                    Select::new(&self.conn_select)
                        .id("sync-conn-select")
                        .small()
                        .w_full(),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("er.reverse.database").to_string(),
                    Select::new(&self.db_select)
                        .id("sync-db-select")
                        .small()
                        .w_full(),
                )
                .hug_label(),
            )
            .when(self.has_schemas, |col| {
                col.child(
                    FormRow::new(
                        t!("er.reverse.schema").to_string(),
                        Select::new(&self.schema_select)
                            .id("sync-schema-select")
                            .small()
                            .w_full(),
                    )
                    .hug_label(),
                )
            });

        let (left, right) = match self.mode {
            SyncMode::ModelToDatabase => (model_card, db_card),
            SyncMode::DatabaseToModel => (db_card, model_card),
            SyncMode::CompareWorkspaces => unreachable!(),
        };

        v_flex()
            .flex_1()
            .gap_3()
            .child(h_flex().gap_4().items_stretch().child(left).child(right))
            .when(
                self.waiting_conn_id.is_some() || self.schemas_loading,
                |col| {
                    col.child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Progress::new("sync-conn-prog").value(50.0))
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("er.reverse.connecting").to_string()),
                            ),
                    )
                },
            )
            .when_some(self.general_error.as_ref(), |col, err| {
                col.child(Alert::error("sync-general-err", err.clone()))
            })
            .into_any_element()
    }

    fn render_step2(&self, p: &naviduck_ui::tokens::Palette) -> impl IntoElement {
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .when_none(&self.compare_error, |col| {
                col.child(
                    div()
                        .w(tokens::form::FIELD_WIDTH.rems())
                        .child(Progress::new("sync-compare-progress").value(50.0)),
                )
                .child(
                    div()
                        .text_size(tokens::font::SIZE_BODY.rems())
                        .text_color(p.label_secondary)
                        .child(t!("er.sync.comparing").to_string()),
                )
            })
            .when_some(self.compare_error.as_ref(), |col, err| {
                col.child(Alert::error("sync-compare-error", err.clone()))
            })
    }

    fn render_step3(
        &mut self,
        p: &naviduck_ui::tokens::Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let filtered = self.filtered_items();
        let mut groups: BTreeMap<String, Vec<DiffItem>> = BTreeMap::new();
        for it in filtered {
            let group_key = match self.group_by {
                GroupByMode::ObjectType => match it.kind {
                    SyncObjectKind::Table => format!("0:{}", t!("er.model.cat_tables")),
                    SyncObjectKind::View => format!("1:{}", t!("er.model.cat_views")),
                    SyncObjectKind::Function => format!("2:{}", t!("er.reverse.functions")),
                    SyncObjectKind::Procedure => format!("3:{}", t!("er.reverse.procedures")),
                },
                GroupByMode::Operation => match it.op {
                    DiffOp::Create => format!("0:{}", t!("er.sync.op_create")),
                    DiffOp::Modify => format!("1:{}", t!("er.sync.op_modify")),
                    DiffOp::Delete => format!("2:{}", t!("er.sync.op_delete")),
                    DiffOp::Same => format!("3:{}", t!("er.sync.op_same")),
                },
            };
            groups.entry(group_key).or_default().push(it.clone());
        }

        let selected = self.selected_item().cloned();
        let script_text = if self.mode == SyncMode::CompareWorkspaces {
            selected
                .as_ref()
                .map(|s| s.source_ddl.clone())
                .unwrap_or_default()
        } else {
            self.full_deployment_sql()
        };

        let mut tree_rows = Vec::new();
        let mut row_idx = 0usize;
        for (gkey, items) in groups {
            let g_label = gkey
                .split_once(':')
                .map_or(gkey.as_str(), |(_, l)| l)
                .to_string();
            let collapsed = self.collapsed_groups.contains(&gkey);
            let gkey_click = gkey.clone();
            tree_rows.push(
                h_flex()
                    .id(("sync-grp", row_idx))
                    .h(tokens::model::IMPORT_TREE_HEADER_HEIGHT.rems())
                    .px_2()
                    .gap_2()
                    .items_center()
                    .bg(p.fill_tertiary)
                    .border_b_1()
                    .border_color(p.separator)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed_groups.remove(&gkey_click) {
                            this.collapsed_groups.insert(gkey_click.clone());
                        }
                        cx.notify();
                    }))
                    .child(lucide(if collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    }))
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label)
                            .child(format!("{g_label} ({})", items.len())),
                    )
                    .into_any_element(),
            );
            row_idx += 1;
            if collapsed {
                continue;
            }

            for item in items {
                let is_selected = self.selected_item_key.as_ref() == Some(&item.key);
                let expanded = self.expanded_tables.contains(&item.key);
                let has_sub = !item.sub_diffs.is_empty();
                let key_sel = item.key.clone();
                let key_chk = item.key.clone();
                let key_exp = item.key.clone();

                let (op_icon, op_color, op_label) = match item.op {
                    DiffOp::Create => ("plus", p.success, t!("er.sync.op_create").to_string()),
                    DiffOp::Modify => {
                        ("pencil", p.icon_orange, t!("er.sync.op_modify").to_string())
                    }
                    DiffOp::Delete => ("minus", p.danger, t!("er.sync.op_delete").to_string()),
                    DiffOp::Same => (
                        "check",
                        p.label_secondary,
                        t!("er.sync.op_same").to_string(),
                    ),
                };
                let left_name = if item.op == DiffOp::Delete {
                    String::new()
                } else {
                    item.name.clone()
                };
                let right_name = if item.op == DiffOp::Create {
                    String::new()
                } else {
                    item.name.clone()
                };

                tree_rows.push(
                    h_flex()
                        .id(("sync-row", row_idx))
                        .test_support()
                        .h(tokens::model::COMPARE_ROW_HEIGHT.rems())
                        .px_2()
                        .gap_2()
                        .items_center()
                        .bg(if is_selected {
                            p.row_selected
                        } else {
                            p.control_bg
                        })
                        .border_b_1()
                        .border_color(p.grid_line)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_item_key = Some(key_sel.clone());
                            cx.notify();
                        }))
                        .child(
                            Checkbox::new(("sync-chk", row_idx))
                                .disabled(item.op == DiffOp::Same || item.parse_error.is_some())
                                .checked(item.selected)
                                .on_click(cx.listener(move |this, v, _, cx| {
                                    this.toggle_item_checked(&key_chk, *v, cx);
                                })),
                        )
                        .child(if has_sub {
                            div()
                                .id(("sync-exp", row_idx))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.expanded_tables.remove(&key_exp) {
                                        this.expanded_tables.insert(key_exp.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(lucide(if expanded {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                }))
                                .into_any_element()
                        } else {
                            div().w(tokens::Pt(14.).rems()).into_any_element()
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(tokens::font::SIZE_BODY.rems())
                                .text_color(p.label)
                                .child(truncated(("sync-left", row_idx), left_name)),
                        )
                        .child(
                            h_flex()
                                .w(tokens::Pt(90.).rems())
                                .gap_1()
                                .items_center()
                                .justify_center()
                                .child(lucide(op_icon).text_color(op_color))
                                .child(
                                    div()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(op_color)
                                        .child(op_label),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(tokens::font::SIZE_BODY.rems())
                                .text_color(p.label)
                                .child(truncated(("sync-right", row_idx), right_name)),
                        )
                        .into_any_element(),
                );
                row_idx += 1;

                if expanded {
                    for (sub_ix, sub) in item.sub_diffs.iter().enumerate() {
                        let sub_color = match sub.op {
                            SubDiffOp::Added => p.success,
                            SubDiffOp::Removed => p.danger,
                            SubDiffOp::Changed => p.icon_orange,
                        };
                        tree_rows.push(
                            h_flex()
                                .h(tokens::model::IMPORT_TREE_ROW_HEIGHT.rems())
                                .pl_8()
                                .pr_2()
                                .gap_2()
                                .items_center()
                                .bg(p.row_alt)
                                .border_b_1()
                                .border_color(p.grid_line)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(sub_color)
                                        .child(truncated(
                                            ("sync-sub-src", row_idx * 100 + sub_ix),
                                            format!("{}: {}", sub.label, sub.source_detail),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(p.label_secondary)
                                        .child(truncated(
                                            ("sync-sub-tgt", row_idx * 100 + sub_ix),
                                            sub.target_detail.clone(),
                                        )),
                                )
                                .into_any_element(),
                        );
                    }
                }
            }
        }

        let script_tab_label = if self.mode == SyncMode::CompareWorkspaces {
            t!("er.sync.tab_ref_script").to_string()
        } else {
            t!("er.sync.tab_deploy_script").to_string()
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .when_some(self.apply_summary, |col, (applied, skipped, failed)| {
                col.child(Alert::info(
                    "sync-apply-summary",
                    t!(
                        "er.sync.apply_done",
                        applied = applied,
                        skipped = skipped,
                        failed = failed
                    )
                    .to_string(),
                ))
            })
            .when(!self.apply_removed_diagrams.is_empty(), |col| {
                let msg = self
                    .apply_removed_diagrams
                    .iter()
                    .map(|(obj, diags)| format!("{obj} ({})", diags.join(", ")))
                    .collect::<Vec<_>>()
                    .join("; ");
                col.child(Alert::info(
                    "sync-apply-diagram-cleanup",
                    t!("er.sync.diagram_cleanup_info", details = msg).to_string(),
                ))
            })
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div().w(tokens::Pt(170.).rems()).child(
                                    Select::new(&self.group_select).id("sync-group-by").small(),
                                ),
                            )
                            .child(
                                div().w(tokens::Pt(210.).rems()).child(
                                    Select::new(&self.filter_select).id("sync-filter").small(),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("sync-select-all")
                                    .xsmall()
                                    .outline()
                                    .label(t!("er.reverse.select_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        for it in &mut this.plan.items {
                                            if it.op != DiffOp::Same && it.parse_error.is_none() {
                                                it.selected = true;
                                            }
                                        }
                                        this.plan.steps = rebuild_deployment_steps(
                                            &this.plan.items,
                                            this.loaded_dialect.as_deref(),
                                        );
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("sync-deselect-all")
                                    .xsmall()
                                    .outline()
                                    .label(t!("er.reverse.deselect_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        for it in &mut this.plan.items {
                                            it.selected = false;
                                        }
                                        this.plan.steps.clear();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .child(
                        h_flex()
                            .h(tokens::model::IMPORT_TREE_HEADER_HEIGHT.rems())
                            .px_2()
                            .gap_2()
                            .items_center()
                            .border_b_1()
                            .border_color(p.separator)
                            .bg(p.fill_tertiary)
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("er.sync.col_referenced").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::Pt(90.).rems())
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("er.sync.col_diff").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("er.sync.col_current").to_string()),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .children(tree_rows),
                    ),
            )
            .child(
                TabBar::new("sync-lower-tabs")
                    .selected_index(if self.lower_tab == LowerTab::DdlComparison {
                        0
                    } else {
                        1
                    })
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.lower_tab = if *ix == 0 {
                            LowerTab::DdlComparison
                        } else {
                            LowerTab::Script
                        };
                        cx.notify();
                    }))
                    .child(Tab::new().label(t!("er.sync.tab_ddl_compare").to_string()))
                    .child(Tab::new().label(script_tab_label)),
            )
            .child(if self.lower_tab == LowerTab::DdlComparison {
                let (left_ddl, right_ddl) = selected
                    .as_ref()
                    .map(|s| (s.source_ddl.as_str(), s.target_ddl.as_str()))
                    .unwrap_or(("", ""));
                render_ddl_diff_pane(left_ddl, right_ddl, p, cx).into_any_element()
            } else {
                div()
                    .h(tokens::model::SYNC_DDL_HEIGHT.rems())
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .overflow_y_scrollbar()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label)
                    .child(if script_text.is_empty() {
                        t!("er.sync.no_script").to_string()
                    } else {
                        script_text
                    })
                    .into_any_element()
            })
            .into_any_element()
    }

    fn render_step4(
        &mut self,
        p: &naviduck_ui::tokens::Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total_steps = self.plan.steps.len();
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .when(!self.baseline_changes.is_empty(), |col| {
                let list = self
                    .baseline_changes
                    .iter()
                    .map(|b| format!("• {} ({})", b.name, b.reason))
                    .collect::<Vec<_>>()
                    .join("\n");
                col.child(Alert::warning(
                    "sync-baseline-warning",
                    format!("{}\n{list}", t!("er.sync.concurrent_changed")),
                ))
            })
            .when_some(
                self.exec_summary,
                |col, (succeeded, failed, rolled_back, stopped_early)| {
                    let msg = if rolled_back {
                        t!(
                            "er.sync.exec_rolled_back",
                            succeeded = succeeded,
                            failed = failed
                        )
                        .to_string()
                    } else if stopped_early {
                        t!(
                            "er.sync.exec_stopped_early",
                            succeeded = succeeded,
                            failed = failed
                        )
                        .to_string()
                    } else {
                        t!("er.sync.exec_done", succeeded = succeeded, failed = failed).to_string()
                    };
                    col.child(Alert::info("sync-exec-summary", msg))
                },
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("sync-copy-script")
                                    .xsmall()
                                    .outline()
                                    .icon(lucide("copy"))
                                    .label(t!("er.sync.copy_script").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let sql = this.full_deployment_sql();
                                        cx.write_to_clipboard(ClipboardItem::new_string(sql));
                                        window.push_notification(
                                            t!("er.sync.copied_toast").to_string(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("sync-open-in-query")
                                    .xsmall()
                                    .outline()
                                    .icon(lucide("file-code"))
                                    .label(t!("er.sync.open_in_query").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_script_in_query_editor(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                Checkbox::new("sync-opt-continue-err")
                                    .label(t!("er.sync.continue_on_error").to_string())
                                    .checked(self.continue_on_error)
                                    .on_click(cx.listener(|this, v, _, cx| {
                                        this.continue_on_error = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("sync-opt-include-queries")
                                    .label(t!("er.sync.include_queries_log").to_string())
                                    .checked(self.include_queries_in_log)
                                    .on_click(cx.listener(|this, v, _, cx| {
                                        this.include_queries_in_log = *v;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .overflow_y_scrollbar()
                    .children(self.plan.steps.iter().enumerate().map(|(ix, st)| {
                        h_flex()
                            .p_2()
                            .gap_2()
                            .items_center()
                            .border_b_1()
                            .border_color(p.grid_line)
                            .child(
                                div()
                                    .w(tokens::Pt(24.).rems())
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(format!("{}", ix + 1)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label)
                                    .child(truncated(("sync-step-sql", ix), st.sql.clone())),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new(("sync-step-up", ix))
                                            .xsmall()
                                            .ghost()
                                            .disabled(ix == 0 || self.deploy_running)
                                            .icon(lucide("arrow-up"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_step(ix, -1, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("sync-step-down", ix))
                                            .xsmall()
                                            .ghost()
                                            .disabled(ix + 1 >= total_steps || self.deploy_running)
                                            .icon(lucide("arrow-down"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_step(ix, 1, cx);
                                            })),
                                    ),
                            )
                    })),
            )
            .when(!self.exec_logs.is_empty(), |col| {
                col.child(
                    v_flex()
                        .h(tokens::model::SYNC_DDL_HEIGHT.rems())
                        .p_2()
                        .gap_1()
                        .rounded_md()
                        .border_1()
                        .border_color(p.separator)
                        .bg(p.control_bg)
                        .overflow_y_scrollbar()
                        .children(self.exec_logs.iter().map(|entry| {
                            let color = if entry.success { p.label } else { p.danger };
                            let line = if let Some(err) = &entry.error {
                                if self.include_queries_in_log && !entry.sql.is_empty() {
                                    format!("[ERR] {} — {err}", entry.sql)
                                } else {
                                    format!("[ERR] {err}")
                                }
                            } else if self.include_queries_in_log {
                                format!("[OK {}ms] {}", entry.duration_ms, entry.sql)
                            } else {
                                format!("[OK {}ms]", entry.duration_ms)
                            };
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(color)
                                .child(line)
                        })),
                )
            })
    }

    fn render_footer(
        &mut self,
        p: &naviduck_ui::tokens::Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let checked_changes = self
            .plan
            .items
            .iter()
            .filter(|i| i.selected && i.op != DiffOp::Same && i.parse_error.is_none())
            .count();

        h_flex()
            .h(tokens::model::WIZARD_FOOTER_HEIGHT.rems())
            .px_4()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(p.separator)
            .child(
                h_flex().gap_2().child(
                    Button::new("sync-options-btn")
                        .outline()
                        .disabled(self.step == WizardStep::Comparing || self.deploy_running)
                        .label(t!("er.sync.options_btn").to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_options_dialog(window, cx);
                        })),
                ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .when(self.step != WizardStep::General, |row| {
                        row.child(
                            Button::new("sync-back")
                                .outline()
                                .disabled(self.deploy_running)
                                .label(t!("er.reverse.back").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step = match this.step {
                                        WizardStep::Deployment => WizardStep::CompareResult,
                                        _ => WizardStep::General,
                                    };
                                    cx.notify();
                                })),
                        )
                    })
                    .when(
                        matches!(
                            self.step,
                            WizardStep::CompareResult | WizardStep::Deployment
                        ),
                        |row| {
                            row.child(
                                Button::new("sync-recompare")
                                    .outline()
                                    .disabled(self.deploy_running)
                                    .label(t!("er.sync.recompare").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_compare(window, cx);
                                    })),
                            )
                        },
                    )
                    .child(match self.step {
                        WizardStep::General => Button::new("sync-compare")
                            .primary()
                            .disabled(self.waiting_conn_id.is_some() || self.schemas_loading)
                            .label(t!("er.sync.compare_btn").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_compare(window, cx);
                            })),
                        WizardStep::Comparing => Button::new("sync-cancel-compare")
                            .outline()
                            .label(t!("er.workspace.cancel").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.compare_gen = this.compare_gen.wrapping_add(1);
                                this._compare_task = None;
                                this.step = WizardStep::General;
                                cx.notify();
                            })),
                        WizardStep::CompareResult => match self.mode {
                            SyncMode::ModelToDatabase => Button::new("sync-next")
                                .primary()
                                .disabled(self.plan.steps.is_empty())
                                .label(t!("er.reverse.next").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step = WizardStep::Deployment;
                                    cx.notify();
                                })),
                            SyncMode::DatabaseToModel | SyncMode::CompareWorkspaces => {
                                if self.deploy_done {
                                    Button::new("sync-close")
                                        .primary()
                                        .label(t!("er.reverse.close").to_string())
                                        .on_click(|_, window, cx| window.close_dialog(cx))
                                } else {
                                    Button::new("sync-apply")
                                        .primary()
                                        .disabled(checked_changes == 0)
                                        .label(if self.mode == SyncMode::CompareWorkspaces {
                                            t!("er.sync.apply_changes").to_string()
                                        } else {
                                            t!("er.sync.apply").to_string()
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_to_current_workspace(window, cx);
                                        }))
                                }
                            }
                        },
                        WizardStep::Deployment => {
                            if self.deploy_done {
                                Button::new("sync-close")
                                    .primary()
                                    .label(t!("er.reverse.close").to_string())
                                    .on_click(|_, window, cx| window.close_dialog(cx))
                            } else {
                                Button::new("sync-start")
                                    .primary()
                                    .disabled(self.deploy_running || self.plan.steps.is_empty())
                                    .label(t!("er.reverse.start").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_deployment(window, cx);
                                    }))
                            }
                        }
                    }),
            )
    }
}

impl Render for SyncCompareDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body_h = clamped_sync_body_height(window);

        let body = match self.step {
            WizardStep::General => self.render_step1(&p, cx).into_any_element(),
            WizardStep::Comparing => self.render_step2(&p).into_any_element(),
            WizardStep::CompareResult => self.render_step3(&p, cx).into_any_element(),
            WizardStep::Deployment => self.render_step4(&p, cx).into_any_element(),
        };

        v_flex()
            .w_full()
            .child(self.render_header(&p))
            .child(v_flex().h(body_h).p_4().child(body))
            .child(self.render_footer(&p, cx))
    }
}

fn render_ddl_diff_pane(
    left: &str,
    right: &str,
    p: &naviduck_ui::tokens::Palette,
    cx: &App,
) -> impl IntoElement {
    let mono = cx.theme().mono_font_family.clone();
    let left_lines: Vec<&str> = left.lines().collect();
    let right_lines: Vec<&str> = right.lines().collect();
    let left_set: HashSet<&str> = left_lines.iter().copied().collect();
    let right_set: HashSet<&str> = right_lines.iter().copied().collect();

    let render_side = |lines: Vec<&str>, other: &HashSet<&str>, added_color: gpui_kit::Hsla| {
        v_flex()
            .flex_1()
            .min_w_0()
            .h(tokens::model::SYNC_DDL_HEIGHT.rems())
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(p.separator)
            .bg(p.control_bg)
            .overflow_y_scrollbar()
            .children(lines.into_iter().map(|line| {
                let changed = !line.trim().is_empty() && !other.contains(line);
                div()
                    .w_full()
                    .px_1()
                    .when(changed, |d| d.bg(added_color))
                    .font_family(mono.clone())
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label)
                    .child(line.to_string())
            }))
    };

    h_flex()
        .gap_2()
        .child(render_side(left_lines, &right_set, p.grid_inserted))
        .child(render_side(right_lines, &left_set, p.grid_deleted))
}

fn collect_reference_workspaces(
    current: &Entity<ModelWorkspacePanel>,
    cx: &App,
) -> Vec<ExistingWorkspaceOption> {
    let cur_id = current.read(cx).store().read(cx).doc.id;
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();
    for panel in open_workspace_panels(cx) {
        let doc = &panel.read(cx).store().read(cx).doc;
        if doc.id == cur_id {
            continue;
        }
        seen_ids.insert(doc.id);
        out.push(ExistingWorkspaceOption {
            label: format!("{} (Open)", doc.name),
            path: None,
            open_panel: Some(panel),
        });
    }
    for entry in list_internal_workspaces() {
        if entry.id == cur_id || seen_ids.contains(&entry.id) {
            continue;
        }
        out.push(ExistingWorkspaceOption {
            label: entry.name,
            path: Some(entry.path),
            open_panel: None,
        });
    }
    out
}

struct CompareOptionsDialog {
    opts: CompareOptions,
    dialect: Option<Arc<dyn Dialect>>,
    case_select: Entity<SelectState<Vec<SharedString>>>,
    _sub: Subscription,
}

impl CompareOptionsDialog {
    fn new(
        opts: CompareOptions,
        dialect: Option<Arc<dyn Dialect>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let case_labels: Vec<SharedString> = vec![
            t!("er.sync.case_server_default").to_string().into(),
            t!("er.sync.case_ignore").to_string().into(),
            t!("er.sync.case_respect").to_string().into(),
        ];
        let initial_ix = match opts.identifier_case {
            IdentifierCase::ServerDefault => 0,
            IdentifierCase::Ignore => 1,
            IdentifierCase::Respect => 2,
        };
        let case_select = cx.new(|cx| {
            SelectState::new(
                case_labels,
                Some(IndexPath::default().row(initial_ix)),
                window,
                cx,
            )
        });
        let sub = cx.subscribe(&case_select, |this: &mut Self, state, ev, cx| {
            if let SelectEvent::Confirm(_) = ev
                && let Some(ix) = state.read(cx).selected_index(cx)
            {
                this.opts.identifier_case = match ix.row {
                    1 => IdentifierCase::Ignore,
                    2 => IdentifierCase::Respect,
                    _ => IdentifierCase::ServerDefault,
                };
                cx.notify();
            }
        });
        Self {
            opts,
            dialect,
            case_select,
            _sub: sub,
        }
    }
}

impl Render for CompareOptionsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let f = self.dialect.as_ref().map(|d| d.features());
        let supports_funcs = self
            .dialect
            .as_ref()
            .is_none_or(|d| d.object_kinds().contains(&ObjectKind::Function));
        let supports_excludes = f.is_none_or(|x| x.supports_exclude);
        let supports_partitions = f.is_none_or(|x| x.supports_partitions);
        let supports_charset = f.is_none_or(|x| x.supports_column_charset);
        let supports_cascade = f.is_none_or(|x| x.supports_drop_cascade);

        type CompareOptSetter = Rc<dyn Fn(&mut CompareOptions, bool)>;
        let flag = |id: &'static str,
                    label: String,
                    val: bool,
                    enabled: bool,
                    setter: CompareOptSetter| {
            Checkbox::new(id)
                .disabled(!enabled)
                .label(label)
                .checked(val && enabled)
                .on_click(cx.listener(move |this, v, _, cx| {
                    setter(&mut this.opts, *v);
                    cx.notify();
                }))
        };

        v_flex()
            .gap_3()
            .w_full()
            .child(
                h_flex()
                    .gap_4()
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(flag(
                                "cmp-tables",
                                t!("er.model.cat_tables").to_string(),
                                self.opts.tables,
                                true,
                                Rc::new(|o, v| o.tables = v),
                            ))
                            .child(flag(
                                "cmp-views",
                                t!("er.model.cat_views").to_string(),
                                self.opts.views,
                                true,
                                Rc::new(|o, v| o.views = v),
                            ))
                            .child(flag(
                                "cmp-funcs",
                                t!("er.reverse.functions").to_string(),
                                self.opts.functions,
                                supports_funcs,
                                Rc::new(|o, v| o.functions = v),
                            ))
                            .child(flag(
                                "cmp-pk",
                                t!("er.export_sql.opt_primary_keys").to_string(),
                                self.opts.primary_keys,
                                true,
                                Rc::new(|o, v| o.primary_keys = v),
                            ))
                            .child(flag(
                                "cmp-fk",
                                t!("er.export_sql.opt_foreign_keys").to_string(),
                                self.opts.foreign_keys,
                                true,
                                Rc::new(|o, v| o.foreign_keys = v),
                            ))
                            .child(flag(
                                "cmp-idx",
                                t!("er.export_sql.opt_indexes").to_string(),
                                self.opts.indexes,
                                true,
                                Rc::new(|o, v| o.indexes = v),
                            ))
                            .child(flag(
                                "cmp-uniq",
                                t!("er.export_sql.opt_uniques").to_string(),
                                self.opts.uniques,
                                true,
                                Rc::new(|o, v| o.uniques = v),
                            ))
                            .child(flag(
                                "cmp-chk",
                                t!("er.export_sql.opt_checks").to_string(),
                                self.opts.checks,
                                true,
                                Rc::new(|o, v| o.checks = v),
                            ))
                            .child(flag(
                                "cmp-exc",
                                t!("er.export_sql.opt_excludes").to_string(),
                                self.opts.excludes,
                                supports_excludes,
                                Rc::new(|o, v| o.excludes = v),
                            ))
                            .child(flag(
                                "cmp-trig",
                                t!("er.export_sql.opt_triggers").to_string(),
                                self.opts.triggers,
                                true,
                                Rc::new(|o, v| o.triggers = v),
                            ))
                            .child(flag(
                                "cmp-ai",
                                t!("er.export_sql.opt_auto_increment").to_string(),
                                self.opts.auto_increment,
                                true,
                                Rc::new(|o, v| o.auto_increment = v),
                            )),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(flag(
                                "cmp-charset",
                                t!("er.export_sql.opt_charset").to_string(),
                                self.opts.charset,
                                supports_charset,
                                Rc::new(|o, v| o.charset = v),
                            ))
                            .child(flag(
                                "cmp-coll",
                                t!("er.sync.opt_collation").to_string(),
                                self.opts.collation,
                                true,
                                Rc::new(|o, v| o.collation = v),
                            ))
                            .child(flag(
                                "cmp-def",
                                t!("er.sync.opt_definer").to_string(),
                                self.opts.definer,
                                true,
                                Rc::new(|o, v| o.definer = v),
                            ))
                            .child(flag(
                                "cmp-own",
                                t!("er.sync.opt_owner").to_string(),
                                self.opts.owner,
                                true,
                                Rc::new(|o, v| o.owner = v),
                            ))
                            .child(flag(
                                "cmp-part",
                                t!("er.sync.opt_partitions").to_string(),
                                self.opts.partitions,
                                supports_partitions,
                                Rc::new(|o, v| o.partitions = v),
                            ))
                            .child(flag(
                                "cmp-rules",
                                t!("er.sync.opt_rules").to_string(),
                                self.opts.rules,
                                false,
                                Rc::new(|o, v| o.rules = v),
                            ))
                            .child(flag(
                                "cmp-seq",
                                t!("er.sync.opt_sequences").to_string(),
                                self.opts.sequences,
                                false,
                                Rc::new(|o, v| o.sequences = v),
                            ))
                            .child(flag(
                                "cmp-seqv",
                                t!("er.sync.opt_seq_last_value").to_string(),
                                self.opts.sequence_last_value,
                                false,
                                Rc::new(|o, v| o.sequence_last_value = v),
                            ))
                            .child(flag(
                                "cmp-idv",
                                t!("er.sync.opt_identity_last_value").to_string(),
                                self.opts.identity_last_value,
                                f.is_some_and(|x| x.supports_identity),
                                Rc::new(|o, v| o.identity_last_value = v),
                            ))
                            .child(flag(
                                "cmp-stor",
                                t!("er.sync.opt_storage").to_string(),
                                self.opts.storage,
                                true,
                                Rc::new(|o, v| o.storage = v),
                            ))
                            .child(flag(
                                "cmp-topt",
                                t!("er.sync.opt_table_options").to_string(),
                                self.opts.table_options,
                                true,
                                Rc::new(|o, v| o.table_options = v),
                            )),
                    ),
            )
            .child(flag(
                "cmp-cascade",
                t!("er.sync.opt_use_cascade").to_string(),
                self.opts.use_cascade,
                supports_cascade,
                Rc::new(|o, v| o.use_cascade = v),
            ))
            .child(
                FormRow::new(
                    t!("er.sync.opt_identifier_case").to_string(),
                    Select::new(&self.case_select)
                        .id("sync-opt-case")
                        .small()
                        .w_full(),
                )
                .hug_label(),
            )
    }
}
