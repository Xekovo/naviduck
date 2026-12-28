//! Independent Data Transfer 3-step window (`F-XFER-001`, `816 × 690`, min `655 × 492`,
//! 80-data-transfer-sync.md §§5.1–5.6).

mod options_dialog;
mod step2_objects;
mod step3_summary;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::component::button::Button;
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::OpenDataTransfer;
use naviduck_app_state::workspace::Workspace;
use naviduck_db::CancelHandle;
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    DataTransferProfileData, SelectionSpec, TransferAdvancedOptions, TransferProfile,
};
use naviduck_session::sessions::{Sessions, SessionsEvent};
use naviduck_sql::dialect::Dialect;
use naviduck_sql::span::Lex;
use naviduck_ui::assets::lucide;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::export::PauseController;
use crate::pipeline::transfer::{
    TransferEvent, TransferJobConfig, TransferTarget, find_self_destruction_collisions,
    run_data_transfer,
};
use crate::pipeline::type_map_ddl::convert_target_name;
use crate::ui::bridge::resolve_wizard_scope;
use crate::ui::data_transfer::options_dialog::open_transfer_options_dialog;
use crate::ui::data_transfer::step2_objects::{SourceObjectMeta, Step2State};
use crate::ui::data_transfer::step3_summary::{
    TransferPhase, render_deployment_view, render_step3_summary,
};
use crate::ui::endpoint_picker::{
    EndpointCard, EndpointMode, EndpointSide, render_endpoint_pair, swap_endpoint_cards,
};
use crate::ui::xfer_window::{
    StepBadge, XferToolKind, XferWindowRegistry, nav_action_button, open_load_profile_dialog,
    open_save_profile_dialog, prompt_busy_close, render_xfer_footer, render_xfer_header,
    render_xfer_titlebar, xfer_window_options,
};

pub(crate) const STANDARD_LEX: Lex = Lex {
    backtick_idents: false,
    hash_comments: false,
    dollar_quotes: false,
    bracket_idents: false,
    backslash_strings: false,
    escape_string_prefix: false,
    double_quote_strings: false,
    nested_block_comments: false,
    delimiter_command: false,
    go_batches: false,
    alternative_quotes: false,
    slash_blocks: false,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransferStep {
    Connection = 0,
    Objects = 1,
    Summary = 2,
}

/// Opens the independent Data Transfer window (`816 × 690`, min `655 × 492`).
pub fn open_data_transfer_window(action: OpenDataTransfer, cx: &mut App) {
    if XferWindowRegistry::is_opening(XferToolKind::DataTransfer, cx) {
        return;
    }
    XferWindowRegistry::begin_opening(XferToolKind::DataTransfer, cx);

    let prefill_src = resolve_wizard_scope(action.source.clone(), cx);
    let prefill_dst = action.target.clone();
    let prefill_objs = action.objects.clone();

    let options = xfer_window_options(
        tokens::transfer::TRANSFER_MIN_WIDTH,
        tokens::transfer::TRANSFER_MIN_HEIGHT,
        cx,
    );
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx
            .new(|cx| DataTransferWindow::new(prefill_src, prefill_dst, prefill_objs, window, cx));
        let close_watch = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            if !close_watch.read(cx).is_busy() {
                return true;
            }
            let view_for_close = close_watch.clone();
            prompt_busy_close(window, cx, move |window, cx| {
                view_for_close.update(cx, |this, cx| this.stop_task(cx));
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
            XferWindowRegistry::end_opening(XferToolKind::DataTransfer, cx);
            if let Ok((handle, _)) = res {
                XferWindowRegistry::register_window(XferToolKind::DataTransfer, handle, cx);
            }
        });
    })
    .detach();
}

pub(crate) struct DataTransferWindow {
    step: TransferStep,
    source_card: Entity<EndpointCard>,
    target_card: Entity<EndpointCard>,
    step2: Entity<Step2State>,
    advanced: TransferAdvancedOptions,
    prefill_objects: Vec<String>,
    active_profile_name: Option<String>,
    summary_warnings: Vec<String>,
    phase: TransferPhase,
    logs: Vec<String>,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    pause_ctrl: Arc<PauseController>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DataTransferWindow {
    fn new(
        prefill_src: Option<Scope>,
        prefill_dst: Option<Scope>,
        prefill_objects: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source_card =
            cx.new(|cx| EndpointCard::new(EndpointSide::Source, false, prefill_src, window, cx));
        let target_card =
            cx.new(|cx| EndpointCard::new(EndpointSide::Target, true, prefill_dst, window, cx));
        let step2 = cx.new(|cx| Step2State::new(window, cx));
        if !prefill_objects.is_empty() {
            let selected: BTreeSet<String> = prefill_objects.iter().cloned().collect();
            step2.update(cx, |s2, _| {
                s2.selection = SelectionSpec::Explicit { selected };
            });
        }

        let window_handle = window.window_handle();
        let subs = vec![
            cx.observe(&source_card, |_, _, cx| cx.notify()),
            cx.observe(&target_card, |_, _, cx| cx.notify()),
            cx.observe(&step2, |_, _, cx| cx.notify()),
            cx.subscribe(
                &Sessions::global(cx),
                |this, _, event: &SessionsEvent, cx| this.on_session_event(event, cx),
            ),
            cx.on_release(move |this, cx| {
                this.cancel_flag.store(true, Ordering::Relaxed);
                this.pause_ctrl.set_paused(false);
                if let Some(handle) = this.cancel_slot.lock().expect("cancel mutex").clone() {
                    naviduck_db::runtime::spawn(async move {
                        let _ = handle().await;
                    });
                }
                this.task = None;
                XferWindowRegistry::unregister_window(window_handle, cx);
            }),
        ];

        Self {
            step: TransferStep::Connection,
            source_card,
            target_card,
            step2,
            advanced: TransferAdvancedOptions::default(),
            prefill_objects,
            active_profile_name: None,
            summary_warnings: Vec::new(),
            phase: TransferPhase::Idle,
            logs: Vec::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            pause_ctrl: PauseController::new(),
            task: None,
            _subs: subs,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            TransferPhase::Running { .. } | TransferPhase::Paused { .. }
        )
    }

    fn on_session_event(&mut self, event: &SessionsEvent, cx: &mut Context<Self>) {
        let (SessionsEvent::Closed(id) | SessionsEvent::Reopening(id)) = event else {
            return;
        };
        let src_match = self.source_card.read(cx).connection_id() == Some(id.as_str());
        let dst_match = self.target_card.read(cx).mode() == EndpointMode::Connection
            && self.target_card.read(cx).connection_id() == Some(id.as_str());
        if (src_match || dst_match) && self.is_busy() {
            self.stop_task(cx);
            let msg = t!("transfer.xfer.common.session_reset_aborted").to_string();
            self.logs.push(msg.clone());
            self.phase = TransferPhase::Finished {
                objects_done: 0,
                objects_total: 0,
                processed_rows: 0,
                transferred_rows: 0,
                errors: 1,
                elapsed_ms: 0,
                cancelled: true,
                fatal_error: Some(msg),
                output_path: None,
            };
            cx.notify();
        }
    }

    fn stop_task(&mut self, cx: &mut Context<Self>) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        self.pause_ctrl.set_paused(false);
        if let Some(handle) = self.cancel_slot.lock().expect("cancel mutex").clone() {
            naviduck_db::runtime::spawn(async move {
                let _ = handle().await;
            });
        }
        self.task = None;
        cx.notify();
    }

    fn step1_ready(&self, cx: &App) -> bool {
        let src = self.source_card.read(cx);
        if src.scope().is_none() || src.has_deleted_placeholder() {
            return false;
        }
        let dst = self.target_card.read(cx);
        match dst.mode() {
            EndpointMode::Connection => dst.scope().is_some() && !dst.has_deleted_placeholder(),
            EndpointMode::SqlFile => !dst.file_path(cx).is_empty(),
        }
    }

    fn same_scope_warning(&self, cx: &App) -> bool {
        let Some(src) = self.source_card.read(cx).scope() else {
            return false;
        };
        let dst = self.target_card.read(cx);
        dst.mode() == EndpointMode::Connection && dst.scope().is_some_and(|d| d == src)
    }

    fn src_lex(&self, cx: &App) -> Lex {
        self.source_card
            .read(cx)
            .active_dialect(cx)
            .map(|d| d.lex())
            .unwrap_or(STANDARD_LEX)
    }

    fn go_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            TransferStep::Connection => {
                if !self.step1_ready(cx) {
                    return;
                }
                self.step = TransferStep::Objects;
                self.load_source_objects(window, cx);
                cx.notify();
            }
            TransferStep::Objects => {
                let lex = self.src_lex(cx);
                if self
                    .step2
                    .read(cx)
                    .validate(&self.advanced, lex, cx)
                    .is_some()
                {
                    return;
                }
                self.summary_warnings = self.collect_summary_warnings(cx);
                self.step = TransferStep::Summary;
                cx.notify();
            }
            TransferStep::Summary => {
                self.request_start(window, cx);
            }
        }
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        match self.step {
            TransferStep::Connection => {}
            TransferStep::Objects => {
                self.step = TransferStep::Connection;
            }
            TransferStep::Summary => {
                self.phase = TransferPhase::Idle;
                self.step = TransferStep::Objects;
            }
        }
        cx.notify();
    }

    fn load_source_objects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.source_card.read(cx).scope() else {
            return;
        };
        let Some(dialect) = Sessions::global(cx).read(cx).dialect(&scope.connection) else {
            return;
        };
        let Some(task) = Sessions::global(cx)
            .read(cx)
            .new_session(&scope.connection, Some(&scope.database))
        else {
            return;
        };
        self.step2.update(cx, |s2, cx| {
            s2.loading = true;
            s2.load_error = None;
            cx.notify();
        });
        let step2 = self.step2.clone();
        let adv = self.advanced.clone();
        let _ = self.prefill_objects.is_empty();
        cx.spawn_in(window, async move |_, cx| {
            let res: Result<Vec<SourceObjectMeta>, String> =
                naviduck_db::runtime::spawn(async move {
                    match task.await {
                        Ok(Ok(mut sess)) => {
                            let out = if let Some(rel) = sess.relational() {
                                let _ = naviduck_session::sessions::prepare_database(
                                    rel,
                                    dialect.as_ref(),
                                    &scope.database,
                                )
                                .await;
                                let mut list = Vec::new();
                                for kind in [ObjectKind::Table, ObjectKind::View] {
                                    let obj_scope = scope.clone();
                                    if let Ok(objs) = rel.list_objects(&obj_scope, kind).await {
                                        for o in objs {
                                            if dialect.is_system_object(&o.name) {
                                                continue;
                                            }
                                            let cols = rel
                                                .table_columns(&obj_scope, &o.name)
                                                .await
                                                .unwrap_or_default();
                                            list.push(SourceObjectMeta {
                                                kind,
                                                name: o.name,
                                                columns: cols,
                                            });
                                        }
                                    }
                                }
                                Ok(list)
                            } else {
                                Err("Not a relational session".to_string())
                            };
                            let _ = sess.close().await;
                            out
                        }
                        Ok(Err(err)) => Err(err.to_string()),
                        Err(err) => Err(err.to_string()),
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = step2.update_in(cx, |s2, window, cx| {
                s2.loading = false;
                match res {
                    Ok(objs) => s2.set_objects(objs, &adv, window, cx),
                    Err(err) => {
                        s2.load_error = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn collect_summary_warnings(&self, cx: &App) -> Vec<String> {
        let mut warnings = Vec::new();
        let src_d = self.source_card.read(cx).active_dialect(cx);
        let dst_d = if self.target_card.read(cx).mode() == EndpointMode::SqlFile {
            self.target_card
                .read(cx)
                .resolved_file_dialect(src_d.clone(), cx)
        } else {
            self.target_card.read(cx).active_dialect(cx)
        };
        if let (Some(s), Some(d)) = (src_d.as_ref(), dst_d.as_ref())
            && !s.structure_sync_compatible(d.as_ref())
            && self.advanced.include_foreign_keys
        {
            warnings.push(
                "Cross-dialect transfer: foreign keys are omitted in cross-family table DDL."
                    .to_string(),
            );
        }
        warnings
    }

    fn request_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let Some(src_scope) = self.source_card.read(cx).scope() else {
            return;
        };
        let resolved_objs = self.step2.read(cx).resolved_objects(&self.advanced);
        if resolved_objs.is_empty() {
            return;
        }

        // Guard 1: Check Target connection readiness (or SqlFile path).
        let target_mode = self.target_card.read(cx).mode();
        if target_mode == EndpointMode::Connection {
            let Some(dst_scope) = self.target_card.read(cx).scope() else {
                return;
            };
            let dst_state = Sessions::global(cx).read(cx).state(&dst_scope.connection);
            if !dst_state.is_open() {
                naviduck_transfer_reopen(&dst_scope.connection, cx);
                window.push_notification(
                    gpui_kit::component::notification::Notification::info(
                        t!("transfer.xfer.common.connecting_wait").to_string(),
                    ),
                    cx,
                );
                return;
            }

            // Guard 2: Hard block on same-scope self-destruction.
            let collisions = find_self_destruction_collisions(
                &src_scope,
                &dst_scope,
                &self.advanced,
                &resolved_objs,
            );
            if !collisions.is_empty() {
                let joined = collisions.join(", ");
                window.open_alert_dialog(cx, move |alert, _, _| {
                    alert
                        .icon(lucide("triangle-alert"))
                        .title(t!("transfer.xfer.dt.block_self_destruct_title").to_string())
                        .description(
                            t!(
                                "transfer.xfer.dt.block_self_destruct_desc",
                                tables = joined.clone()
                            )
                            .to_string(),
                        )
                        .ok_text(t!("transfer.xfer.common.ok").to_string())
                });
                return;
            }

            // Guard 3: Replace-without-PK check when use_replace_insert is active.
            if self.advanced.create_records && self.advanced.use_replace_insert {
                let s2 = self.step2.read(cx);
                let mut missing_pk = Vec::new();
                for obj in &resolved_objs {
                    if obj.kind == ObjectKind::Table
                        && let Some(meta) = s2.objects.iter().find(|o| o.name == obj.source_name)
                        && !meta.columns.iter().any(|c| c.primary_key)
                    {
                        missing_pk.push(obj.source_name.clone());
                    }
                }
                if !missing_pk.is_empty() {
                    let joined = missing_pk.join(", ");
                    window.open_alert_dialog(cx, move |alert, _, _| {
                        alert
                            .icon(lucide("triangle-alert"))
                            .title(t!("transfer.xfer.dt.block_replace_pk_title").to_string())
                            .description(
                                t!(
                                    "transfer.xfer.dt.block_replace_pk_desc",
                                    tables = joined.clone()
                                )
                                .to_string(),
                            )
                            .ok_text(t!("transfer.xfer.common.ok").to_string())
                    });
                    return;
                }
            }

            // Guard 4: Probe existing target tables & confirm Drop / Empty in one AlertDialog.
            if self.advanced.drop_before_create || self.advanced.empty_target_before_insert {
                let this = cx.entity().clone();
                let adv = self.advanced.clone();
                let objs = resolved_objs.clone();
                let sess_task = Sessions::global(cx)
                    .read(cx)
                    .new_session(&dst_scope.connection, Some(&dst_scope.database));
                let dst_dialect = Sessions::global(cx).read(cx).dialect(&dst_scope.connection);
                cx.spawn_in(window, async move |_, cx| {
                    let existing = naviduck_db::runtime::spawn(async move {
                        let mut existing = BTreeSet::new();
                        if let (Some(task), Some(d)) = (sess_task, dst_dialect)
                            && let Ok(Ok(mut sess)) = task.await
                        {
                            if let Some(rel) = sess.relational() {
                                let _ = naviduck_session::sessions::prepare_database(
                                    rel,
                                    d.as_ref(),
                                    &dst_scope.database,
                                )
                                .await;
                                for k in [ObjectKind::Table, ObjectKind::View] {
                                    if let Ok(list) = rel.list_objects(&dst_scope, k).await {
                                        for o in list {
                                            existing.insert(o.name.to_lowercase());
                                        }
                                    }
                                }
                            }
                            let _ = sess.close().await;
                        }
                        existing
                    })
                    .await
                    .unwrap_or_default();
                    let matching_targets: Vec<String> = objs
                        .iter()
                        .map(|o| {
                            convert_target_name(
                                &o.source_name,
                                &adv,
                                o.mode.target_name_overridden,
                                &o.mode.target_name,
                            )
                        })
                        .filter(|t| existing.is_empty() || existing.contains(&t.to_lowercase()))
                        .collect();
                    let _ = cx.update(|window, cx| {
                        let mut paras = Vec::new();
                        if adv.drop_before_create && !matching_targets.is_empty() {
                            paras.push(
                                t!(
                                    "transfer.xfer.dt.confirm_drop_line",
                                    count = matching_targets.len(),
                                    names = matching_targets.join(", ")
                                )
                                .to_string(),
                            );
                        }
                        if adv.empty_target_before_insert
                            && !adv.drop_before_create
                            && !matching_targets.is_empty()
                        {
                            paras.push(
                                t!(
                                    "transfer.xfer.dt.confirm_empty_line",
                                    names = matching_targets.join(", ")
                                )
                                .to_string(),
                            );
                        }
                        if paras.is_empty() {
                            this.update(cx, |w, cx| w.begin_execution(window, cx));
                        } else {
                            let desc = paras.join("\n\n");
                            let this_ok = this.clone();
                            window.open_alert_dialog(cx, move |alert, _, _| {
                                let this_ok = this_ok.clone();
                                alert
                                    .icon(lucide("triangle-alert"))
                                    .title(t!("transfer.xfer.dt.confirm_danger_title").to_string())
                                    .description(desc.clone())
                                    .show_cancel(true)
                                    .ok_text(t!("transfer.xfer.common.continue_btn").to_string())
                                    .cancel_text(t!("transfer.xfer.common.cancel").to_string())
                                    .on_ok(move |_, window, cx| {
                                        let this_run = this_ok.clone();
                                        window.defer(cx, move |window, cx| {
                                            this_run.update(cx, |w, cx| {
                                                w.begin_execution(window, cx);
                                            });
                                        });
                                        true
                                    })
                            });
                        }
                    });
                })
                .detach();
                return;
            }
        } else {
            // SqlFile overwrite guard
            let path = PathBuf::from(self.target_card.read(cx).file_path(cx));
            if path.exists() {
                let this = cx.entity().clone();
                let path_s = path.display().to_string();
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let this = this.clone();
                    alert
                        .icon(lucide("triangle-alert"))
                        .title(t!("transfer.xfer.dt.confirm_overwrite_file_title").to_string())
                        .description(
                            t!(
                                "transfer.xfer.dt.confirm_overwrite_file_desc",
                                path = path_s.clone()
                            )
                            .to_string(),
                        )
                        .show_cancel(true)
                        .ok_text(t!("transfer.xfer.dt.overwrite_btn").to_string())
                        .cancel_text(t!("transfer.xfer.common.cancel").to_string())
                        .on_ok(move |_, window, cx| {
                            let this_run = this.clone();
                            window.defer(cx, move |window, cx| {
                                this_run.update(cx, |w, cx| w.begin_execution(window, cx));
                            });
                            true
                        })
                });
                return;
            }
        }

        self.begin_execution(window, cx);
    }

    fn begin_execution(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src_scope) = self.source_card.read(cx).scope() else {
            return;
        };
        let Some(src_dialect) = Sessions::global(cx).read(cx).dialect(&src_scope.connection) else {
            return;
        };
        let Some(src_task) = Sessions::global(cx)
            .read(cx)
            .new_session(&src_scope.connection, Some(&src_scope.database))
        else {
            return;
        };

        let resolved_objs = self.step2.read(cx).resolved_objects(&self.advanced);
        let selection = self.step2.read(cx).selection.clone();
        let object_modes = self.step2.read(cx).object_modes.clone();
        let adv = self.advanced.clone();
        let total = resolved_objs.len();

        let target_is_file = self.target_card.read(cx).mode() == EndpointMode::SqlFile;
        let dst_prep = if target_is_file {
            let path = PathBuf::from(self.target_card.read(cx).file_path(cx));
            let encoding = self.target_card.read(cx).selected_encoding(cx);
            let dialect = self
                .target_card
                .read(cx)
                .resolved_file_dialect(Some(Arc::clone(&src_dialect)), cx)
                .unwrap_or_else(|| Arc::clone(&src_dialect));
            PreparedTarget::SqlFile {
                path,
                encoding,
                dialect,
                target_scope: src_scope.clone(),
            }
        } else {
            let Some(dst_scope) = self.target_card.read(cx).scope() else {
                return;
            };
            let Some(dst_dialect) = Sessions::global(cx).read(cx).dialect(&dst_scope.connection)
            else {
                return;
            };
            let Some(dst_task) = Sessions::global(cx)
                .read(cx)
                .new_session(&dst_scope.connection, Some(&dst_scope.database))
            else {
                return;
            };
            let admin_task = if adv.create_target_db_schema {
                Sessions::global(cx)
                    .read(cx)
                    .new_session(&dst_scope.connection, None)
            } else {
                None
            };
            PreparedTarget::Connection {
                dst_task,
                dst_dialect,
                dst_scope,
                admin_task,
            }
        };

        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_slot = Arc::new(Mutex::new(None));
        self.pause_ctrl = PauseController::new();
        self.logs.clear();
        self.phase = TransferPhase::Running {
            objects_done: 0,
            objects_total: total,
            current_object: String::new(),
            processed_rows: 0,
            transferred_rows: 0,
            errors: 0,
            elapsed_ms: 0,
        };
        cx.notify();

        let cancel = Arc::clone(&self.cancel_flag);
        let cancel_slot = Arc::clone(&self.cancel_slot);
        let pause = Arc::clone(&self.pause_ctrl);

        let task = cx.spawn_in(window, async move |this, cx| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<TransferEvent>();
            let target_conn_id = match &dst_prep {
                PreparedTarget::Connection { dst_scope, .. } => Some(dst_scope.connection.clone()),
                PreparedTarget::SqlFile { .. } => None,
            };
            let mut run_handle = naviduck_db::runtime::spawn(async move {
                let Ok(Ok(src_sess)) = src_task.await else {
                    return Err("Failed to open source session".to_string());
                };
                let src_shared = Arc::new(tokio::sync::Mutex::new(Some(src_sess)));
                let target = match target_prep_into(dst_prep).await {
                    Ok(t) => t,
                    Err(msg) => {
                        if let Some(raw) = src_shared.lock().await.take() {
                            let _ = raw.close().await;
                        }
                        return Err(msg);
                    }
                };
                let cfg = TransferJobConfig {
                    source_session: src_shared,
                    source_dialect: src_dialect,
                    source_scope: src_scope,
                    target,
                    advanced: adv,
                    selection,
                    object_modes,
                    resolved_objects: resolved_objs,
                };
                Ok(
                    run_data_transfer(cfg, cancel, cancel_slot, pause, move |ev| {
                        let _ = tx.send(ev);
                    })
                    .await,
                )
            });

            let run_res = loop {
                tokio::select! {
                    maybe_ev = rx.recv() => {
                        if let Some(ev) = maybe_ev {
                            let _ = this.update(cx, |w, cx| {
                                w.apply_event(ev);
                                cx.notify();
                            });
                        }
                    }
                    res = &mut run_handle => {
                        while let Ok(ev) = rx.try_recv() {
                            let _ = this.update(cx, |w, _cx| w.apply_event(ev));
                        }
                        break res;
                    }
                }
            };

            let _ = this.update(cx, |w, cx| {
                match run_res {
                    Ok(Ok(rep)) => {
                        if let Some(cid) = target_conn_id
                            && !rep.cancelled
                        {
                            Workspace::global(cx).update(cx, |ws, cx| ws.database_changed(cid, cx));
                        }
                        w.phase = TransferPhase::Finished {
                            objects_done: rep.objects_done,
                            objects_total: rep.objects_total,
                            processed_rows: rep.processed_rows,
                            transferred_rows: rep.transferred_rows,
                            errors: rep.errors,
                            elapsed_ms: rep.elapsed_ms,
                            cancelled: rep.cancelled,
                            fatal_error: rep.fatal_error,
                            output_path: rep.output_path,
                        };
                    }
                    Ok(Err(msg)) => {
                        w.phase = TransferPhase::Finished {
                            objects_done: 0,
                            objects_total: total,
                            processed_rows: 0,
                            transferred_rows: 0,
                            errors: 1,
                            elapsed_ms: 0,
                            cancelled: false,
                            fatal_error: Some(msg),
                            output_path: None,
                        };
                    }
                    Err(err) => {
                        w.phase = TransferPhase::Finished {
                            objects_done: 0,
                            objects_total: total,
                            processed_rows: 0,
                            transferred_rows: 0,
                            errors: 1,
                            elapsed_ms: 0,
                            cancelled: false,
                            fatal_error: Some(err.to_string()),
                            output_path: None,
                        };
                    }
                }
                w.task = None;
                cx.notify();
            });
        });
        self.task = Some(task);
    }

    fn apply_event(&mut self, ev: TransferEvent) {
        match ev {
            TransferEvent::LogLine(line) => self.logs.push(line),
            TransferEvent::Warning(warn) => self.logs.push(format!("WARN: {warn}")),
            TransferEvent::Progress {
                objects_done,
                objects_total,
                current_object,
                processed_rows,
                transferred_rows,
                errors,
                elapsed_ms,
            } => {
                if matches!(self.phase, TransferPhase::Paused { .. }) {
                    self.phase = TransferPhase::Paused {
                        objects_done,
                        objects_total,
                        processed_rows,
                        transferred_rows,
                        errors,
                        elapsed_ms,
                    };
                } else {
                    self.phase = TransferPhase::Running {
                        objects_done,
                        objects_total,
                        current_object,
                        processed_rows,
                        transferred_rows,
                        errors,
                        elapsed_ms,
                    };
                }
            }
        }
    }

    fn build_profile(&self, cx: &App) -> TransferProfile {
        let src = self.source_card.read(cx).to_profile_ref(cx);
        let dst = self.target_card.read(cx).to_target_config(cx);
        let s2 = self.step2.read(cx);
        let data = DataTransferProfileData {
            source: src,
            target: dst,
            advanced: self.advanced.clone(),
            selection: s2.selection.clone(),
            object_modes: s2
                .object_modes
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        };
        TransferProfile::DataTransfer { version: 1, data }
    }

    fn apply_loaded_profile(
        &mut self,
        label: String,
        prof: TransferProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TransferProfile::DataTransfer { data, .. } = prof else {
            return;
        };
        let short_name = label.split(" — ").next().unwrap_or(&label).to_string();
        self.active_profile_name = Some(short_name);
        self.advanced = data.advanced;
        let selection = data.selection;
        let object_modes: HashMap<String, _> = data.object_modes.into_iter().collect();
        self.step2.update(cx, |s2, cx| {
            s2.selection = selection;
            s2.object_modes = object_modes;
            cx.notify();
        });
        self.source_card
            .update(cx, |c, cx| c.apply_profile_ref(&data.source, window, cx));
        self.target_card
            .update(cx, |c, cx| c.apply_target_config(&data.target, window, cx));
        self.step = TransferStep::Connection;
        self.phase = TransferPhase::Idle;
        cx.notify();
    }
}

enum PreparedTarget {
    SqlFile {
        path: PathBuf,
        encoding: crate::encoding::TextEncoding,
        dialect: Arc<dyn Dialect>,
        target_scope: Scope,
    },
    Connection {
        dst_task: tokio::task::JoinHandle<naviduck_db::DbResult<Box<dyn naviduck_db::Session>>>,
        dst_dialect: Arc<dyn Dialect>,
        dst_scope: Scope,
        admin_task:
            Option<tokio::task::JoinHandle<naviduck_db::DbResult<Box<dyn naviduck_db::Session>>>>,
    },
}

async fn target_prep_into(prep: PreparedTarget) -> Result<TransferTarget, String> {
    match prep {
        PreparedTarget::SqlFile {
            path,
            encoding,
            dialect,
            target_scope,
        } => Ok(TransferTarget::SqlFile {
            path,
            encoding,
            dialect,
            target_scope,
        }),
        PreparedTarget::Connection {
            dst_task,
            dst_dialect,
            dst_scope,
            admin_task,
        } => {
            let Ok(Ok(dst_sess)) = dst_task.await else {
                return Err("Failed to open target session".into());
            };
            let admin_sess = if let Some(adm) = admin_task {
                match adm.await {
                    Ok(Ok(s)) => Some(Arc::new(tokio::sync::Mutex::new(Some(s)))),
                    _ => None,
                }
            } else {
                None
            };
            Ok(TransferTarget::Connection {
                session: Arc::new(tokio::sync::Mutex::new(Some(dst_sess))),
                dialect: dst_dialect,
                scope: dst_scope,
                admin_session: admin_sess,
            })
        }
    }
}

fn naviduck_transfer_reopen(conn_id: &str, cx: &mut App) {
    crate::ui::xfer_window::dispatch_in_main_window(
        Box::new(naviduck_app_state::actions::OpenConnectionId {
            id: SharedString::from(conn_id.to_string()),
        }),
        cx,
    );
}

impl Render for DataTransferWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let is_deployment = !matches!(self.phase, TransferPhase::Idle);

        let steps = [
            StepBadge {
                number: 1,
                label: t!("transfer.xfer.dt.step1_short").to_string().into(),
                active: self.step == TransferStep::Connection && !is_deployment,
                done: self.step as usize > 0 || is_deployment,
            },
            StepBadge {
                number: 2,
                label: t!("transfer.xfer.dt.step2_short").to_string().into(),
                active: self.step == TransferStep::Objects && !is_deployment,
                done: self.step as usize > 1 || is_deployment,
            },
            StepBadge {
                number: 3,
                label: t!("transfer.xfer.dt.step3_short").to_string().into(),
                active: self.step == TransferStep::Summary && !is_deployment,
                done: matches!(self.phase, TransferPhase::Finished { .. }),
            },
        ];

        let subtitle = match (&self.phase, self.step) {
            (TransferPhase::Running { .. } | TransferPhase::Paused { .. }, _) => {
                t!("transfer.xfer.dt.header_running").to_string()
            }
            (TransferPhase::Finished { .. }, _) => {
                t!("transfer.xfer.dt.header_finished").to_string()
            }
            (TransferPhase::Idle, TransferStep::Connection) => {
                t!("transfer.xfer.dt.header_step1").to_string()
            }
            (TransferPhase::Idle, TransferStep::Objects) => {
                t!("transfer.xfer.dt.header_step2").to_string()
            }
            (TransferPhase::Idle, TransferStep::Summary) => {
                t!("transfer.xfer.dt.header_step3").to_string()
            }
        };

        let notice = if self.step == TransferStep::Connection && self.same_scope_warning(cx) {
            Some((
                false,
                t!("transfer.xfer.dt.step1_same_scope_warn")
                    .to_string()
                    .into(),
            ))
        } else {
            None
        };

        let mut extra_left = Vec::new();
        if self.step == TransferStep::Connection && !is_deployment {
            let this_opt = cx.entity().clone();
            extra_left.push(
                Button::new("dt-open-options")
                    .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                    .h(tokens::transfer::NAV_BUTTON_HEIGHT.rems())
                    .icon(lucide("sliders-horizontal"))
                    .label(t!("transfer.xfer.common.options").to_string())
                    .on_click(move |_, window, cx| {
                        let (adv, is_file, src_d, dst_d) = {
                            let w = this_opt.read(cx);
                            let is_file = w.target_card.read(cx).mode() == EndpointMode::SqlFile;
                            let src_d = w.source_card.read(cx).active_dialect(cx);
                            let dst_d = if is_file {
                                w.target_card
                                    .read(cx)
                                    .resolved_file_dialect(src_d.clone(), cx)
                            } else {
                                w.target_card.read(cx).active_dialect(cx)
                            };
                            (w.advanced.clone(), is_file, src_d, dst_d)
                        };
                        let apply_target = this_opt.clone();
                        open_transfer_options_dialog(
                            adv,
                            is_file,
                            src_d.as_ref(),
                            dst_d.as_ref(),
                            window,
                            cx,
                            move |updated, _, cx| {
                                apply_target.update(cx, |w, cx| {
                                    w.advanced = updated;
                                    cx.notify();
                                });
                            },
                        );
                    })
                    .into_any_element(),
            );
        }

        let mut nav_buttons = Vec::new();
        if is_deployment {
            if busy {
                let paused = matches!(self.phase, TransferPhase::Paused { .. });
                let this_p = cx.entity().clone();
                let this_s = cx.entity().clone();
                nav_buttons.push(nav_action_button(
                    "dt-pause-resume",
                    if paused {
                        t!("transfer.xfer.common.resume").to_string()
                    } else {
                        t!("transfer.xfer.common.pause").to_string()
                    },
                    false,
                    false,
                    false,
                    move |_, cx| {
                        this_p.update(cx, |w, cx| {
                            if w.pause_ctrl.is_paused() {
                                w.pause_ctrl.set_paused(false);
                                if let TransferPhase::Paused {
                                    objects_done,
                                    objects_total,
                                    processed_rows,
                                    transferred_rows,
                                    errors,
                                    elapsed_ms,
                                } = w.phase
                                {
                                    w.phase = TransferPhase::Running {
                                        objects_done,
                                        objects_total,
                                        current_object: String::new(),
                                        processed_rows,
                                        transferred_rows,
                                        errors,
                                        elapsed_ms,
                                    };
                                }
                            } else {
                                w.pause_ctrl.set_paused(true);
                                if let TransferPhase::Running {
                                    objects_done,
                                    objects_total,
                                    processed_rows,
                                    transferred_rows,
                                    errors,
                                    elapsed_ms,
                                    ..
                                } = w.phase
                                {
                                    w.phase = TransferPhase::Paused {
                                        objects_done,
                                        objects_total,
                                        processed_rows,
                                        transferred_rows,
                                        errors,
                                        elapsed_ms,
                                    };
                                }
                            }
                            cx.notify();
                        });
                    },
                ));
                nav_buttons.push(nav_action_button(
                    "dt-stop",
                    t!("transfer.xfer.common.stop").to_string(),
                    false,
                    true,
                    false,
                    move |_, cx| {
                        this_s.update(cx, |w, cx| w.stop_task(cx));
                    },
                ));
            } else {
                let this_b = cx.entity().clone();
                nav_buttons.push(nav_action_button(
                    "dt-back-from-done",
                    t!("transfer.xfer.common.back").to_string(),
                    false,
                    false,
                    false,
                    move |_, cx| {
                        this_b.update(cx, |w, cx| w.go_back(cx));
                    },
                ));
                nav_buttons.push(nav_action_button(
                    "dt-finish",
                    t!("transfer.xfer.common.finish").to_string(),
                    true,
                    false,
                    false,
                    |window, _| window.remove_window(),
                ));
            }
        } else {
            if self.step != TransferStep::Connection {
                let this_b = cx.entity().clone();
                nav_buttons.push(nav_action_button(
                    "dt-back",
                    t!("transfer.xfer.common.back").to_string(),
                    false,
                    false,
                    false,
                    move |_, cx| {
                        this_b.update(cx, |w, cx| w.go_back(cx));
                    },
                ));
            }
            let lex = self.src_lex(cx);
            let next_disabled = match self.step {
                TransferStep::Connection => !self.step1_ready(cx),
                TransferStep::Objects => self
                    .step2
                    .read(cx)
                    .validate(&self.advanced, lex, cx)
                    .is_some(),
                TransferStep::Summary => false,
            };
            let next_label = if self.step == TransferStep::Summary {
                t!("transfer.xfer.common.start").to_string()
            } else {
                t!("transfer.xfer.common.next").to_string()
            };
            let this_n = cx.entity().clone();
            nav_buttons.push(nav_action_button(
                "dt-next",
                next_label,
                true,
                false,
                next_disabled,
                move |window, cx| {
                    this_n.update(cx, |w, cx| w.go_next(window, cx));
                },
            ));
        }

        let swap_disabled = self.target_card.read(cx).mode() == EndpointMode::SqlFile;
        let src_ent_swap = self.source_card.clone();
        let dst_ent_swap = self.target_card.clone();

        let this_load = cx.entity().clone();
        let this_save = cx.entity().clone();
        let conn_for_save = self
            .source_card
            .read(cx)
            .connection_id()
            .map(ToOwned::to_owned);
        let active_prof = self.active_profile_name.clone();

        let body: gpui_kit::AnyElement = if is_deployment {
            render_deployment_view(&self.phase, &self.logs, window, cx).into_any_element()
        } else {
            match self.step {
                TransferStep::Connection => render_endpoint_pair(
                    &self.source_card,
                    &self.target_card,
                    swap_disabled,
                    move |window, cx| {
                        swap_endpoint_cards(&src_ent_swap, &dst_ent_swap, window, cx);
                    },
                    cx,
                )
                .into_any_element(),
                TransferStep::Objects => {
                    let src_scope = self.source_card.read(cx).scope();
                    let src_dialect = self.source_card.read(cx).active_dialect(cx);
                    let adv = self.advanced.clone();
                    self.step2.update(cx, |s2, cx| {
                        s2.render_step2(&adv, src_scope.as_ref(), src_dialect.as_ref(), window, cx)
                            .into_any_element()
                    })
                }
                TransferStep::Summary => {
                    let objs = self.step2.read(cx).resolved_objects(&self.advanced);
                    let target_lbl = match self.target_card.read(cx).mode() {
                        EndpointMode::SqlFile => {
                            PathBuf::from(self.target_card.read(cx).file_path(cx))
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("file.sql")
                                .to_string()
                        }
                        EndpointMode::Connection => self
                            .target_card
                            .read(cx)
                            .scope()
                            .map(|s| match s.schema {
                                Some(sch) => format!("{}.{sch}", s.database),
                                None => s.database,
                            })
                            .unwrap_or_default(),
                    };
                    let this_c = cx.entity().clone();
                    let this_d = cx.entity().clone();
                    render_step3_summary(
                        &objs,
                        &target_lbl,
                        &self.advanced,
                        &self.summary_warnings,
                        move |v, cx| {
                            this_c.update(cx, |w, cx| {
                                w.advanced.continue_on_error = v;
                                cx.notify();
                            });
                        },
                        move |v, cx| {
                            this_d.update(cx, |w, cx| {
                                w.advanced.drop_before_create = v;
                                if v {
                                    w.advanced.create_tables = true;
                                }
                                cx.notify();
                            });
                        },
                        cx,
                    )
                    .into_any_element()
                }
            }
        };

        v_flex()
            .size_full()
            .bg(p.window_bg)
            .text_color(p.label)
            .child(render_xfer_titlebar(
                t!("transfer.xfer.dt.title").to_string(),
                self.active_profile_name.as_deref(),
            ))
            .child(render_xfer_header(
                t!("transfer.xfer.dt.title").to_string(),
                subtitle,
                &steps,
                notice,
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
            .child(render_xfer_footer(
                busy,
                extra_left,
                nav_buttons,
                move |window, cx| {
                    let target = this_load.clone();
                    open_load_profile_dialog(
                        XferToolKind::DataTransfer,
                        window,
                        cx,
                        move |label, prof, window, cx| {
                            target.update(cx, |w, cx| {
                                w.apply_loaded_profile(label, prof, window, cx);
                            });
                        },
                    );
                },
                move |window, cx| {
                    let build_ent = this_save.clone();
                    let saved_ent = this_save.clone();
                    open_save_profile_dialog(
                        XferToolKind::DataTransfer,
                        conn_for_save.clone(),
                        active_prof.clone(),
                        move |cx| build_ent.read(cx).build_profile(cx),
                        move |saved_name, _window, cx| {
                            saved_ent.update(cx, |w, cx| {
                                w.active_profile_name = Some(saved_name.clone());
                                cx.notify();
                            });
                        },
                        window,
                        cx,
                    );
                },
                cx,
            ))
    }
}
