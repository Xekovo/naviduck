//! Independent Data Synchronization 4-step window (`F-XFER-002`, `816 × 690`, min `700 × 632`,
//! `80-data-transfer-sync.md` §§6.1–6.7).

mod options_dialogs;
mod step2_mapping;
mod step3_compare;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window,
};
use naviduck_app_state::actions::{OpenConnectionId, OpenDataSync, OpenQueryDraft};
use naviduck_app_state::workspace::Workspace;
use naviduck_db::CancelHandle;
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    DataSyncCompareOptions, DataSyncDeployOptions, DataSyncProfileData, TransferProfile,
};
use naviduck_session::sessions::{Sessions, SessionsEvent};
use naviduck_ui::assets::lucide;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::data_sync::{
    CompareEvent, DataSyncCompareJob, MAX_IN_MEMORY_DEPLOY_STMTS, MAX_QUERY_EDITOR_STMTS,
    SyncDeployPlan, TableMeta, any_valid_mapping_enabled, build_sync_deploy_plan,
    execute_sync_deploy_plan, load_table_metas, run_data_sync_compare,
};
use crate::pipeline::deploy::{DeployEvent, DeployStatement};
use crate::pipeline::export::PauseController;
use crate::ui::bridge::resolve_wizard_scope;
use crate::ui::compare_progress::{CompareProgressState, open_compare_progress_dialog};
use crate::ui::data_sync::options_dialogs::{
    open_data_sync_compare_options_dialog, open_data_sync_deploy_options_dialog,
};
use crate::ui::data_sync::step2_mapping::Step2MappingState;
use crate::ui::data_sync::step3_compare::Step3CompareState;
use crate::ui::deploy_panel::{DeployPanel, DeployPanelStats, DeployTab};
use crate::ui::endpoint_picker::{
    EndpointCard, EndpointSide, render_endpoint_pair, swap_endpoint_cards,
};
use crate::ui::xfer_window::{
    StepBadge, XferToolKind, XferWindowRegistry, dispatch_in_main_window, nav_action_button,
    open_load_profile_dialog, open_save_profile_dialog, prompt_busy_close, render_xfer_footer,
    render_xfer_header, render_xfer_titlebar, xfer_window_options,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DataSyncStep {
    Connection = 0,
    Mapping = 1,
    Compare = 2,
    Deploy = 3,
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

/// Opens the independent Data Synchronization window (`816 × 690`, min `700 × 632`).
pub fn open_data_sync_window(action: OpenDataSync, cx: &mut App) {
    if XferWindowRegistry::is_opening(XferToolKind::DataSync, cx) {
        return;
    }
    XferWindowRegistry::begin_opening(XferToolKind::DataSync, cx);

    let prefill_src = resolve_wizard_scope(action.source.clone(), cx);
    let prefill_dst = action.target.clone();

    let options = xfer_window_options(
        tokens::transfer::DATA_SYNC_MIN_WIDTH,
        tokens::transfer::DATA_SYNC_MIN_HEIGHT,
        cx,
    );
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| DataSyncWindow::new(prefill_src, prefill_dst, window, cx));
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
            XferWindowRegistry::end_opening(XferToolKind::DataSync, cx);
            if let Ok((handle, _)) = res {
                XferWindowRegistry::register_window(XferToolKind::DataSync, handle, cx);
            }
        });
    })
    .detach();
}

pub(crate) struct DataSyncWindow {
    step: DataSyncStep,
    source_card: Entity<EndpointCard>,
    target_card: Entity<EndpointCard>,
    step2: Entity<Step2MappingState>,
    step3: Entity<Step3CompareState>,
    deploy_panel: Entity<DeployPanel>,
    compare_options: DataSyncCompareOptions,
    deploy_options: DataSyncDeployOptions,
    show_identical_tables: bool,
    active_profile_name: Option<String>,
    deploy_plan: Option<SyncDeployPlan>,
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

impl DataSyncWindow {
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
        let step2 = cx.new(|cx| Step2MappingState::new(window, cx));
        let step3 = cx.new(|cx| Step3CompareState::new(window, cx));
        let deploy_panel = cx.new(|cx| DeployPanel::new(window, cx));

        let this_for_panel = cx.entity().clone();
        let this_for_opts = cx.entity().clone();
        let this_for_copy = cx.entity().clone();
        let this_for_query = cx.entity().clone();
        deploy_panel.update(cx, |panel, _| {
            panel.set_callbacks(
                None,
                Some(Arc::new(move |updated: Vec<DeployStatement>, cx| {
                    this_for_panel.update(cx, |w, cx| {
                        if let Some(plan) = w.deploy_plan.as_mut() {
                            plan.head_statements = updated;
                        }
                        cx.notify();
                    });
                })),
            );
            panel.set_extra_actions(
                Some(Arc::new(move |window, cx| {
                    let (opts, batch_supported) = {
                        let w = this_for_opts.read(cx);
                        let ok = w
                            .target_card
                            .read(cx)
                            .active_dialect(cx)
                            .is_some_and(|d| d.features().supports_multi_statement_batch);
                        (w.deploy_options.clone(), ok)
                    };
                    let target_w = this_for_opts.clone();
                    open_data_sync_deploy_options_dialog(
                        opts,
                        batch_supported,
                        window,
                        cx,
                        move |next, _, cx| {
                            target_w.update(cx, |w, cx| {
                                w.deploy_options = next;
                                cx.notify();
                            });
                        },
                    );
                })),
                Some(Arc::new(move |window, cx| {
                    let Some(plan) = this_for_copy.read(cx).deploy_plan.as_ref() else {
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
                    let w = this_for_query.read(cx);
                    let Some(plan) = w.deploy_plan.as_ref() else {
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
            cx.observe(&step3, |_, _, cx| cx.notify()),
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
                this.deploy_plan = None;
                this.step3.update(cx, |s3, cx| s3.clear(cx));
                XferWindowRegistry::unregister_window(window_handle, cx);
            }),
        ];

        Self {
            step: DataSyncStep::Connection,
            source_card,
            target_card,
            step2,
            step3,
            deploy_panel,
            compare_options: DataSyncCompareOptions::default(),
            deploy_options: DataSyncDeployOptions::default(),
            show_identical_tables: false,
            active_profile_name: None,
            deploy_plan: None,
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

    fn same_scope(&self, cx: &App) -> bool {
        let Some(src) = self.source_card.read(cx).scope() else {
            return false;
        };
        self.target_card
            .read(cx)
            .scope()
            .is_some_and(|dst| dst == src)
    }

    fn step1_ready(&self, cx: &App) -> bool {
        let src = self.source_card.read(cx);
        let dst = self.target_card.read(cx);
        src.scope().is_some()
            && !src.has_deleted_placeholder()
            && dst.scope().is_some()
            && !dst.has_deleted_placeholder()
            && !self.same_scope(cx)
    }

    fn go_step2_load_mappings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.step1_ready(cx) {
            return;
        }
        let Some(src_scope) = self.source_card.read(cx).scope() else {
            return;
        };
        let Some(dst_scope) = self.target_card.read(cx).scope() else {
            return;
        };
        let Some(src_dialect) = Sessions::global(cx).read(cx).dialect(&src_scope.connection) else {
            return;
        };
        let Some(dst_dialect) = Sessions::global(cx).read(cx).dialect(&dst_scope.connection) else {
            return;
        };

        // Trigger auto-open if either connection isn't open yet.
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

        self.step = DataSyncStep::Mapping;
        self.step2.update(cx, |s2, cx| {
            s2.loading = true;
            s2.load_error = None;
            cx.notify();
        });
        let step2 = self.step2.clone();
        cx.spawn_in(window, async move |_, cx| {
            let res: Result<(Vec<TableMeta>, Vec<TableMeta>), String> =
                naviduck_db::runtime::spawn(async move {
                    let src_metas = match src_task.await {
                        Ok(Ok(mut sess)) => {
                            let res = if let Some(rel) = sess.relational() {
                                let _ = naviduck_session::sessions::prepare_database(
                                    rel,
                                    src_dialect.as_ref(),
                                    &src_scope.database,
                                )
                                .await;
                                let objs = rel
                                    .list_objects(&src_scope, ObjectKind::Table)
                                    .await
                                    .map_err(|e| e.to_string())?;
                                let names: Vec<String> = objs
                                    .into_iter()
                                    .filter(|o| !src_dialect.is_system_object(&o.name))
                                    .map(|o| o.name)
                                    .collect();
                                load_table_metas(rel, src_dialect.as_ref(), &src_scope, &names)
                                    .await
                            } else {
                                Err("Source is not relational".into())
                            };
                            let _ = sess.close().await;
                            res?
                        }
                        Ok(Err(e)) => return Err(e.to_string()),
                        Err(e) => return Err(e.to_string()),
                    };

                    let dst_metas = match dst_task.await {
                        Ok(Ok(mut sess)) => {
                            let res = if let Some(rel) = sess.relational() {
                                let _ = naviduck_session::sessions::prepare_database(
                                    rel,
                                    dst_dialect.as_ref(),
                                    &dst_scope.database,
                                )
                                .await;
                                let objs = rel
                                    .list_objects(&dst_scope, ObjectKind::Table)
                                    .await
                                    .map_err(|e| e.to_string())?;
                                let names: Vec<String> = objs
                                    .into_iter()
                                    .filter(|o| !dst_dialect.is_system_object(&o.name))
                                    .map(|o| o.name)
                                    .collect();
                                load_table_metas(rel, dst_dialect.as_ref(), &dst_scope, &names)
                                    .await
                            } else {
                                Err("Target is not relational".into())
                            };
                            let _ = sess.close().await;
                            res?
                        }
                        Ok(Err(e)) => return Err(e.to_string()),
                        Err(e) => return Err(e.to_string()),
                    };

                    Ok((src_metas, dst_metas))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));

            let _ = step2.update_in(cx, |s2, window, cx| {
                s2.loading = false;
                match res {
                    Ok((src_m, dst_m)) => s2.set_metadata(src_m, dst_m, window, cx),
                    Err(err) => {
                        s2.load_error = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn start_compare(
        &mut self,
        auto_deploy_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        let Some(src_scope) = self.source_card.read(cx).scope() else {
            return;
        };
        let Some(dst_scope) = self.target_card.read(cx).scope() else {
            return;
        };
        let Some(src_dialect) = Sessions::global(cx).read(cx).dialect(&src_scope.connection) else {
            return;
        };
        let Some(dst_dialect) = Sessions::global(cx).read(cx).dialect(&dst_scope.connection) else {
            return;
        };
        let mappings = self.step2.read(cx).mappings.clone();
        if !any_valid_mapping_enabled(&mappings) {
            return;
        }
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

        self.run_id += 1;
        let current_run_id = self.run_id;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_slot = Arc::new(Mutex::new(None));
        self.comparing = true;

        let active_total = mappings
            .iter()
            .filter(|m| m.enabled && m.validation_error.is_none() && m.target_table.is_some())
            .count();
        let this_for_cancel = cx.entity().clone();
        let prog_entity = cx.new(|_| {
            CompareProgressState::new(active_total, move |window, cx| {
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

        let src_metas = self.step2.read(cx).source_metas.clone();
        let dst_metas = self.step2.read(cx).target_metas.clone();
        let options = self.compare_options.clone();
        let cancel = Arc::clone(&self.cancel_flag);
        let cancel_slot = Arc::clone(&self.cancel_slot);

        let task = cx.spawn_in(window, async move |this, cx| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<CompareEvent>();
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
                let job = DataSyncCompareJob {
                    source_session: src_shared,
                    target_session: dst_shared,
                    source_dialect: src_dialect,
                    target_dialect: dst_dialect,
                    source_scope: src_scope,
                    target_scope: dst_scope,
                    source_metas: src_metas,
                    target_metas: dst_metas,
                    mappings,
                    options,
                };
                Ok(
                    run_data_sync_compare(job, cancel, cancel_slot, move |ev| {
                        let _ = tx.send(ev);
                    })
                    .await,
                )
            });

            let run_res = loop {
                tokio::select! {
                    maybe_ev = rx.recv() => {
                        if let Some(CompareEvent::Progress { tables_done, tables_total, current_table, stage }) = maybe_ev {
                            prog_entity.update(cx, |p, cx| {
                                p.update_progress(tables_done, tables_total, current_table, stage, cx);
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
                        let show_ident = w.show_identical_tables;
                        w.step3.update(cx, |s3, cx| {
                            s3.set_results(report.tables, report.spill_dir, show_ident, window, cx);
                        });
                        if auto_deploy_after {
                            w.enter_deploy_step(window, cx);
                            w.begin_deploy(window, cx);
                        } else {
                            w.step = DataSyncStep::Compare;
                        }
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
        let Some(dst_scope) = self.target_card.read(cx).scope() else {
            return;
        };
        let Some(dst_dialect) = Sessions::global(cx).read(cx).dialect(&dst_scope.connection) else {
            return;
        };
        let (tables, spill_dir) = {
            let s3 = self.step3.read(cx);
            (s3.tables.clone(), s3.spill_dir.clone())
        };
        let plan = build_sync_deploy_plan(&tables, dst_dialect, dst_scope.clone(), spill_dir);

        self.deploy_panel.update(cx, |panel, cx| {
            panel.set_query_scope(Some(dst_scope));
            panel.set_statements(plan.head_statements.clone(), window, cx);
            panel.clear_logs(cx);
            panel.set_stats(None, cx);
            panel.set_active_tab(DeployTab::Script, cx);
            if plan.truncated_for_editor {
                panel.set_truncation_banner(
                    Some(
                        t!(
                            "transfer.xfer.deploy.banner_truncated",
                            total = plan.total_count,
                            shown = MAX_IN_MEMORY_DEPLOY_STMTS
                        )
                        .to_string(),
                    ),
                    cx,
                );
            } else {
                panel.set_truncation_banner(None, cx);
            }
            for err in &plan.generation_errors {
                panel.push_log(format!("ERROR: {err}"), cx);
            }
        });
        self.deploy_plan = Some(plan);
        self.deploy_status = DeployStatus::Idle;
        self.step = DataSyncStep::Deploy;
        cx.notify();
    }

    fn begin_deploy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let Some(plan) = self.deploy_plan.clone() else {
            return;
        };
        if plan.total_count == 0 {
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
                    total: plan.total_count,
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

        let task = cx.spawn_in(window, async move |this, cx| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<DeployEvent>();
            let mut handle = naviduck_db::runtime::spawn(async move {
                let Ok(Ok(dst_sess)) = dst_task.await else {
                    return Err("Failed to open target session".to_string());
                };
                let dst_shared = Arc::new(tokio::sync::Mutex::new(Some(dst_sess)));
                Ok(execute_sync_deploy_plan(
                    dst_shared,
                    plan,
                    opts,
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

            let _ = this.update(cx, |w, cx| {
                if w.run_id != current_run_id {
                    return;
                }
                w.task = None;
                w.deploy_panel.update(cx, |p, cx| p.set_busy(false, cx));
                match run_res {
                    Ok(Ok(rep)) => {
                        if !rep.cancelled {
                            Workspace::global(cx)
                                .update(cx, |ws, cx| ws.database_changed(target_conn_id, cx));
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
                        w.deploy_panel.update(cx, |p, cx| p.push_log(format!("ERROR: {msg}"), cx));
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
                        w.deploy_panel.update(cx, |p, cx| p.push_log(format!("ERROR: {msg}"), cx));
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

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        match self.step {
            DataSyncStep::Connection => {}
            DataSyncStep::Mapping => self.step = DataSyncStep::Connection,
            DataSyncStep::Compare => self.step = DataSyncStep::Mapping,
            DataSyncStep::Deploy => {
                self.deploy_status = DeployStatus::Idle;
                self.step = DataSyncStep::Compare;
            }
        }
        cx.notify();
    }

    fn build_profile(&self, cx: &App) -> TransferProfile {
        let src = self.source_card.read(cx).to_profile_ref(cx);
        let dst = self.target_card.read(cx).to_profile_ref(cx);
        let mappings = self
            .step2
            .read(cx)
            .mappings
            .iter()
            .filter(|m| m.user_customized || m.enabled || m.target_table.is_some())
            .map(|m| m.to_profile())
            .collect();
        TransferProfile::DataSync {
            version: 1,
            data: DataSyncProfileData {
                source: src,
                target: dst,
                options: self.compare_options.clone(),
                deploy_options: self.deploy_options.clone(),
                show_identical_tables: self.show_identical_tables,
                table_mappings: mappings,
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
        let TransferProfile::DataSync { data, .. } = prof else {
            return;
        };
        let short_name = label.split(" — ").next().unwrap_or(&label).to_string();
        self.active_profile_name = Some(short_name);
        self.compare_options = data.options;
        self.deploy_options = data.deploy_options;
        self.show_identical_tables = data.show_identical_tables;
        self.step2.update(cx, |s2, cx| {
            s2.pending_saved_profile = data.table_mappings;
            cx.notify();
        });
        self.source_card
            .update(cx, |c, cx| c.apply_profile_ref(&data.source, window, cx));
        self.target_card
            .update(cx, |c, cx| c.apply_profile_ref(&data.target, window, cx));
        self.step3.update(cx, |s3, cx| s3.clear(cx));
        self.deploy_plan = None;
        self.deploy_status = DeployStatus::Idle;
        self.step = DataSyncStep::Connection;
        cx.notify();
    }
}

impl Render for DataSyncWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let deploying = self.is_deploying();

        let steps = [
            StepBadge {
                number: 1,
                label: t!("transfer.xfer.ds.step1_short").to_string().into(),
                active: self.step == DataSyncStep::Connection,
                done: self.step as usize > 0,
            },
            StepBadge {
                number: 2,
                label: t!("transfer.xfer.ds.step2_short").to_string().into(),
                active: self.step == DataSyncStep::Mapping,
                done: self.step as usize > 1,
            },
            StepBadge {
                number: 3,
                label: t!("transfer.xfer.ds.step3_short").to_string().into(),
                active: self.step == DataSyncStep::Compare,
                done: self.step as usize > 2,
            },
            StepBadge {
                number: 4,
                label: t!("transfer.xfer.ds.step4_short").to_string().into(),
                active: self.step == DataSyncStep::Deploy,
                done: matches!(self.deploy_status, DeployStatus::Finished { .. }),
            },
        ];

        let subtitle = match self.step {
            DataSyncStep::Connection => t!("transfer.xfer.ds.header_step1").to_string(),
            DataSyncStep::Mapping => t!("transfer.xfer.ds.header_step2").to_string(),
            DataSyncStep::Compare => t!("transfer.xfer.ds.header_step3").to_string(),
            DataSyncStep::Deploy => t!("transfer.xfer.ds.header_step4").to_string(),
        };

        let notice = if self.step == DataSyncStep::Connection && self.same_scope(cx) {
            Some((
                true,
                t!("transfer.xfer.ds.err_same_scope").to_string().into(),
            ))
        } else if self.step == DataSyncStep::Mapping
            && !self.step2.read(cx).loading
            && !any_valid_mapping_enabled(&self.step2.read(cx).mappings)
        {
            Some((
                false,
                t!("transfer.xfer.ds.err_no_valid_mapping")
                    .to_string()
                    .into(),
            ))
        } else {
            None
        };

        let mut extra_left = Vec::new();
        if self.step == DataSyncStep::Connection {
            let this_opt = cx.entity().clone();
            extra_left.push(
                Button::new("ds-open-options")
                    .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                    .h(tokens::transfer::NAV_BUTTON_HEIGHT.rems())
                    .icon(lucide("sliders-horizontal"))
                    .disabled(busy)
                    .label(t!("transfer.xfer.common.options").to_string())
                    .on_click(move |_, window, cx| {
                        let initial = this_for_opts_read(&this_opt, cx);
                        let target_w = this_opt.clone();
                        open_data_sync_compare_options_dialog(
                            initial,
                            window,
                            cx,
                            move |updated, _, cx| {
                                target_w.update(cx, |w, cx| {
                                    w.compare_options = updated.clone();
                                    w.step3.update(cx, |s3, cx| {
                                        s3.apply_compare_options(&updated, cx)
                                    });
                                    cx.notify();
                                });
                            },
                        );
                    })
                    .into_any_element(),
            );
        } else if self.step == DataSyncStep::Compare {
            let this_ident = cx.entity().clone();
            extra_left.push(
                Checkbox::new("ds-show-identical")
                    .checked(self.show_identical_tables)
                    .label(t!("transfer.xfer.ds.show_identical").to_string())
                    .on_click(move |v: &bool, _, cx| {
                        this_ident.update(cx, |w, cx| {
                            w.show_identical_tables = *v;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }

        let mut nav_buttons = Vec::new();
        match self.step {
            DataSyncStep::Connection => {
                let this_n = cx.entity().clone();
                nav_buttons.push(nav_action_button(
                    "ds-next",
                    t!("transfer.xfer.common.next").to_string(),
                    true,
                    false,
                    !self.step1_ready(cx) || busy,
                    move |window, cx| {
                        this_n.update(cx, |w, cx| w.go_step2_load_mappings(window, cx));
                    },
                ));
            }
            DataSyncStep::Mapping => {
                let valid = any_valid_mapping_enabled(&self.step2.read(cx).mappings);
                let this_b = cx.entity().clone();
                let this_p = cx.entity().clone();
                let this_d = cx.entity().clone();
                nav_buttons.push(nav_action_button(
                    "ds-back",
                    t!("transfer.xfer.common.back").to_string(),
                    false,
                    false,
                    busy,
                    move |_, cx| this_b.update(cx, |w, cx| w.go_back(cx)),
                ));
                nav_buttons.push(nav_action_button(
                    "ds-compare-preview",
                    t!("transfer.xfer.ds.compare_and_preview").to_string(),
                    true,
                    false,
                    !valid || busy,
                    move |window, cx| {
                        this_p.update(cx, |w, cx| w.start_compare(false, window, cx));
                    },
                ));
                nav_buttons.push(nav_action_button(
                    "ds-compare-deploy",
                    t!("transfer.xfer.ds.compare_and_deploy").to_string(),
                    false,
                    false,
                    !valid || busy,
                    move |window, cx| {
                        this_d.update(cx, |w, cx| w.start_compare(true, window, cx));
                    },
                ));
            }
            DataSyncStep::Compare => {
                let any_dep = self.step3.read(cx).any_deployable();
                let this_b = cx.entity().clone();
                let this_r = cx.entity().clone();
                let this_n = cx.entity().clone();
                nav_buttons.push(nav_action_button(
                    "ds-back",
                    t!("transfer.xfer.common.back").to_string(),
                    false,
                    false,
                    busy,
                    move |_, cx| this_b.update(cx, |w, cx| w.go_back(cx)),
                ));
                nav_buttons.push(nav_action_button(
                    "ds-recompare",
                    t!("transfer.xfer.ds.recompare").to_string(),
                    false,
                    false,
                    busy,
                    move |window, cx| {
                        this_r.update(cx, |w, cx| w.start_compare(false, window, cx));
                    },
                ));
                nav_buttons.push(nav_action_button(
                    "ds-next",
                    t!("transfer.xfer.common.next").to_string(),
                    true,
                    false,
                    !any_dep || busy,
                    move |window, cx| {
                        this_n.update(cx, |w, cx| w.enter_deploy_step(window, cx));
                    },
                ));
            }
            DataSyncStep::Deploy => {
                if deploying {
                    let paused = matches!(self.deploy_status, DeployStatus::Paused);
                    let this_p = cx.entity().clone();
                    let this_s = cx.entity().clone();
                    nav_buttons.push(nav_action_button(
                        "ds-pause-resume",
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
                                    w.deploy_status = DeployStatus::Running;
                                } else {
                                    w.pause_ctrl.set_paused(true);
                                    w.deploy_status = DeployStatus::Paused;
                                }
                                cx.notify();
                            });
                        },
                    ));
                    nav_buttons.push(nav_action_button(
                        "ds-stop",
                        t!("transfer.xfer.common.stop").to_string(),
                        false,
                        true,
                        false,
                        move |_, cx| this_s.update(cx, |w, cx| w.stop_task(cx)),
                    ));
                } else {
                    let empty_plan = self.deploy_plan.as_ref().is_none_or(|p| p.total_count == 0);
                    let finished = matches!(self.deploy_status, DeployStatus::Finished { .. });
                    let this_b = cx.entity().clone();
                    let this_r = cx.entity().clone();
                    let this_st = cx.entity().clone();
                    nav_buttons.push(nav_action_button(
                        "ds-back",
                        t!("transfer.xfer.common.back").to_string(),
                        false,
                        false,
                        false,
                        move |_, cx| this_b.update(cx, |w, cx| w.go_back(cx)),
                    ));
                    if finished {
                        nav_buttons.push(nav_action_button(
                            "ds-recompare",
                            t!("transfer.xfer.ds.recompare").to_string(),
                            false,
                            false,
                            false,
                            move |window, cx| {
                                this_r.update(cx, |w, cx| w.start_compare(false, window, cx));
                            },
                        ));
                        nav_buttons.push(nav_action_button(
                            "ds-finish",
                            t!("transfer.xfer.common.finish").to_string(),
                            true,
                            false,
                            false,
                            |window, _| window.remove_window(),
                        ));
                    } else {
                        nav_buttons.push(nav_action_button(
                            "ds-start",
                            t!("transfer.xfer.common.start").to_string(),
                            true,
                            false,
                            empty_plan,
                            move |window, cx| {
                                this_st.update(cx, |w, cx| w.begin_deploy(window, cx));
                            },
                        ));
                    }
                }
            }
        }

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

        let body: gpui_kit::AnyElement = match self.step {
            DataSyncStep::Connection => render_endpoint_pair(
                &self.source_card,
                &self.target_card,
                false,
                move |window, cx| {
                    swap_endpoint_cards(&src_ent_swap, &dst_ent_swap, window, cx);
                },
                cx,
            )
            .into_any_element(),
            DataSyncStep::Mapping => self
                .step2
                .update(cx, |s2, cx| s2.render_step2(cx).into_any_element()),
            DataSyncStep::Compare => {
                let show_ident = self.show_identical_tables;
                self.step3.update(cx, |s3, cx| {
                    s3.render_step3(show_ident, window, cx).into_any_element()
                })
            }
            DataSyncStep::Deploy => v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap(tokens::form::ROW_GAP.rems())
                .when_some(
                    match &self.deploy_status {
                        DeployStatus::Finished {
                            fatal_error: Some(err),
                            ..
                        } => Some((true, err.clone())),
                        DeployStatus::Finished {
                            failed,
                            succeeded,
                            total,
                            cancelled,
                            ..
                        } => {
                            let msg = t!(
                                "transfer.xfer.ds.deploy_finished_msg",
                                total = *total,
                                succeeded = *succeeded,
                                failed = *failed
                            )
                            .to_string();
                            Some((*cancelled || *failed > 0, msg))
                        }
                        _ => None,
                    },
                    |col, (is_warn, msg)| {
                        if is_warn {
                            col.child(Alert::warning("ds-deploy-summary-alert", msg))
                        } else {
                            col.child(Alert::success("ds-deploy-summary-alert", msg))
                        }
                    },
                )
                .child(self.deploy_panel.clone())
                .into_any_element(),
        };

        v_flex()
            .size_full()
            .bg(p.window_bg)
            .text_color(p.label)
            .child(render_xfer_titlebar(
                t!("transfer.xfer.ds.title").to_string(),
                self.active_profile_name.as_deref(),
            ))
            .child(render_xfer_header(
                t!("transfer.xfer.ds.title").to_string(),
                subtitle,
                &steps,
                notice,
                cx,
            ))
            .child(
                gpui_kit::div()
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
                        XferToolKind::DataSync,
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
                        XferToolKind::DataSync,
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

fn this_for_opts_read(ent: &Entity<DataSyncWindow>, cx: &App) -> DataSyncCompareOptions {
    ent.read(cx).compare_options.clone()
}

pub fn _assert_shared_string(_: SharedString) {}
