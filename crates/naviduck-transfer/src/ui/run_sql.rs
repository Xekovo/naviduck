//! "Run SQL File" dialog (`F-QRY-015`, 60-import-export.md §4.1).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, SharedString, Styled as _, Subscription, Task,
    Window, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_db::CancelHandle;
use naviduck_model::object::Scope;
use naviduck_session::sessions::{Sessions, SessionsEvent, SharedSession};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::skin::{FormRow, form_note, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::encoding::TextEncoding;
use crate::runner::{
    RunSqlConfig, RunSqlEvent, RunSqlReport, execute_sql_file, finish_pending_transaction,
};
use crate::ui::encoding_display_name;

#[derive(Clone, Debug, PartialEq, Eq)]
enum RunPhase {
    Idle,
    Connecting,
    Running { done: u64, errors: u64 },
    Finished { done: u64, errors: u64 },
    Cancelled { done: u64 },
    Aborted { reason: String },
}

#[derive(Clone, Debug)]
struct ResolvedTarget {
    connection: String,
    connection_name: String,
    database: Option<String>,
    schema: Option<String>,
    dialect: Option<Arc<dyn Dialect>>,
    open: bool,
    generation: u64,
}

impl ResolvedTarget {
    fn from_scope(scope: Option<Scope>, cx: &App) -> Self {
        let scope = scope.or_else(|| {
            let sel = Workspace::global(cx).read(cx).selection();
            sel.scope().or_else(|| {
                sel.connection_id()
                    .map(|cid| Scope::new(cid.clone(), String::new(), None))
            })
        });
        let Some(scope) = scope else {
            return Self {
                connection: String::new(),
                connection_name: String::new(),
                database: None,
                schema: None,
                dialect: None,
                open: false,
                generation: 0,
            };
        };
        let sessions = Sessions::global(cx).read(cx);
        let open = sessions.state(&scope.connection).is_open();
        let dialect = sessions.dialect(&scope.connection);
        let generation = sessions.generation(&scope.connection);
        let connection_name = ConnectionStore::global(cx)
            .read(cx)
            .get(&scope.connection)
            .map(|c| c.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| scope.connection.clone());
        Self {
            connection: scope.connection,
            connection_name,
            database: (!scope.database.is_empty()).then_some(scope.database),
            schema: scope.schema,
            dialect,
            open,
            generation,
        }
    }

    fn can_run(&self) -> bool {
        self.open && self.dialect.is_some()
    }
}

/// Opens the "Run SQL File" modal dialog (`640 × 480`).
pub fn open_run_sql_dialog(
    scope: Option<Scope>,
    prefill_path: Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let target = ResolvedTarget::from_scope(scope, cx);
    let view = cx.new(|cx| RunSqlDialog::new(target, prefill_path, window, cx));
    let watch = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let is_busy = watch.read(cx).is_busy();
        dialog
            .w(tokens::transfer::RUN_SQL_WIDTH.to_pixels(window.rem_size()))
            .title(t!("transfer.run_sql.title").to_string())
            .close_button(!is_busy)
            .keyboard(!is_busy)
            .child(view.clone())
    });
}

pub(crate) struct RunSqlDialog {
    target: ResolvedTarget,
    file_input: Entity<InputState>,
    encoding_select: Entity<SelectState<Vec<SharedString>>>,
    batch_input: Entity<InputState>,
    continue_on_error: bool,
    multi_query: bool,
    autocommit_off: bool,
    phase: RunPhase,
    bytes_read: u64,
    total_bytes: u64,
    logs: Vec<SharedString>,
    outcome_unknown: bool,
    pending_tx_session: Option<SharedSession>,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl RunSqlDialog {
    fn new(
        target: ResolvedTarget,
        prefill_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_path = prefill_path
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial_path)
                .placeholder(t!("transfer.run_sql.no_file").to_string())
        });
        let encodings: Vec<SharedString> = TextEncoding::RUN_SQL_CHOICES
            .iter()
            .copied()
            .map(encoding_display_name)
            .collect();
        let encoding_select =
            cx.new(|cx| SelectState::new(encodings, Some(IndexPath::default().row(0)), window, cx));
        let batch_input = cx.new(|cx| InputState::new(window, cx).default_value("50"));
        let _subs = vec![
            cx.observe(&file_input, |_, _, cx| cx.notify()),
            cx.subscribe(
                &Sessions::global(cx),
                |this, _, event: &SessionsEvent, cx| this.on_session_event(event, cx),
            ),
        ];

        Self {
            target,
            file_input,
            encoding_select,
            batch_input,
            continue_on_error: false,
            multi_query: false,
            autocommit_off: false,
            phase: RunPhase::Idle,
            bytes_read: 0,
            total_bytes: 0,
            logs: Vec::new(),
            outcome_unknown: false,
            pending_tx_session: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            task: None,
            _subs,
        }
    }

    fn is_busy(&self) -> bool {
        matches!(self.phase, RunPhase::Connecting | RunPhase::Running { .. })
    }

    fn on_session_event(&mut self, event: &SessionsEvent, cx: &mut Context<Self>) {
        let (SessionsEvent::Closed(id) | SessionsEvent::Reopening(id)) = event else {
            return;
        };
        if id != &self.target.connection {
            return;
        }
        self.target.open = false;
        if self.is_busy() {
            self.trigger_cancel();
            self.task = None;
            self.pending_tx_session = None;
            let msg = t!("transfer.run_sql.session_closed").to_string();
            self.logs.push(msg.clone().into());
            self.phase = RunPhase::Aborted { reason: msg };
            cx.notify();
        } else if self.pending_tx_session.take().is_some() {
            let msg = t!("transfer.run_sql.session_closed").to_string();
            self.logs.push(msg.into());
            cx.notify();
        }
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("transfer.run_sql.file").to_string().into()),
        });
        let input = self.file_input.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.first()
            {
                let text = path.to_string_lossy().into_owned();
                let _ = input.update_in(cx, |s, window, cx| s.set_value(text, window, cx));
            }
        })
        .detach();
    }

    fn selected_encoding(&self, cx: &App) -> TextEncoding {
        let idx = self
            .encoding_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        TextEncoding::RUN_SQL_CHOICES
            .get(idx)
            .copied()
            .unwrap_or(TextEncoding::Auto)
    }

    fn supports_multi_query(&self) -> bool {
        self.target
            .dialect
            .as_ref()
            .is_some_and(|d| d.features().supports_multi_statement_batch)
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() || !self.target.can_run() {
            return;
        }
        let path_text = self.file_input.read(cx).value().trim().to_string();
        if path_text.is_empty() {
            return;
        }
        let path = PathBuf::from(&path_text);
        let dialect = match self.target.dialect.clone() {
            Some(d) => d,
            None => return,
        };
        let batch_size = self
            .batch_input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(50)
            .clamp(1, 10_000);
        let encoding = self.selected_encoding(cx);
        let multi_query =
            self.multi_query && !self.continue_on_error && self.supports_multi_query();
        let config = RunSqlConfig {
            path,
            encoding,
            database: self.target.database.clone(),
            schema: self.target.schema.clone(),
            batch_size,
            continue_on_error: self.continue_on_error,
            multi_query,
            autocommit_off: self.autocommit_off,
        };

        // Discard any leftover idle session before starting a fresh run.
        self.pending_tx_session = None;
        self.logs.clear();
        self.outcome_unknown = false;
        self.bytes_read = 0;
        self.total_bytes = 0;
        self.phase = RunPhase::Connecting;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_slot = Arc::new(Mutex::new(None));

        let conn_id = self.target.connection.clone();
        let start_gen = Sessions::global(cx).read(cx).generation(&conn_id);
        self.target.generation = start_gen;

        let Some(connect_handle) = Sessions::global(cx)
            .read(cx)
            .new_session(&conn_id, self.target.database.as_deref())
        else {
            self.phase = RunPhase::Aborted {
                reason: t!("transfer.run_sql.no_connection").to_string(),
            };
            cx.notify();
            return;
        };

        let cancel = self.cancel_flag.clone();
        let cancel_slot = self.cancel_slot.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let session_box = match connect_handle.await {
                Ok(Ok(s)) => s,
                Ok(Err(err)) => {
                    let msg = err.to_string();
                    let _ = this.update(cx, |this, cx| {
                        this.logs.push(msg.clone().into());
                        this.phase = RunPhase::Aborted { reason: msg };
                        this.task = None;
                        cx.notify();
                    });
                    return;
                }
                Err(join_err) => {
                    let msg = join_err.to_string();
                    let _ = this.update(cx, |this, cx| {
                        this.logs.push(msg.clone().into());
                        this.phase = RunPhase::Aborted { reason: msg };
                        this.task = None;
                        cx.notify();
                    });
                    return;
                }
            };

            if cancel.load(Ordering::Acquire) {
                let _ = session_box.close().await;
                let _ = this.update(cx, |this, cx| {
                    this.phase = RunPhase::Cancelled { done: 0 };
                    this.task = None;
                    cx.notify();
                });
                return;
            }

            let shared_session: SharedSession =
                Arc::new(tokio::sync::Mutex::new(Some(session_box)));
            let session_for_exec = shared_session.clone();
            let _ = this.update(cx, |this, cx| {
                this.phase = RunPhase::Running { done: 0, errors: 0 };
                cx.notify();
            });

            let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<RunSqlEvent>();
            let run_handle = naviduck_db::runtime::spawn(execute_sql_file(
                session_for_exec,
                dialect,
                config,
                cancel,
                cancel_slot,
                move |ev| {
                    let _ = ev_tx.send(ev);
                },
            ));

            while let Some(ev) = ev_rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.apply_event(ev);
                    cx.notify();
                });
            }

            let report = match run_handle.await {
                Ok(r) => r,
                Err(err) => RunSqlReport {
                    fatal_error: Some(err.to_string()),
                    ..Default::default()
                },
            };

            let keep_session = if report.pending_transaction {
                Some(shared_session)
            } else {
                // Close dedicated session cleanly outside UI lock
                let s = shared_session;
                naviduck_db::runtime::spawn(async move {
                    if let Some(raw) = s.lock().await.take() {
                        let _ = raw.close().await;
                    }
                });
                None
            };

            let _ = this.update(cx, |this, cx| {
                this.finish_with_report(&report, keep_session, start_gen, cx);
                cx.notify();
            });
        });
        self.task = Some(task);
        cx.notify();
    }

    fn apply_event(&mut self, ev: RunSqlEvent) {
        match ev {
            RunSqlEvent::Progress {
                bytes_read,
                total_bytes,
                statements_executed,
                error_count,
            } => {
                self.bytes_read = bytes_read;
                self.total_bytes = total_bytes;
                if matches!(self.phase, RunPhase::Running { .. } | RunPhase::Connecting) {
                    self.phase = RunPhase::Running {
                        done: statements_executed,
                        errors: error_count,
                    };
                }
            }
            RunSqlEvent::StatementError {
                index,
                snippet,
                code,
                message,
            } => {
                let prefix = match code {
                    Some(c) => format!("[#{index} {c}]"),
                    None => format!("[#{index}]"),
                };
                self.push_log(format!("{prefix} {message} — {snippet}"));
            }
            RunSqlEvent::LogLine(line) => self.push_log(line),
        }
    }

    fn finish_with_report(
        &mut self,
        report: &RunSqlReport,
        keep_session: Option<SharedSession>,
        start_gen: u64,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        self.bytes_read = report.bytes_read;
        self.total_bytes = report.total_bytes;
        self.outcome_unknown = report.outcome_unknown;
        self.pending_tx_session = keep_session;

        if report.outcome_unknown {
            self.push_log(t!("transfer.run_sql.outcome_unknown").to_string());
        } else if let Some(ref fatal) = report.fatal_error {
            self.push_log(fatal.clone());
        }

        self.phase = if report.cancelled {
            RunPhase::Cancelled {
                done: report.statements_executed,
            }
        } else if let Some(ref reason) = report.fatal_error {
            RunPhase::Aborted {
                reason: reason.clone(),
            }
        } else {
            RunPhase::Finished {
                done: report.statements_executed,
                errors: report.error_count,
            }
        };

        if report.statements_executed > 0 {
            let conn = self.target.connection.clone();
            if Sessions::global(cx).read(cx).generation(&conn) == start_gen {
                Workspace::global(cx).update(cx, |w, cx| w.database_changed(conn, cx));
            }
        }
    }

    fn push_log(&mut self, line: String) {
        const MAX_LOG_LINES: usize = 500;
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.remove(0);
        }
        self.logs.push(line.into());
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.trigger_cancel();
        cx.notify();
    }

    fn trigger_cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self
            .cancel_slot
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .cloned()
        {
            naviduck_db::runtime::spawn(async move {
                let _ = handle().await;
            });
        }
    }

    fn resolve_pending_tx(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.pending_tx_session.take() else {
            return;
        };
        let conn = self.target.connection.clone();
        let target_gen = self.target.generation;
        cx.spawn_in(window, async move |this, cx| {
            let res = naviduck_db::runtime::spawn(async move {
                let r = finish_pending_transaction(session.clone(), commit).await;
                if let Some(raw) = session.lock().await.take() {
                    let _ = raw.close().await;
                }
                r
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        let msg = if commit {
                            t!("transfer.run_sql.tx_committed").to_string()
                        } else {
                            t!("transfer.run_sql.tx_rolled_back").to_string()
                        };
                        this.push_log(msg);
                        if commit && Sessions::global(cx).read(cx).generation(&conn) == target_gen {
                            Workspace::global(cx).update(cx, |w, cx| w.database_changed(conn, cx));
                        }
                    }
                    Ok(Err(err)) => this.push_log(err.to_string()),
                    Err(err) => this.push_log(err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        if let Some(session) = self.pending_tx_session.take() {
            // Default safety: roll back uncommitted transaction if closing without choosing Commit.
            naviduck_db::runtime::spawn(async move {
                let _ = finish_pending_transaction(session.clone(), false).await;
                if let Some(raw) = session.lock().await.take() {
                    let _ = raw.close().await;
                }
            });
        }
        window.close_dialog(cx);
    }

    fn status_text(&self) -> String {
        match &self.phase {
            RunPhase::Idle => t!("transfer.run_sql.status.idle").to_string(),
            RunPhase::Connecting => t!("transfer.run_sql.status.connecting").to_string(),
            RunPhase::Running { done, errors } => t!(
                "transfer.run_sql.status.running",
                done = done,
                errors = errors
            )
            .to_string(),
            RunPhase::Finished { done, errors } if *errors == 0 => {
                t!("transfer.run_sql.status.finished_ok", done = done).to_string()
            }
            RunPhase::Finished { done, errors } => t!(
                "transfer.run_sql.status.finished_errors",
                done = done,
                errors = errors
            )
            .to_string(),
            RunPhase::Cancelled { done } => {
                t!("transfer.run_sql.status.cancelled", done = done).to_string()
            }
            RunPhase::Aborted { reason } => {
                t!("transfer.run_sql.status.aborted", reason = reason).to_string()
            }
        }
    }

    fn progress_bar(&self) -> impl IntoElement {
        if matches!(self.phase, RunPhase::Connecting)
            || (matches!(self.phase, RunPhase::Running { .. }) && self.total_bytes == 0)
        {
            Progress::new("run-sql-progress").w_full().loading(true)
        } else {
            let pct = if self.total_bytes == 0 {
                if matches!(self.phase, RunPhase::Finished { .. }) {
                    100.0
                } else {
                    0.0
                }
            } else {
                ((self.bytes_read as f64 / self.total_bytes as f64) * 100.0).clamp(0.0, 100.0)
                    as f32
            };
            Progress::new("run-sql-progress").w_full().value(pct)
        }
    }
}

impl Render for RunSqlDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let has_file = !self.file_input.read(cx).value().trim().is_empty();
        let can_start = !busy && self.target.can_run() && has_file;
        let can_multi = self.supports_multi_query() && !self.continue_on_error;

        let conn_label = if self.target.connection_name.is_empty() {
            "-".to_string()
        } else {
            self.target.connection_name.clone()
        };
        let db_label = self.target.database.clone().unwrap_or_else(|| "-".into());
        let schema_label = self.target.schema.clone().unwrap_or_default();

        let status = self.status_text();
        let notice = if !self.target.open {
            Some(t!("transfer.run_sql.no_connection").to_string())
        } else if self.target.dialect.is_none() {
            Some(t!("transfer.run_sql.unsupported_non_sql").to_string())
        } else {
            None
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .when_some(notice, |el, msg| {
                el.child(
                    div()
                        .w_full()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.danger)
                        .text_color(p.danger)
                        .child(msg),
                )
            })
            .child(
                FormRow::new(
                    t!("transfer.run_sql.connection").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(truncated("run-sql-conn", conn_label).text_color(p.label)),
                        )
                        .child(form_note(
                            format!("{}: {db_label}", t!("transfer.run_sql.database")),
                            cx,
                        ))
                        .when(!schema_label.is_empty(), |row| {
                            row.child(form_note(
                                format!("{}: {schema_label}", t!("transfer.run_sql.schema")),
                                cx,
                            ))
                        }),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.run_sql.file").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.file_input).small()),
                        )
                        .child(
                            Button::new("run-sql-choose")
                                .small()
                                .label(t!("transfer.run_sql.choose_file").to_string())
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.choose_file(window, cx);
                                })),
                        ),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.run_sql.encoding").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_4()
                        .items_center()
                        .child(
                            div()
                                .w(tokens::form::POPUP_WIDTH_MEDIUM.rems())
                                .flex_none()
                                .child(Select::new(&self.encoding_select).small().disabled(busy)),
                        )
                        .child(
                            h_flex()
                                .flex_none()
                                .gap(tokens::form::LABEL_GAP.rems())
                                .items_center()
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(p.label)
                                        .child(format!("{}:", t!("transfer.run_sql.batch_size"))),
                                )
                                .child(
                                    Input::new(&self.batch_input)
                                        .small()
                                        .w(tokens::form::FIELD_WIDTH_SHORT.rems())
                                        .disabled(busy),
                                ),
                        ),
                )
                .hug_label(),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Checkbox::new("run-sql-continue")
                            .label(t!("transfer.run_sql.continue_on_error").to_string())
                            .checked(self.continue_on_error)
                            .disabled(busy)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.continue_on_error = *checked;
                                if this.continue_on_error {
                                    this.multi_query = false;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("run-sql-multi")
                            .label(t!("transfer.run_sql.multi_query").to_string())
                            .checked(self.multi_query && can_multi)
                            .disabled(busy || !can_multi)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.multi_query = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("run-sql-autocommit")
                            .label(t!("transfer.run_sql.autocommit_off").to_string())
                            .checked(self.autocommit_off)
                            .disabled(busy)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.autocommit_off = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.pending_tx_session.is_some(), |el| {
                el.child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.icon_orange)
                        .child(
                            div()
                                .text_color(p.icon_orange)
                                .child(t!("transfer.run_sql.tx_prompt").to_string()),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("run-sql-tx-rollback")
                                        .small()
                                        .label(t!("transfer.run_sql.tx_rollback").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.resolve_pending_tx(false, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("run-sql-tx-commit")
                                        .small()
                                        .primary()
                                        .label(t!("transfer.run_sql.tx_commit").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.resolve_pending_tx(true, window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .child(self.progress_bar())
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .child(truncated("run-sql-status", status).text_color(p.label_secondary)),
            )
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(heading(t!("transfer.run_sql.log").to_string()))
                    .child(
                        div()
                            .id("run-sql-log-box")
                            .w_full()
                            .h(tokens::transfer::LOG_VIEW_HEIGHT.rems())
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(p.separator)
                            .bg(p.control_bg)
                            .overflow_y_scrollbar()
                            .child(if self.logs.is_empty() {
                                div()
                                    .text_color(p.label_tertiary)
                                    .child(t!("transfer.run_sql.log_empty").to_string())
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_1()
                                    .children(self.logs.iter().enumerate().map(|(i, line)| {
                                        let color = if self.outcome_unknown {
                                            p.danger
                                        } else {
                                            p.label
                                        };
                                        div().w_full().min_w_0().child(
                                            truncated(("run-sql-log-line", i), line.clone())
                                                .text_color(color),
                                        )
                                    }))
                                    .into_any_element()
                            }),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("run-sql-close")
                            .label(t!("transfer.run_sql.close").to_string())
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_dialog(window, cx);
                            })),
                    )
                    .when(busy, |row| {
                        row.child(
                            Button::new("run-sql-stop")
                                .danger()
                                .label(t!("transfer.run_sql.stop").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.stop(cx);
                                })),
                        )
                    })
                    .when(!busy, |row| {
                        row.child(
                            Button::new("run-sql-start")
                                .primary()
                                .label(t!("transfer.run_sql.start").to_string())
                                .disabled(!can_start)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start(window, cx);
                                })),
                        )
                    }),
            )
    }
}
