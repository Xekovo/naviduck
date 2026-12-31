//! Built-in Backup independent window (`F-AUTO-001`, `F-AUTO-003`, `754 × 561`, min `600 × 460`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::component::button::{Button, ButtonVariants as _, DropdownButton};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::OpenBackupWindow;
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_automation_core::backup::{
    BackupConfig, BackupEvent, BackupReport, backupable_kinds, run_backup,
};
use naviduck_db::CancelHandle;
use naviduck_db::session_exec as sessions;
use naviduck_model::backups;
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{BackupObjectKey, BackupProfileData, BackupSelectionMode};
use naviduck_session::sessions::{Sessions, SessionsEvent};
use naviduck_sql::dialect::Dialect;
use naviduck_transfer_core::profile::{
    ProfileSubdir, list_profiles, load_backup_profile, save_backup_profile,
};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::ui::object_checklist::{ChecklistItem, ObjectChecklist};
use crate::ui::window_chrome::{
    AutomationWindowKind, AutomationWindowRegistry, automation_window_options, prompt_busy_close,
    render_message_log_panel, render_window_titlebar, resolve_relational_scope,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackupTab {
    General = 0,
    Objects = 1,
    Advanced = 2,
    MessageLog = 3,
}

#[derive(Clone, Debug)]
enum BackupPhase {
    Idle,
    Running {
        done: usize,
        total: usize,
        rows: u64,
        current: String,
    },
    Finished(Box<BackupReport>),
    Cancelled,
    Failed(String),
}

pub fn open_backup_window(action: OpenBackupWindow, cx: &mut App) {
    if AutomationWindowRegistry::is_opening(AutomationWindowKind::Backup, cx) {
        return;
    }
    AutomationWindowRegistry::begin_opening(AutomationWindowKind::Backup, cx);

    let scope = resolve_relational_scope(action.scope.clone(), cx);
    let options = automation_window_options(
        tokens::automation::BACKUP_WIDTH,
        tokens::automation::BACKUP_HEIGHT,
        tokens::automation::BACKUP_MIN_WIDTH,
        tokens::automation::BACKUP_MIN_HEIGHT,
        cx,
    );
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| BackupWindow::new(scope, window, cx));
        let watch = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            if !watch.read(cx).is_busy() {
                return true;
            }
            let view_for_close = watch.clone();
            prompt_busy_close(window, cx, move |window, cx| {
                view_for_close.update(cx, |this, cx| this.stop_backup(cx));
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
            AutomationWindowRegistry::end_opening(AutomationWindowKind::Backup, cx);
            if let Ok((handle, _)) = res {
                AutomationWindowRegistry::register_window(AutomationWindowKind::Backup, handle, cx);
            }
        });
    })
    .detach();
}

pub(crate) struct BackupWindow {
    scope: Option<Scope>,
    connection_name: String,
    host: String,
    server_version: String,
    driver: String,
    dialect: Option<Arc<dyn Dialect>>,
    tab: BackupTab,
    comment_input: Entity<TextareaState>,
    checklist: Entity<ObjectChecklist>,
    lock_all_tables: bool,
    single_transaction: bool,
    use_specified_file: bool,
    file_name_input: Entity<InputState>,
    compress: bool,
    encrypt: bool,
    password_input: Entity<InputState>,
    confirm_password_input: Entity<InputState>,
    active_profile_name: Option<String>,
    pending_profile_selection: Option<BackupSelectionMode>,
    phase: BackupPhase,
    objects_done: usize,
    objects_total: usize,
    rows_written: u64,
    errors: usize,
    started_at: Option<Instant>,
    elapsed_ms: u64,
    logs: Vec<SharedString>,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    run_task: Option<Task<()>>,
    _load_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl BackupWindow {
    fn new(scope: Option<Scope>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (connection_name, host, driver, server_version, dialect) =
            resolve_connection_meta(scope.as_ref(), cx);

        let comment_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("automation.backup.comment_placeholder").to_string())
        });
        let checklist = cx.new(|cx| ObjectChecklist::new("backup-obj-list", window, cx));
        let file_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("automation.backup.file_name_placeholder").to_string())
        });
        let password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t!("automation.common.password").to_string())
        });
        let confirm_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t!("automation.common.confirm_password").to_string())
        });

        let handle = window.window_handle();
        let subs = vec![
            cx.observe(&checklist, |_, _, cx| cx.notify()),
            cx.observe(&file_name_input, |_, _, cx| cx.notify()),
            cx.observe(&password_input, |_, _, cx| cx.notify()),
            cx.observe(&confirm_password_input, |_, _, cx| cx.notify()),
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
            connection_name,
            host,
            server_version,
            driver,
            dialect,
            tab: BackupTab::General,
            comment_input,
            checklist,
            lock_all_tables: false,
            single_transaction: false,
            use_specified_file: false,
            file_name_input,
            compress: true,
            encrypt: false,
            password_input,
            confirm_password_input,
            active_profile_name: None,
            pending_profile_selection: None,
            phase: BackupPhase::Idle,
            objects_done: 0,
            objects_total: 0,
            rows_written: 0,
            errors: 0,
            started_at: None,
            elapsed_ms: 0,
            logs: Vec::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            run_task: None,
            _load_task: None,
            _subs: subs,
        };
        this.load_objects(cx);
        this
    }

    fn is_busy(&self) -> bool {
        matches!(self.phase, BackupPhase::Running { .. })
    }

    fn can_run(&self) -> bool {
        self.scope.is_some() && self.dialect.is_some() && self.encryption_error_check(false)
    }

    fn encryption_error_check(&self, _show: bool) -> bool {
        true
    }

    fn password_validation_error(&self, cx: &App) -> Option<String> {
        if !self.encrypt {
            return None;
        }
        let pw = self.password_input.read(cx).value();
        let confirm = self.confirm_password_input.read(cx).value();
        if pw.is_empty() {
            return Some(t!("automation.backup.password_empty").to_string());
        }
        if pw != confirm {
            return Some(t!("automation.backup.password_mismatch").to_string());
        }
        None
    }

    fn on_session_event(&mut self, event: &SessionsEvent, cx: &mut Context<Self>) {
        let (SessionsEvent::Closed(id) | SessionsEvent::Reopening(id)) = event else {
            return;
        };
        if self.scope.as_ref().is_some_and(|s| &s.connection == id) && self.is_busy() {
            self.stop_backup(cx);
            self.phase = BackupPhase::Failed(t!("automation.common.not_connected").to_string());
            cx.notify();
        }
    }

    fn load_objects(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let Some(dialect) = self.dialect.clone() else {
            return;
        };
        let connect_handle = Sessions::global(cx)
            .read(cx)
            .new_session(&scope.connection, Some(&scope.database));
        let Some(connect_handle) = connect_handle else {
            return;
        };
        self.checklist.update(cx, |c, cx| c.set_loading(true, cx));

        let weak = cx.entity().downgrade();
        self._load_task = Some(cx.spawn(async move |_, cx| {
            let loaded = match connect_handle.await {
                Ok(Ok(session_box)) => {
                    let shared: sessions::SharedSession =
                        Arc::new(tokio::sync::Mutex::new(Some(session_box)));
                    sessions::run_on(shared, move |rel| {
                        Box::pin(async move {
                            let mut items = Vec::new();
                            for kind in backupable_kinds(rel, dialect.as_ref()) {
                                if let Ok(objs) = rel.list_objects(&scope, kind).await {
                                    for obj in objs {
                                        if !dialect.is_system_object(&obj.name) {
                                            items.push(ChecklistItem {
                                                kind,
                                                name: obj.name,
                                                row_hint: obj
                                                    .properties
                                                    .iter()
                                                    .find(|(k, _)| k == "rows")
                                                    .and_then(|(_, v)| v.parse::<u64>().ok()),
                                            });
                                        }
                                    }
                                }
                            }
                            Ok(items)
                        })
                    })
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map_err(|e| e.to_string()))
                }
                Ok(Err(err)) => Err(err.to_string()),
                Err(join_err) => Err(join_err.to_string()),
            };

            let _ = weak.update(cx, |this, cx| {
                match loaded {
                    Ok(items) => {
                        let pending = this.pending_profile_selection.take();
                        this.checklist.update(cx, |c, cx| {
                            c.set_items(items, true, cx);
                            if let Some(BackupSelectionMode::Explicit { objects }) = pending {
                                let set: HashSet<(ObjectKind, String)> =
                                    objects.into_iter().map(|o| (o.kind, o.name)).collect();
                                c.set_explicit_selection(&set, cx);
                            }
                        });
                    }
                    Err(msg) => {
                        this.checklist.update(cx, |c, cx| c.set_loading(false, cx));
                        this.push_log(msg);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn resolved_output_path(&self, cx: &App) -> Option<PathBuf> {
        let scope = self.scope.as_ref()?;
        let spec = self.file_name_input.read(cx).value();
        Some(backups::resolve_output_path(
            scope,
            self.use_specified_file,
            spec.as_ref(),
        ))
    }

    fn push_log(&mut self, line: String) {
        const MAX_LOG: usize = 500;
        if self.logs.len() >= MAX_LOG {
            self.logs.remove(0);
        }
        self.logs.push(line.into());
    }

    fn start_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let Some(dialect) = self.dialect.clone() else {
            return;
        };
        if let Some(pw_err) = self.password_validation_error(cx) {
            self.tab = BackupTab::Advanced;
            self.phase = BackupPhase::Failed(pw_err.clone());
            self.push_log(pw_err);
            cx.notify();
            return;
        }
        let checklist = self.checklist.read(cx);
        let selected_count = checklist.selected_count();
        if selected_count == 0 {
            let msg = t!("automation.backup.no_objects_selected").to_string();
            self.tab = BackupTab::Objects;
            self.phase = BackupPhase::Failed(msg.clone());
            self.push_log(msg);
            cx.notify();
            return;
        }
        let selection = if checklist.is_all_selected() {
            BackupSelectionMode::All
        } else {
            BackupSelectionMode::Explicit {
                objects: checklist
                    .selected_pairs()
                    .into_iter()
                    .map(|(kind, name)| BackupObjectKey { kind, name })
                    .collect(),
            }
        };

        let Some(output_path) = self.resolved_output_path(cx) else {
            return;
        };
        let connect_handle = Sessions::global(cx)
            .read(cx)
            .new_session(&scope.connection, Some(&scope.database));
        let Some(connect_handle) = connect_handle else {
            self.phase = BackupPhase::Failed(t!("automation.common.not_connected").to_string());
            cx.notify();
            return;
        };

        let comment = self.comment_input.read(cx).value().to_string();
        let password = self
            .encrypt
            .then(|| self.password_input.read(cx).value().to_string());
        let mut cfg = BackupConfig::new(scope, output_path);
        cfg.connection_name = self.connection_name.clone();
        cfg.driver = self.driver.clone();
        cfg.server_version = self.server_version.clone();
        cfg.comment = comment;
        cfg.selection = selection;
        cfg.lock_all_tables = self.lock_all_tables && !self.single_transaction;
        cfg.single_transaction = self.single_transaction && !self.lock_all_tables;
        cfg.compress = self.compress;
        cfg.password = password;

        self.logs.clear();
        self.objects_done = 0;
        self.objects_total = selected_count;
        self.rows_written = 0;
        self.errors = 0;
        self.started_at = Some(Instant::now());
        self.elapsed_ms = 0;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_slot = Arc::new(Mutex::new(None));
        self.tab = BackupTab::MessageLog;
        self.phase = BackupPhase::Running {
            done: 0,
            total: selected_count,
            rows: 0,
            current: String::new(),
        };
        self.checklist.update(cx, |c, cx| c.set_disabled(true, cx));
        let _ = window;
        cx.notify();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<BackupEvent>();
        let cancel = self.cancel_flag.clone();
        let cancel_slot = self.cancel_slot.clone();
        let handle = naviduck_db::runtime::spawn(async move {
            let session_box = match connect_handle.await {
                Ok(Ok(s)) => s,
                Ok(Err(err)) => {
                    return BackupReport {
                        fatal_error: Some(err.to_string()),
                        ..Default::default()
                    };
                }
                Err(join_err) => {
                    return BackupReport {
                        fatal_error: Some(join_err.to_string()),
                        ..Default::default()
                    };
                }
            };
            let shared: sessions::SharedSession =
                Arc::new(tokio::sync::Mutex::new(Some(session_box)));
            run_backup(shared, dialect, cfg, cancel, cancel_slot, move |ev| {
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
                                    this.finish_backup(report, cx);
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
                            this.finish_backup(report, cx);
                        });
                        break;
                    }
                }
            }
        }));
    }

    fn apply_event(&mut self, ev: BackupEvent) {
        if let Some(st) = self.started_at {
            self.elapsed_ms = st.elapsed().as_millis() as u64;
        }
        match ev {
            BackupEvent::Progress {
                objects_done,
                objects_total,
                rows_written,
                current_object,
            } => {
                self.objects_done = objects_done;
                self.objects_total = objects_total;
                self.rows_written = rows_written;
                self.phase = BackupPhase::Running {
                    done: objects_done,
                    total: objects_total,
                    rows: rows_written,
                    current: current_object,
                };
            }
            BackupEvent::LogLine(line) => self.push_log(line),
            BackupEvent::SkippedObject { .. } => {
                self.errors += 1;
            }
        }
    }

    fn finish_backup(
        &mut self,
        res: Result<BackupReport, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        self.run_task = None;
        self.checklist.update(cx, |c, cx| c.set_disabled(false, cx));
        if let Some(st) = self.started_at {
            self.elapsed_ms = st.elapsed().as_millis() as u64;
        }
        match res {
            Ok(report) => {
                self.objects_done = report.objects_backed_up;
                self.rows_written = report.rows_written;
                if report.cancelled {
                    self.phase = BackupPhase::Cancelled;
                } else if let Some(err) = report.fatal_error.clone() {
                    self.phase = BackupPhase::Failed(err);
                } else {
                    self.phase = BackupPhase::Finished(Box::new(report));
                    if let Some(ws) = Workspace::try_global(cx) {
                        ws.update(cx, |w, cx| w.backups_changed(cx));
                    }
                }
            }
            Err(join_err) => {
                self.phase = BackupPhase::Failed(join_err.to_string());
            }
        }
        cx.notify();
    }

    fn stop_backup(&mut self, cx: &mut Context<Self>) {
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

    fn browse_output_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self
            .scope
            .as_ref()
            .map(backups::dir)
            .unwrap_or_else(std::env::temp_dir);
        let suggested = format!("{}.ndbak", backups::default_backup_name());
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        let input = self.file_name_input.clone();
        let weak = cx.entity().downgrade();
        let window_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(picked))) = rx.await else {
                return;
            };
            let _ = window_handle.update(cx, |_, window, cx| {
                input.update(cx, |s, cx| {
                    s.set_value(picked.to_string_lossy().into_owned(), window, cx);
                });
                let _ = weak.update(cx, |this, cx| {
                    this.use_specified_file = true;
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn current_profile_data(&self, cx: &App) -> Option<BackupProfileData> {
        let scope = self.scope.as_ref()?;
        let checklist = self.checklist.read(cx);
        let selection = if checklist.is_all_selected() {
            BackupSelectionMode::All
        } else {
            BackupSelectionMode::Explicit {
                objects: checklist
                    .selected_pairs()
                    .into_iter()
                    .map(|(kind, name)| BackupObjectKey { kind, name })
                    .collect(),
            }
        };
        Some(BackupProfileData {
            connection_id: scope.connection.clone(),
            database: scope.database.clone(),
            schema: scope.schema.clone(),
            comment: self.comment_input.read(cx).value().to_string(),
            selection,
            lock_all_tables: self.lock_all_tables,
            single_transaction: self.single_transaction,
            use_specified_file_name: self.use_specified_file,
            file_name: self.file_name_input.read(cx).value().to_string(),
            compress: self.compress,
            encrypt: self.encrypt,
        })
    }

    fn apply_profile_data(
        &mut self,
        name: String,
        data: BackupProfileData,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_profile_name = Some(name);
        self.comment_input
            .update(cx, |s, cx| s.set_value(data.comment.clone(), window, cx));
        self.lock_all_tables = data.lock_all_tables;
        self.single_transaction = data.single_transaction && !data.lock_all_tables;
        self.use_specified_file = data.use_specified_file_name;
        self.file_name_input
            .update(cx, |s, cx| s.set_value(data.file_name.clone(), window, cx));
        self.compress = data.compress;
        self.encrypt = data.encrypt;
        match &data.selection {
            BackupSelectionMode::All => self.checklist.update(cx, |c, cx| c.select_all(cx)),
            BackupSelectionMode::Explicit { objects } => {
                let set: HashSet<(ObjectKind, String)> =
                    objects.iter().map(|o| (o.kind, o.name.clone())).collect();
                self.checklist
                    .update(cx, |c, cx| c.set_explicit_selection(&set, cx));
                self.pending_profile_selection = Some(data.selection);
            }
        }
        cx.notify();
    }

    fn save_current_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.active_profile_name.clone()
            && let Some(scope) = &self.scope
            && let Some(data) = self.current_profile_data(cx)
        {
            match save_backup_profile(&scope.connection, &name, data) {
                Ok(_) => return,
                Err(err) => {
                    self.push_log(err.to_string());
                    cx.notify();
                    return;
                }
            }
        }
        self.open_save_profile_as(window, cx);
    }

    fn open_save_profile_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("automation.common.profile_name_placeholder").to_string())
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let input_ref = input.clone();
            let scope_for_ok = scope.clone();
            let weak_ok = weak.clone();
            dialog
                .title(t!("automation.common.save_profile_as").to_string())
                .child(FormRow::new(
                    t!("automation.common.profile_name_label").to_string(),
                    div()
                        .id("backup-save-prof-name-wrap")
                        .w_full()
                        .child(Input::new(&input).small().w_full()),
                ))
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("backup-save-prof-cancel")
                                .ghost()
                                .label(t!("automation.common.cancel").to_string())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("backup-save-prof-ok")
                                .primary()
                                .label(t!("automation.common.ok").to_string())
                                .on_click(move |_, window, cx| {
                                    let name = input_ref.read(cx).value().trim().to_string();
                                    if name.is_empty() {
                                        return;
                                    }
                                    let _ = weak_ok.update(cx, |this, cx| {
                                        if let Some(data) = this.current_profile_data(cx)
                                            && save_backup_profile(
                                                &scope_for_ok.connection,
                                                &name,
                                                data,
                                            )
                                            .is_ok()
                                        {
                                            this.active_profile_name = Some(name.clone());
                                            cx.notify();
                                        }
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    fn open_load_profile_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let names = list_profiles(&scope.connection, ProfileSubdir::Backup);
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let p = palette(cx);
            let body: AnyElement = if names.is_empty() {
                div()
                    .p_3()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label_secondary)
                    .child(t!("automation.common.no_profiles_found").to_string())
                    .into_any_element()
            } else {
                v_flex()
                    .gap_1()
                    .max_h(tokens::automation::PROFILE_LIST_MAX_HEIGHT.rems())
                    .overflow_y_scrollbar()
                    .children(names.iter().enumerate().map(|(ix, name)| {
                        let name_click = name.clone();
                        let sc = scope.clone();
                        let wk = weak.clone();
                        Button::new(("backup-load-prof-item", ix))
                            .ghost()
                            .w_full()
                            .label(name.clone())
                            .on_click(move |_, window, cx| {
                                if let Ok(data) = load_backup_profile(&sc.connection, &name_click) {
                                    let n = name_click.clone();
                                    let _ = wk.update(cx, |this, cx| {
                                        this.apply_profile_data(n, data, window, cx);
                                    });
                                }
                                window.close_dialog(cx);
                            })
                    }))
                    .into_any_element()
            };
            dialog
                .title(t!("automation.common.select_profile").to_string())
                .child(body)
                .footer(
                    h_flex().w_full().justify_end().child(
                        Button::new("backup-load-prof-close")
                            .ghost()
                            .label(t!("automation.common.close").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    fn render_general_tab(&self, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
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
            .dialect
            .as_ref()
            .is_some_and(|d| d.features().has_schemas);

        let ro_value = |id: &'static str, text: String| {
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
            .when(self.scope.is_none(), |el| {
                el.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(p.control_bg)
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.danger)
                        .child(t!("automation.common.not_connected").to_string()),
                )
            })
            .child(FormRow::new(
                t!("automation.backup.connection_name").to_string(),
                ro_value("backup-ro-conn", self.connection_name.clone()),
            ))
            .child(FormRow::new(
                t!("automation.backup.host").to_string(),
                ro_value("backup-ro-host", self.host.clone()),
            ))
            .child(FormRow::new(
                t!("automation.backup.database").to_string(),
                ro_value("backup-ro-db", db),
            ))
            .when(has_schemas, |el| {
                el.child(FormRow::new(
                    t!("automation.backup.schema").to_string(),
                    ro_value("backup-ro-schema", schema.clone()),
                ))
            })
            .child(FormRow::new(
                t!("automation.backup.comment").to_string(),
                Textarea::new(&self.comment_input)
                    .h(tokens::automation::COMMENT_HEIGHT.rems())
                    .w_full(),
            ))
            .into_any_element()
    }

    fn render_advanced_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let lock_supported = self
            .dialect
            .as_ref()
            .is_some_and(|d| d.features().supports_lock_tables);
        let single_tx_supported = self
            .dialect
            .as_ref()
            .is_some_and(|d| d.features().supports_single_tx_snapshot);
        let busy = self.is_busy();
        let output_preview = self
            .resolved_output_path(cx)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let pw_err = self.password_validation_error(cx);

        v_flex()
            .size_full()
            .gap(tokens::form::ROW_GAP.rems())
            .overflow_y_scrollbar()
            .child(
                Checkbox::new("backup-opt-lock-tables")
                    .checked(self.lock_all_tables)
                    .disabled(busy || !lock_supported)
                    .label(t!("automation.backup.lock_all_tables").to_string())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.lock_all_tables = *checked;
                        if *checked {
                            this.single_transaction = false;
                        }
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("backup-opt-single-tx")
                    .checked(self.single_transaction)
                    .disabled(busy || !single_tx_supported)
                    .label(t!("automation.backup.single_transaction").to_string())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.single_transaction = *checked;
                        if *checked {
                            this.lock_all_tables = false;
                        }
                        cx.notify();
                    })),
            )
            .child(div().h_px().w_full().bg(p.separator))
            .child(
                Checkbox::new("backup-opt-specified-file")
                    .checked(self.use_specified_file)
                    .disabled(busy)
                    .label(t!("automation.backup.use_specified_file").to_string())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.use_specified_file = *checked;
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .w_full()
                    .pl_5()
                    .gap_2()
                    .items_center()
                    .child(
                        div().id("backup-file-name-wrap").flex_1().min_w_0().child(
                            Input::new(&self.file_name_input)
                                .small()
                                .w_full()
                                .disabled(busy || !self.use_specified_file),
                        ),
                    )
                    .child(
                        Button::new("backup-browse-file")
                            .ghost()
                            .small()
                            .disabled(busy)
                            .label(t!("automation.common.browse").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.browse_output_file(window, cx);
                            })),
                    ),
            )
            .when(!output_preview.is_empty(), |el| {
                el.child(
                    div().pl_5().child(form_note(
                        t!(
                            "automation.backup.resolved_path_note",
                            path = output_preview
                        )
                        .to_string(),
                        cx,
                    )),
                )
            })
            .child(div().h_px().w_full().bg(p.separator))
            .child(
                Checkbox::new("backup-opt-compress")
                    .checked(self.compress)
                    .disabled(busy)
                    .label(t!("automation.backup.compress").to_string())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.compress = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("backup-opt-encrypt")
                    .checked(self.encrypt)
                    .disabled(busy)
                    .label(t!("automation.backup.encrypt").to_string())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.encrypt = *checked;
                        cx.notify();
                    })),
            )
            .when(self.encrypt, |el| {
                el.child(
                    v_flex()
                        .pl_5()
                        .gap_2()
                        .child(FormRow::new(
                            t!("automation.common.password").to_string(),
                            div().id("backup-pw-wrap").w_full().child(
                                Input::new(&self.password_input)
                                    .small()
                                    .w_full()
                                    .disabled(busy),
                            ),
                        ))
                        .child(FormRow::new(
                            t!("automation.common.confirm_password").to_string(),
                            div().id("backup-pw-confirm-wrap").w_full().child(
                                Input::new(&self.confirm_password_input)
                                    .small()
                                    .w_full()
                                    .disabled(busy),
                            ),
                        ))
                        .when_some(pw_err, |box_el, msg| {
                            box_el.child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.danger)
                                    .child(msg),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    fn status_line(&self) -> String {
        match &self.phase {
            BackupPhase::Idle => t!("automation.backup.status_idle").to_string(),
            BackupPhase::Running {
                done,
                total,
                rows,
                current,
            } => t!(
                "automation.backup.status_running",
                object = current,
                done = done,
                total = total,
                rows = rows
            )
            .to_string(),
            BackupPhase::Finished(r) => t!(
                "automation.backup.status_finished",
                objects = r.objects_backed_up,
                rows = r.rows_written
            )
            .to_string(),
            BackupPhase::Cancelled => t!("automation.backup.status_cancelled").to_string(),
            BackupPhase::Failed(reason) => {
                t!("automation.backup.status_failed", reason = reason).to_string()
            }
        }
    }
}

impl Render for BackupWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let title: SharedString = match &self.active_profile_name {
            Some(prof) => format!("{} — {prof}", t!("automation.backup.title")).into(),
            None => t!("automation.backup.title").to_string().into(),
        };

        let body: AnyElement = match self.tab {
            BackupTab::General => self.render_general_tab(cx),
            BackupTab::Objects => self.checklist.update(cx, |c, cx| c.render_panel(cx)),
            BackupTab::Advanced => self.render_advanced_tab(cx),
            BackupTab::MessageLog => {
                let pct = if self.objects_total == 0 {
                    None
                } else {
                    Some((self.objects_done as f32 / self.objects_total as f32) * 100.0)
                };
                render_message_log_panel(
                    "backup-log",
                    format!("{}/{}", self.objects_done, self.objects_total),
                    self.objects_done.to_string(),
                    self.rows_written.to_string(),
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
            .child(render_window_titlebar(title))
            .child(
                div()
                    .w_full()
                    .px(tokens::form::MARGIN.rems())
                    .py_2()
                    .border_b_1()
                    .border_color(p.separator)
                    .child(
                        TabBar::new("backup-tabs")
                            .segmented()
                            .selected_index(self.tab as usize)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.tab = match *ix {
                                    1 => BackupTab::Objects,
                                    2 => BackupTab::Advanced,
                                    3 => BackupTab::MessageLog,
                                    _ => BackupTab::General,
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
                    .justify_between()
                    .border_t_1()
                    .border_color(p.separator)
                    .bg(p.window_bg)
                    .child(
                        h_flex()
                            .gap_2()
                            .child({
                                let view_save = cx.entity().downgrade();
                                let view_save_as = cx.entity().downgrade();
                                let main_btn = Button::new("backup-save-profile")
                                    .ghost()
                                    .small()
                                    .disabled(busy || self.scope.is_none())
                                    .label(t!("automation.common.save_profile").to_string())
                                    .on_click(move |_, window, cx| {
                                        let _ = view_save.update(cx, |this, cx| {
                                            this.save_current_profile(window, cx);
                                        });
                                    });
                                DropdownButton::new("backup-profile-dropdown")
                                    .button(main_btn)
                                    .dropdown_menu(move |menu, _, _| {
                                        let wk_save_as = view_save_as.clone();
                                        menu.item(
                                            gpui_kit::component::menu::PopupMenuItem::new(
                                                t!("automation.common.save_profile_as").to_string(),
                                            )
                                            .on_click(
                                                move |_, window, cx| {
                                                    let _ = wk_save_as.update(cx, |this, cx| {
                                                        this.open_save_profile_as(window, cx);
                                                    });
                                                },
                                            ),
                                        )
                                    })
                            })
                            .child(
                                Button::new("backup-load-profile")
                                    .ghost()
                                    .small()
                                    .disabled(busy || self.scope.is_none())
                                    .label(t!("automation.common.load_profile").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_load_profile_dialog(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("backup-close")
                                    .ghost()
                                    .small()
                                    .label(t!("automation.common.close").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.is_busy() {
                                            let weak = cx.entity().downgrade();
                                            prompt_busy_close(window, cx, move |window, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    this.stop_backup(cx);
                                                });
                                                window.remove_window();
                                            });
                                        } else {
                                            window.remove_window();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("backup-stop")
                                    .ghost()
                                    .small()
                                    .disabled(!busy)
                                    .icon(lucide("square"))
                                    .label(t!("automation.common.stop").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| this.stop_backup(cx))),
                            )
                            .child(
                                Button::new("backup-start")
                                    .primary()
                                    .small()
                                    .disabled(busy || !self.can_run())
                                    .icon(lucide("database-backup"))
                                    .label(t!("automation.backup.start").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_backup(window, cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn resolve_connection_meta(
    scope: Option<&Scope>,
    cx: &App,
) -> (String, String, String, String, Option<Arc<dyn Dialect>>) {
    let Some(scope) = scope else {
        return (
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            None,
        );
    };
    let conn = ConnectionStore::global(cx)
        .read(cx)
        .get(&scope.connection)
        .cloned();
    let sessions = Sessions::global(cx).read(cx);
    let dialect = sessions.dialect(&scope.connection);
    let server_version = match sessions.state(&scope.connection) {
        naviduck_session::sessions::ConnState::Open { version, .. } => version.clone(),
        _ => String::new(),
    };
    let (name, host, driver) = match conn {
        Some(c) => {
            let host = if c.general.host.is_empty() {
                c.general.file.clone().unwrap_or_else(|| "localhost".into())
            } else {
                c.general.host.clone()
            };
            (c.name.clone(), host, c.driver.clone())
        }
        None => (scope.connection.clone(), String::new(), String::new()),
    };
    (name, host, driver, server_version, dialect)
}
