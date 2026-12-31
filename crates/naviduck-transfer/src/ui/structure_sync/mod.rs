//! Independent Structure Synchronization 3-step window (`F-XFER-003`, `816 × 690`,
//! min `655 × 593`, `80-data-transfer-sync.md` §§7.1–7.5).

mod options_dialogs;
mod step2_compare;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::{
    ManageConnections, OpenConnectionId, OpenQueryDraft, OpenStructureSync, TableStructureChanged,
};
use naviduck_app_state::workspace::Workspace;
use naviduck_db::CancelHandle;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    StructureCompareOptions, StructureDeployOptions, StructureSyncProfileData, TransferProfile,
};
use naviduck_schema::schema_diff::BaselineChange;
use naviduck_session::sessions::{Sessions, SessionsEvent};
use naviduck_ui::assets::lucide;
use naviduck_ui::tokens;
use rust_i18n::t;

use crate::pipeline::data_sync::MAX_QUERY_EDITOR_STMTS;
use crate::pipeline::deploy::{DeployEvent, DeployStatement};
use crate::pipeline::export::PauseController;
use crate::pipeline::structure_sync::{
    StructureCompareEvent, StructureDeployOutcome, StructureSyncCompareJob,
    execute_structure_deploy, run_structure_compare,
};
use crate::ui::bridge::{clamped_width, resolve_wizard_scope};
use crate::ui::compare_progress::{CompareProgressState, open_compare_progress_dialog};
use crate::ui::deploy_panel::{DeployPanel, DeployPanelStats, DeployTab};
use crate::ui::endpoint_picker::{
    EndpointCard, EndpointSide, render_endpoint_pair, swap_endpoint_cards,
};
use crate::ui::structure_sync::options_dialogs::{
    StructureOptionCapabilities, open_structure_compare_options_dialog,
    open_structure_deploy_options_dialog,
};
use crate::ui::structure_sync::step2_compare::{GroupByMode, Step2CompareState};
use crate::ui::xfer_window::{
    StepBadge, XferToolKind, XferWindowRegistry, dispatch_in_main_window, nav_action_button,
    open_load_profile_dialog, open_save_profile_dialog, prompt_busy_close, render_xfer_footer,
    render_xfer_header, render_xfer_titlebar, xfer_window_options,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StructureSyncStep {
    Connection = 0,
    Compare = 1,
    Deploy = 2,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DeployStatus {
    Idle,
    Running,
    Paused,
    Finished {
        total: usize,
        succeeded: usize,
        failed: usize,
        cancelled: bool,
        aborted_unknown: bool,
        fatal_error: Option<String>,
    },
}

/// Opens the independent Structure Synchronization window (`816 × 690`, min `655 × 593`).
pub fn open_structure_sync_window(action: OpenStructureSync, cx: &mut App) {
    if XferWindowRegistry::is_opening(XferToolKind::StructureSync, cx) {
        return;
    }
    XferWindowRegistry::begin_opening(XferToolKind::StructureSync, cx);

    let prefill_src = resolve_wizard_scope(action.source.clone(), cx);
    let prefill_dst = action.target.clone();

    let options = xfer_window_options(
        tokens::transfer::STRUCTURE_SYNC_MIN_WIDTH,
        tokens::transfer::STRUCTURE_SYNC_MIN_HEIGHT,
        cx,
    );
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| StructureSyncWindow::new(prefill_src, prefill_dst, window, cx));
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
            XferWindowRegistry::end_opening(XferToolKind::StructureSync, cx);
            if let Ok((handle, _)) = res {
                XferWindowRegistry::register_window(XferToolKind::StructureSync, handle, cx);
            }
        });
    })
    .detach();
}

pub(crate) struct StructureSyncWindow {
    step: StructureSyncStep,
    source_card: Entity<EndpointCard>,
    target_card: Entity<EndpointCard>,
    step2: Entity<Step2CompareState>,
    deploy_panel: Entity<DeployPanel>,
    group_by_select: Entity<SelectState<Vec<SharedString>>>,
    compare_options: StructureCompareOptions,
    deploy_options: StructureDeployOptions,
    active_profile_name: Option<String>,
    deploy_status: DeployStatus,
    comparing: bool,
    compare_progress: Option<Entity<CompareProgressState>>,
    run_id: u64,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    pause_ctrl: Arc<PauseController>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl StructureSyncWindow {
    fn new(
        prefill_src: Option<Scope>,
        prefill_dst: Option<Scope>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source_card =
            cx.new(|cx| EndpointCard::new(EndpointSide::Source, false, prefill_src, window, cx));
        let target_card =
            cx.new(|cx| EndpointCard::new(EndpointSide::Target, false, prefill_dst, window, cx));
        let step2 = cx.new(|cx| Step2CompareState::new(window, cx));
        let deploy_panel = cx.new(|cx| DeployPanel::new(window, cx));

        let group_labels: Vec<SharedString> = vec![
            t!("transfer.xfer.ss.group_by_operation").to_string().into(),
            t!("transfer.xfer.ss.group_by_type").to_string().into(),
        ];
        let group_by_select = cx.new(|cx| {
            SelectState::new(group_labels, Some(IndexPath::default().row(0)), window, cx)
        });

        let this_for_s2_opts = cx.entity().clone();
        step2.update(cx, |s2, _| {
            s2.on_deploy_opts_changed = Some(Arc::new(move |next, cx| {
                this_for_s2_opts.update(cx, |w, cx| {
                    w.deploy_options = next;
                    cx.notify();
                });
            }));
        });

        let this_for_panel = cx.entity().clone();
        let this_for_opts = cx.entity().clone();
        let this_for_copy = cx.entity().clone();
        let this_for_query = cx.entity().clone();
        deploy_panel.update(cx, |panel, _| {
            panel.set_callbacks(
                None,
                Some(Arc::new(move |updated: Vec<DeployStatement>, cx| {
                    this_for_panel.update(cx, |w, cx| {
                        w.step2.update(cx, |s2, cx| {
                            if let Some(plan) = s2.deploy_plan.as_mut() {
                                plan.statements = updated;
                                plan.script_customized = true;
                            }
                            cx.notify();
                        });
                        cx.notify();
                    });
                })),
            );
            panel.set_extra_actions(
                Some(Arc::new(move |window, cx| {
                    let opts = this_for_opts.read(cx).deploy_options.clone();
                    let target_w = this_for_opts.clone();
                    open_structure_deploy_options_dialog(opts, window, cx, move |next, _, cx| {
                        target_w.update(cx, |w, cx| {
                            w.deploy_options = next.clone();
                            w.step2.update(cx, |s2, cx| {
                                s2.deploy_options = next;
                                cx.notify();
                            });
                            cx.notify();
                        });
                    });
                })),
                Some(Arc::new(move |window, cx| {
                    let Some(plan) = this_for_copy.read(cx).step2.read(cx).deploy_plan.as_ref()
                    else {
                        return;
                    };
                    let (sql, truncated) = plan.compose_clipboard_capped();
                    cx.write_to_clipboard(ClipboardItem::new_string(sql));
                    let msg = if truncated {
                        t!("transfer.xfer.deploy.clipboard_truncated").to_string()
                    } else {
                        t!("transfer.xfer.common.copied").to_string()
                    };
                    window.push_notification(
                        gpui_kit::component::notification::Notification::info(msg),
                        cx,
                    );
                })),
                Some(Arc::new(move |window, cx| {
                    let Some(plan) = this_for_query.read(cx).step2.read(cx).deploy_plan.as_ref()
                    else {
                        return;
                    };
                    let scope = plan.target_scope.clone();
                    let (sql, truncated) = plan.compose_query_editor_capped();
                    dispatch_in_main_window(
                        Box::new(OpenQueryDraft {
                            connection: scope.connection.into(),
                            database: scope.database.into(),
                            schema: scope.schema.map(Into::into),
                            sql: sql.into(),
                        }),
                        cx,
                    );
                    if truncated {
                        window.push_notification(
                            gpui_kit::component::notification::Notification::warning(
                                t!(
                                    "transfer.xfer.deploy.query_editor_truncated",
                                    limit = MAX_QUERY_EDITOR_STMTS
                                )
                                .to_string(),
                            ),
                            cx,
                        );
                    }
                })),
            );
        });

        let window_handle = window.window_handle();
        let subs = vec![
            cx.observe(&source_card, |_, _, cx| cx.notify()),
            cx.observe(&target_card, |_, _, cx| cx.notify()),
            cx.observe(&step2, |_, _, cx| cx.notify()),
            cx.subscribe(
                &group_by_select,
                |this, sel, ev: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(_) = ev;
                    if let Some(row) = sel.read(cx).selected_index(cx).map(|p| p.row) {
                        let mode = if row == 1 {
                            GroupByMode::ObjectType
                        } else {
                            GroupByMode::Operation
                        };
                        this.step2.update(cx, |s2, cx| s2.set_group_by(mode, cx));
                    }
                },
            ),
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
            step: StructureSyncStep::Connection,
            source_card,
            target_card,
            step2,
            deploy_panel,
            group_by_select,
            compare_options: StructureCompareOptions::default(),
            deploy_options: StructureDeployOptions::default(),
            active_profile_name: None,
            deploy_status: DeployStatus::Idle,
            comparing: false,
            compare_progress: None,
            run_id: 0,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            pause_ctrl: PauseController::new(),
            task: None,
            _subs: subs,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.comparing
            || matches!(
                self.deploy_status,
                DeployStatus::Running | DeployStatus::Paused
            )
    }

    fn is_deploying(&self) -> bool {
        matches!(
            self.deploy_status,
            DeployStatus::Running | DeployStatus::Paused
        )
    }

    fn on_session_event(&mut self, event: &SessionsEvent, cx: &mut Context<Self>) {
        let (SessionsEvent::Closed(id) | SessionsEvent::Reopening(id)) = event else {
            return;
        };
        let src_match = self.source_card.read(cx).connection_id() == Some(id.as_str());
        let dst_match = self.target_card.read(cx).connection_id() == Some(id.as_str());
        if (src_match || dst_match) && self.is_busy() {
            self.stop_task(cx);
            let msg = t!("transfer.xfer.common.session_reset_aborted").to_string();
            self.deploy_panel.update(cx, |p, cx| {
                p.set_busy(false, cx);
                p.push_log(msg.clone(), cx);
            });
            self.deploy_status = DeployStatus::Finished {
                total: 0,
                succeeded: 0,
                failed: 1,
                cancelled: true,
                aborted_unknown: false,
                fatal_error: Some(msg),
            };
            cx.notify();
        }
    }

    fn stop_task(&mut self, cx: &mut Context<Self>) {
        self.run_id += 1;
        self.cancel_flag.store(true, Ordering::Relaxed);
        self.pause_ctrl.set_paused(false);
        if let Some(handle) = self.cancel_slot.lock().expect("cancel mutex").clone() {
            naviduck_db::runtime::spawn(async move {
                let _ = handle().await;
            });
        }
        self.comparing = false;
        self.task = None;
        self.deploy_panel.update(cx, |p, cx| p.set_busy(false, cx));
        cx.notify();
    }

    /// Evaluates whether the selected source and target endpoints support Structure Sync.
    /// Returns `None` when ready, or `Some((is_error, message))` describing why Compare is disabled.
    fn step1_block_reason(&self, cx: &App) -> Option<(bool, String)> {
        let src = self.source_card.read(cx);
        let dst = self.target_card.read(cx);
        let src_dialect = src.active_dialect(cx);
        let dst_dialect = dst.active_dialect(cx);

        if let Some(sd) = &src_dialect
            && !sd.features().table_designer
        {
            return Some((
                true,
                t!("transfer.xfer.ss.err_table_designer_disabled").to_string(),
            ));
        }
        if let Some(dd) = &dst_dialect
            && !dd.features().table_designer
        {
            return Some((
                true,
                t!("transfer.xfer.ss.err_table_designer_disabled").to_string(),
            ));
        }
        if let (Some(sd), Some(dd)) = (&src_dialect, &dst_dialect)
            && !sd.structure_sync_compatible(dd.as_ref())
        {
            return Some((true, t!("transfer.xfer.ss.err_cross_family").to_string()));
        }

        let src_scope = src.scope()?;
        let dst_scope = dst.scope()?;
        if src.has_deleted_placeholder() || dst.has_deleted_placeholder() {
            return Some((
                true,
                t!("transfer.xfer.endpoint.deleted_placeholder").to_string(),
            ));
        }
        if src_scope == dst_scope {
            return Some((false, t!("transfer.xfer.ss.err_same_scope").to_string()));
        }
        None
    }

    fn step1_ready(&self, cx: &App) -> bool {
        let src = self.source_card.read(cx);
        let dst = self.target_card.read(cx);
        src.scope().is_some()
            && dst.scope().is_some()
            && !src.has_deleted_placeholder()
            && !dst.has_deleted_placeholder()
            && self.step1_block_reason(cx).is_none()
    }

    fn option_capabilities(&self, cx: &App) -> StructureOptionCapabilities {
        let src = self.source_card.read(cx);
        let dst = self.target_card.read(cx);
        let src_d = src.active_dialect(cx);
        let dst_d = dst.active_dialect(cx);
        let (src_drv, src_ver) = src.driver_and_version(cx);
        let (dst_drv, dst_ver) = dst.driver_and_version(cx);
        StructureOptionCapabilities::from_dialects(
            src_d.as_deref(),
            &src_drv,
            &src_ver,
            dst_d.as_deref(),
            &dst_drv,
            &dst_ver,
        )
    }

    fn start_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() || !self.step1_ready(cx) {
            return;
        }
        let Some(src_scope) = self.source_card.read(cx).scope() else {
            return;
        };
        let Some(dst_scope) = self.target_card.read(cx).scope() else {
            return;
        };
        let src_open = Sessions::global(cx)
            .read(cx)
            .state(&src_scope.connection)
            .is_open();
        let dst_open = Sessions::global(cx)
            .read(cx)
            .state(&dst_scope.connection)
            .is_open();
        if !src_open {
            dispatch_in_main_window(
                Box::new(OpenConnectionId {
                    id: src_scope.connection.clone().into(),
                }),
                cx,
            );
        }
        if !dst_open {
            dispatch_in_main_window(
                Box::new(OpenConnectionId {
                    id: dst_scope.connection.clone().into(),
                }),
                cx,
            );
        }
        if !src_open || !dst_open {
            window.push_notification(
                gpui_kit::component::notification::Notification::info(
                    t!("transfer.xfer.common.connecting_wait").to_string(),
                ),
                cx,
            );
            return;
        }

        let Some(src_dialect) = Sessions::global(cx).read(cx).dialect(&src_scope.connection) else {
            return;
        };
        let Some(dst_dialect) = Sessions::global(cx).read(cx).dialect(&dst_scope.connection) else {
            return;
        };
        let Some(src_task) = Sessions::global(cx)
            .read(cx)
            .new_session(&src_scope.connection, Some(&src_scope.database))
        else {
            return;
        };
        let Some(dst_task) = Sessions::global(cx)
            .read(cx)
            .new_session(&dst_scope.connection, Some(&dst_scope.database))
        else {
            return;
        };

        let (src_drv, src_ver) = self.source_card.read(cx).driver_and_version(cx);
        let (dst_drv, dst_ver) = self.target_card.read(cx).driver_and_version(cx);
        let include_system = naviduck_app_state::settings::Settings::global(cx).show_system_objects;

        self.run_id += 1;
        let current_run_id = self.run_id;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_slot = Arc::new(Mutex::new(None));
        self.comparing = true;

        let this_for_cancel = cx.entity().clone();
        let prog_entity = cx.new(|_| {
            CompareProgressState::new(0, move |window, cx| {
                this_for_cancel.update(cx, |w, cx| {
                    w.stop_task(cx);
                });
                window.close_dialog(cx);
                window.push_notification(
                    gpui_kit::component::notification::Notification::info(
                        t!("transfer.xfer.ds.compare_cancelled_toast").to_string(),
                    ),
                    cx,
                );
            })
        });
        self.compare_progress = Some(prog_entity.clone());
        open_compare_progress_dialog(prog_entity.clone(), window, cx);

        let options = self.compare_options.clone();
        let cancel = Arc::clone(&self.cancel_flag);
        let cancel_slot = Arc::clone(&self.cancel_slot);
        let dst_dialect_ui = Arc::clone(&dst_dialect);
        let dst_scope_ui = dst_scope.clone();
        let dst_drv_ui = dst_drv.clone();
        let dst_ver_ui = dst_ver.clone();
        let opts_ui = options.clone();

        let task = cx.spawn_in(window, async move |this, cx| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<StructureCompareEvent>();
            let mut handle = naviduck_db::runtime::spawn(async move {
                let Ok(Ok(src_sess)) = src_task.await else {
                    return Err("Failed to open source session".to_string());
                };
                let src_shared = Arc::new(tokio::sync::Mutex::new(Some(src_sess)));
                let Ok(Ok(dst_sess)) = dst_task.await else {
                    if let Some(raw) = src_shared.lock().await.take() {
                        let _ = raw.close().await;
                    }
                    return Err("Failed to open target session".to_string());
                };
                let dst_shared = Arc::new(tokio::sync::Mutex::new(Some(dst_sess)));
                let job = StructureSyncCompareJob {
                    source_session: src_shared,
                    target_session: dst_shared,
                    source_dialect: src_dialect,
                    target_dialect: dst_dialect,
                    source_scope: src_scope,
                    target_scope: dst_scope,
                    source_driver: src_drv,
                    source_version: src_ver,
                    target_driver: dst_drv,
                    target_version: dst_ver,
                    options,
                    include_system,
                };
                Ok(
                    run_structure_compare(job, cancel, cancel_slot, move |ev| {
                        let _ = tx.send(ev);
                    })
                    .await,
                )
            });

            let run_res = loop {
                tokio::select! {
                    maybe_ev = rx.recv() => {
                        if let Some(StructureCompareEvent::Progress { current_object, stage, .. }) = maybe_ev {
                            prog_entity.update(cx, |p, cx| {
                                p.update_progress(0, 0, current_object, stage, cx);
                            });
                        }
                    }
                    res = &mut handle => {
                        break res;
                    }
                }
            };

            let _ = this.update_in(cx, |w, window, cx| {
                if w.run_id != current_run_id {
                    return;
                }
                w.comparing = false;
                w.compare_progress = None;
                w.task = None;
                window.close_all_dialogs(cx);

                match run_res {
                    Ok(Ok(report)) => {
                        if report.cancelled {
                            window.push_notification(
                                gpui_kit::component::notification::Notification::info(
                                    t!("transfer.xfer.ds.compare_cancelled_toast").to_string(),
                                ),
                                cx,
                            );
                            cx.notify();
                            return;
                        }
                        if let Some(err) = report.fatal_error {
                            window.push_notification(
                                gpui_kit::component::notification::Notification::error(err),
                                cx,
                            );
                            cx.notify();
                            return;
                        }
                        let dep_opts = w.deploy_options.clone();
                        w.step2.update(cx, |s2, cx| {
                            s2.set_results(
                                report.plan.items,
                                dst_scope_ui,
                                dst_dialect_ui,
                                dst_drv_ui,
                                dst_ver_ui,
                                opts_ui,
                                dep_opts,
                                window,
                                cx,
                            );
                        });
                        w.step = StructureSyncStep::Compare;
                    }
                    Ok(Err(err)) => {
                        window.push_notification(
                            gpui_kit::component::notification::Notification::error(err),
                            cx,
                        );
                    }
                    Err(err) => {
                        window.push_notification(
                            gpui_kit::component::notification::Notification::error(
                                err.to_string(),
                            ),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        });
        self.task = Some(task);
        cx.notify();
    }

    fn enter_deploy_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.step2.read(cx).deploy_plan.clone() else {
            return;
        };
        if plan.statements.is_empty() {
            return;
        }
        self.deploy_panel.update(cx, |panel, cx| {
            panel.set_query_scope(Some(plan.target_scope.clone()));
            panel.set_statements(plan.statements.clone(), window, cx);
            panel.clear_logs(cx);
            panel.set_stats(None, cx);
            panel.set_truncation_banner(None, cx);
            panel.set_active_tab(DeployTab::Script, cx);
        });
        self.deploy_status = DeployStatus::Idle;
        self.step = StructureSyncStep::Deploy;
        cx.notify();
    }

    fn begin_deploy(
        &mut self,
        skip_baseline_check: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        let Some(plan) = self.step2.read(cx).deploy_plan.clone() else {
            return;
        };
        let total_active = plan.statements.iter().filter(|s| s.enabled).count();
        if total_active == 0 {
            return;
        }
        let dst_scope = plan.target_scope.clone();
        let Some(dst_task) = Sessions::global(cx)
            .read(cx)
            .new_session(&dst_scope.connection, Some(&dst_scope.database))
        else {
            return;
        };

        self.run_id += 1;
        let current_run_id = self.run_id;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_slot = Arc::new(Mutex::new(None));
        self.pause_ctrl = PauseController::new();
        self.deploy_status = DeployStatus::Running;
        self.deploy_panel.update(cx, |p, cx| {
            p.set_busy(true, cx);
            p.clear_logs(cx);
            p.set_stats(
                Some(DeployPanelStats {
                    total: total_active,
                    succeeded: 0,
                    failed: 0,
                    elapsed_ms: 0,
                }),
                cx,
            );
            p.set_active_tab(DeployTab::Log, cx);
        });
        cx.notify();

        let opts = self.deploy_options.clone();
        let cancel = Arc::clone(&self.cancel_flag);
        let cancel_slot = Arc::clone(&self.cancel_slot);
        let pause = Arc::clone(&self.pause_ctrl);
        let deploy_panel = self.deploy_panel.clone();
        let target_conn_id = dst_scope.connection.clone();
        let target_scope_for_refresh = dst_scope.clone();

        let task = cx.spawn_in(window, async move |this, cx| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<DeployEvent>();
            let mut handle = naviduck_db::runtime::spawn(async move {
                let Ok(Ok(dst_sess)) = dst_task.await else {
                    return Err("Failed to open target session".to_string());
                };
                let dst_shared = Arc::new(tokio::sync::Mutex::new(Some(dst_sess)));
                Ok(execute_structure_deploy(
                    dst_shared,
                    plan,
                    opts,
                    skip_baseline_check,
                    cancel,
                    cancel_slot,
                    pause,
                    move |ev| {
                        let _ = tx.send(ev);
                    },
                )
                .await)
            });

            let run_res = loop {
                tokio::select! {
                    maybe_ev = rx.recv() => {
                        if let Some(ev) = maybe_ev {
                            deploy_panel.update(cx, |p, cx| match ev {
                                DeployEvent::LogLine(line) => p.push_log(line, cx),
                                DeployEvent::Progress { total, succeeded, failed, elapsed_ms, .. } => {
                                    p.set_stats(Some(DeployPanelStats { total, succeeded, failed, elapsed_ms }), cx);
                                }
                            });
                        }
                    }
                    res = &mut handle => {
                        while let Ok(ev) = rx.try_recv() {
                            deploy_panel.update(cx, |p, cx| match ev {
                                DeployEvent::LogLine(line) => p.push_log(line, cx),
                                DeployEvent::Progress { total, succeeded, failed, elapsed_ms, .. } => {
                                    p.set_stats(Some(DeployPanelStats { total, succeeded, failed, elapsed_ms }), cx);
                                }
                            });
                        }
                        break res;
                    }
                }
            };

            let _ = this.update_in(cx, |w, window, cx| {
                if w.run_id != current_run_id {
                    return;
                }
                w.task = None;
                w.deploy_panel.update(cx, |p, cx| p.set_busy(false, cx));
                match run_res {
                    Ok(Ok(StructureDeployOutcome::BaselineChanged(changes))) => {
                        w.deploy_status = DeployStatus::Idle;
                        w.show_baseline_changed_dialog(&changes, window, cx);
                    }
                    Ok(Ok(StructureDeployOutcome::Completed(rep))) => {
                        if !rep.cancelled {
                            Workspace::global(cx)
                                .update(cx, |ws, cx| ws.database_changed(target_conn_id, cx));
                            dispatch_in_main_window(
                                Box::new(TableStructureChanged {
                                    scope: target_scope_for_refresh,
                                }),
                                cx,
                            );
                        }
                        let summary = t!(
                            "transfer.xfer.ds.deploy_finished_msg",
                            total = rep.total,
                            succeeded = rep.succeeded,
                            failed = rep.failed
                        )
                        .to_string();
                        w.deploy_panel.update(cx, |p, cx| {
                            p.set_stats(
                                Some(DeployPanelStats {
                                    total: rep.total,
                                    succeeded: rep.succeeded,
                                    failed: rep.failed,
                                    elapsed_ms: rep.elapsed_ms,
                                }),
                                cx,
                            );
                            p.push_log(summary, cx);
                        });
                        w.deploy_status = DeployStatus::Finished {
                            total: rep.total,
                            succeeded: rep.succeeded,
                            failed: rep.failed,
                            cancelled: rep.cancelled,
                            aborted_unknown: rep.aborted_unknown,
                            fatal_error: rep.fatal_error,
                        };
                    }
                    Ok(Err(msg)) => {
                        w.deploy_panel
                            .update(cx, |p, cx| p.push_log(format!("ERROR: {msg}"), cx));
                        w.deploy_status = DeployStatus::Finished {
                            total: 0,
                            succeeded: 0,
                            failed: 1,
                            cancelled: false,
                            aborted_unknown: false,
                            fatal_error: Some(msg),
                        };
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        w.deploy_panel
                            .update(cx, |p, cx| p.push_log(format!("ERROR: {msg}"), cx));
                        w.deploy_status = DeployStatus::Finished {
                            total: 0,
                            succeeded: 0,
                            failed: 1,
                            cancelled: false,
                            aborted_unknown: false,
                            fatal_error: Some(msg),
                        };
                    }
                }
                cx.notify();
            });
        });
        self.task = Some(task);
        cx.notify();
    }

    fn show_baseline_changed_dialog(
        &mut self,
        changes: &[BaselineChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let names = changes
            .iter()
            .map(|c| format!("• {} ({})", c.name, c.reason))
            .collect::<Vec<_>>()
            .join("\n");
        let body = t!("transfer.xfer.ss.baseline_changed_body", objects = names).to_string();
        let this_continue = cx.entity().clone();
        let this_recompare = cx.entity().clone();

        window.open_dialog(cx, move |dialog, window, _| {
            let cont = this_continue.clone();
            let recomp = this_recompare.clone();
            let content = v_flex()
                .w_full()
                .gap(tokens::form::ROW_GAP.rems())
                .child(
                    div()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .child(body.clone()),
                )
                .child(crate::ui::xfer_window::action_dialog_footer(vec![
                    Button::new("ss-baseline-continue")
                        .small()
                        .label(t!("transfer.xfer.ss.baseline_continue_btn").to_string())
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            cont.update(cx, |w, cx| w.begin_deploy(true, window, cx));
                        })
                        .into_any_element(),
                    Button::new("ss-baseline-recompare")
                        .small()
                        .primary()
                        .label(t!("transfer.xfer.ss.baseline_recompare_btn").to_string())
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            recomp.update(cx, |w, cx| {
                                w.deploy_status = DeployStatus::Idle;
                                w.start_compare(window, cx);
                            });
                        })
                        .into_any_element(),
                ]));
            dialog
                .w(clamped_width(
                    tokens::transfer::IMPORT_CONFLICT_WIDTH,
                    window,
                ))
                .title(t!("transfer.xfer.ss.baseline_changed_title").to_string())
                .child(content)
        });
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        match self.step {
            StructureSyncStep::Connection => {}
            StructureSyncStep::Compare => self.step = StructureSyncStep::Connection,
            StructureSyncStep::Deploy => {
                self.deploy_status = DeployStatus::Idle;
                self.step = StructureSyncStep::Compare;
            }
        }
        cx.notify();
    }

    fn build_profile(&self, cx: &App) -> TransferProfile {
        TransferProfile::StructureSync {
            version: 1,
            data: StructureSyncProfileData {
                source: self.source_card.read(cx).to_profile_ref(cx),
                target: self.target_card.read(cx).to_profile_ref(cx),
                options: self.compare_options.clone(),
                deploy_options: self.deploy_options.clone(),
            },
        }
    }

    fn apply_loaded_profile(
        &mut self,
        label: String,
        prof: TransferProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TransferProfile::StructureSync { data, .. } = prof else {
            return;
        };
        let short_name = label.split(" — ").next().unwrap_or(&label).to_string();
        self.active_profile_name = Some(short_name);
        self.compare_options = data.options;
        self.deploy_options = data.deploy_options.clone();
        self.source_card
            .update(cx, |c, cx| c.apply_profile_ref(&data.source, window, cx));
        self.target_card
            .update(cx, |c, cx| c.apply_profile_ref(&data.target, window, cx));
        self.step2.update(cx, |s2, cx| {
            s2.deploy_options = data.deploy_options;
            s2.clear(window, cx);
        });
        self.deploy_status = DeployStatus::Idle;
        self.step = StructureSyncStep::Connection;
        cx.notify();
    }
}

impl Render for StructureSyncWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = t!("transfer.xfer.ss.title").to_string();
        window.set_window_title(&title);

        let busy = self.is_busy();
        let deploying = self.is_deploying();

        let steps = [
            StepBadge {
                number: 1,
                label: t!("transfer.xfer.ss.step1_short").to_string().into(),
                active: self.step == StructureSyncStep::Connection,
                done: self.step as usize > 0,
            },
            StepBadge {
                number: 2,
                label: t!("transfer.xfer.ss.step2_short").to_string().into(),
                active: self.step == StructureSyncStep::Compare,
                done: self.step as usize > 1,
            },
            StepBadge {
                number: 3,
                label: t!("transfer.xfer.ss.step3_short").to_string().into(),
                active: self.step == StructureSyncStep::Deploy,
                done: matches!(self.deploy_status, DeployStatus::Finished { .. }),
            },
        ];

        let subtitle = match self.step {
            StructureSyncStep::Connection => t!("transfer.xfer.ss.header_step1").to_string(),
            StructureSyncStep::Compare => t!("transfer.xfer.ss.header_step2").to_string(),
            StructureSyncStep::Deploy => t!("transfer.xfer.ss.header_step3").to_string(),
        };

        let notice = if self.step == StructureSyncStep::Connection {
            self.step1_block_reason(cx)
                .map(|(err, msg)| (err, SharedString::from(msg)))
        } else {
            None
        };

        let body = match self.step {
            StructureSyncStep::Connection => render_endpoint_pair(
                &self.source_card,
                &self.target_card,
                false,
                {
                    let src = self.source_card.clone();
                    let dst = self.target_card.clone();
                    move |window, cx| {
                        swap_endpoint_cards(&src, &dst, window, cx);
                    }
                },
                cx,
            )
            .into_any_element(),
            StructureSyncStep::Compare => self.step2.clone().into_any_element(),
            StructureSyncStep::Deploy => {
                let non_tx = self
                    .step2
                    .read(cx)
                    .deploy_plan
                    .as_ref()
                    .is_some_and(|pl| !pl.target_dialect.features().transactional_ddl);
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(tokens::form::ROW_GAP.rems())
                    .when(non_tx, |col| {
                        col.child(Alert::warning(
                            "ss-non-tx-ddl-warning",
                            t!("transfer.xfer.ss.non_transactional_warning").to_string(),
                        ))
                    })
                    .child(self.deploy_panel.clone())
                    .into_any_element()
            }
        };

        let extra_left = match self.step {
            StructureSyncStep::Connection => vec![
                Button::new("ss-options")
                    .small()
                    .min_w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                    .disabled(busy)
                    .icon(lucide("sliders-horizontal"))
                    .label(t!("transfer.xfer.common.options").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        let opts = this.compare_options.clone();
                        let caps = this.option_capabilities(cx);
                        let entity = cx.entity().clone();
                        open_structure_compare_options_dialog(
                            opts,
                            caps,
                            window,
                            cx,
                            move |next, _, cx| {
                                entity.update(cx, |w, cx| {
                                    w.compare_options = next;
                                    cx.notify();
                                });
                            },
                        );
                    }))
                    .into_any_element(),
                Button::new("ss-manage-connections")
                    .small()
                    .ghost()
                    .disabled(busy)
                    .label(t!("transfer.xfer.ss.manage_connections").to_string())
                    .on_click(|_, _, cx| {
                        dispatch_in_main_window(Box::new(ManageConnections), cx);
                    })
                    .into_any_element(),
            ],
            StructureSyncStep::Compare => vec![
                div()
                    .w(tokens::form::LABEL_COLUMN.rems() * 1.6)
                    .child(Select::new(&self.group_by_select).small())
                    .into_any_element(),
            ],
            StructureSyncStep::Deploy => Vec::new(),
        };

        let nav_buttons = match self.step {
            StructureSyncStep::Connection => {
                let this_c = cx.entity().clone();
                vec![nav_action_button(
                    "ss-compare",
                    t!("transfer.xfer.ss.compare").to_string(),
                    true,
                    false,
                    busy || !self.step1_ready(cx),
                    move |window, cx| {
                        this_c.update(cx, |this, cx| this.start_compare(window, cx));
                    },
                )]
            }
            StructureSyncStep::Compare => {
                let any_selected = self.step2.read(cx).has_any_selected();
                let this_b = cx.entity().clone();
                let this_r = cx.entity().clone();
                let this_n = cx.entity().clone();
                vec![
                    nav_action_button(
                        "ss-back",
                        t!("transfer.xfer.common.back").to_string(),
                        false,
                        false,
                        busy,
                        move |_, cx| {
                            this_b.update(cx, |this, cx| this.go_back(cx));
                        },
                    ),
                    nav_action_button(
                        "ss-recompare",
                        t!("transfer.xfer.ds.recompare").to_string(),
                        false,
                        false,
                        busy,
                        move |window, cx| {
                            this_r.update(cx, |this, cx| this.start_compare(window, cx));
                        },
                    ),
                    nav_action_button(
                        "ss-next",
                        t!("transfer.xfer.common.next").to_string(),
                        true,
                        false,
                        busy || !any_selected,
                        move |window, cx| {
                            this_n.update(cx, |this, cx| this.enter_deploy_step(window, cx));
                        },
                    ),
                ]
            }
            StructureSyncStep::Deploy => {
                if deploying {
                    let paused = self.deploy_status == DeployStatus::Paused;
                    let this_p = cx.entity().clone();
                    let this_s = cx.entity().clone();
                    vec![
                        nav_action_button(
                            "ss-pause",
                            if paused {
                                t!("transfer.xfer.common.resume").to_string()
                            } else {
                                t!("transfer.xfer.common.pause").to_string()
                            },
                            false,
                            false,
                            false,
                            move |_, cx| {
                                this_p.update(cx, |this, cx| {
                                    let next = !paused;
                                    this.pause_ctrl.set_paused(next);
                                    this.deploy_status = if next {
                                        DeployStatus::Paused
                                    } else {
                                        DeployStatus::Running
                                    };
                                    cx.notify();
                                });
                            },
                        ),
                        nav_action_button(
                            "ss-stop",
                            t!("transfer.xfer.common.stop").to_string(),
                            false,
                            true,
                            false,
                            move |_, cx| {
                                this_s.update(cx, |this, cx| {
                                    this.stop_task(cx);
                                    this.deploy_status = DeployStatus::Finished {
                                        total: 0,
                                        succeeded: 0,
                                        failed: 0,
                                        cancelled: true,
                                        aborted_unknown: false,
                                        fatal_error: None,
                                    };
                                    cx.notify();
                                });
                            },
                        ),
                    ]
                } else {
                    let finished = matches!(self.deploy_status, DeployStatus::Finished { .. });
                    let has_stmts = self
                        .step2
                        .read(cx)
                        .deploy_plan
                        .as_ref()
                        .is_some_and(|pl| pl.statements.iter().any(|s| s.enabled));
                    let this_b = cx.entity().clone();
                    let this_r = cx.entity().clone();
                    let this_st = cx.entity().clone();
                    let mut btns = vec![nav_action_button(
                        "ss-back",
                        t!("transfer.xfer.common.back").to_string(),
                        false,
                        false,
                        false,
                        move |_, cx| {
                            this_b.update(cx, |this, cx| this.go_back(cx));
                        },
                    )];
                    if finished {
                        btns.push(nav_action_button(
                            "ss-recompare",
                            t!("transfer.xfer.ds.recompare").to_string(),
                            false,
                            false,
                            false,
                            move |window, cx| {
                                this_r.update(cx, |this, cx| {
                                    this.deploy_status = DeployStatus::Idle;
                                    this.start_compare(window, cx);
                                });
                            },
                        ));
                    }
                    btns.push(nav_action_button(
                        "ss-start",
                        t!("transfer.xfer.common.start").to_string(),
                        true,
                        false,
                        !has_stmts,
                        move |window, cx| {
                            this_st.update(cx, |this, cx| this.begin_deploy(false, window, cx));
                        },
                    ));
                    btns
                }
            }
        };

        let this_load = cx.entity().clone();
        let on_load_profile = move |window: &mut Window, cx: &mut App| {
            let entity = this_load.clone();
            open_load_profile_dialog(
                XferToolKind::StructureSync,
                window,
                cx,
                move |label, prof, window, cx| {
                    entity.update(cx, |w, cx| {
                        w.apply_loaded_profile(label, prof, window, cx);
                    });
                },
            );
        };

        let this_save = cx.entity().clone();
        let on_save_profile = move |window: &mut Window, cx: &mut App| {
            let entity = this_save.clone();
            let (src_conn, active_name, prof) = {
                let w = entity.read(cx);
                (
                    w.source_card
                        .read(cx)
                        .connection_id()
                        .map(ToString::to_string),
                    w.active_profile_name.clone(),
                    w.build_profile(cx),
                )
            };
            open_save_profile_dialog(
                XferToolKind::StructureSync,
                src_conn,
                active_name,
                move |_| prof.clone(),
                move |saved_name, _, cx| {
                    entity.update(cx, |w, cx| {
                        w.active_profile_name = Some(saved_name);
                        cx.notify();
                    });
                },
                window,
                cx,
            );
        };

        let p = naviduck_ui::palette(cx);
        v_flex()
            .size_full()
            .bg(p.window_bg)
            .child(render_xfer_titlebar(
                title,
                self.active_profile_name.as_deref(),
            ))
            .child(render_xfer_header(
                t!("transfer.xfer.ss.title").to_string(),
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
                on_load_profile,
                on_save_profile,
                cx,
            ))
    }
}
