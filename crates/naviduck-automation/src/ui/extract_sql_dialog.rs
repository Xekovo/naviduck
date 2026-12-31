//! Offline Extract SQL independent window (`F-QRY-017`, `560 × 440`, `90-backup-automation.md` §3.5).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, PathPromptOptions,
    Render, SharedString, Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::{OpenExternalQueryPath, OpenExtractSqlDialog};
use naviduck_app_state::settings::{ExternalLaunch, open_in_external_editor};
use naviduck_automation_core::AutomationError;
use naviduck_automation_core::extract_sql::{
    ExtractSqlConfig, ExtractSqlEvent, ExtractSqlReport, extract_sql_file,
};
use naviduck_automation_core::ndbak::NdbakArchiveReader;
use naviduck_model::backups::{self, NdbakHeader};
use naviduck_transfer_core::encoding::TextEncoding;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::automation_error_message;
use crate::ui::object_checklist::{ChecklistItem, ObjectChecklist};
use crate::ui::window_chrome::{
    AutomationWindowKind, AutomationWindowRegistry, automation_window_options, open_unlock_dialog,
    prompt_busy_close, render_window_titlebar, resolve_relational_scope,
};

#[derive(Clone, Debug)]
enum ExtractPhase {
    Idle,
    Running {
        done: usize,
        total: usize,
        current: String,
    },
    Finished {
        path: PathBuf,
        report: ExtractSqlReport,
    },
    Cancelled,
    Failed(String),
}

pub fn open_extract_sql_dialog(action: OpenExtractSqlDialog, cx: &mut App) {
    if AutomationWindowRegistry::is_opening(AutomationWindowKind::ExtractSql, cx) {
        return;
    }
    AutomationWindowRegistry::begin_opening(AutomationWindowKind::ExtractSql, cx);

    let scope = resolve_relational_scope(action.scope.clone(), cx);
    let initial_path = action.path.clone().or_else(|| {
        let s = scope.as_ref()?;
        let name = action.name.as_deref()?;
        Some(backups::path(s, name))
    });

    let options = automation_window_options(
        tokens::automation::EXTRACT_WIDTH,
        tokens::automation::EXTRACT_HEIGHT,
        tokens::automation::EXTRACT_MIN_WIDTH,
        tokens::automation::EXTRACT_MIN_HEIGHT,
        cx,
    );
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| ExtractSqlWindow::new(initial_path, window, cx));
        let watch = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            if !watch.read(cx).is_busy() {
                return true;
            }
            let view_for_close = watch.clone();
            prompt_busy_close(window, cx, move |window, cx| {
                view_for_close.update(cx, |this, cx| this.stop_extract(cx));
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
            AutomationWindowRegistry::end_opening(AutomationWindowKind::ExtractSql, cx);
            if let Ok((handle, _)) = res {
                AutomationWindowRegistry::register_window(
                    AutomationWindowKind::ExtractSql,
                    handle,
                    cx,
                );
            }
        });
    })
    .detach();
}

pub(crate) struct ExtractSqlWindow {
    archive_input: Entity<InputState>,
    output_input: Entity<InputState>,
    encoding_select: Entity<SelectState<Vec<SharedString>>>,
    checklist: Entity<ObjectChecklist>,
    archive_path: Option<PathBuf>,
    header: Option<NdbakHeader>,
    password: Option<String>,
    unlocked: bool,
    load_error: Option<String>,
    phase: ExtractPhase,
    cancel_flag: Arc<AtomicBool>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl ExtractSqlWindow {
    fn new(initial_path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let archive_str = initial_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let output_str = initial_path
            .as_ref()
            .map(|p| p.with_extension("sql").to_string_lossy().into_owned())
            .unwrap_or_default();

        let archive_input = cx.new(|cx| InputState::new(window, cx).default_value(archive_str));
        let output_input = cx.new(|cx| InputState::new(window, cx).default_value(output_str));
        let encodings: Vec<SharedString> = TextEncoding::EXPORT_CHOICES
            .iter()
            .map(|e| SharedString::from(e.label()))
            .collect();
        let encoding_select =
            cx.new(|cx| SelectState::new(encodings, Some(IndexPath::default().row(0)), window, cx));
        let checklist = cx.new(|cx| ObjectChecklist::new("extract-obj-list", window, cx));

        let handle = window.window_handle();
        let subs = vec![
            cx.observe(&checklist, |_, _, cx| cx.notify()),
            cx.observe(&output_input, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &archive_input,
                window,
                |this, inp, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::Change) {
                        let p = PathBuf::from(inp.read(cx).value().trim());
                        if p.is_file() {
                            this.load_archive(p, None, window, cx);
                        }
                    }
                },
            ),
            cx.on_release(move |_, cx| {
                AutomationWindowRegistry::unregister_window(handle, cx);
            }),
        ];

        let mut this = Self {
            archive_input,
            output_input,
            encoding_select,
            checklist,
            archive_path: initial_path.clone(),
            header: None,
            password: None,
            unlocked: false,
            load_error: None,
            phase: ExtractPhase::Idle,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            task: None,
            _subs: subs,
        };
        if let Some(p) = initial_path {
            this.load_archive(p, None, window, cx);
        }
        this
    }

    fn is_busy(&self) -> bool {
        matches!(self.phase, ExtractPhase::Running { .. })
    }

    fn can_run(&self, cx: &App) -> bool {
        self.archive_path.is_some()
            && self.unlocked
            && !self.output_input.read(cx).value().trim().is_empty()
            && self.checklist.read(cx).selected_count() > 0
    }

    fn selected_encoding(&self, cx: &App) -> TextEncoding {
        let idx = self
            .encoding_select
            .read(cx)
            .selected_index(cx)
            .map(|p| p.row)
            .unwrap_or(0);
        TextEncoding::EXPORT_CHOICES
            .get(idx)
            .copied()
            .unwrap_or(TextEncoding::Utf8)
    }

    fn load_archive(
        &mut self,
        path: PathBuf,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.archive_path = Some(path.clone());
        self.password = password.clone();
        self.load_error = None;
        self.unlocked = false;

        if self.output_input.read(cx).value().trim().is_empty() {
            let suggested = path.with_extension("sql").to_string_lossy().into_owned();
            self.output_input
                .update(cx, |s, cx| s.set_value(suggested, window, cx));
        }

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
                    Err(err) => self.load_error = Some(automation_error_message(&err)),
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
        let input = self.archive_input.clone();
        let output_input = self.output_input.clone();
        let weak = cx.entity().downgrade();
        let handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(picked) = paths.into_iter().next() else {
                return;
            };
            let _ = handle.update(cx, |_, window, cx| {
                input.update(cx, |s, cx| {
                    s.set_value(picked.to_string_lossy().into_owned(), window, cx);
                });
                let sql_default = picked.with_extension("sql").to_string_lossy().into_owned();
                output_input.update(cx, |s, cx| {
                    s.set_value(sql_default, window, cx);
                });
                let needs_pw = weak
                    .update(cx, |this, cx| {
                        this.load_archive(picked.clone(), None, window, cx);
                        this.header
                            .as_ref()
                            .is_some_and(|h| h.encrypted.is_encrypted())
                            && !this.unlocked
                    })
                    .unwrap_or(false);
                if needs_pw {
                    let wk = weak.clone();
                    open_unlock_dialog(window, cx, move |pw, window, cx| {
                        let _ = wk.update(cx, |this, cx| {
                            if let Some(p) = this.archive_path.clone() {
                                this.load_archive(p, Some(pw), window, cx);
                            }
                        });
                    });
                }
            });
        })
        .detach();
    }

    fn browse_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur = PathBuf::from(self.output_input.read(cx).value().trim());
        let dir = cur
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let name = cur
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| "extracted.sql".into());
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let out_input = self.output_input.clone();
        let handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(picked))) = rx.await else {
                return;
            };
            let _ = handle.update(cx, |_, window, cx| {
                out_input.update(cx, |s, cx| {
                    s.set_value(picked.to_string_lossy().into_owned(), window, cx);
                });
            });
        })
        .detach();
    }

    fn request_extract(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() || !self.can_run(cx) {
            return;
        }
        let dest = PathBuf::from(self.output_input.read(cx).value().trim());
        if dest.exists() {
            let dest_display = dest.to_string_lossy().into_owned();
            let weak = cx.entity().downgrade();
            window.open_dialog(cx, move |dialog, _, cx| {
                let wk = weak.clone();
                dialog
                    .title(t!("automation.extract.confirm_overwrite_title").to_string())
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .text_color(palette(cx).label)
                            .child(
                                t!(
                                    "automation.extract.confirm_overwrite_desc",
                                    path = dest_display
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
                                Button::new("extract-overwrite-cancel")
                                    .ghost()
                                    .label(t!("automation.common.cancel").to_string())
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("extract-overwrite-ok")
                                    .primary()
                                    .label(t!("automation.extract.overwrite").to_string())
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let _ = wk.update(cx, |this, cx| this.start_extract(cx));
                                    }),
                            ),
                    )
            });
            return;
        }
        self.start_extract(cx);
    }

    fn start_extract(&mut self, cx: &mut Context<Self>) {
        let Some(archive_path) = self.archive_path.clone() else {
            return;
        };
        let output_path = PathBuf::from(self.output_input.read(cx).value().trim());
        let checklist = self.checklist.read(cx);
        let selected_count = checklist.selected_count();
        let selected_objects = (!checklist.is_all_selected()).then(|| checklist.selected_set());
        let dialect = self.header.as_ref().and_then(|h| {
            naviduck_drivers::builtin_driver(&h.driver).and_then(|d| d.info().dialect.clone())
        });
        let cfg = ExtractSqlConfig {
            archive_path,
            output_path: output_path.clone(),
            password: self.password.clone(),
            encoding: self.selected_encoding(cx),
            selected_objects,
            dialect,
        };

        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel_flag.clone();
        self.phase = ExtractPhase::Running {
            done: 0,
            total: selected_count,
            current: String::new(),
        };
        self.checklist.update(cx, |c, cx| c.set_disabled(true, cx));
        cx.notify();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ExtractSqlEvent>();
        let bg = cx.background_spawn(async move {
            extract_sql_file(&cfg, &cancel, move |ev| {
                let _ = tx.send(ev);
            })
        });

        let weak = cx.entity().downgrade();
        self.task = Some(cx.spawn(async move |_, cx| {
            let mut bg_fut = Box::pin(bg);
            loop {
                tokio::select! {
                    maybe_ev = rx.recv() => {
                        match maybe_ev {
                            Some(ExtractSqlEvent::Progress { sections_done, objects_total, current_object }) => {
                                let _ = weak.update(cx, |this, cx| {
                                    this.phase = ExtractPhase::Running {
                                        done: sections_done,
                                        total: objects_total,
                                        current: current_object,
                                    };
                                    cx.notify();
                                });
                            }
                            Some(ExtractSqlEvent::LogLine(_)) => {}
                            None => {
                                let res = bg_fut.await;
                                let _ = weak.update(cx, |this, cx| {
                                    this.finish_extract(output_path.clone(), res, cx);
                                });
                                break;
                            }
                        }
                    }
                    res = &mut bg_fut => {
                        let _ = weak.update(cx, |this, cx| {
                            this.finish_extract(output_path.clone(), res, cx);
                        });
                        break;
                    }
                }
            }
        }));
    }

    fn finish_extract(
        &mut self,
        path: PathBuf,
        res: Result<ExtractSqlReport, AutomationError>,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        self.checklist.update(cx, |c, cx| c.set_disabled(false, cx));
        match res {
            Ok(report) => {
                self.phase = ExtractPhase::Finished { path, report };
            }
            Err(AutomationError::Cancelled) => {
                self.phase = ExtractPhase::Cancelled;
            }
            Err(err) => {
                self.phase = ExtractPhase::Failed(automation_error_message(&err));
            }
        }
        cx.notify();
    }

    fn stop_extract(&mut self, cx: &mut Context<Self>) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        cx.notify();
    }

    fn status_line(&self) -> String {
        match &self.phase {
            ExtractPhase::Idle => t!("automation.extract.status_idle").to_string(),
            ExtractPhase::Running {
                done,
                total,
                current,
            } => t!(
                "automation.extract.status_running",
                object = current,
                done = done,
                total = total
            )
            .to_string(),
            ExtractPhase::Finished { report, .. } => t!(
                "automation.extract.status_finished",
                objects = report.objects_extracted,
                stmts = report.statements_written,
                bytes = report.bytes_written
            )
            .to_string(),
            ExtractPhase::Cancelled => t!("automation.extract.status_cancelled").to_string(),
            ExtractPhase::Failed(reason) => {
                t!("automation.extract.status_failed", reason = reason).to_string()
            }
        }
    }
}

impl Render for ExtractSqlWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let needs_unlock = self
            .header
            .as_ref()
            .is_some_and(|h| h.encrypted.is_encrypted())
            && !self.unlocked;
        let finished_path = match &self.phase {
            ExtractPhase::Finished { path, .. } => Some(path.clone()),
            _ => None,
        };
        let pct = match &self.phase {
            ExtractPhase::Running { done, total, .. } if *total > 0 => {
                ((*done as f32 / *total as f32) * 100.0).clamp(0.0, 100.0)
            }
            ExtractPhase::Finished { .. } => 100.0,
            _ => 0.0,
        };

        v_flex()
            .size_full()
            .bg(p.window_bg)
            .child(render_window_titlebar(
                t!("automation.extract.title").to_string(),
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(tokens::form::MARGIN.rems())
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(FormRow::new(
                        t!("automation.extract.archive_file").to_string(),
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(Input::new(&self.archive_input).small().flex_1().disabled(busy))
                            .child(
                                Button::new("extract-browse-archive")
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
                                    Button::new("extract-unlock-btn")
                                        .primary()
                                        .small()
                                        .icon(lucide("lock"))
                                        .label(t!("automation.common.unlock").to_string())
                                        .on_click(cx.listener(|_, _, window, cx| {
                                            let weak = cx.entity().downgrade();
                                            open_unlock_dialog(window, cx, move |pw, window, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    if let Some(p) = this.archive_path.clone() {
                                                        this.load_archive(p, Some(pw), window, cx);
                                                    }
                                                });
                                            });
                                        })),
                                )
                            }),
                    ))
                    .child(FormRow::new(
                        t!("automation.extract.output_file").to_string(),
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(Input::new(&self.output_input).small().flex_1().disabled(busy))
                            .child(
                                Button::new("extract-browse-output")
                                    .ghost()
                                    .small()
                                    .disabled(busy)
                                    .label(t!("automation.common.browse").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.browse_output(window, cx);
                                    })),
                            ),
                    ))
                    .child(FormRow::new(
                        t!("automation.extract.encoding").to_string(),
                        Select::new(&self.encoding_select).small().w_full(),
                    ))
                    .when_some(self.load_error.as_ref(), |el, err| {
                        el.child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.danger)
                                .child(err.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(self.checklist.update(cx, |c, cx| c.render_panel(cx))),
                    )
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(truncated("extract-status-line", self.status_line())),
                    )
                    .child(if busy {
                        Progress::new("extract-progress").w_full().loading(true)
                    } else {
                        Progress::new("extract-progress").w_full().value(pct)
                    }),
            )
            .child(
                h_flex()
                    .h(tokens::automation::BACKUP_FOOTER_HEIGHT.rems())
                    .w_full()
                    .px(tokens::form::MARGIN.rems())
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_t_1()
                    .border_color(p.separator)
                    .bg(p.window_bg)
                    .child(
                        h_flex()
                            .gap_1()
                            .when_some(finished_path, |row, path| {
                                let p_query = path.clone();
                                let p_ext = path.clone();
                                let p_reveal = path;
                                row.child(
                                    Button::new("extract-open-query")
                                        .ghost()
                                        .small()
                                        .icon(lucide("file-code"))
                                        .label(t!("automation.extract.open_query_editor").to_string())
                                        .on_click(move |_, _, cx| {
                                            crate::dispatch_in_main_window(
                                                Box::new(OpenExternalQueryPath {
                                                    path: p_query.clone(),
                                                }),
                                                cx,
                                            );
                                        }),
                                )
                                .child(
                                    Button::new("extract-open-external")
                                        .ghost()
                                        .small()
                                        .icon(lucide("external-link"))
                                        .label(
                                            t!("automation.extract.open_external_editor")
                                                .to_string(),
                                        )
                                        .on_click(move |_, window, cx| {
                                            match open_in_external_editor(&p_ext, cx) {
                                                Ok(ExternalLaunch::LaunchedCustom) => {}
                                                Ok(ExternalLaunch::UseSystemDefault) => {
                                                    cx.open_with_system(&p_ext);
                                                }
                                                Err(err) => {
                                                    window.open_alert_dialog(
                                                        cx,
                                                        move |alert, _, _| {
                                                            alert
                                                                .title(
                                                                    t!("automation.extract.external_error_title")
                                                                        .to_string(),
                                                                )
                                                                .description(err.clone())
                                                                .ok_text(
                                                                    t!("automation.common.ok")
                                                                        .to_string(),
                                                                )
                                                        },
                                                    );
                                                }
                                            }
                                        }),
                                )
                                .child(
                                    Button::new("extract-reveal-finder")
                                        .ghost()
                                        .small()
                                        .icon(lucide("folder-open"))
                                        .label(t!("automation.extract.reveal_finder").to_string())
                                        .on_click(move |_, _, cx| {
                                            cx.reveal_path(&p_reveal);
                                        }),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("extract-close")
                                    .ghost()
                                    .small()
                                    .label(t!("automation.common.close").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.is_busy() {
                                            let weak = cx.entity().downgrade();
                                            prompt_busy_close(window, cx, move |window, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    this.stop_extract(cx)
                                                });
                                                window.remove_window();
                                            });
                                        } else {
                                            window.remove_window();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("extract-start")
                                    .primary()
                                    .small()
                                    .disabled(busy || !self.can_run(cx))
                                    .icon(lucide("file-output"))
                                    .label(t!("automation.extract.start").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.request_extract(window, cx);
                                    })),
                            ),
                    ),
            )
    }
}
