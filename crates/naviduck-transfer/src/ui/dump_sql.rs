//! "Dump SQL File" dialog (`F-QRY-016`, 60-import-export.md §4.2).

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
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::{DumpSqlFile, OpenExternalQueryPath};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_db::CancelHandle;
use naviduck_model::object::Scope;
use naviduck_session::sessions::{Sessions, SessionsEvent, SharedSession};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::skin::{FormRow, form_note, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::dump::{DumpMode, DumpSqlConfig, DumpSqlEvent, DumpSqlReport, dump_sql_file};
use crate::encoding::TextEncoding;
use crate::ui::encoding_display_name;

#[derive(Clone, Debug)]
enum DumpPhase {
    Idle,
    ConfirmOverwrite(PathBuf),
    Connecting,
    Running {
        done: usize,
        total: usize,
        rows: u64,
        current: String,
    },
    Finished {
        path: PathBuf,
        report: DumpSqlReport,
    },
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
struct ResolvedDumpTarget {
    connection: String,
    connection_name: String,
    database: String,
    schema: Option<String>,
    tables: Vec<String>,
    dialect: Option<Arc<dyn Dialect>>,
    server_version: String,
    open: bool,
}

impl ResolvedDumpTarget {
    fn from_action(action: &DumpSqlFile, cx: &App) -> Self {
        let scope = action.scope.clone().or_else(|| {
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
                database: String::new(),
                schema: None,
                tables: Vec::new(),
                dialect: None,
                server_version: String::new(),
                open: false,
            };
        };
        let sessions = Sessions::global(cx).read(cx);
        let state = sessions.state(&scope.connection);
        let open = state.is_open();
        let dialect = sessions.dialect(&scope.connection);
        let server_version = match state {
            naviduck_session::sessions::ConnState::Open { version, .. } => version.clone(),
            _ => String::new(),
        };
        let connection_name = ConnectionStore::global(cx)
            .read(cx)
            .get(&scope.connection)
            .map(|c| c.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| scope.connection.clone());
        let database = if scope.database.is_empty() {
            ConnectionStore::global(cx)
                .read(cx)
                .get(&scope.connection)
                .and_then(|c| c.general.database.clone())
                .unwrap_or_else(|| "main".into())
        } else {
            scope.database
        };
        Self {
            connection: scope.connection,
            connection_name,
            database,
            schema: scope.schema,
            tables: action.tables.iter().map(|s| s.to_string()).collect(),
            dialect,
            server_version,
            open,
        }
    }

    fn can_run(&self) -> bool {
        self.open && self.dialect.is_some()
    }

    fn scope(&self) -> Scope {
        Scope::new(
            self.connection.clone(),
            self.database.clone(),
            self.schema.clone(),
        )
    }

    fn default_filename(&self) -> String {
        let base = if self.tables.len() == 1 {
            self.tables[0].as_str()
        } else if let Some(s) = self.schema.as_deref().filter(|s| !s.is_empty()) {
            s
        } else if !self.database.is_empty() {
            self.database.as_str()
        } else {
            "dump"
        };
        let cleaned: String = base
            .chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        format!("{cleaned}.sql")
    }
}

/// Opens the "Dump SQL File" modal dialog (`655 × 480`).
pub fn open_dump_sql_dialog(action: DumpSqlFile, window: &mut Window, cx: &mut App) {
    let target = ResolvedDumpTarget::from_action(&action, cx);
    let mode = if action.include_data {
        DumpMode::StructureAndData
    } else {
        DumpMode::StructureOnly
    };
    let view = cx.new(|cx| DumpSqlDialog::new(target, mode, window, cx));
    let watch = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let busy = watch.read(cx).is_busy();
        dialog
            .w(tokens::transfer::DUMP_SQL_WIDTH.to_pixels(window.rem_size()))
            .title(t!("transfer.dump_sql.title").to_string())
            .close_button(!busy)
            .keyboard(!busy)
            .child(view.clone())
    });
}

pub(crate) struct DumpSqlDialog {
    target: ResolvedDumpTarget,
    mode: DumpMode,
    path_input: Entity<InputState>,
    encoding_select: Entity<SelectState<Vec<SharedString>>>,
    include_drop: bool,
    disable_fk: bool,
    extended_insert: bool,
    wrap_tx: bool,
    phase: DumpPhase,
    logs: Vec<SharedString>,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DumpSqlDialog {
    fn new(
        target: ResolvedDumpTarget,
        mode: DumpMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let default_path = default_output_dir()
            .join(target.default_filename())
            .to_string_lossy()
            .into_owned();
        let path_input = cx.new(|cx| InputState::new(window, cx).default_value(default_path));
        let encodings: Vec<SharedString> = TextEncoding::EXPORT_CHOICES
            .iter()
            .copied()
            .map(encoding_display_name)
            .collect();
        let encoding_select =
            cx.new(|cx| SelectState::new(encodings, Some(IndexPath::default().row(0)), window, cx));
        let extended_default = target
            .dialect
            .as_ref()
            .is_none_or(|d| d.features().supports_extended_insert);
        let _subs = vec![
            cx.observe(&path_input, |_, _, cx| cx.notify()),
            cx.subscribe(
                &Sessions::global(cx),
                |this, _, event: &SessionsEvent, cx| this.on_session_event(event, cx),
            ),
        ];

        Self {
            target,
            mode,
            path_input,
            encoding_select,
            include_drop: true,
            disable_fk: true,
            extended_insert: extended_default,
            wrap_tx: true,
            phase: DumpPhase::Idle,
            logs: Vec::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            task: None,
            _subs,
        }
    }

    fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            DumpPhase::Connecting | DumpPhase::Running { .. }
        )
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
            let msg = t!("transfer.dump_sql.session_closed").to_string();
            self.push_log(msg.clone());
            self.phase = DumpPhase::Failed(msg);
            cx.notify();
        }
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = PathBuf::from(self.path_input.read(cx).value().to_string());
        let dir = current
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(default_output_dir);
        let suggested = current
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| self.target.default_filename());
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        let input = self.path_input.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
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
        TextEncoding::EXPORT_CHOICES
            .get(idx)
            .copied()
            .unwrap_or(TextEncoding::Utf8)
    }

    fn request_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() || !self.target.can_run() {
            return;
        }
        let path_text = self.path_input.read(cx).value().trim().to_string();
        if path_text.is_empty() {
            return;
        }
        let path = PathBuf::from(&path_text);
        if path.exists() {
            self.phase = DumpPhase::ConfirmOverwrite(path);
            cx.notify();
            return;
        }
        self.start_dump(path, window, cx);
    }

    fn start_dump(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialect) = self.target.dialect.clone() else {
            return;
        };
        let mut config = DumpSqlConfig::new(self.target.scope(), path.clone(), self.mode);
        config.tables = self.target.tables.clone();
        config.encoding = self.selected_encoding(cx);
        config.include_drop = self.include_drop;
        config.disable_fk_checks = self.disable_fk;
        config.extended_insert =
            self.extended_insert && dialect.features().supports_extended_insert;
        config.wrap_table_tx = self.wrap_tx;
        config.server_version = self.target.server_version.clone();

        self.logs.clear();
        self.phase = DumpPhase::Connecting;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_slot = Arc::new(Mutex::new(None));

        let db_opt = (!self.target.database.is_empty()).then_some(self.target.database.as_str());
        let Some(connect_handle) = Sessions::global(cx)
            .read(cx)
            .new_session(&self.target.connection, db_opt)
        else {
            self.phase = DumpPhase::Failed(t!("transfer.dump_sql.no_connection").to_string());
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
                        this.push_log(msg.clone());
                        this.phase = DumpPhase::Failed(msg);
                        this.task = None;
                        cx.notify();
                    });
                    return;
                }
                Err(join_err) => {
                    let msg = join_err.to_string();
                    let _ = this.update(cx, |this, cx| {
                        this.push_log(msg.clone());
                        this.phase = DumpPhase::Failed(msg);
                        this.task = None;
                        cx.notify();
                    });
                    return;
                }
            };

            if cancel.load(Ordering::Acquire) {
                let _ = session_box.close().await;
                let _ = this.update(cx, |this, cx| {
                    this.phase = DumpPhase::Cancelled;
                    this.task = None;
                    cx.notify();
                });
                return;
            }

            let shared: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(session_box)));
            let session_for_dump = shared.clone();
            let _ = this.update(cx, |this, cx| {
                this.phase = DumpPhase::Running {
                    done: 0,
                    total: 0,
                    rows: 0,
                    current: String::new(),
                };
                cx.notify();
            });

            let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<DumpSqlEvent>();
            let run_handle = naviduck_db::runtime::spawn(dump_sql_file(
                session_for_dump,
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
                Err(err) => DumpSqlReport {
                    fatal_error: Some(err.to_string()),
                    ..Default::default()
                },
            };

            naviduck_db::runtime::spawn(async move {
                if let Some(raw) = shared.lock().await.take() {
                    let _ = raw.close().await;
                }
            });

            let _ = this.update(cx, |this, cx| {
                this.task = None;
                this.phase = if report.cancelled {
                    DumpPhase::Cancelled
                } else if let Some(ref reason) = report.fatal_error {
                    DumpPhase::Failed(reason.clone())
                } else {
                    DumpPhase::Finished { path, report }
                };
                cx.notify();
            });
        });
        self.task = Some(task);
        cx.notify();
    }

    fn apply_event(&mut self, ev: DumpSqlEvent) {
        match ev {
            DumpSqlEvent::Progress {
                objects_done,
                objects_total,
                rows_written,
                current_object,
                ..
            } => {
                if matches!(
                    self.phase,
                    DumpPhase::Running { .. } | DumpPhase::Connecting
                ) {
                    self.phase = DumpPhase::Running {
                        done: objects_done,
                        total: objects_total,
                        rows: rows_written,
                        current: current_object,
                    };
                }
            }
            DumpSqlEvent::LogLine(line) => self.push_log(line),
            DumpSqlEvent::SkippedObject { .. } => {}
        }
    }

    fn push_log(&mut self, line: String) {
        const MAX_LOG_LINES: usize = 500;
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.remove(0);
        }
        self.logs.push(line.into());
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

    fn status_text(&self) -> String {
        match &self.phase {
            DumpPhase::Idle | DumpPhase::ConfirmOverwrite(_) => {
                t!("transfer.dump_sql.status.idle").to_string()
            }
            DumpPhase::Connecting => t!("transfer.dump_sql.status.connecting").to_string(),
            DumpPhase::Running {
                done,
                total,
                rows,
                current,
            } => t!(
                "transfer.dump_sql.status.running",
                object = current,
                done = done,
                total = total,
                rows = rows
            )
            .to_string(),
            DumpPhase::Finished { report, .. } if report.skipped.is_empty() => t!(
                "transfer.dump_sql.status.finished_ok",
                objects = report.objects_dumped,
                tables = report.tables_dumped,
                rows = report.rows_written,
                bytes = report.bytes_written
            )
            .to_string(),
            DumpPhase::Finished { report, .. } => t!(
                "transfer.dump_sql.status.finished_skipped",
                skipped = report.skipped.len(),
                objects = report.objects_dumped,
                rows = report.rows_written
            )
            .to_string(),
            DumpPhase::Cancelled => t!("transfer.dump_sql.status.cancelled").to_string(),
            DumpPhase::Failed(reason) => {
                t!("transfer.dump_sql.status.failed", reason = reason).to_string()
            }
        }
    }

    fn progress_bar(&self) -> impl IntoElement {
        match &self.phase {
            DumpPhase::Connecting => Progress::new("dump-sql-progress").w_full().loading(true),
            DumpPhase::Running { done, total, .. } if *total == 0 => {
                Progress::new("dump-sql-progress").w_full().loading(true)
            }
            DumpPhase::Running { done, total, .. } => {
                let pct = ((*done as f64 / *total as f64) * 100.0).clamp(0.0, 100.0) as f32;
                Progress::new("dump-sql-progress").w_full().value(pct)
            }
            DumpPhase::Finished { .. } => Progress::new("dump-sql-progress").w_full().value(100.0),
            _ => Progress::new("dump-sql-progress").w_full().value(0.0),
        }
    }
}

fn default_output_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| {
            let desktop = h.join("Desktop");
            if desktop.is_dir() { desktop } else { h }
        })
        .unwrap_or_else(std::env::temp_dir)
}

impl Render for DumpSqlDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let has_path = !self.path_input.read(cx).value().trim().is_empty();
        let can_start = !busy && self.target.can_run() && has_path;
        let supports_extended = self
            .target
            .dialect
            .as_ref()
            .is_some_and(|d| d.features().supports_extended_insert);

        let conn_label = if self.target.connection_name.is_empty() {
            "-".to_string()
        } else {
            self.target.connection_name.clone()
        };
        let db_label = if self.target.database.is_empty() {
            "-".to_string()
        } else {
            self.target.database.clone()
        };
        let schema_label = self.target.schema.clone().unwrap_or_default();
        let scope_label = if self.target.tables.is_empty() {
            t!("transfer.dump_sql.scope_all").to_string()
        } else {
            t!(
                "transfer.dump_sql.scope_tables",
                count = self.target.tables.len(),
                names = self.target.tables.join(", ")
            )
            .to_string()
        };

        let notice = if !self.target.open {
            Some(t!("transfer.dump_sql.no_connection").to_string())
        } else if self.target.dialect.is_none() {
            Some(t!("transfer.dump_sql.unsupported_non_sql").to_string())
        } else {
            None
        };

        let done_path = match &self.phase {
            DumpPhase::Finished { path, .. } => Some(path.clone()),
            _ => None,
        };
        let overwrite_path = match &self.phase {
            DumpPhase::ConfirmOverwrite(path) => Some(path.clone()),
            _ => None,
        };
        let status = self.status_text();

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
                    t!("transfer.dump_sql.connection").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(truncated("dump-sql-conn", conn_label).text_color(p.label)),
                        )
                        .child(form_note(
                            format!("{}: {db_label}", t!("transfer.dump_sql.database")),
                            cx,
                        ))
                        .when(!schema_label.is_empty(), |row| {
                            row.child(form_note(
                                format!("{}: {schema_label}", t!("transfer.dump_sql.schema")),
                                cx,
                            ))
                        }),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.dump_sql.scope").to_string(),
                    div().w_full().min_w_0().child(
                        truncated("dump-sql-scope", scope_label).text_color(p.label_secondary),
                    ),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.dump_sql.mode").to_string(),
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("dump-mode-all")
                                .small()
                                .when(self.mode == DumpMode::StructureAndData, |b| b.primary())
                                .label(t!("transfer.dump_sql.mode_structure_data").to_string())
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mode = DumpMode::StructureAndData;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("dump-mode-struct")
                                .small()
                                .when(self.mode == DumpMode::StructureOnly, |b| b.primary())
                                .label(t!("transfer.dump_sql.mode_structure_only").to_string())
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mode = DumpMode::StructureOnly;
                                    cx.notify();
                                })),
                        ),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.dump_sql.file").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.path_input).small().disabled(busy)),
                        )
                        .child(
                            Button::new("dump-sql-browse")
                                .small()
                                .label(t!("transfer.dump_sql.choose_file").to_string())
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse(window, cx);
                                })),
                        ),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.dump_sql.encoding").to_string(),
                    div()
                        .w(tokens::form::POPUP_WIDTH_MEDIUM.rems())
                        .child(Select::new(&self.encoding_select).small().disabled(busy)),
                )
                .hug_label(),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_4()
                    .child(
                        Checkbox::new("dump-include-drop")
                            .label(t!("transfer.dump_sql.include_drop").to_string())
                            .checked(self.include_drop)
                            .disabled(busy)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.include_drop = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("dump-disable-fk")
                            .label(t!("transfer.dump_sql.disable_fk").to_string())
                            .checked(self.disable_fk)
                            .disabled(busy)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.disable_fk = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("dump-extended-insert")
                            .label(t!("transfer.dump_sql.extended_insert").to_string())
                            .checked(self.extended_insert && supports_extended)
                            .disabled(
                                busy || !supports_extended || self.mode == DumpMode::StructureOnly,
                            )
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.extended_insert = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("dump-wrap-tx")
                            .label(t!("transfer.dump_sql.wrap_tx").to_string())
                            .checked(self.wrap_tx)
                            .disabled(busy || self.mode == DumpMode::StructureOnly)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.wrap_tx = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(overwrite_path, |el, existing| {
                let display = existing.to_string_lossy().into_owned();
                let target_confirm = existing.clone();
                el.child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.icon_orange)
                        .child(div().text_color(p.icon_orange).child(
                            t!("transfer.dump_sql.overwrite_body", path = display).to_string(),
                        ))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("dump-overwrite-cancel")
                                        .small()
                                        .label(t!("transfer.dump_sql.cancel_btn").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.phase = DumpPhase::Idle;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("dump-overwrite-confirm")
                                        .small()
                                        .danger()
                                        .label(
                                            t!("transfer.dump_sql.overwrite_confirm").to_string(),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_dump(target_confirm.clone(), window, cx);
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
                    .child(truncated("dump-sql-status", status).text_color(p.label_secondary)),
            )
            .when_some(done_path, |el, finished_path| {
                let for_editor = finished_path.clone();
                let for_external = finished_path.clone();
                let for_finder = finished_path;
                el.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.success)
                        .child(
                            Button::new("dump-open-editor")
                                .small()
                                .primary()
                                .label(t!("transfer.dump_sql.open_in_editor").to_string())
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    window.dispatch_action(
                                        Box::new(OpenExternalQueryPath {
                                            path: for_editor.clone(),
                                        }),
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            Button::new("dump-open-external")
                                .small()
                                .label(t!("transfer.dump_sql.open_external").to_string())
                                .on_click(move |_, window, cx| {
                                    match naviduck_app_state::settings::open_in_external_editor(
                                        &for_external,
                                        cx,
                                    ) {
                                        Ok(
                                            naviduck_app_state::settings::ExternalLaunch::LaunchedCustom,
                                        ) => {}
                                        Ok(
                                            naviduck_app_state::settings::ExternalLaunch::UseSystemDefault,
                                        ) => cx.open_with_system(&for_external),
                                        Err(err) => window.push_notification(err, cx),
                                    }
                                }),
                        )
                        .child(
                            Button::new("dump-reveal-finder")
                                .small()
                                .label(t!("transfer.dump_sql.reveal_file").to_string())
                                .on_click(move |_, _, cx| {
                                    cx.reveal_path(&for_finder);
                                }),
                        ),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(heading(t!("transfer.dump_sql.log").to_string()))
                    .child(
                        div()
                            .id("dump-sql-log-box")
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
                                    .child(t!("transfer.dump_sql.log_empty").to_string())
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_1()
                                    .children(self.logs.iter().enumerate().map(|(i, line)| {
                                        div().w_full().min_w_0().child(
                                            truncated(("dump-sql-log-line", i), line.clone())
                                                .text_color(p.label),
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
                        Button::new("dump-sql-close")
                            .label(t!("transfer.dump_sql.close").to_string())
                            .disabled(busy)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .when(busy, |row| {
                        row.child(
                            Button::new("dump-sql-stop")
                                .danger()
                                .label(t!("transfer.dump_sql.stop").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_cancel();
                                    cx.notify();
                                })),
                        )
                    })
                    .when(!busy, |row| {
                        row.child(
                            Button::new("dump-sql-start")
                                .primary()
                                .label(t!("transfer.dump_sql.start").to_string())
                                .disabled(!can_start)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.request_start(window, cx);
                                })),
                        )
                    }),
            )
    }
}
