//! Saved Batch Jobs management panel (`BatchJobListPanel`, `F-AUTO-004`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    BasePanel, Panel, PanelEvent, PanelId, PanelInfo, PanelState, TabGroup,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    WeakEntity, Window, div,
};
use naviduck_app_state::actions::{NewBatchJob, OpenBatchJob};
use naviduck_app_state::store::ConnectionStore;
use naviduck_automation_core::batch::{BatchRunOptions, BatchRunTrigger, run_batch_job};
use naviduck_automation_core::schedule::format_cron_summary;
use naviduck_model::automation::{
    AutomationJobEntry, JobRunRecord, JobRunStatus, delete_job, format_timestamp_ms, list_jobs,
    load_job, load_latest_run_record_in, save_job,
};
use naviduck_model::paths::config_dir;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{
    FormRow, confirm_with, dialog_footer, heading, truncated, two_choice_footer,
};
use naviduck_ui::{palette, tabs, tokens};
use rust_i18n::t;

use crate::ui::automation::{
    BatchJobListRevision, current_launchd_controller, current_smtp_sender,
    notify_batch_job_list_changed, open_schedule_setup_dialog,
};
use crate::ui::window_chrome::{clamped_body_height, clamped_width};

pub const BATCH_JOB_LIST_PANEL: &str = "automation.batch_job_list";

#[derive(Default)]
struct SharedBatchJobList(Option<WeakEntity<BatchJobListPanel>>);
impl Global for SharedBatchJobList {}

/// Lists all saved batch jobs (`<config_dir>/automation/*.json`) with New, Edit, Start,
/// Schedule Setup, Last Run Log, Rename, and Delete actions.
pub struct BatchJobListPanel {
    focus_handle: FocusHandle,
    jobs: Vec<AutomationJobEntry>,
    selected_id: Option<String>,
    last_runs: HashMap<String, JobRunRecord>,
    filter_input: Entity<InputState>,
    filter_text: String,
    running_job_id: Option<String>,
    cancel_flag: Option<Arc<AtomicBool>>,
    status_banner: Option<(bool, String)>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for BatchJobListPanel {}

impl Focusable for BatchJobListPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BatchJobListPanel {
    /// Returns the shared Automation list panel if still open, or creates a new one.
    pub fn shared(window: &mut Window, cx: &mut App) -> Entity<Self> {
        if let Some(existing) = cx
            .try_global::<SharedBatchJobList>()
            .and_then(|g| g.0.as_ref())
            .and_then(WeakEntity::upgrade)
        {
            return existing;
        }
        let panel = cx.new(|cx| Self::new(window, cx));
        cx.set_global(SharedBatchJobList(Some(panel.downgrade())));
        panel
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("automation.jobs.filter_available").to_string())
        });
        cx.default_global::<BatchJobListRevision>();
        let mut subs = Vec::new();
        subs.push(
            cx.subscribe(&filter_input, |this, inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.filter_text = inp.read(cx).value().to_string();
                    cx.notify();
                }
            }),
        );
        subs.push(cx.observe_global::<BatchJobListRevision>(|this, cx| {
            this.reload(cx);
        }));

        let mut panel = Self {
            focus_handle: cx.focus_handle(),
            jobs: Vec::new(),
            selected_id: None,
            last_runs: HashMap::new(),
            filter_input,
            filter_text: String::new(),
            running_job_id: None,
            cancel_flag: None,
            status_banner: None,
            _subs: subs,
        };
        panel.reload(cx);
        panel
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.jobs = list_jobs();
        let root = config_dir();
        self.last_runs.clear();
        for entry in &self.jobs {
            if let Some(rec) = load_latest_run_record_in(&root, &entry.job.id) {
                self.last_runs.insert(entry.job.id.clone(), rec);
            }
        }
        let still_valid = self
            .selected_id
            .as_ref()
            .is_some_and(|id| self.jobs.iter().any(|e| &e.job.id == id));
        if !still_valid {
            self.selected_id = self.jobs.first().map(|e| e.job.id.clone());
        }
        cx.notify();
    }

    fn selected_entry(&self) -> Option<&AutomationJobEntry> {
        let id = self.selected_id.as_deref()?;
        self.jobs.iter().find(|e| e.job.id == id)
    }

    fn filtered_jobs(&self) -> Vec<&AutomationJobEntry> {
        let q = self.filter_text.trim().to_lowercase();
        if q.is_empty() {
            self.jobs.iter().collect()
        } else {
            self.jobs
                .iter()
                .filter(|e| e.job.name.to_lowercase().contains(&q))
                .collect()
        }
    }

    fn open_selected(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        window.dispatch_action(
            Box::new(OpenBatchJob {
                id: entry.job.id.clone(),
            }),
            cx,
        );
    }

    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running_job_id.is_some() {
            return;
        }
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let job_id = entry.job.id.clone();
        let Ok(job) = load_job(&job_id) else {
            return;
        };
        let key_override = ConnectionStore::global(cx).update(cx, |store, _| {
            if store.is_master() {
                store.key().ok()
            } else {
                None
            }
        });
        let mut opts = BatchRunOptions::new(config_dir());
        opts.trigger = BatchRunTrigger::Manual;
        opts.non_interactive = false;
        opts.key_override = key_override;
        opts.smtp_sender = current_smtp_sender(cx);

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let cancel_slot = Arc::new(Mutex::new(None));
        self.running_job_id = Some(job_id);
        self.cancel_flag = Some(cancel);
        self.status_banner = Some((true, t!("automation.jobs.status_running").to_string()));
        cx.notify();

        let handle = naviduck_db::runtime::runtime()
            .spawn(async move { run_batch_job(job, opts, cancel_bg, cancel_slot, |_| {}).await });

        cx.spawn_in(window, async move |this, cx| {
            let result = handle.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.running_job_id = None;
                this.cancel_flag = None;
                match result {
                    Ok(rec) => {
                        this.status_banner = Some((
                            rec.summary.status == JobRunStatus::Success,
                            t!(
                                "automation.jobs.run_finished_toast",
                                succeeded = rec.summary.tasks_succeeded,
                                total = rec.summary.tasks_total
                            )
                            .to_string(),
                        ));
                    }
                    Err(err) => {
                        this.status_banner = Some((false, err.to_string()));
                    }
                }
                this.reload(cx);
                notify_batch_job_list_changed(cx);
            });
        })
        .detach();
    }

    fn stop_running(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, Ordering::SeqCst);
        }
        cx.notify();
    }

    fn open_schedule_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let Ok(job) = load_job(&entry.job.id) else {
            return;
        };
        let view = cx.entity().clone();
        open_schedule_setup_dialog(job.clone(), window, cx, move |schedule, _, cx| {
            let mut updated = job.clone();
            updated.schedule = schedule;
            if save_job(&updated).is_ok() {
                notify_batch_job_list_changed(cx);
                view.update(cx, |v, cx| v.reload(cx));
            }
        });
    }

    fn open_last_run_log(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected_id.as_deref() else {
            return;
        };
        let Some(record) = self.last_runs.get(id).cloned() else {
            return;
        };
        window.open_dialog(cx, move |dialog, window, cx| {
            let p = palette(cx);
            let lines_text = if record.log_lines.is_empty() {
                "-".to_string()
            } else {
                record.log_lines.join("\n")
            };
            dialog
                .w(clamped_width(tokens::automation::PARAM_WIDTH, window))
                .title(format!(
                    "{} — {}",
                    t!("automation.jobs.last_run_log"),
                    record.job_name
                ))
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_3()
                                .text_xs()
                                .text_color(p.label_secondary)
                                .child(format!(
                                    "{}: {}",
                                    t!("automation.jobs.col_last_run"),
                                    status_label(record.summary.status)
                                ))
                                .child(format!(
                                    "{}/{}, {} ms",
                                    record.summary.tasks_succeeded,
                                    record.summary.tasks_total,
                                    record.summary.elapsed_ms
                                )),
                        )
                        .child(
                            div()
                                .id("batch-last-run-log-scroll")
                                .w_full()
                                .h(clamped_body_height(
                                    tokens::automation::DATAGEN_ORDER_HEIGHT,
                                    window,
                                ))
                                .overflow_y_scrollbar()
                                .p_2()
                                .rounded_md()
                                .border_1()
                                .border_color(p.separator)
                                .bg(p.grid)
                                .font_family("Menlo")
                                .text_xs()
                                .child(lines_text),
                        )
                        .child(
                            h_flex().justify_end().child(
                                Button::new("batch-log-close")
                                    .primary()
                                    .label(t!("automation.common.close").to_string())
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            ),
                        ),
                )
        });
    }

    fn open_rename_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let job_id = entry.job.id.clone();
        let initial_name = entry.job.name.clone();
        let list_view = cx.entity().clone();
        let rename_view = cx.new(|cx| RenameJobDialog {
            job_id,
            input: cx.new(|cx| InputState::new(window, cx).default_value(initial_name)),
            error: None,
            list_view,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            let dialog = confirm_with(dialog, &rename_view, RenameJobDialog::commit);
            dialog
                .title(t!("automation.jobs.rename_title").to_string())
                .child(rename_view.clone())
        });
    }

    fn confirm_delete_selected(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let job_id = entry.job.id.clone();
        let job_name = entry.job.name.clone();
        let plist_label = entry
            .job
            .schedule
            .as_ref()
            .and_then(|s| s.plist_label.clone());
        let list_view = cx.entity().clone();

        window.open_dialog(cx, move |dialog, _, _| {
            let job_id = job_id.clone();
            let plist_label = plist_label.clone();
            let list_view = list_view.clone();
            dialog
                .title(t!("automation.jobs.delete_title", name = job_name).to_string())
                .child(
                    v_flex()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .child(t!("automation.jobs.delete_body").to_string()),
                        )
                        .child(two_choice_footer(
                            "batch-delete",
                            t!("automation.common.cancel").to_string(),
                            t!("automation.jobs.delete").to_string(),
                            |_, window, cx| window.close_dialog(cx),
                            move |_, window, cx| {
                                let _ = current_launchd_controller(cx)
                                    .uninstall_job(&job_id, plist_label.as_deref());
                                if let Err(err) = delete_job(&job_id) {
                                    window.push_notification(err.to_string(), cx);
                                    return;
                                }
                                notify_batch_job_list_changed(cx);
                                list_view.update(cx, |v, cx| v.reload(cx));
                                window.close_dialog(cx);
                            },
                        )),
                )
        });
    }
}

struct RenameJobDialog {
    job_id: String,
    input: Entity<InputState>,
    error: Option<String>,
    list_view: Entity<BatchJobListPanel>,
}

impl RenameJobDialog {
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.error = Some(t!("automation.jobs.name_required").to_string());
            cx.notify();
            return;
        }
        match load_job(&self.job_id) {
            Ok(mut job) => {
                job.name = name;
                if let Err(err) = save_job(&job) {
                    self.error = Some(err.to_string());
                    cx.notify();
                    return;
                }
                notify_batch_job_list_changed(cx);
                self.list_view.update(cx, |v, cx| v.reload(cx));
                window.close_dialog(cx);
            }
            Err(err) => {
                self.error = Some(err.to_string());
                cx.notify();
            }
        }
    }
}

impl Render for RenameJobDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .gap_3()
            .child(
                FormRow::new(
                    t!("automation.jobs.name_label").to_string(),
                    Input::new(&self.input).small(),
                )
                .hug_label(),
            )
            .when_some(self.error.clone(), |col, msg| {
                col.child(div().text_xs().text_color(p.danger).child(msg))
            })
            .child(dialog_footer(
                t!("automation.common.cancel").to_string(),
                t!("automation.common.ok").to_string(),
                cx.listener(|this, _, window, cx| this.commit(window, cx)),
            ))
    }
}

fn status_label(status: JobRunStatus) -> String {
    match status {
        JobRunStatus::Success => t!("automation.jobs.status_success").to_string(),
        JobRunStatus::PartialError => t!("automation.jobs.status_partial_error").to_string(),
        JobRunStatus::Failed => t!("automation.jobs.status_failed").to_string(),
        JobRunStatus::Cancelled => t!("automation.jobs.status_cancelled").to_string(),
    }
}

impl BasePanel for BatchJobListPanel {
    fn panel_name(&self) -> &'static str {
        BATCH_JOB_LIST_PANEL
    }

    fn on_added_to(
        &mut self,
        tab_group: WeakEntity<TabGroup>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tabs::added(PanelId::from(cx.entity_id()), tab_group, cx);
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        let id = PanelId::from(cx.entity_id());
        tabs::set_active(id, active, cx);
        if active {
            tabs::set_surface(id, true, tabs::MenuSurface::Other, Default::default(), cx);
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let _ = tabs::removed(PanelId::from(cx.entity_id()), cx);
    }

    fn dump(&self, _: &App) -> PanelState {
        PanelState {
            panel_name: BATCH_JOB_LIST_PANEL.to_string(),
            info: PanelInfo::panel(serde_json::json!({})),
            ..Default::default()
        }
    }

    fn closable(&self, _: &App) -> bool {
        true
    }
}

impl Panel for BatchJobListPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tabs::title(
            PanelId::from(cx.entity_id()),
            Some(Icon::new(lucide("calendar-clock"))),
            t!("automation.jobs.list_tab_title").to_string(),
            None,
            false,
        )
    }

    fn tab_name(&self, _: &App) -> Option<SharedString> {
        None
    }
}

impl Render for BatchJobListPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let has_sel = self.selected_entry().is_some();
        let has_log = self
            .selected_id
            .as_deref()
            .is_some_and(|id| self.last_runs.contains_key(id));
        let is_running = self.running_job_id.is_some();
        let filtered = self.filtered_jobs();

        v_flex()
            .id("batch-job-list-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(p.window_bg)
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("batch-list-new")
                                    .small()
                                    .primary()
                                    .icon(lucide("plus"))
                                    .label(t!("automation.jobs.new_job").to_string())
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(NewBatchJob), cx);
                                    }),
                            )
                            .child(
                                Button::new("batch-list-edit")
                                    .small()
                                    .outline()
                                    .icon(lucide("pencil"))
                                    .label(t!("automation.jobs.edit").to_string())
                                    .disabled(!has_sel)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_selected(window, cx);
                                    })),
                            )
                            .when(!is_running, |bar| {
                                bar.child(
                                    Button::new("batch-list-run")
                                        .small()
                                        .outline()
                                        .icon(lucide("play"))
                                        .label(t!("automation.jobs.run_now").to_string())
                                        .disabled(!has_sel)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.run_selected(window, cx);
                                        })),
                                )
                            })
                            .when(is_running, |bar| {
                                bar.child(
                                    Button::new("batch-list-stop")
                                        .small()
                                        .danger()
                                        .icon(lucide("square"))
                                        .label(t!("automation.jobs.stop").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_running(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("batch-list-schedule")
                                    .small()
                                    .outline()
                                    .icon(lucide("calendar-clock"))
                                    .label(t!("automation.jobs.schedule_btn").to_string())
                                    .disabled(!has_sel)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_schedule_dialog(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("batch-list-log")
                                    .small()
                                    .outline()
                                    .icon(lucide("file-text"))
                                    .label(t!("automation.jobs.last_run_log").to_string())
                                    .disabled(!has_log)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_last_run_log(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("batch-list-rename")
                                    .small()
                                    .outline()
                                    .label(t!("automation.jobs.rename").to_string())
                                    .disabled(!has_sel)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_rename_dialog(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("batch-list-delete")
                                    .small()
                                    .outline()
                                    .icon(lucide("trash"))
                                    .label(t!("automation.jobs.delete").to_string())
                                    .disabled(!has_sel || is_running)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_delete_selected(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w(tokens::automation::DESIGN_CAT_WIDTH.rems())
                            .child(Input::new(&self.filter_input).small().cleanable(true)),
                    ),
            )
            .when_some(self.status_banner.clone(), |root, (ok, msg)| {
                let alert = if ok {
                    Alert::info("batch-list-status", msg)
                } else {
                    Alert::error("batch-list-status", msg)
                };
                root.child(div().px_3().pt_2().child(alert))
            })
            .when(self.jobs.is_empty(), |root| {
                root.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .p_6()
                        .child(
                            Icon::new(lucide("calendar-clock"))
                                .size(tokens::toolbar::ITEM_ICON.rems())
                                .text_color(p.icon_purple),
                        )
                        .child(heading(t!("automation.jobs.empty_list_title").to_string()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.label_secondary)
                                .max_w(tokens::automation::BACKUP_MIN_WIDTH.rems())
                                .text_center()
                                .child(t!("automation.jobs.empty_list_hint").to_string()),
                        )
                        .child(
                            Button::new("batch-list-empty-new")
                                .primary()
                                .icon(lucide("plus"))
                                .label(t!("automation.jobs.new_job").to_string())
                                .on_click(|_, window, cx| {
                                    window.dispatch_action(Box::new(NewBatchJob), cx);
                                }),
                        ),
                )
            })
            .when(!self.jobs.is_empty(), |root| {
                root.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .bg(p.grid)
                        .child(
                            h_flex()
                                .w_full()
                                .h_7()
                                .px_3()
                                .gap_2()
                                .items_center()
                                .border_b_1()
                                .border_color(p.separator)
                                .bg(p.control_bg)
                                .text_xs()
                                .text_color(p.label_secondary)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(t!("automation.jobs.col_name").to_string()),
                                )
                                .child(
                                    div()
                                        .w_16()
                                        .flex_none()
                                        .child(t!("automation.jobs.col_tasks").to_string()),
                                )
                                .child(
                                    div()
                                        .w_48()
                                        .flex_none()
                                        .child(t!("automation.jobs.col_schedule").to_string()),
                                )
                                .child(
                                    div()
                                        .w_40()
                                        .flex_none()
                                        .child(t!("automation.jobs.col_last_run").to_string()),
                                )
                                .child(
                                    div()
                                        .w_32()
                                        .flex_none()
                                        .child(t!("automation.jobs.col_modified").to_string()),
                                ),
                        )
                        .child(
                            v_flex()
                                .id("batch-job-list-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .children(filtered.into_iter().enumerate().map(|(ix, entry)| {
                                    let id = entry.job.id.clone();
                                    let selected = self.selected_id.as_deref() == Some(id.as_str());
                                    let bg = if selected {
                                        p.row_selected
                                    } else if ix % 2 == 1 {
                                        p.row_alt
                                    } else {
                                        p.grid
                                    };
                                    let schedule_text = entry
                                        .job
                                        .schedule
                                        .as_ref()
                                        .filter(|s| s.enabled)
                                        .map(format_cron_summary)
                                        .unwrap_or_else(|| {
                                            t!("automation.jobs.not_scheduled").to_string()
                                        });
                                    let (last_run_text, last_run_color) =
                                        if self.running_job_id.as_deref() == Some(id.as_str()) {
                                            (
                                                t!("automation.jobs.status_running").to_string(),
                                                p.accent,
                                            )
                                        } else if let Some(last) = &entry.job.last_run {
                                            let c = match last.status {
                                                JobRunStatus::Success => p.success,
                                                JobRunStatus::PartialError
                                                | JobRunStatus::Failed => p.danger,
                                                JobRunStatus::Cancelled => p.label_secondary,
                                            };
                                            (status_label(last.status), c)
                                        } else {
                                            (
                                                t!("automation.jobs.never_run").to_string(),
                                                p.label_secondary,
                                            )
                                        };
                                    let modified = format_timestamp_ms(entry.modified_ms);

                                    h_flex()
                                        .id(("batch-job-row", ix))
                                        .w_full()
                                        .h_7()
                                        .px_3()
                                        .gap_2()
                                        .items_center()
                                        .bg(bg)
                                        .border_b_1()
                                        .border_color(p.grid_line)
                                        .text_xs()
                                        .text_color(p.label)
                                        .cursor_pointer()
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1p5()
                                                .items_center()
                                                .child(
                                                    Icon::new(lucide("calendar-clock"))
                                                        .xsmall()
                                                        .text_color(p.icon_purple),
                                                )
                                                .child(
                                                    truncated(
                                                        ("batch-job-name", ix),
                                                        entry.job.name.clone(),
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_16()
                                                .flex_none()
                                                .text_color(p.label_secondary)
                                                .child(entry.job.tasks.len().to_string()),
                                        )
                                        .child(
                                            truncated(("batch-job-sched", ix), schedule_text)
                                                .w_48()
                                                .flex_none()
                                                .text_color(p.label_secondary),
                                        )
                                        .child(
                                            truncated(("batch-job-last", ix), last_run_text)
                                                .w_40()
                                                .flex_none()
                                                .text_color(last_run_color),
                                        )
                                        .child(
                                            truncated(("batch-job-mod", ix), modified)
                                                .w_32()
                                                .flex_none()
                                                .text_color(p.label_secondary),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(
                                                move |this, ev: &MouseDownEvent, window, cx| {
                                                    this.selected_id = Some(id.clone());
                                                    window.focus(&this.focus_handle, cx);
                                                    if ev.click_count >= 2 {
                                                        this.open_selected(window, cx);
                                                    }
                                                    cx.notify();
                                                },
                                            ),
                                        )
                                        .on_click(|_, _, _| {})
                                        .test_support()
                                })),
                        ),
                )
            })
    }
}
