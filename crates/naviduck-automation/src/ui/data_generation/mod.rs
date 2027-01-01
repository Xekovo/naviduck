//! Independent 3-step Data Generation wizard window (`F-TOOL-006`, `F-DATA-015`,
//! `816 × 690`, min `655 × 532`, `91-data-generation.md`).

mod dialogs;
mod step2_objects;
mod step3_summary;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _, DropdownButton};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::{OpenConnectionId, OpenDataGeneration};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_automation_core::datagen::{
    DataGenerationConfig, DataGenerationEvent, FkPoolMap, TableGenerationSpec,
    compute_generation_order, load_fk_pools_for_table, load_table_columns_meta, preview_table_rows,
    preview_table_sql, run_data_generation,
};
use naviduck_db::session_exec as sessions;
use naviduck_db::{CancelHandle, Family};
use naviduck_model::datagen::{DataGenerationOptions, DataGenerationProfileData};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{ExportValue, TransferProfile};
use naviduck_session::sessions::{ConnState, Sessions, SessionsEvent};
use naviduck_sql::dialect::Dialect;
use naviduck_transfer_core::profile::{
    ProfileSubdir, list_all_profiles_of_kind, load_profile_from_path_any,
    save_data_generation_profile,
};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::dispatch_in_main_window;
use crate::ui::data_generation::dialogs::{
    open_datagen_options_dialog, open_datagen_order_dialog, open_datagen_sql_preview_dialog,
};
use crate::ui::data_generation::step2_objects::{Step2State, TableActionCb};
use crate::ui::data_generation::step3_summary::{
    DatagenPhase, render_step3_deployment, render_step3_preview,
};
use crate::ui::window_chrome::{
    AutomationWindowKind, AutomationWindowRegistry, StepBadge, automation_window_options,
    nav_action_button, prompt_busy_close, render_window_titlebar, render_wizard_header,
    resolve_relational_scope,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DatagenStep {
    General = 0,
    Objects = 1,
    Preview = 2,
}

/// Opens the independent 3-step Data Generation wizard (`816 × 690`, min `655 × 532`).
pub fn open_data_generation_window(action: OpenDataGeneration, cx: &mut App) {
    if AutomationWindowRegistry::is_opening(AutomationWindowKind::DataGeneration, cx) {
        return;
    }
    AutomationWindowRegistry::begin_opening(AutomationWindowKind::DataGeneration, cx);

    let scope = resolve_relational_scope(action.scope.clone(), cx);
    let prefill_tables = action.tables.clone();
    let options = automation_window_options(
        tokens::transfer::SYNC_WINDOW_WIDTH,
        tokens::transfer::SYNC_WINDOW_HEIGHT,
        tokens::automation::DATAGEN_MIN_WIDTH,
        tokens::automation::DATAGEN_MIN_HEIGHT,
        cx,
    );

    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| DataGenerationWindow::new(scope, prefill_tables, window, cx));
        let watch = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            if !watch.read(cx).is_busy() {
                return true;
            }
            let view_for_close = watch.clone();
            prompt_busy_close(window, cx, move |window, cx| {
                view_for_close.update(cx, |this, cx| this.stop_generation(cx));
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
            });
            false
        });
        view
    });

    cx.spawn(async move |cx| {
        let res = opening.await;
        cx.update(|cx| {
            AutomationWindowRegistry::end_opening(AutomationWindowKind::DataGeneration, cx);
            if let Ok((handle, _)) = res {
                AutomationWindowRegistry::register_window(
                    AutomationWindowKind::DataGeneration,
                    handle,
                    cx,
                );
            }
        });
    })
    .detach();
}

pub(crate) struct DataGenerationWindow {
    step: DatagenStep,
    rel_conn_ids: Vec<String>,
    conn_select: Entity<SelectState<Vec<SharedString>>>,
    db_names: Vec<String>,
    db_select: Entity<SelectState<Vec<SharedString>>>,
    schema_names: Vec<String>,
    schema_select: Entity<SelectState<Vec<SharedString>>>,
    selected_conn_id: Option<String>,
    selected_db: String,
    selected_schema: Option<String>,
    prefill_tables: Vec<String>,
    step2: Entity<Step2State>,
    options: DataGenerationOptions,
    table_order: Vec<String>,
    active_profile_name: Option<String>,
    pending_profile: Option<DataGenerationProfileData>,
    // Step 3 preview state
    preview_seed: u64,
    preview_tables: Vec<String>,
    preview_table_select: Entity<SelectState<Vec<SharedString>>>,
    preview_cols: Vec<String>,
    preview_rows: Vec<Vec<ExportValue>>,
    preview_error: Option<String>,
    // Execution state
    phase: DatagenPhase,
    objects_done: usize,
    objects_total: usize,
    processed_rows: u64,
    transferred_rows: u64,
    errors: u64,
    started_at: Option<Instant>,
    elapsed_ms: u64,
    logs: Vec<SharedString>,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    run_task: Option<Task<()>>,
    load_task: Option<Task<()>>,
    schema_load_task: Option<Task<()>>,
    col_load_tasks: Vec<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DataGenerationWindow {
    fn new(
        initial_scope: Option<Scope>,
        prefill_tables: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rel_conns = list_relational_connections(cx);
        let rel_conn_ids: Vec<String> = rel_conns.iter().map(|(id, _)| id.clone()).collect();
        let conn_labels: Vec<SharedString> = rel_conns
            .iter()
            .map(|(_, label)| label.clone().into())
            .collect();

        let selected_conn_id = initial_scope
            .as_ref()
            .map(|s| s.connection.clone())
            .filter(|id| rel_conn_ids.contains(id))
            .or_else(|| rel_conn_ids.first().cloned());
        let selected_conn_ix = selected_conn_id
            .as_ref()
            .and_then(|id| rel_conn_ids.iter().position(|x| x == id))
            .map(|r| IndexPath::default().row(r));

        let conn_select = cx.new(|cx| SelectState::new(conn_labels, selected_conn_ix, window, cx));
        let db_select = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let schema_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let preview_table_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let step2 = cx.new(|cx| Step2State::new(window, cx));

        let window_handle = window.window_handle();
        let weak_for_sess = cx.entity().downgrade();
        let subs = vec![
            cx.observe(&step2, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &conn_select,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                    if let SelectEvent::Confirm(Some(_)) = ev
                        && let Some(idx) = this.conn_select.read(cx).selected_index(cx)
                        && let Some(cid) = this.rel_conn_ids.get(idx.row).cloned()
                    {
                        this.select_connection(cid, None, None, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &db_select,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                    if let SelectEvent::Confirm(Some(_)) = ev
                        && let Some(idx) = this.db_select.read(cx).selected_index(cx)
                        && let Some(db) = this.db_names.get(idx.row).cloned()
                    {
                        this.select_database(db, None, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &schema_select,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                    if let SelectEvent::Confirm(Some(_)) = ev
                        && let Some(idx) = this.schema_select.read(cx).selected_index(cx)
                        && let Some(sch) = this.schema_names.get(idx.row).cloned()
                    {
                        this.selected_schema = Some(sch);
                        this.reload_tables_for_scope(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &preview_table_select,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, _, cx| {
                    if let SelectEvent::Confirm(Some(_)) = ev {
                        this.refresh_preview_sample(cx);
                    }
                },
            ),
            cx.subscribe(
                &Sessions::global(cx),
                move |this, _, ev: &SessionsEvent, cx| match ev {
                    SessionsEvent::Opened(cid) | SessionsEvent::Closed(cid)
                        if this.selected_conn_id.as_deref() == Some(cid.as_str()) =>
                    {
                        let cid = cid.clone();
                        let wk = weak_for_sess.clone();
                        let h = window_handle;
                        cx.defer(move |cx| {
                            let _ = h.update(cx, |_, window, cx| {
                                let _ = wk.update(cx, |this, cx| {
                                    let db = (!this.selected_db.is_empty())
                                        .then(|| this.selected_db.clone());
                                    let sch = this.selected_schema.clone();
                                    this.select_connection(cid, db, sch, window, cx);
                                });
                            });
                        });
                    }
                    _ => {}
                },
            ),
            cx.on_release(move |this, cx| {
                this.cancel_flag.store(true, Ordering::Relaxed);
                if let Some(handle) = this
                    .cancel_slot
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone()
                {
                    naviduck_db::runtime::spawn(async move {
                        let _ = handle().await;
                    });
                }
                this.run_task = None;
                this.load_task = None;
                this.schema_load_task = None;
                this.col_load_tasks.clear();
                AutomationWindowRegistry::unregister_window(window_handle, cx);
            }),
        ];

        let initial_step = if !prefill_tables.is_empty()
            && initial_scope
                .as_ref()
                .is_some_and(|s| !s.database.is_empty())
        {
            DatagenStep::Objects
        } else {
            DatagenStep::General
        };

        let mut this = Self {
            step: initial_step,
            rel_conn_ids,
            conn_select,
            db_names: Vec::new(),
            db_select,
            schema_names: Vec::new(),
            schema_select,
            selected_conn_id: selected_conn_id.clone(),
            selected_db: initial_scope
                .as_ref()
                .map(|s| s.database.clone())
                .unwrap_or_default(),
            selected_schema: initial_scope.as_ref().and_then(|s| s.schema.clone()),
            prefill_tables,
            step2,
            options: DataGenerationOptions::default(),
            table_order: Vec::new(),
            active_profile_name: None,
            pending_profile: None,
            preview_seed: 0x5EED_2027_0001,
            preview_tables: Vec::new(),
            preview_table_select,
            preview_cols: Vec::new(),
            preview_rows: Vec::new(),
            preview_error: None,
            phase: DatagenPhase::Preview,
            objects_done: 0,
            objects_total: 0,
            processed_rows: 0,
            transferred_rows: 0,
            errors: 0,
            started_at: None,
            elapsed_ms: 0,
            logs: Vec::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            run_task: None,
            load_task: None,
            schema_load_task: None,
            col_load_tasks: Vec::new(),
            _subs: subs,
        };

        if let Some(cid) = selected_conn_id {
            let db = (!this.selected_db.is_empty()).then(|| this.selected_db.clone());
            let sch = this.selected_schema.clone();
            this.select_connection(cid, db, sch, window, cx);
        }
        this
    }

    pub fn is_busy(&self) -> bool {
        self.phase.is_running()
    }

    fn current_dialect(&self, cx: &App) -> Option<Arc<dyn Dialect>> {
        self.selected_conn_id
            .as_deref()
            .and_then(|id| Sessions::global(cx).read(cx).dialect(id))
    }

    fn current_scope(&self) -> Option<Scope> {
        let cid = self.selected_conn_id.as_ref()?.clone();
        if self.selected_db.is_empty() {
            return None;
        }
        Some(Scope::new(
            cid,
            self.selected_db.clone(),
            self.selected_schema.clone(),
        ))
    }

    fn step1_valid(&self, cx: &App) -> bool {
        let Some(cid) = self.selected_conn_id.as_deref() else {
            return false;
        };
        let sessions = Sessions::global(cx).read(cx);
        if !sessions.state(cid).is_open() || self.selected_db.is_empty() {
            return false;
        }
        let needs_schema = sessions
            .dialect(cid)
            .is_some_and(|d| d.features().has_schemas);
        !(needs_schema && self.selected_schema.as_deref().unwrap_or("").is_empty())
    }

    fn select_connection(
        &mut self,
        cid: String,
        preferred_db: Option<String>,
        preferred_schema: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_conn_id = Some(cid.clone());
        let dbs = match Sessions::global(cx).read(cx).state(&cid) {
            ConnState::Open { databases, .. } => databases.clone(),
            _ => Vec::new(),
        };
        self.db_names = dbs.clone();
        let conn_default_db = ConnectionStore::global(cx)
            .read(cx)
            .get(&cid)
            .and_then(|c| c.general.database.clone())
            .filter(|d| !d.is_empty());
        let chosen_db = preferred_db
            .filter(|d| !d.is_empty() && (dbs.is_empty() || dbs.contains(d)))
            .or_else(|| conn_default_db.filter(|d| dbs.is_empty() || dbs.contains(d)))
            .or_else(|| dbs.first().cloned())
            .unwrap_or_default();

        let db_ix = dbs
            .iter()
            .position(|d| d == &chosen_db)
            .map(|r| IndexPath::default().row(r));
        let db_items: Vec<SharedString> = dbs.into_iter().map(Into::into).collect();
        self.db_select.update(cx, |s, cx| {
            s.set_items(db_items, window, cx);
            s.set_selected_index(db_ix, window, cx);
        });

        self.select_database(chosen_db, preferred_schema, window, cx);
    }

    fn select_database(
        &mut self,
        db: String,
        preferred_schema: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_db = db.clone();
        self.selected_schema = None;
        self.schema_names.clear();
        self.schema_select.update(cx, |s, cx| {
            s.set_items(Vec::<SharedString>::new(), window, cx);
            s.set_selected_index(None, window, cx);
        });

        let Some(cid) = self.selected_conn_id.clone() else {
            return;
        };
        let dialect = Sessions::global(cx).read(cx).dialect(&cid);
        let has_schemas = dialect.as_ref().is_some_and(|d| d.features().has_schemas);
        if !has_schemas {
            self.reload_tables_for_scope(window, cx);
            return;
        }
        if db.is_empty() {
            cx.notify();
            return;
        }
        let default_schema = preferred_schema
            .or_else(|| dialect.and_then(|d| d.default_schema().map(ToOwned::to_owned)));
        let Some(task) = Sessions::global(cx)
            .read(cx)
            .run_rel(&cid, Some(&db), move |rel| {
                Box::pin(async move { rel.list_schemas().await })
            })
        else {
            cx.notify();
            return;
        };
        self.schema_load_task = Some(cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(schemas)) = task.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.schema_names = schemas.clone();
                    let chosen = default_schema
                        .filter(|s| schemas.contains(s))
                        .or_else(|| schemas.first().cloned());
                    let ix = chosen
                        .as_ref()
                        .and_then(|s| schemas.iter().position(|x| x == s))
                        .map(|r| IndexPath::default().row(r));
                    let items: Vec<SharedString> = schemas.into_iter().map(Into::into).collect();
                    this.schema_select.update(cx, |sel, cx| {
                        sel.set_items(items, window, cx);
                        sel.set_selected_index(ix, window, cx);
                    });
                    this.selected_schema = chosen;
                    this.reload_tables_for_scope(window, cx);
                });
            }
        }));
        cx.notify();
    }

    fn reload_tables_for_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.col_load_tasks.clear();
        self.step2.update(cx, |s2, cx| {
            s2.table_names.clear();
            s2.table_selected.clear();
            s2.table_specs.clear();
            s2.loading_tables.clear();
            s2.table_errors.clear();
            s2.active_table = None;
            s2.column_rows.clear();
            cx.notify();
        });
        let Some(scope) = self.current_scope() else {
            cx.notify();
            return;
        };
        let cid = scope.connection.clone();
        let sc = scope.clone();
        let Some(task) =
            Sessions::global(cx)
                .read(cx)
                .run_rel(&cid, Some(&scope.database), move |rel| {
                    Box::pin(async move { rel.list_objects(&sc, ObjectKind::Table).await })
                })
        else {
            return;
        };
        self.load_task = Some(cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(objects)) = task.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let names: Vec<String> = objects
                        .into_iter()
                        .map(|o| o.name)
                        .filter(|n| !n.starts_with("sqlite_"))
                        .collect();
                    let pending = this.pending_profile.take();
                    let prefill = std::mem::take(&mut this.prefill_tables);
                    let first_active = if let Some(prof) = &pending {
                        prof.tables
                            .iter()
                            .find(|t| t.selected && names.contains(&t.table_name))
                            .map(|t| t.table_name.clone())
                            .or_else(|| names.first().cloned())
                    } else if !prefill.is_empty() {
                        prefill
                            .iter()
                            .find(|t| names.contains(t))
                            .cloned()
                            .or_else(|| names.first().cloned())
                    } else {
                        names.first().cloned()
                    };

                    this.step2.update(cx, |s2, cx| {
                        s2.table_names = names.clone();
                        for name in &names {
                            let sel = if let Some(prof) = &pending {
                                prof.tables
                                    .iter()
                                    .find(|t| &t.table_name == name)
                                    .map(|t| t.selected)
                                    .unwrap_or(false)
                            } else if !prefill.is_empty() {
                                prefill.contains(name)
                            } else {
                                true
                            };
                            s2.table_selected.insert(name.clone(), sel);
                        }
                        s2.active_table = first_active.clone();
                        cx.notify();
                    });

                    if let Some(prof) = pending {
                        this.table_order = prof.table_order.clone();
                        // Apply profile column settings after loading each selected table.
                        for tbl in prof.tables {
                            if names.contains(&tbl.table_name) {
                                this.load_table_columns_with_profile(
                                    tbl.table_name.clone(),
                                    Some(tbl),
                                    window,
                                    cx,
                                );
                            }
                        }
                    } else {
                        if this.table_order.is_empty() {
                            this.table_order = names.clone();
                        }
                        if let Some(active) = first_active {
                            this.ensure_table_loaded(active, window, cx);
                        }
                    }
                });
            }
        }));
    }

    fn ensure_table_loaded(&mut self, table: String, window: &mut Window, cx: &mut Context<Self>) {
        self.load_table_columns_with_profile(table, None, window, cx);
    }

    fn load_table_columns_with_profile(
        &mut self,
        table: String,
        profile_override: Option<naviduck_model::datagen::DataGenerationTableProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already = self.step2.read(cx).table_specs.contains_key(&table);
        if already {
            if let Some(prof) = profile_override {
                self.step2.update(cx, |s2, _| {
                    if let Some(spec) = s2.table_specs.get_mut(&table) {
                        spec.apply_profile(&prof);
                    }
                });
            }
            if self.step2.read(cx).active_table.as_deref() == Some(table.as_str()) {
                self.step2
                    .update(cx, |s2, cx| s2.sync_active_table_controls(window, cx));
            }
            return;
        }
        if self
            .step2
            .read(cx)
            .loading_tables
            .get(&table)
            .copied()
            .unwrap_or(false)
        {
            return;
        }
        let Some(scope) = self.current_scope() else {
            return;
        };
        let Some(dialect) = self.current_dialect(cx) else {
            return;
        };

        self.step2.update(cx, |s2, cx| {
            s2.loading_tables.insert(table.clone(), true);
            s2.table_errors.remove(&table);
            cx.notify();
        });

        let cid = scope.connection.clone();
        let tbl_name = table.clone();
        let sc = scope.clone();
        let Some(task) =
            Sessions::global(cx)
                .read(cx)
                .run_rel(&cid, Some(&scope.database), move |rel| {
                    Box::pin(async move {
                        load_table_columns_meta(rel, dialect.as_ref(), &sc, &tbl_name)
                            .await
                            .map_err(naviduck_db::DbError::msg)
                    })
                })
        else {
            return;
        };

        let t_handle = cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.step2.update(cx, |s2, cx| {
                    s2.loading_tables.remove(&table);
                    match res {
                        Ok(Ok(cols)) => {
                            let selected = s2.table_selected.get(&table).copied().unwrap_or(true);
                            let mut spec = TableGenerationSpec::from_metadata(table.clone(), cols);
                            spec.selected = selected;
                            if let Some(prof) = profile_override {
                                spec.apply_profile(&prof);
                                s2.table_selected.insert(table.clone(), spec.selected);
                            }
                            s2.table_specs.insert(table.clone(), spec);
                        }
                        Ok(Err(err)) => {
                            s2.table_errors.insert(table.clone(), err.to_string());
                        }
                        Err(err) => {
                            s2.table_errors.insert(table.clone(), err.to_string());
                        }
                    }
                    if s2.active_table.as_deref() == Some(table.as_str()) {
                        s2.sync_active_table_controls(window, cx);
                    } else {
                        cx.notify();
                    }
                });
                this.recompute_default_order(cx);
            });
        });
        self.col_load_tasks.push(t_handle);
    }

    fn recompute_default_order(&mut self, cx: &App) {
        let s2 = self.step2.read(cx);
        let selected: Vec<TableGenerationSpec> =
            s2.table_names
                .iter()
                .filter(|n| s2.table_selected.get(*n).copied().unwrap_or(false))
                .map(|n| {
                    s2.table_specs.get(n).cloned().unwrap_or_else(|| {
                        TableGenerationSpec::from_metadata(n.clone(), Vec::new())
                    })
                })
                .collect();
        let (sorted, _) = compute_generation_order(&selected);
        self.table_order = sorted;
    }

    fn ensure_all_selected_tables_loaded_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_ready: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let missing: Vec<String> = {
            let s2 = self.step2.read(cx);
            s2.selected_table_names()
                .into_iter()
                .filter(|n| !s2.table_specs.contains_key(n))
                .collect()
        };
        if missing.is_empty() {
            on_ready(self, window, cx);
            return;
        }
        let Some(scope) = self.current_scope() else {
            return;
        };
        let Some(dialect) = self.current_dialect(cx) else {
            return;
        };
        let cid = scope.connection.clone();
        let sc = scope.clone();
        let missing_clone = missing.clone();
        let Some(task) =
            Sessions::global(cx)
                .read(cx)
                .run_rel(&cid, Some(&scope.database), move |rel| {
                    Box::pin(async move {
                        let mut out = Vec::new();
                        for tbl in missing_clone {
                            let cols = load_table_columns_meta(rel, dialect.as_ref(), &sc, &tbl)
                                .await
                                .map_err(naviduck_db::DbError::msg)?;
                            out.push((tbl, cols));
                        }
                        Ok(out)
                    })
                })
        else {
            return;
        };
        self.load_task = Some(cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| match res {
                Ok(Ok(items)) => {
                    this.step2.update(cx, |s2, cx| {
                        for (tbl, cols) in items {
                            let selected = s2.table_selected.get(&tbl).copied().unwrap_or(true);
                            let mut spec = TableGenerationSpec::from_metadata(tbl.clone(), cols);
                            spec.selected = selected;
                            s2.table_specs.insert(tbl, spec);
                        }
                        if s2.active_table.is_some() {
                            s2.sync_active_table_controls(window, cx);
                        }
                    });
                    this.recompute_default_order(cx);
                    on_ready(this, window, cx);
                }
                Ok(Err(err)) => {
                    window.push_notification(
                        gpui_kit::component::notification::Notification::error(err.to_string()),
                        cx,
                    );
                }
                Err(err) => {
                    window.push_notification(
                        gpui_kit::component::notification::Notification::error(err.to_string()),
                        cx,
                    );
                }
            });
        }));
    }

    fn go_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            DatagenStep::General => {
                if !self.step1_valid(cx) {
                    return;
                }
                self.step = DatagenStep::Objects;
                if self.step2.read(cx).table_names.is_empty() {
                    self.reload_tables_for_scope(window, cx);
                }
                cx.notify();
            }
            DatagenStep::Objects => {
                let selected = self.step2.read(cx).selected_table_names();
                if selected.is_empty() {
                    window.push_notification(
                        gpui_kit::component::notification::Notification::warning(
                            t!("automation.datagen.preview_empty").to_string(),
                        ),
                        cx,
                    );
                    return;
                }
                self.ensure_all_selected_tables_loaded_then(window, cx, |this, window, cx| {
                    this.step = DatagenStep::Preview;
                    this.phase = DatagenPhase::Preview;
                    this.sync_preview_table_list(window, cx);
                    this.refresh_preview_sample(cx);
                });
            }
            DatagenStep::Preview => {}
        }
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        match self.step {
            DatagenStep::General => {}
            DatagenStep::Objects => {
                self.step = DatagenStep::General;
                cx.notify();
            }
            DatagenStep::Preview => {
                self.step = DatagenStep::Objects;
                self.phase = DatagenPhase::Preview;
                cx.notify();
            }
        }
    }

    fn sync_preview_table_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s2 = self.step2.read(cx);
        let selected_set: HashSet<String> = s2.selected_table_names().into_iter().collect();
        let mut ordered: Vec<String> = self
            .table_order
            .iter()
            .filter(|n| selected_set.contains(*n))
            .cloned()
            .collect();
        for n in s2.selected_table_names() {
            if !ordered.contains(&n) {
                ordered.push(n);
            }
        }
        self.preview_tables = ordered.clone();
        let labels: Vec<SharedString> = ordered.iter().cloned().map(Into::into).collect();
        let ix = (!labels.is_empty()).then(|| IndexPath::default().row(0));
        self.preview_table_select.update(cx, |sel, cx| {
            sel.set_items(labels, window, cx);
            sel.set_selected_index(ix, window, cx);
        });
    }

    fn refresh_preview_sample(&mut self, cx: &mut Context<Self>) {
        let ix = self
            .preview_table_select
            .read(cx)
            .selected_index(cx)
            .map(|p| p.row)
            .unwrap_or(0);
        let Some(tbl) = self.preview_tables.get(ix).cloned() else {
            self.preview_cols.clear();
            self.preview_rows.clear();
            self.preview_error = None;
            cx.notify();
            return;
        };
        let Some(spec) = self.step2.read(cx).table_specs.get(&tbl).cloned() else {
            return;
        };
        let seed = spec.seed.unwrap_or(self.preview_seed);
        let scope = self.current_scope();
        let dialect = self.current_dialect(cx);

        // If the table has FK columns, load a live sample pool (falling back to generated parent preview).
        let has_fk = spec.columns.iter().any(|c| {
            c.included && c.config.kind == naviduck_model::datagen::GeneratorKind::ForeignKeyLookup
        });
        if !has_fk {
            self.apply_preview_result(preview_table_rows(&spec, seed, &FkPoolMap::new()), cx);
            return;
        }

        let Some(scope) = scope else {
            return;
        };
        let Some(dialect) = dialect else {
            return;
        };
        let cid = scope.connection.clone();
        let db = scope.database.clone();
        let selected_tables: HashSet<String> = self
            .step2
            .read(cx)
            .selected_table_names()
            .into_iter()
            .collect();
        let parent_specs: HashMap<String, TableGenerationSpec> =
            self.step2.read(cx).table_specs.clone();
        let spec_clone = spec.clone();
        let Some(task) = Sessions::global(cx)
            .read(cx)
            .run_rel(&cid, Some(&db), move |rel| {
                Box::pin(async move {
                    let pools = load_and_seed_preview_fk_pools(
                        rel,
                        dialect.as_ref(),
                        &scope,
                        &spec_clone,
                        &selected_tables,
                        &parent_specs,
                        seed,
                    )
                    .await;
                    preview_table_rows(&spec_clone, seed, &pools).map_err(naviduck_db::DbError::msg)
                })
            })
        else {
            return;
        };
        self.load_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(res) = task.await {
                let res = res.map_err(|e| e.to_string());
                let _ = this.update(cx, |this, cx| this.apply_preview_result(res, cx));
            }
        }));
    }

    fn apply_preview_result(
        &mut self,
        res: Result<(Vec<String>, Vec<Vec<ExportValue>>), String>,
        cx: &mut Context<Self>,
    ) {
        match res {
            Ok((cols, rows)) => {
                self.preview_cols = cols;
                self.preview_rows = rows;
                self.preview_error = None;
            }
            Err(err) => {
                self.preview_cols.clear();
                self.preview_rows.clear();
                self.preview_error = Some(err);
            }
        }
        cx.notify();
    }

    fn open_sql_preview(&mut self, table: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spec) = self.step2.read(cx).table_specs.get(&table).cloned() else {
            return;
        };
        let Some(scope) = self.current_scope() else {
            return;
        };
        let Some(dialect) = self.current_dialect(cx) else {
            return;
        };
        let extended = self.options.extended_insert;
        let seed = spec.seed.unwrap_or(self.preview_seed);
        let has_fk = spec.columns.iter().any(|c| {
            c.included && c.config.kind == naviduck_model::datagen::GeneratorKind::ForeignKeyLookup
        });
        if !has_fk {
            match preview_table_sql(
                &spec,
                dialect.as_ref(),
                &scope,
                extended,
                seed,
                &FkPoolMap::new(),
            ) {
                Ok(sql) => open_datagen_sql_preview_dialog(table, sql, window, cx),
                Err(err) => {
                    window.push_notification(
                        gpui_kit::component::notification::Notification::error(err),
                        cx,
                    );
                }
            }
            return;
        }

        let cid = scope.connection.clone();
        let db = scope.database.clone();
        let selected_tables: HashSet<String> = self
            .step2
            .read(cx)
            .selected_table_names()
            .into_iter()
            .collect();
        let parent_specs = self.step2.read(cx).table_specs.clone();
        let Some(task) = Sessions::global(cx)
            .read(cx)
            .run_rel(&cid, Some(&db), move |rel| {
                Box::pin(async move {
                    let pools = load_and_seed_preview_fk_pools(
                        rel,
                        dialect.as_ref(),
                        &scope,
                        &spec,
                        &selected_tables,
                        &parent_specs,
                        seed,
                    )
                    .await;
                    preview_table_sql(&spec, dialect.as_ref(), &scope, extended, seed, &pools)
                        .map_err(naviduck_db::DbError::msg)
                })
            })
        else {
            return;
        };
        self.load_task = Some(cx.spawn_in(window, async move |_, cx| {
            if let Ok(res) = task.await {
                let _ = cx.update(|window, cx| match res {
                    Ok(sql) => open_datagen_sql_preview_dialog(table, sql, window, cx),
                    Err(err) => window.push_notification(
                        gpui_kit::component::notification::Notification::error(err.to_string()),
                        cx,
                    ),
                });
            }
        }));
    }

    fn request_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let selected = self.step2.read(cx).selected_table_names();
        if selected.is_empty() {
            window.push_notification(
                gpui_kit::component::notification::Notification::warning(
                    t!("automation.datagen.preview_empty").to_string(),
                ),
                cx,
            );
            return;
        }
        if self.options.empty_tables {
            let weak = cx.entity().downgrade();
            let list = selected.join(", ");
            window.open_alert_dialog(cx, move |alert, _, _| {
                let wk = weak.clone();
                alert
                    .title(t!("automation.datagen.confirm_empty_title").to_string())
                    .description(
                        t!(
                            "automation.datagen.confirm_empty_desc",
                            tables = list.clone()
                        )
                        .to_string(),
                    )
                    .icon(lucide("triangle-alert"))
                    .show_cancel(true)
                    .cancel_text(t!("automation.common.cancel").to_string())
                    .ok_text(t!("automation.datagen.confirm_empty_ok").to_string())
                    .on_ok(move |_, window, cx| {
                        let _ = wk.update(cx, |this, cx| this.start_generation(window, cx));
                        true
                    })
            });
        } else {
            self.start_generation(window, cx);
        }
    }

    fn start_generation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.current_scope() else {
            return;
        };
        let Some(dialect) = self.current_dialect(cx) else {
            return;
        };
        let s2 = self.step2.read(cx);
        let tables: Vec<TableGenerationSpec> = s2
            .table_names
            .iter()
            .filter(|n| s2.table_selected.get(*n).copied().unwrap_or(false))
            .filter_map(|n| s2.table_specs.get(n).cloned())
            .collect();
        if tables.is_empty() {
            return;
        }

        let total_tables = tables.len();
        self.objects_done = 0;
        self.objects_total = total_tables;
        self.processed_rows = 0;
        self.transferred_rows = 0;
        self.errors = 0;
        self.started_at = Some(Instant::now());
        self.elapsed_ms = 0;
        self.logs.clear();
        self.cancel_flag.store(false, Ordering::Relaxed);
        self.phase = DatagenPhase::Running {
            objects_done: 0,
            objects_total: total_tables,
            processed_rows: 0,
            transferred_rows: 0,
            errors: 0,
            current_table: tables[0].table_name.clone(),
        };
        cx.notify();

        let config = DataGenerationConfig {
            scope: scope.clone(),
            tables,
            table_order: self.table_order.clone(),
            options: self.options.clone(),
            fallback_seed: self.preview_seed,
        };

        let cancel = self.cancel_flag.clone();
        let cancel_slot = self.cancel_slot.clone();
        let Some(session_task) = Sessions::global(cx)
            .read(cx)
            .new_session(&scope.connection, Some(&scope.database))
        else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<DataGenerationEvent>();
        let weak = cx.entity().downgrade();

        self.run_task = Some(cx.spawn_in(window, async move |_, cx| {
            let drain_weak = weak.clone();
            let drain = cx.spawn(async move |cx| {
                while let Some(ev) = rx.recv().await {
                    let _ = drain_weak.update(cx, |this, cx| {
                        if let Some(st) = this.started_at {
                            this.elapsed_ms = st.elapsed().as_millis() as u64;
                        }
                        match ev {
                            DataGenerationEvent::Progress {
                                objects_done,
                                objects_total,
                                processed_rows,
                                transferred_rows,
                                errors,
                                current_table,
                            } => {
                                this.objects_done = objects_done;
                                this.objects_total = objects_total;
                                this.processed_rows = processed_rows;
                                this.transferred_rows = transferred_rows;
                                this.errors = errors;
                                this.phase = DatagenPhase::Running {
                                    objects_done,
                                    objects_total,
                                    processed_rows,
                                    transferred_rows,
                                    errors,
                                    current_table,
                                };
                            }
                            DataGenerationEvent::LogLine(line) => {
                                this.logs.push(line.into());
                            }
                        }
                        cx.notify();
                    });
                }
            });

            let session = match session_task.await {
                Ok(Ok(s)) => s,
                Ok(Err(err)) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.phase = DatagenPhase::Failed(err.to_string());
                        this.logs.push(err.to_string().into());
                        cx.notify();
                    });
                    return;
                }
                Err(err) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.phase = DatagenPhase::Failed(err.to_string());
                        this.logs.push(err.to_string().into());
                        cx.notify();
                    });
                    return;
                }
            };

            let shared = sessions::shared(session);
            let report =
                run_data_generation(shared, dialect, config, cancel, cancel_slot, move |ev| {
                    let _ = tx.send(ev);
                })
                .await;
            drain.await;

            let _ = weak.update(cx, |this, cx| {
                if let Some(st) = this.started_at {
                    this.elapsed_ms = st.elapsed().as_millis() as u64;
                }
                this.objects_done = report.objects_done;
                this.objects_total = report.objects_total;
                this.processed_rows = report.processed_rows;
                this.transferred_rows = report.transferred_rows;
                this.errors = report.error_count;

                if report.cancelled {
                    this.phase = DatagenPhase::Cancelled;
                } else if let Some(err) = &report.fatal_error {
                    if report.transferred_rows > 0 {
                        Workspace::global(cx)
                            .update(cx, |w, cx| w.database_changed(scope.connection.clone(), cx));
                    }
                    this.phase = DatagenPhase::Failed(err.clone());
                } else {
                    Workspace::global(cx)
                        .update(cx, |w, cx| w.database_changed(scope.connection.clone(), cx));
                    this.phase = DatagenPhase::Finished(report);
                }
                cx.notify();
            });
        }));
    }

    fn stop_generation(&mut self, cx: &mut Context<Self>) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self
            .cancel_slot
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            naviduck_db::runtime::spawn(async move {
                let _ = handle().await;
            });
        }
        cx.notify();
    }

    fn build_profile_data(&self, cx: &App) -> Option<DataGenerationProfileData> {
        let scope = self.current_scope()?;
        let s2 = self.step2.read(cx);
        let tables = s2
            .table_names
            .iter()
            .map(|name| {
                if let Some(spec) = s2.table_specs.get(name) {
                    spec.to_profile()
                } else {
                    let selected = s2.table_selected.get(name).copied().unwrap_or(false);
                    naviduck_model::datagen::DataGenerationTableProfile {
                        table_name: name.clone(),
                        selected,
                        ..Default::default()
                    }
                }
            })
            .collect();
        Some(DataGenerationProfileData {
            connection_id: scope.connection,
            database: scope.database,
            schema: scope.schema,
            options: self.options.clone(),
            table_order: self.table_order.clone(),
            tables,
        })
    }

    fn save_current_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.active_profile_name.clone() {
            if let Some(data) = self.build_profile_data(cx) {
                let cid = data.connection_id.clone();
                let _ = save_data_generation_profile(&cid, &name, data);
                cx.notify();
            }
        } else {
            self.open_save_profile_as(window, cx);
        }
    }

    fn open_save_profile_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = self.build_profile_data(cx) else {
            return;
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("automation.datagen.profile_name_placeholder").to_string())
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _cx| {
            let inp = input.clone();
            let d = data.clone();
            let wk = weak.clone();
            dialog
                .title(t!("automation.common.save_profile_as").to_string())
                .child(FormRow::new(
                    t!("automation.common.profile_name_label").to_string(),
                    Input::new(&input).small().w_full(),
                ))
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("dg-prof-cancel")
                                .ghost()
                                .label(t!("automation.common.cancel").to_string())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("dg-prof-ok")
                                .primary()
                                .label(t!("automation.common.ok").to_string())
                                .on_click(move |_, window, cx| {
                                    let name = inp.read(cx).value().trim().to_string();
                                    if name.is_empty() {
                                        return;
                                    }
                                    if save_data_generation_profile(
                                        &d.connection_id,
                                        &name,
                                        d.clone(),
                                    )
                                    .is_ok()
                                    {
                                        let _ = wk.update(cx, |this, cx| {
                                            this.active_profile_name = Some(name.clone());
                                            cx.notify();
                                        });
                                    }
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    fn open_load_profile_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let discovered = list_all_profiles_of_kind(ProfileSubdir::DataGeneration);
        let store = ConnectionStore::global(cx).read(cx);
        let rows: Vec<(String, String, std::path::PathBuf)> = discovered
            .into_iter()
            .map(|e| {
                let cname = store
                    .get(&e.connection_id)
                    .map(|c| c.name.clone())
                    .unwrap_or(e.connection_id);
                (e.name.clone(), format!("{} — {cname}", e.name), e.path)
            })
            .collect();
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let p = palette(cx);
            let body: AnyElement = if rows.is_empty() {
                div()
                    .p_3()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label_secondary)
                    .child(t!("automation.datagen.no_profiles_found").to_string())
                    .into_any_element()
            } else {
                v_flex()
                    .gap_1()
                    .max_h(tokens::automation::PROFILE_LIST_MAX_HEIGHT.rems())
                    .overflow_y_scrollbar()
                    .children(rows.iter().enumerate().map(|(ix, (name, label, path))| {
                        let nm = name.clone();
                        let pt = path.clone();
                        let wk = weak.clone();
                        Button::new(("dg-load-prof-item", ix))
                            .ghost()
                            .w_full()
                            .label(label.clone())
                            .on_click(move |_, window, cx| {
                                if let Ok(TransferProfile::DataGeneration { data, .. }) =
                                    load_profile_from_path_any(&pt)
                                {
                                    let _ = wk.update(cx, |this, cx| {
                                        this.apply_profile_data(nm.clone(), data, window, cx);
                                    });
                                }
                                window.close_dialog(cx);
                            })
                    }))
                    .into_any_element()
            };
            dialog
                .title(t!("automation.datagen.select_profile").to_string())
                .child(body)
                .footer(
                    h_flex().w_full().justify_end().child(
                        Button::new("dg-load-prof-close")
                            .ghost()
                            .label(t!("automation.common.close").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    fn apply_profile_data(
        &mut self,
        name: String,
        data: DataGenerationProfileData,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_profile_name = Some(name);
        self.options = data.options.clone();
        self.table_order = data.table_order.clone();
        let conn_id = data.connection_id.clone();
        let db = (!data.database.is_empty()).then(|| data.database.clone());
        let sch = data.schema.clone();
        self.pending_profile = Some(data);

        if self.rel_conn_ids.contains(&conn_id) {
            if let Some(ix) = self.rel_conn_ids.iter().position(|id| id == &conn_id) {
                self.conn_select.update(cx, |s, cx| {
                    s.set_selected_index(Some(IndexPath::default().row(ix)), window, cx);
                });
            }
            self.select_connection(conn_id, db, sch, window, cx);
        }
        cx.notify();
    }

    fn render_step1_general(&self, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
        let conn_id = self.selected_conn_id.as_deref();
        let is_open = conn_id.is_some_and(|id| Sessions::global(cx).read(cx).state(id).is_open());
        let dialect = self.current_dialect(cx);
        let has_schemas = dialect.as_ref().is_some_and(|d| d.features().has_schemas);
        let server_version = conn_id
            .and_then(|id| match Sessions::global(cx).read(cx).state(id) {
                ConnState::Open { version, .. } => Some(version.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let driver_name = conn_id
            .and_then(|id| {
                ConnectionStore::global(cx)
                    .read(cx)
                    .get(id)
                    .map(|c| c.driver.clone())
            })
            .and_then(|drv| {
                naviduck_session::DriverRegistry::get(cx, &drv).map(|d| d.info().name.to_string())
            })
            .unwrap_or_else(|| "-".into());

        let scope_text = if let Some(sc) = self.current_scope() {
            match sc.schema {
                Some(ref s) if !s.is_empty() => format!("{}.{}", sc.database, s),
                _ => sc.database,
            }
        } else {
            "-".into()
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .overflow_y_scrollbar()
            .when(self.rel_conn_ids.is_empty(), |col| {
                col.child(
                    Alert::warning(
                        "dg-no-rel",
                        t!("automation.datagen.no_relational_connections").to_string(),
                    )
                    .small(),
                )
            })
            .child(FormRow::new(
                t!("automation.datagen.connection").to_string(),
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        Select::new(&self.conn_select)
                            .small()
                            .flex_1()
                            .disabled(self.rel_conn_ids.is_empty()),
                    )
                    .when(conn_id.is_some() && !is_open, |row| {
                        let cid = conn_id.unwrap().to_string();
                        row.child(
                            Button::new("dg-open-conn-btn")
                                .small()
                                .primary()
                                .label(t!("automation.datagen.connect_now").to_string())
                                .on_click(move |_, _, cx| {
                                    dispatch_in_main_window(
                                        Box::new(OpenConnectionId {
                                            id: cid.clone().into(),
                                        }),
                                        cx,
                                    );
                                }),
                        )
                    }),
            ))
            .child(FormRow::new(
                t!("automation.datagen.database").to_string(),
                Select::new(&self.db_select)
                    .small()
                    .w_full()
                    .disabled(!is_open || self.db_names.is_empty()),
            ))
            .when(has_schemas, |col| {
                col.child(FormRow::new(
                    t!("automation.datagen.schema").to_string(),
                    Select::new(&self.schema_select)
                        .small()
                        .w_full()
                        .disabled(!is_open || self.schema_names.is_empty()),
                ))
            })
            .child(
                v_flex()
                    .w_full()
                    .p_3()
                    .gap(tokens::form::ROW_GAP.rems())
                    .rounded_sm()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.label)
                            .child(t!("automation.datagen.info_header").to_string()),
                    )
                    .child(FormRow::new(
                        t!("automation.datagen.info_driver").to_string(),
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .text_color(p.label)
                            .child(driver_name),
                    ))
                    .child(FormRow::new(
                        t!("automation.datagen.info_version").to_string(),
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .text_color(p.label)
                            .child(if server_version.is_empty() {
                                "-".into()
                            } else {
                                server_version
                            }),
                    ))
                    .child(FormRow::new(
                        t!("automation.datagen.info_scope").to_string(),
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .text_color(p.label)
                            .child(truncated("dg-info-scope", scope_text)),
                    ))
                    .child(form_note(
                        t!("automation.datagen.info_note").to_string(),
                        cx,
                    )),
            )
            .into_any_element()
    }
}

impl Render for DataGenerationWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let title_base = t!("automation.datagen.title").to_string();
        let window_title = if let Some(prof) = self.active_profile_name.as_deref() {
            format!("{title_base} — {prof}")
        } else {
            title_base
        };

        let target_subtitle = if let Some(sc) = self.current_scope() {
            let cname = ConnectionStore::global(cx)
                .read(cx)
                .get(&sc.connection)
                .map(|c| c.name.clone())
                .unwrap_or(sc.connection);
            let scope_part = match sc.schema {
                Some(ref s) if !s.is_empty() => format!("{}.{}", sc.database, s),
                _ => sc.database,
            };
            t!(
                "automation.datagen.banner_sub",
                target = format!("{cname} · {scope_part}")
            )
            .to_string()
        } else {
            t!("automation.datagen.banner_no_target").to_string()
        };

        let steps = [
            StepBadge {
                number: 1,
                label: t!("automation.datagen.step_general").to_string().into(),
                active: self.step == DatagenStep::General,
                done: self.step != DatagenStep::General,
            },
            StepBadge {
                number: 2,
                label: t!("automation.datagen.step_objects").to_string().into(),
                active: self.step == DatagenStep::Objects,
                done: self.step == DatagenStep::Preview,
            },
            StepBadge {
                number: 3,
                label: t!("automation.datagen.step_preview").to_string().into(),
                active: self.step == DatagenStep::Preview,
                done: matches!(self.phase, DatagenPhase::Finished(_)),
            },
        ];

        let body: AnyElement = match self.step {
            DatagenStep::General => self.render_step1_general(cx),
            DatagenStep::Objects => {
                let weak_sel = cx.entity().downgrade();
                let on_sel: TableActionCb = Arc::new(move |tbl, window, cx| {
                    let _ = weak_sel.update(cx, |this, cx| {
                        this.step2.update(cx, |s2, _| {
                            s2.active_table = Some(tbl.clone());
                        });
                        this.ensure_table_loaded(tbl, window, cx);
                    });
                });
                let weak_prev = cx.entity().downgrade();
                let on_prev: TableActionCb = Arc::new(move |tbl, window, cx| {
                    let _ = weak_prev.update(cx, |this, cx| {
                        this.open_sql_preview(tbl, window, cx);
                    });
                });
                self.step2
                    .update(cx, |s2, cx| s2.render_pane(on_sel, on_prev, cx))
            }
            DatagenStep::Preview => {
                if self.phase.is_deployment_view() {
                    let weak_back = cx.entity().downgrade();
                    render_step3_deployment(
                        &self.phase,
                        self.objects_done,
                        self.objects_total,
                        self.processed_rows,
                        self.transferred_rows,
                        self.errors,
                        self.elapsed_ms,
                        &self.logs,
                        move |_, cx| {
                            let _ = weak_back.update(cx, |this, cx| {
                                this.phase = DatagenPhase::Preview;
                                this.refresh_preview_sample(cx);
                            });
                        },
                        cx,
                    )
                } else {
                    let weak_regen = cx.entity().downgrade();
                    render_step3_preview(
                        &self.preview_table_select,
                        &self.preview_cols,
                        &self.preview_rows,
                        self.preview_error.as_deref(),
                        move |_, cx| {
                            let _ = weak_regen.update(cx, |this, cx| {
                                this.preview_seed = this.preview_seed.wrapping_add(1);
                                this.refresh_preview_sample(cx);
                            });
                        },
                        cx,
                    )
                }
            }
        };

        let weak_save = cx.entity().downgrade();
        let weak_save_as = cx.entity().downgrade();
        let weak_load = cx.entity().downgrade();
        let weak_opt = cx.entity().downgrade();
        let weak_ord = cx.entity().downgrade();
        let weak_back = cx.entity().downgrade();
        let weak_next = cx.entity().downgrade();
        let weak_start = cx.entity().downgrade();
        let weak_stop = cx.entity().downgrade();

        let can_next = match self.step {
            DatagenStep::General => self.step1_valid(cx),
            DatagenStep::Objects => !self.step2.read(cx).selected_table_names().is_empty(),
            DatagenStep::Preview => false,
        };

        let save_main_btn = Button::new("dg-save-profile")
            .ghost()
            .small()
            .disabled(busy || !self.step1_valid(cx))
            .label(t!("automation.common.save_profile").to_string())
            .on_click(move |_, window, cx| {
                let _ = weak_save.update(cx, |this, cx| this.save_current_profile(window, cx));
            });

        let mut nav_buttons = vec![nav_action_button(
            "dg-back-btn",
            t!("automation.datagen.back").to_string(),
            false,
            false,
            busy || self.step == DatagenStep::General,
            move |_, cx| {
                let _ = weak_back.update(cx, |this, cx| this.go_back(cx));
            },
        )];

        if self.step == DatagenStep::Preview {
            if busy {
                nav_buttons.push(nav_action_button(
                    "dg-stop-btn",
                    t!("automation.common.stop").to_string(),
                    false,
                    true,
                    false,
                    move |_, cx| {
                        let _ = weak_stop.update(cx, |this, cx| this.stop_generation(cx));
                    },
                ));
            } else {
                nav_buttons.push(nav_action_button(
                    "dg-start-btn",
                    t!("automation.datagen.start").to_string(),
                    true,
                    false,
                    self.preview_tables.is_empty(),
                    move |window, cx| {
                        let _ = weak_start.update(cx, |this, cx| this.request_start(window, cx));
                    },
                ));
            }
        } else {
            nav_buttons.push(nav_action_button(
                "dg-next-btn",
                t!("automation.datagen.next").to_string(),
                true,
                false,
                !can_next,
                move |window, cx| {
                    let _ = weak_next.update(cx, |this, cx| this.go_next(window, cx));
                },
            ));
        }

        v_flex()
            .size_full()
            .bg(p.window_bg)
            .child(render_window_titlebar(window_title))
            .child(render_wizard_header(
                t!("automation.datagen.banner_title").to_string(),
                target_subtitle,
                &steps,
                None,
                cx,
            ))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(tokens::form::MARGIN.rems())
                    .flex()
                    .flex_col()
                    .child(body),
            )
            .child(
                h_flex()
                    .h(tokens::transfer::WINDOW_FOOTER_HEIGHT.rems())
                    .flex_shrink_0()
                    .w_full()
                    .px(tokens::form::MARGIN.rems())
                    .items_center()
                    .justify_between()
                    .gap(tokens::form::ROW_GAP.rems())
                    .bg(p.window_bg)
                    .border_t_1()
                    .border_color(p.separator)
                    .child(
                        h_flex()
                            .items_center()
                            .gap(tokens::form::ROW_GAP.rems())
                            .child(
                                DropdownButton::new("dg-save-profile-dd")
                                    .button(save_main_btn)
                                    .dropdown_menu(move |menu, _, _| {
                                        let wk = weak_save_as.clone();
                                        menu.item(
                                            gpui_kit::component::menu::PopupMenuItem::new(
                                                t!("automation.common.save_profile_as").to_string(),
                                            )
                                            .on_click(
                                                move |_, window, cx| {
                                                    let _ = wk.update(cx, |this, cx| {
                                                        this.open_save_profile_as(window, cx);
                                                    });
                                                },
                                            ),
                                        )
                                    }),
                            )
                            .child(
                                Button::new("dg-load-profile")
                                    .ghost()
                                    .small()
                                    .disabled(busy)
                                    .label(t!("automation.common.load_profile").to_string())
                                    .on_click(move |_, window, cx| {
                                        let _ = weak_load.update(cx, |this, cx| {
                                            this.open_load_profile_dialog(window, cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new("dg-options-btn")
                                    .small()
                                    .disabled(busy)
                                    .icon(lucide("sliders-horizontal"))
                                    .label(t!("automation.datagen.options_btn").to_string())
                                    .on_click(move |_, window, cx| {
                                        let _ = weak_opt.update(cx, |this, cx| {
                                            let initial = this.options.clone();
                                            let dialect = this.current_dialect(cx);
                                            let wk = cx.entity().downgrade();
                                            open_datagen_options_dialog(
                                                initial,
                                                dialect.as_ref(),
                                                window,
                                                cx,
                                                move |opts, _, cx| {
                                                    let _ = wk.update(cx, |this, cx| {
                                                        this.options = opts;
                                                        cx.notify();
                                                    });
                                                },
                                            );
                                        });
                                    }),
                            )
                            .child(
                                Button::new("dg-order-btn")
                                    .small()
                                    .disabled(busy || !self.step1_valid(cx))
                                    .icon(lucide("list-ordered"))
                                    .label(t!("automation.datagen.order_btn").to_string())
                                    .on_click(move |_, window, cx| {
                                        let _ = weak_ord.update(cx, |this, cx| {
                                            this.ensure_all_selected_tables_loaded_then(
                                                window,
                                                cx,
                                                |this, window, cx| {
                                                    let s2 = this.step2.read(cx);
                                                    let selected = s2.selected_table_names();
                                                    let mut order: Vec<String> = this
                                                        .table_order
                                                        .iter()
                                                        .filter(|n| selected.contains(n))
                                                        .cloned()
                                                        .collect();
                                                    for n in &selected {
                                                        if !order.contains(n) {
                                                            order.push(n.clone());
                                                        }
                                                    }
                                                    let specs: Vec<TableGenerationSpec> = selected
                                                        .iter()
                                                        .filter_map(|n| {
                                                            s2.table_specs.get(n).cloned()
                                                        })
                                                        .collect();
                                                    let wk = cx.entity().downgrade();
                                                    open_datagen_order_dialog(
                                                        order,
                                                        specs,
                                                        window,
                                                        cx,
                                                        move |new_order, window, cx| {
                                                            let _ = wk.update(cx, |this, cx| {
                                                                this.table_order = new_order;
                                                                if this.step == DatagenStep::Preview
                                                                {
                                                                    this.sync_preview_table_list(
                                                                        window, cx,
                                                                    );
                                                                }
                                                                cx.notify();
                                                            });
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(tokens::form::ROW_GAP.rems())
                            .children(nav_buttons),
                    ),
            )
    }
}

async fn load_and_seed_preview_fk_pools(
    rel: &mut dyn naviduck_db::Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    spec: &TableGenerationSpec,
    selected_tables: &HashSet<String>,
    loaded_specs: &HashMap<String, TableGenerationSpec>,
    seed: u64,
) -> FkPoolMap {
    let mut pools = load_fk_pools_for_table(rel, dialect, scope, spec)
        .await
        .unwrap_or_default();
    for col in &spec.columns {
        if !col.included
            || col.config.kind != naviduck_model::datagen::GeneratorKind::ForeignKeyLookup
        {
            continue;
        }
        let key = naviduck_automation_core::datagen::fk_pool_key(
            &col.config.fk_schema,
            &col.config.fk_table,
            &col.config.fk_column,
        );
        if pools.get(&key).is_some_and(|v| !v.is_empty()) {
            continue;
        }
        let parent_name = &col.config.fk_table;
        if !selected_tables.contains(parent_name) {
            continue;
        }
        let parent_spec = if let Some(existing) = loaded_specs.get(parent_name) {
            Some(existing.clone())
        } else if let Ok(cols) = load_table_columns_meta(rel, dialect, scope, parent_name).await {
            Some(TableGenerationSpec::from_metadata(
                parent_name.clone(),
                cols,
            ))
        } else {
            None
        };
        let Some(pspec) = parent_spec else {
            continue;
        };
        // If the referenced parent column is an excluded auto-increment/identity column,
        // synthesize 1..=20 sample keys for preview.
        let ref_col_excluded = pspec
            .columns
            .iter()
            .find(|c| c.meta.name == col.config.fk_column)
            .is_some_and(|c| !c.included);
        if ref_col_excluded {
            pools.insert(key, (1..=20).map(ExportValue::Int).collect());
            continue;
        }
        if let Ok((pcols, prows)) = preview_table_rows(&pspec, seed, &FkPoolMap::new())
            && let Some(pcol_ix) = pcols.iter().position(|c| c == &col.config.fk_column)
        {
            let sampled: Vec<ExportValue> = prows
                .iter()
                .filter_map(|r| r.get(pcol_ix).cloned())
                .collect();
            if !sampled.is_empty() {
                pools.insert(key, sampled);
            }
        }
    }
    pools
}

fn list_relational_connections(cx: &App) -> Vec<(String, String)> {
    let store = ConnectionStore::global(cx).read(cx);
    store
        .connections()
        .iter()
        .filter(|c| {
            naviduck_session::DriverRegistry::get(cx, &c.driver)
                .is_some_and(|d| d.info().family == Family::Relational)
        })
        .map(|c| (c.id.clone(), c.name.clone()))
        .collect()
}
