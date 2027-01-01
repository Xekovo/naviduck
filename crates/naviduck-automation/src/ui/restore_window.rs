//! Restore Backup independent window (`F-AUTO-002`, `754 × 561`, min `600 × 460`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::{OpenRestoreWindow, TableStructureChanged};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_automation_core::AutomationError;
use naviduck_automation_core::ndbak::NdbakArchiveReader;
use naviduck_automation_core::restore::{
    RestoreConfig, RestoreEvent, RestoreOptions, RestoreReport, run_restore,
};
use naviduck_db::CancelHandle;
use naviduck_model::backups::{self, NdbakHeader};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_session::sessions::{Sessions, SessionsEvent};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::automation_error_message;
use crate::ui::object_checklist::{ChecklistItem, ObjectChecklist};
use crate::ui::window_chrome::{
    AutomationWindowKind, AutomationWindowRegistry, automation_window_options, open_unlock_dialog,
    prompt_busy_close, render_message_log_panel, render_window_titlebar, resolve_relational_scope,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RestoreTab {
    General = 0,
    Objects = 1,
    Advanced = 2,
    MessageLog = 3,
}

#[derive(Clone, Debug)]
enum RestorePhase {
    Idle,
    Running {
        done: usize,
        total: usize,
        stmts: u64,
        errors: u64,
        current: String,
    },
    Finished(RestoreReport),
    Cancelled,
    Failed(String),
}

pub fn open_restore_window(action: OpenRestoreWindow, cx: &mut App) {
    if AutomationWindowRegistry::is_opening(AutomationWindowKind::Restore, cx) {
        return;
    }
    AutomationWindowRegistry::begin_opening(AutomationWindowKind::Restore, cx);

    let scope = resolve_relational_scope(action.scope.clone(), cx);
    let initial_path = action.path.clone().or_else(|| {
        let s = scope.as_ref()?;
        let name = action.name.as_deref()?;
        Some(backups::path(s, name))
    });

    let options = automation_window_options(
        tokens::automation::BACKUP_WIDTH,
        tokens::automation::BACKUP_HEIGHT,
        tokens::automation::BACKUP_MIN_WIDTH,
        tokens::automation::BACKUP_MIN_HEIGHT,
        cx,
    );
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| RestoreWindow::new(scope, initial_path, window, cx));
        let watch = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            if !watch.read(cx).is_busy() {
                return true;
            }
            let view_for_close = watch.clone();
            prompt_busy_close(window, cx, move |window, cx| {
                view_for_close.update(cx, |this, cx| this.stop_restore(cx));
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
            AutomationWindowRegistry::end_opening(AutomationWindowKind::Restore, cx);
            if let Ok((handle, _)) = res {
                AutomationWindowRegistry::register_window(
                    AutomationWindowKind::Restore,
                    handle,
                    cx,
                );
            }
        });
    })
    .detach();
}

pub(crate) struct RestoreWindow {
    scope: Option<Scope>,
    target_conn_name: String,
    target_dialect: Option<Arc<dyn Dialect>>,
    tab: RestoreTab,
    file_input: Entity<InputState>,
    archive_path: Option<PathBuf>,
    header: Option<NdbakHeader>,
    password: Option<String>,
    unlocked: bool,
    load_error: Option<String>,
    checklist: Entity<ObjectChecklist>,
    options: RestoreOptions,
    phase: RestorePhase,
    objects_done: usize,
    objects_total: usize,
    statements_executed: u64,
    errors: u64,
    started_at: Option<Instant>,
    elapsed_ms: u64,
    logs: Vec<SharedString>,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    run_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl RestoreWindow {
    fn new(
        scope: Option<Scope>,
        initial_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let target_conn_name = scope
            .as_ref()
            .and_then(|s| ConnectionStore::global(cx).read(cx).get(&s.connection))
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let target_dialect = scope
            .as_ref()
            .and_then(|s| Sessions::global(cx).read(cx).dialect(&s.connection));

        let initial_str = initial_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file_input = cx.new(|cx| InputState::new(window, cx).default_value(initial_str));
        let checklist = cx.new(|cx| ObjectChecklist::new("restore-obj-list", window, cx));

        let handle = window.window_handle();
        let subs = vec![
            cx.observe(&checklist, |_, _, cx| cx.notify()),
            cx.subscribe(&file_input, |this, inp, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    let p = PathBuf::from(inp.read(cx).value().trim());
                    if p.is_file() {
                        this.load_archive(p, None, cx);
                    }
                }
            }),
            cx.subscribe(
                &Sessions::global(cx),
                |this, _, event: &SessionsEvent, cx| this.on_session_event(event, cx),
            ),
            cx.on_release(move |_, cx| {
                AutomationWindowRegistry::unregister_window(handle, cx);
            }),
        ];

        let mut this = Self {
            scope,
            target_conn_name,
            target_dialect,
            tab: RestoreTab::General,
            file_input,
            archive_path: initial_path.clone(),
            header: None,
            password: None,
            unlocked: false,
            load_error: None,
            checklist,
            options: RestoreOptions::default(),
            phase: RestorePhase::Idle,
            objects_done: 0,
            objects_total: 0,
            statements_executed: 0,
            errors: 0,
            started_at: None,
            elapsed_ms: 0,
            logs: Vec::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            run_task: None,
            _subs: subs,
        };
        if let Some(p) = initial_path {
            this.load_archive(p, None, cx);
        }
        this
    }

    fn is_busy(&self) -> bool {
        matches!(self.phase, RestorePhase::Running { .. })
    }

    fn can_run(&self, cx: &App) -> bool {
        self.scope.is_some()
            && self.target_dialect.is_some()
            && self.archive_path.is_some()
            && self.unlocked
            && self.checklist.read(cx).selected_count() > 0
    }

    fn on_session_event(&mut self, event: &SessionsEvent, cx: &mut Context<Self>) {
        let (SessionsEvent::Closed(id) | SessionsEvent::Reopening(id)) = event else {
            return;
        };
        if self.scope.as_ref().is_some_and(|s| &s.connection == id) && self.is_busy() {
            self.stop_restore(cx);
            self.phase = RestorePhase::Failed(t!("automation.common.not_connected").to_string());
            cx.notify();
        }
    }

    fn load_archive(&mut self, path: PathBuf, password: Option<String>, cx: &mut Context<Self>) {
        self.archive_path = Some(path.clone());
        self.password = password.clone();
        self.load_error = None;
        self.unlocked = false;

        match backups::read_header(&path) {
            Ok(hdr) => self.header = Some(hdr),
            Err(err) => {
                self.header = None;
                self.load_error = Some(err.to_string());
                self.checklist
                    .update(cx, |c, cx| c.set_items(Vec::new(), false, cx));
                cx.notify();
                return;
            }
        }

        match NdbakArchiveReader::open(&path, password.as_deref()) {
            Ok(reader) => {
                self.header = Some(reader.header().clone());
                match reader.read_manifest() {
                    Ok(entries) => {
                        let items: Vec<ChecklistItem> = entries
                            .into_iter()
                            .map(|e| ChecklistItem {
                                kind: e.kind,
                                name: e.name,
                                row_hint: e.has_data.then_some(e.row_count),
                            })
                            .collect();
                        self.checklist
                            .update(cx, |c, cx| c.set_items(items, true, cx));
                        self.unlocked = true;
                        self.load_error = None;
                    }
                    Err(err) => {
                        self.load_error = Some(automation_error_message(&err));
                    }
                }
            }
            Err(AutomationError::PasswordRequired) => {
                self.unlocked = false;
                self.checklist
                    .update(cx, |c, cx| c.set_items(Vec::new(), false, cx));
            }
            Err(err) => {
                self.unlocked = false;
                self.load_error = Some(automation_error_message(&err));
                self.checklist
                    .update(cx, |c, cx| c.set_items(Vec::new(), false, cx));
            }
        }
        cx.notify();
    }

    fn browse_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let input = self.file_input.clone();
        let weak = cx.entity().downgrade();
        let window_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(picked) = paths.into_iter().next() else {
                return;
            };
            let _ = window_handle.update(cx, |_, window, cx| {
                input.update(cx, |s, cx| {
                    s.set_value(picked.to_string_lossy().into_owned(), window, cx);
                });
                let needs_pw = weak
                    .update(cx, |this, cx| {
                        this.load_archive(picked.clone(), None, cx);
                        this.header
                            .as_ref()
                            .is_some_and(|h| h.encrypted.is_encrypted())
                            && !this.unlocked
                    })
                    .unwrap_or(false);
                if needs_pw {
                    let wk = weak.clone();
                    open_unlock_dialog(window, cx, move |pw, _, cx| {
                        let _ = wk.update(cx, |this, cx| {
                            if let Some(p) = this.archive_path.clone() {
                                this.load_archive(p, Some(pw), cx);
                            }
                        });
                    });
                }
            });
        })
        .detach();
    }

    fn request_start_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        if !self.unlocked || self.archive_path.is_none() {
            let msg = t!("automation.restore.no_archive_selected").to_string();
            self.phase = RestorePhase::Failed(msg.clone());
            self.push_log(msg);
            cx.notify();
            return;
        }
        if self.options.has_destructive_overwrite() {
            let target_label = self
                .scope
                .as_ref()
                .map(|s| match s.schema.as_deref() {
                    Some(sc) => format!("{}.{sc}", s.database),
                    None => s.database.clone(),
                })
                .unwrap_or_default();
            let weak = cx.entity().downgrade();
            window.open_dialog(cx, move |dialog, _, cx| {
                let wk = weak.clone();
                dialog
                    .title(t!("automation.restore.confirm_overwrite_title").to_string())
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .text_color(palette(cx).label)
                            .child(
                                t!(
                                    "automation.restore.confirm_overwrite_desc",
                                    target = target_label
                                )
                                .to_string(),
                            ),
                    )
                    .footer(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("restore-confirm-cancel")
                                    .ghost()
                                    .label(t!("automation.common.cancel").to_string())
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("restore-confirm-ok")
                                    .primary()
                                    .label(
                                        t!("automation.restore.confirm_overwrite_ok").to_string(),
                                    )
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let _ = wk.update(cx, |this, cx| {
                                            this.start_restore_confirmed(cx);
                                        });
                                    }),
                            ),
                    )
            });
            return;
        }
        self.start_restore_confirmed(cx);
    }

    fn start_restore_confirmed(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let Some(dialect) = self.target_dialect.clone() else {
            return;
        };
        let Some(archive_path) = self.archive_path.clone() else {
            return;
        };
        let connect_handle = Sessions::global(cx)
            .read(cx)
            .new_session(&scope.connection, Some(&scope.database));
        let Some(connect_handle) = connect_handle else {
            self.phase = RestorePhase::Failed(t!("automation.common.not_connected").to_string());
            cx.notify();
            return;
        };

        let checklist = self.checklist.read(cx);
        let selected_count = checklist.selected_count();
        let selected_objects = (!checklist.is_all_selected()).then(|| checklist.selected_set());

        let cfg = RestoreConfig {
            archive_path,
            password: self.password.clone(),
            target_scope: scope,
            selected_objects,
            options: self.options.clone(),
        };

        self.logs.clear();
        self.objects_done = 0;
        self.objects_total = selected_count;
        self.statements_executed = 0;
        self.errors = 0;
        self.started_at = Some(Instant::now());
        self.elapsed_ms = 0;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_slot = Arc::new(Mutex::new(None));
        self.tab = RestoreTab::MessageLog;
        self.phase = RestorePhase::Running {
            done: 0,
            total: selected_count,
            stmts: 0,
            errors: 0,
            current: String::new(),
        };
        self.checklist.update(cx, |c, cx| c.set_disabled(true, cx));
        cx.notify();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<RestoreEvent>();
        let cancel = self.cancel_flag.clone();
        let cancel_slot = self.cancel_slot.clone();
        let handle = naviduck_db::runtime::spawn(async move {
            let session_box = match connect_handle.await {
                Ok(Ok(s)) => s,
                Ok(Err(err)) => {
                    return RestoreReport {
                        fatal_error: Some(err.to_string()),
                        ..Default::default()
                    };
                }
                Err(join_err) => {
                    return RestoreReport {
                        fatal_error: Some(join_err.to_string()),
                        ..Default::default()
                    };
                }
            };
            let shared: naviduck_db::session_exec::SharedSession =
                Arc::new(tokio::sync::Mutex::new(Some(session_box)));
            run_restore(shared, dialect, cfg, cancel, cancel_slot, move |ev| {
                let _ = tx.send(ev);
            })
            .await
        });

        let weak = cx.entity().downgrade();
        self.run_task = Some(cx.spawn(async move |_, cx| {
            let mut join_fut = Box::pin(handle);
            loop {
                tokio::select! {
                    maybe_ev = rx.recv() => {
                        match maybe_ev {
                            Some(ev) => {
                                let _ = weak.update(cx, |this, cx| {
                                    this.apply_event(ev);
                                    cx.notify();
                                });
                            }
                            None => {
                                let report = join_fut.await;
                                let _ = weak.update(cx, |this, cx| {
                                    this.finish_restore(report, cx);
                                });
                                break;
                            }
                        }
                    }
                    report = &mut join_fut => {
                        while let Ok(ev) = rx.try_recv() {
                            let _ = weak.update(cx, |this, _cx| this.apply_event(ev));
                        }
                        let _ = weak.update(cx, |this, cx| {
                            this.finish_restore(report, cx);
                        });
                        break;
                    }
                }
            }
        }));
    }

    fn apply_event(&mut self, ev: RestoreEvent) {
        if let Some(st) = self.started_at {
            self.elapsed_ms = st.elapsed().as_millis() as u64;
        }
        match ev {
            RestoreEvent::Progress {
                objects_done,
                objects_total,
                statements_executed,
                errors,
                current_object,
            } => {
                self.objects_done = objects_done;
                self.objects_total = objects_total;
                self.statements_executed = statements_executed;
                self.errors = errors;
                self.phase = RestorePhase::Running {
                    done: objects_done,
                    total: objects_total,
                    stmts: statements_executed,
                    errors,
                    current: current_object,
                };
            }
            RestoreEvent::StatementError {
                object,
                code,
                message,
            } => {
                self.errors += 1;
                let line = match code {
                    Some(c) => format!("[{object}] {c} - {message}"),
                    None => format!("[{object}] {message}"),
                };
                self.push_log(line);
            }
            RestoreEvent::LogLine(line) => self.push_log(line),
        }
    }

    fn finish_restore(
        &mut self,
        res: Result<RestoreReport, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        self.run_task = None;
        self.checklist.update(cx, |c, cx| c.set_disabled(false, cx));
        if let Some(st) = self.started_at {
            self.elapsed_ms = st.elapsed().as_millis() as u64;
        }
        match res {
            Ok(report) => {
                self.objects_done = report.objects_restored;
                self.statements_executed = report.statements_executed;
                self.errors = report.error_count;
                if report.outcome_unknown {
                    self.phase =
                        RestorePhase::Failed(t!("automation.err.outcome_unknown").to_string());
                } else if report.cancelled {
                    self.phase = RestorePhase::Cancelled;
                } else if let Some(err) = report.fatal_error.clone() {
                    self.phase = RestorePhase::Failed(err);
                } else {
                    self.phase = RestorePhase::Finished(report);
                    if let Some(scope) = self.scope.clone() {
                        if let Some(ws) = Workspace::try_global(cx) {
                            ws.update(cx, |w, cx| {
                                w.database_changed(scope.connection.clone(), cx);
                            });
                        }
                        crate::dispatch_in_main_window(
                            Box::new(TableStructureChanged { scope }),
                            cx,
                        );
                    }
                }
            }
            Err(join_err) => {
                self.phase = RestorePhase::Failed(join_err.to_string());
            }
        }
        cx.notify();
    }

    fn stop_restore(&mut self, cx: &mut Context<Self>) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        if let Some(cancel) = self
            .cancel_slot
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .cloned()
        {
            naviduck_db::runtime::spawn(async move {
                let _ = cancel().await;
            });
        }
        cx.notify();
    }

    fn push_log(&mut self, line: String) {
        const MAX_LOG: usize = 500;
        if self.logs.len() >= MAX_LOG {
            self.logs.remove(0);
        }
        self.logs.push(line.into());
    }

    fn render_general_tab(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _ = window;
        let p = palette(cx);
        let busy = self.is_busy();
        let db = self
            .scope
            .as_ref()
            .map(|s| s.database.clone())
            .unwrap_or_default();
        let schema = self
            .scope
            .as_ref()
            .and_then(|s| s.schema.clone())
            .unwrap_or_default();
        let has_schemas = self
            .target_dialect
            .as_ref()
            .is_some_and(|d| d.features().has_schemas);
        let hdr = self.header.as_ref();
        let needs_unlock = hdr.is_some_and(|h| h.encrypted.is_encrypted()) && !self.unlocked;

        let ro_val = |id: &'static str, text: String| {
            div()
                .flex_1()
                .min_w_0()
                .text_size(tokens::font::SIZE_BODY.rems())
                .text_color(p.label)
                .child(truncated(
                    id,
                    if text.is_empty() { "-".into() } else { text },
                ))
        };

        v_flex()
            .size_full()
            .gap(tokens::form::ROW_GAP.rems())
            .overflow_y_scrollbar()
            .child(FormRow::new(
                t!("automation.restore.backup_file").to_string(),
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.file_input).small().flex_1().disabled(busy))
                    .child(
                        Button::new("restore-browse-file")
                            .ghost()
                            .small()
                            .disabled(busy)
                            .label(t!("automation.common.browse").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.browse_archive(window, cx);
                            })),
                    )
                    .when(needs_unlock, |row| {
                        row.child(
                            Button::new("restore-unlock-btn")
                                .primary()
                                .small()
                                .icon(lucide("lock"))
                                .label(t!("automation.common.unlock").to_string())
                                .on_click(cx.listener(|_, _, window, cx| {
                                    let weak = cx.entity().downgrade();
                                    open_unlock_dialog(window, cx, move |pw, _, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if let Some(p) = this.archive_path.clone() {
                                                this.load_archive(p, Some(pw), cx);
                                            }
                                        });
                                    });
                                })),
                        )
                    }),
            ))
            .when(needs_unlock, |el| {
                el.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(p.control_bg)
                        .border_1()
                        .border_color(p.separator)
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.label_secondary)
                        .child(t!("automation.restore.locked_banner").to_string()),
                )
            })
            .when_some(self.load_error.as_ref(), |el, err| {
                el.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(p.control_bg)
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.danger)
                        .child(err.clone()),
                )
            })
            .child(FormRow::new(
                t!("automation.restore.connection_name").to_string(),
                ro_val("restore-ro-conn", self.target_conn_name.clone()),
            ))
            .child(FormRow::new(
                t!("automation.restore.database").to_string(),
                ro_val(
                    "restore-ro-target-db",
                    if has_schemas && !schema.is_empty() {
                        format!("{db}.{schema}")
                    } else {
                        db
                    },
                ),
            ))
            .child(div().h_px().w_full().bg(p.separator))
            .child(FormRow::new(
                t!("automation.restore.backup_version").to_string(),
                ro_val(
                    "restore-ro-ver",
                    hdr.map(|h| h.version.to_string()).unwrap_or_default(),
                ),
            ))
            .child(FormRow::new(
                t!("automation.restore.start_time").to_string(),
                ro_val(
                    "restore-ro-start",
                    hdr.map(|h| h.started_at.clone()).unwrap_or_default(),
                ),
            ))
            .child(FormRow::new(
                t!("automation.restore.end_time").to_string(),
                ro_val(
                    "restore-ro-end",
                    hdr.map(|h| h.finished_at.clone()).unwrap_or_default(),
                ),
            ))
            .child(FormRow::new(
                t!("automation.restore.source_database").to_string(),
                ro_val(
                    "restore-ro-src-db",
                    hdr.map(|h| match h.schema.as_deref() {
                        Some(s) if !s.is_empty() => format!("{}.{s}", h.database),
                        _ => h.database.clone(),
                    })
                    .unwrap_or_default(),
                ),
            ))
            .child(FormRow::new(
                t!("automation.restore.database_type").to_string(),
                ro_val(
                    "restore-ro-driver",
                    hdr.map(|h| h.driver.clone()).unwrap_or_default(),
                ),
            ))
            .child(FormRow::new(
                t!("automation.restore.comment").to_string(),
                ro_val(
                    "restore-ro-comment",
                    hdr.map(|h| h.comment.clone()).unwrap_or_default(),
                ),
            ))
            .child(form_note(
                t!("automation.restore.privilege_note").to_string(),
                cx,
            ))
            .into_any_element()
    }

    fn render_objects_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let mismatch = self
            .header
            .as_ref()
            .zip(self.target_dialect.as_ref())
            .filter(|(h, d)| !h.driver.is_empty() && !dialect_matches_driver(&h.driver, d.as_ref()))
            .map(|(h, d)| {
                t!(
                    "automation.restore.cross_dialect_warn",
                    source = h.driver,
                    target = d.id()
                )
                .to_string()
            });

        v_flex()
            .size_full()
            .gap_2()
            .when_some(mismatch, |el, msg| {
                el.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(p.control_bg)
                        .border_1()
                        .border_color(p.separator)
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.icon_orange)
                        .child(msg),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.checklist.update(cx, |c, cx| c.render_panel(cx))),
            )
            .into_any_element()
    }

    fn render_advanced_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let lock_supported = self
            .target_dialect
            .as_ref()
            .is_some_and(|d| d.features().supports_lock_tables);
        let supports_event = self
            .target_dialect
            .as_ref()
            .is_some_and(|d| d.object_kinds().contains(&ObjectKind::Event));
        let supports_seq = self
            .target_dialect
            .as_ref()
            .is_some_and(|d| d.object_kinds().contains(&ObjectKind::Sequence));
        let supports_type = self
            .target_dialect
            .as_ref()
            .is_some_and(|d| d.object_kinds().contains(&ObjectKind::Type));

        let opts = &self.options;
        let create_tables = opts.create_tables;
        let create_indexes = opts.create_indexes;
        let create_triggers = opts.create_triggers;
        let create_records = opts.create_records;

        v_flex()
            .size_full()
            .gap_2()
            .overflow_y_scrollbar()
            .child(
                Checkbox::new("restore-opt-continue-err")
                    .checked(opts.continue_on_error)
                    .disabled(busy)
                    .label(t!("automation.restore.continue_on_error").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.continue_on_error = *v;
                        cx.notify();
                    })),
            )
            .child(div().h_px().w_full().bg(p.separator))
            .child(
                Checkbox::new("restore-opt-create-tables")
                    .checked(opts.create_tables)
                    .disabled(busy)
                    .label(t!("automation.restore.create_tables").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.create_tables = *v;
                        cx.notify();
                    })),
            )
            .child(
                div().pl_5().child(
                    Checkbox::new("restore-opt-overwrite-tables")
                        .checked(opts.overwrite_tables)
                        .disabled(busy || !create_tables)
                        .label(t!("automation.restore.overwrite_tables").to_string())
                        .on_click(cx.listener(|this, v: &bool, _, cx| {
                            this.options.overwrite_tables = *v;
                            cx.notify();
                        })),
                ),
            )
            .child(
                Checkbox::new("restore-opt-create-indexes")
                    .checked(opts.create_indexes)
                    .disabled(busy)
                    .label(t!("automation.restore.create_indexes").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.create_indexes = *v;
                        cx.notify();
                    })),
            )
            .child(
                div().pl_5().child(
                    Checkbox::new("restore-opt-overwrite-indexes")
                        .checked(opts.overwrite_indexes)
                        .disabled(busy || !create_indexes)
                        .label(t!("automation.restore.overwrite_indexes").to_string())
                        .on_click(cx.listener(|this, v: &bool, _, cx| {
                            this.options.overwrite_indexes = *v;
                            cx.notify();
                        })),
                ),
            )
            .child(
                Checkbox::new("restore-opt-create-triggers")
                    .checked(opts.create_triggers)
                    .disabled(busy)
                    .label(t!("automation.restore.create_triggers").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.create_triggers = *v;
                        cx.notify();
                    })),
            )
            .child(
                div().pl_5().child(
                    Checkbox::new("restore-opt-overwrite-triggers")
                        .checked(opts.overwrite_triggers)
                        .disabled(busy || !create_triggers)
                        .label(t!("automation.restore.overwrite_triggers").to_string())
                        .on_click(cx.listener(|this, v: &bool, _, cx| {
                            this.options.overwrite_triggers = *v;
                            cx.notify();
                        })),
                ),
            )
            .child(div().h_px().w_full().bg(p.separator))
            .child(
                Checkbox::new("restore-opt-create-records")
                    .checked(opts.create_records)
                    .disabled(busy)
                    .label(t!("automation.restore.create_records").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.create_records = *v;
                        cx.notify();
                    })),
            )
            .child(
                v_flex()
                    .pl_5()
                    .gap_2()
                    .child(
                        Checkbox::new("restore-opt-lock-write")
                            .checked(opts.lock_tables_for_write)
                            .disabled(busy || !create_records || !lock_supported)
                            .label(t!("automation.restore.lock_tables_write").to_string())
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.options.lock_tables_for_write = *v;
                                if *v {
                                    this.options.use_transaction = false;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("restore-opt-use-tx")
                            .checked(opts.use_transaction)
                            .disabled(busy || !create_records)
                            .label(t!("automation.restore.use_transaction").to_string())
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.options.use_transaction = *v;
                                if *v {
                                    this.options.lock_tables_for_write = false;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("restore-opt-empty-table")
                            .checked(opts.empty_table)
                            .disabled(busy || !create_records)
                            .label(t!("automation.restore.empty_table").to_string())
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.options.empty_table = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("restore-opt-extended-insert")
                            .checked(opts.extended_insert)
                            .disabled(busy || !create_records)
                            .label(t!("automation.restore.extended_insert").to_string())
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.options.extended_insert = *v;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().h_px().w_full().bg(p.separator))
            .child(
                Checkbox::new("restore-opt-overwrite-views")
                    .checked(opts.overwrite_views)
                    .disabled(busy)
                    .label(t!("automation.restore.overwrite_views").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.overwrite_views = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("restore-opt-overwrite-functions")
                    .checked(opts.overwrite_functions)
                    .disabled(busy)
                    .label(t!("automation.restore.overwrite_functions").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.overwrite_functions = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("restore-opt-overwrite-events")
                    .checked(opts.overwrite_events)
                    .disabled(busy || !supports_event)
                    .label(t!("automation.restore.overwrite_events").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.overwrite_events = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("restore-opt-overwrite-sequences")
                    .checked(opts.overwrite_sequences)
                    .disabled(busy || !supports_seq)
                    .label(t!("automation.restore.overwrite_sequences").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.overwrite_sequences = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("restore-opt-overwrite-types")
                    .checked(opts.overwrite_types)
                    .disabled(busy || !supports_type)
                    .label(t!("automation.restore.overwrite_types").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.options.overwrite_types = *v;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn status_line(&self) -> String {
        match &self.phase {
            RestorePhase::Idle => t!("automation.restore.status_idle").to_string(),
            RestorePhase::Running {
                done,
                total,
                stmts,
                errors,
                current,
            } => t!(
                "automation.restore.status_running",
                object = current,
                done = done,
                total = total,
                stmts = stmts,
                errors = errors
            )
            .to_string(),
            RestorePhase::Finished(r) => t!(
                "automation.restore.status_finished",
                objects = r.objects_restored,
                stmts = r.statements_executed,
                errors = r.error_count
            )
            .to_string(),
            RestorePhase::Cancelled => t!("automation.restore.status_cancelled").to_string(),
            RestorePhase::Failed(reason) => {
                t!("automation.restore.status_failed", reason = reason).to_string()
            }
        }
    }
}

fn dialect_matches_driver(driver_id: &str, target: &dyn Dialect) -> bool {
    let Some(src_dialect) =
        naviduck_drivers::builtin_driver(driver_id).and_then(|d| d.info().dialect.clone())
    else {
        return false;
    };
    src_dialect.structure_sync_compatible(target)
}

impl Render for RestoreWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let body: AnyElement = match self.tab {
            RestoreTab::General => self.render_general_tab(window, cx),
            RestoreTab::Objects => self.render_objects_tab(cx),
            RestoreTab::Advanced => self.render_advanced_tab(cx),
            RestoreTab::MessageLog => {
                let pct = if self.objects_total == 0 {
                    None
                } else {
                    Some((self.objects_done as f32 / self.objects_total as f32) * 100.0)
                };
                render_message_log_panel(
                    "restore-log",
                    format!("{}/{}", self.objects_done, self.objects_total),
                    self.statements_executed.to_string(),
                    self.statements_executed.to_string(),
                    self.errors.to_string(),
                    format!("{} ms", self.elapsed_ms),
                    pct,
                    busy,
                    self.status_line(),
                    &self.logs,
                    cx,
                )
            }
        };

        v_flex()
            .size_full()
            .bg(p.window_bg)
            .child(render_window_titlebar(
                t!("automation.restore.title").to_string(),
            ))
            .child(
                div()
                    .w_full()
                    .px(tokens::form::MARGIN.rems())
                    .py_2()
                    .border_b_1()
                    .border_color(p.separator)
                    .child(
                        TabBar::new("restore-tabs")
                            .segmented()
                            .selected_index(self.tab as usize)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.tab = match *ix {
                                    1 => RestoreTab::Objects,
                                    2 => RestoreTab::Advanced,
                                    3 => RestoreTab::MessageLog,
                                    _ => RestoreTab::General,
                                };
                                cx.notify();
                            }))
                            .children([
                                Tab::new().label(t!("automation.common.tab_general").to_string()),
                                Tab::new().label(t!("automation.common.tab_objects").to_string()),
                                Tab::new().label(t!("automation.common.tab_advanced").to_string()),
                                Tab::new().label(t!("automation.common.tab_log").to_string()),
                            ]),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(tokens::form::MARGIN.rems())
                    .child(body),
            )
            .child(
                h_flex()
                    .h(tokens::automation::BACKUP_FOOTER_HEIGHT.rems())
                    .w_full()
                    .px(tokens::form::MARGIN.rems())
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(p.separator)
                    .bg(p.window_bg)
                    .child(
                        Button::new("restore-close")
                            .ghost()
                            .small()
                            .label(t!("automation.common.close").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.is_busy() {
                                    let weak = cx.entity().downgrade();
                                    prompt_busy_close(window, cx, move |window, cx| {
                                        let _ = weak.update(cx, |this, cx| this.stop_restore(cx));
                                        window.remove_window();
                                    });
                                } else {
                                    window.remove_window();
                                }
                            })),
                    )
                    .child(
                        Button::new("restore-stop")
                            .ghost()
                            .small()
                            .disabled(!busy)
                            .icon(lucide("square"))
                            .label(t!("automation.common.stop").to_string())
                            .on_click(cx.listener(|this, _, _, cx| this.stop_restore(cx))),
                    )
                    .child(
                        Button::new("restore-start")
                            .primary()
                            .small()
                            .disabled(busy || !self.can_run(cx))
                            .icon(lucide("archive-restore"))
                            .label(t!("automation.restore.start").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_start_restore(window, cx);
                            })),
                    ),
            )
    }
}
