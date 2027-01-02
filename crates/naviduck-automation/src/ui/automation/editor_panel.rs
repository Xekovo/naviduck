//! Batch Job Designer editor panel (`AutomationDesignGeneralModule`, `F-AUTO-004`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dock::{
    BasePanel, Panel, PanelEvent, PanelId, PanelInfo, PanelState, TabGroup,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, WeakEntity, Window, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_automation_core::batch::{
    BatchJobEvent, BatchRunOptions, BatchRunTrigger, run_batch_job,
};
use naviduck_model::automation::{
    AutomationJob, BatchTask, BatchTaskKind, JobRunStatus, new_job_id, save_job,
};
use naviduck_model::paths::config_dir;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{
    FormRow, close_prompt_footer, confirm_with, dialog_footer, heading, truncated,
};
use naviduck_ui::{palette, tabs, tokens};
use rust_i18n::t;

use crate::ui::automation::catalog::{
    AvailableTaskEntry, discover_available_jobs, inspect_batch_task, kind_icon, kind_label,
};
use crate::ui::automation::{
    current_smtp_sender, notify_batch_job_list_changed, open_automation_param_dialog,
    open_schedule_setup_dialog,
};

pub const BATCH_JOB_EDITOR_PANEL: &str = "automation.batch_job_editor";

type AfterSaveCb = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Default)]
struct OpenJobEditors(HashMap<String, WeakEntity<BatchJobEditorPanel>>);
impl Global for OpenJobEditors {}

#[derive(Clone)]
struct DragAvailableTask(AvailableTaskEntry);

struct DragTaskGhost {
    label: String,
    icon: &'static str,
}

impl Render for DragTaskGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        h_flex()
            .px_2()
            .py_1()
            .gap_1p5()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(p.accent)
            .bg(p.window_bg)
            .shadow_sm()
            .text_xs()
            .text_color(p.label)
            .child(Icon::new(lucide(self.icon)).xsmall())
            .child(self.label.clone())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DetailSource {
    SelectedTask(usize),
    Available(usize),
}

/// Interactive Batch Job Designer (`AutomationDesignGeneralModule`).
pub struct BatchJobEditorPanel {
    focus_handle: FocusHandle,
    job: AutomationJob,
    persisted: bool,
    dirty: bool,
    selected_task_ix: Option<usize>,
    available: Vec<AvailableTaskEntry>,
    selected_category: Option<&'static str>,
    selected_available_ix: Option<usize>,
    detail_source: Option<DetailSource>,
    filter_input: Entity<InputState>,
    filter_text: String,
    running: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    progress: Option<(usize, usize)>,
    logs: Vec<String>,
    show_logs: bool,
    status_banner: Option<(bool, String)>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for BatchJobEditorPanel {}

impl Focusable for BatchJobEditorPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BatchJobEditorPanel {
    pub fn new_untitled(window: &mut Window, cx: &mut App) -> Entity<Self> {
        let job = AutomationJob::new(t!("automation.jobs.untitled_name").to_string());
        cx.new(|cx| Self::new(job, false, window, cx))
    }

    pub fn open_existing(job: AutomationJob, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let id = job.id.clone();
        if let Some(existing) = cx
            .try_global::<OpenJobEditors>()
            .and_then(|m| m.0.get(&id))
            .and_then(WeakEntity::upgrade)
        {
            return existing;
        }
        let entity = cx.new(|cx| Self::new(job, true, window, cx));
        cx.default_global::<OpenJobEditors>()
            .0
            .insert(id, entity.downgrade());
        entity
    }

    fn new(
        job: AutomationJob,
        persisted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("automation.jobs.filter_available").to_string())
        });
        let sub = cx.subscribe(&filter_input, |this, inp, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.filter_text = inp.read(cx).value().to_string();
                cx.notify();
            }
        });
        let available = discover_available_jobs(cx);
        let has_available = !available.is_empty();
        let selected_task_ix = (!job.tasks.is_empty()).then_some(0);
        let detail_source = selected_task_ix
            .map(DetailSource::SelectedTask)
            .or_else(|| has_available.then_some(DetailSource::Available(0)));

        Self {
            focus_handle: cx.focus_handle(),
            job,
            persisted,
            dirty: false,
            selected_task_ix,
            available,
            selected_category: None,
            selected_available_ix: has_available.then_some(0),
            detail_source,
            filter_input,
            filter_text: String::new(),
            running: false,
            cancel_flag: None,
            progress: None,
            logs: Vec::new(),
            show_logs: false,
            status_banner: None,
            _subs: vec![sub],
        }
    }

    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.available = discover_available_jobs(cx);
        if self
            .selected_available_ix
            .is_some_and(|ix| ix >= self.available.len())
        {
            self.selected_available_ix = None;
        }
        cx.notify();
    }

    pub fn add_task_kind(&mut self, kind: BatchTaskKind, cx: &mut Context<Self>) {
        let ix = self.job.tasks.len();
        self.job.tasks.push(BatchTask::new(kind));
        self.selected_task_ix = Some(ix);
        self.detail_source = Some(DetailSource::SelectedTask(ix));
        self.dirty = true;
        cx.notify();
    }

    fn filtered_available(&self) -> Vec<(usize, &AvailableTaskEntry)> {
        let q = self.filter_text.trim().to_lowercase();
        self.available
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                self.selected_category
                    .is_none_or(|cat| entry.kind_key == cat)
                    && (q.is_empty()
                        || entry.name.to_lowercase().contains(&q)
                        || entry.connection_name.to_lowercase().contains(&q)
                        || entry.database.to_lowercase().contains(&q))
            })
            .collect()
    }

    fn add_selected_available(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_available_ix else {
            return;
        };
        let Some(entry) = self.available.get(ix).cloned() else {
            return;
        };
        self.add_task_kind(entry.task_kind, cx);
    }

    fn remove_selected_task(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_task_ix else {
            return;
        };
        if ix >= self.job.tasks.len() {
            return;
        }
        self.job.tasks.remove(ix);
        self.selected_task_ix = if self.job.tasks.is_empty() {
            None
        } else {
            Some(ix.min(self.job.tasks.len() - 1))
        };
        self.detail_source = self.selected_task_ix.map(DetailSource::SelectedTask);
        self.dirty = true;
        cx.notify();
    }

    fn move_selected_task(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_task_ix else {
            return;
        };
        let next = ix as isize + delta;
        if next < 0 || next as usize >= self.job.tasks.len() {
            return;
        }
        let next_ix = next as usize;
        self.job.tasks.swap(ix, next_ix);
        self.selected_task_ix = Some(next_ix);
        self.detail_source = Some(DetailSource::SelectedTask(next_ix));
        self.dirty = true;
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.job.name.trim().is_empty() {
            self.open_save_as_dialog(true, None, window, cx);
            return false;
        }
        match save_job(&self.job) {
            Ok(_) => {
                self.persisted = true;
                self.dirty = false;
                let weak = cx.entity().downgrade();
                cx.default_global::<OpenJobEditors>()
                    .0
                    .insert(self.job.id.clone(), weak);
                notify_batch_job_list_changed(cx);
                self.status_banner = Some((true, t!("automation.jobs.saved_toast").to_string()));
                cx.notify();
                true
            }
            Err(err) => {
                self.status_banner = Some((false, err.to_string()));
                cx.notify();
                false
            }
        }
    }

    fn open_save_as_dialog(
        &self,
        overwrite_existing_id: bool,
        after_save: Option<AfterSaveCb>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.entity().clone();
        let initial = self.job.name.clone();
        let view = cx.new(|cx| SaveAsDialog {
            editor,
            overwrite_existing_id,
            input: cx.new(|cx| InputState::new(window, cx).default_value(initial)),
            error: None,
            after_save,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            let dialog = confirm_with(dialog, &view, SaveAsDialog::commit);
            dialog
                .title(t!("automation.jobs.save_as_title").to_string())
                .child(view.clone())
        });
    }

    fn open_params(&self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.entity().clone();
        open_automation_param_dialog(
            self.job.clone(),
            window,
            cx,
            move |continue_on_error, email, _, cx| {
                editor.update(cx, |this, cx| {
                    this.job.continue_on_error = continue_on_error;
                    this.job.email = email;
                    this.dirty = true;
                    cx.notify();
                });
            },
        );
    }

    fn open_schedule(&self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.entity().clone();
        open_schedule_setup_dialog(self.job.clone(), window, cx, move |schedule, _, cx| {
            editor.update(cx, |this, cx| {
                this.job.schedule = schedule;
                this.dirty = true;
                let _ = save_job(&this.job);
                this.persisted = true;
                this.dirty = false;
                notify_batch_job_list_changed(cx);
                cx.notify();
            });
        });
    }

    fn start_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running || self.job.tasks.is_empty() {
            return;
        }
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
        let job = self.job.clone();
        let total = job.tasks.iter().filter(|t| t.enabled).count();

        self.running = true;
        self.cancel_flag = Some(cancel);
        self.progress = Some((0, total));
        self.logs.clear();
        self.show_logs = true;
        self.status_banner = None;
        cx.notify();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<BatchJobEvent>();
        let handle = naviduck_db::runtime::runtime().spawn(async move {
            run_batch_job(job, opts, cancel_bg, cancel_slot, move |ev| {
                let _ = tx.send(ev);
            })
            .await
        });

        cx.spawn_in(window, async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                let cont = this.update_in(cx, |this, _, cx| {
                    match ev {
                        BatchJobEvent::TaskStarted { index, total, .. } => {
                            this.progress = Some((index, total));
                        }
                        BatchJobEvent::TaskFinished { index, result } => {
                            let tot = this.progress.map(|p| p.1).unwrap_or(index + 1);
                            this.progress = Some((index + 1, tot));
                            this.logs.push(format!(
                                "[{}] {} ({} ms): {}",
                                result.status, result.name, result.elapsed_ms, result.message
                            ));
                        }
                        BatchJobEvent::LogLine(line) => {
                            this.logs.push(line);
                        }
                    }
                    cx.notify();
                });
                if cont.is_err() {
                    break;
                }
            }

            let record = handle.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.running = false;
                this.cancel_flag = None;
                match record {
                    Ok(rec) => {
                        this.job.last_run = Some(rec.summary.clone());
                        this.status_banner = Some((
                            rec.summary.status == JobRunStatus::Success,
                            t!(
                                "automation.jobs.run_finished_toast",
                                succeeded = rec.summary.tasks_succeeded,
                                total = rec.summary.tasks_total
                            )
                            .to_string(),
                        ));
                        notify_batch_job_list_changed(cx);
                    }
                    Err(err) => {
                        this.status_banner = Some((false, err.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_run(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, Ordering::SeqCst);
        }
        cx.notify();
    }

    fn ask_save_before_close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.entity().clone();
        let panel_id = PanelId::from(cx.entity_id());
        let name = self.job.name.clone();

        window.open_dialog(cx, move |dialog, _, _| {
            let editor_discard = editor.clone();
            let editor_save = editor.clone();
            dialog
                .title(t!("automation.jobs.dirty_close_title").to_string())
                .child(
                    v_flex()
                        .gap_3()
                        .child(
                            div().text_sm().child(
                                t!("automation.jobs.dirty_close_desc", name = name).to_string(),
                            ),
                        )
                        .child(close_prompt_footer(
                            "batch-dirty-close",
                            t!("automation.jobs.keep_editing").to_string(),
                            t!("automation.jobs.discard").to_string(),
                            t!("automation.jobs.save").to_string(),
                            move |_, window, cx| {
                                tabs::abort_pending_dirty_closes(panel_id, cx);
                                window.close_dialog(cx);
                            },
                            move |_, window, cx| {
                                editor_discard.update(cx, |this, cx| {
                                    this.dirty = false;
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                                window.dispatch_action(
                                    Box::new(tabs::CloseTabs {
                                        panel: Some(panel_id),
                                        which: tabs::Close::This,
                                    }),
                                    cx,
                                );
                            },
                            move |_, window, cx| {
                                let saved =
                                    editor_save.update(cx, |this, cx| this.save(window, cx));
                                if saved {
                                    window.close_dialog(cx);
                                    window.dispatch_action(
                                        Box::new(tabs::CloseTabs {
                                            panel: Some(panel_id),
                                            which: tabs::Close::This,
                                        }),
                                        cx,
                                    );
                                }
                            },
                        )),
                )
        });
    }
}

struct SaveAsDialog {
    editor: Entity<BatchJobEditorPanel>,
    overwrite_existing_id: bool,
    input: Entity<InputState>,
    error: Option<String>,
    after_save: Option<AfterSaveCb>,
}

impl SaveAsDialog {
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.error = Some(t!("automation.jobs.name_required").to_string());
            cx.notify();
            return;
        }
        let saved = self.editor.update(cx, |this, cx| {
            if !self.overwrite_existing_id && this.persisted {
                this.job.id = new_job_id();
            }
            this.job.name = name;
            this.save(window, cx)
        });
        if saved {
            window.close_dialog(cx);
            if let Some(cb) = &self.after_save {
                cb(window, cx);
            }
        }
    }
}

impl Render for SaveAsDialog {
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
                t!("automation.jobs.save").to_string(),
                cx.listener(|this, _, window, cx| this.commit(window, cx)),
            ))
    }
}

impl BasePanel for BatchJobEditorPanel {
    fn panel_name(&self) -> &'static str {
        BATCH_JOB_EDITOR_PANEL
    }

    fn on_added_to(
        &mut self,
        tab_group: WeakEntity<TabGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel_id = PanelId::from(cx.entity_id());
        tabs::added(panel_id, tab_group, cx);
        let entity = cx.entity().downgrade();
        let wh = window.window_handle();
        tabs::set_close_guard(
            panel_id,
            Rc::new(move |cx| {
                let Some(panel) = entity.upgrade() else {
                    return;
                };
                let _ = wh.update(cx, |_, window, cx| {
                    panel.update(cx, |this, cx| this.ask_save_before_close(window, cx));
                });
            }),
            cx,
        );
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        let id = PanelId::from(cx.entity_id());
        tabs::set_active(id, active, cx);
        if active {
            tabs::set_surface(id, true, tabs::MenuSurface::Other, Default::default(), cx);
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let moving = tabs::removed(PanelId::from(cx.entity_id()), cx);
        if !moving && cx.has_global::<OpenJobEditors>() {
            cx.global_mut::<OpenJobEditors>().0.remove(&self.job.id);
        }
    }

    fn dump(&self, _: &App) -> PanelState {
        PanelState {
            panel_name: BATCH_JOB_EDITOR_PANEL.to_string(),
            info: PanelInfo::panel(serde_json::json!({ "job_id": self.job.id })),
            ..Default::default()
        }
    }

    fn closable(&self, _: &App) -> bool {
        !self.dirty
    }
}

impl Panel for BatchJobEditorPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tabs::title(
            PanelId::from(cx.entity_id()),
            Some(Icon::new(lucide("calendar-clock"))),
            self.job.name.clone(),
            None,
            self.dirty,
        )
    }

    fn tab_name(&self, _: &App) -> Option<SharedString> {
        None
    }
}

impl Render for BatchJobEditorPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let filtered_avail = self.filtered_available();
        let sel_ix = self.selected_task_ix;
        let can_up = sel_ix.is_some_and(|i| i > 0);
        let can_down = sel_ix.is_some_and(|i| i + 1 < self.job.tasks.len());
        let has_avail_sel = self.selected_available_ix.is_some();

        // Count entries per kind for category badges.
        let mut kind_counts: HashMap<&'static str, usize> = HashMap::new();
        for item in &self.available {
            *kind_counts.entry(item.kind_key).or_default() += 1;
        }

        // Compute Detail rows for currently selected item.
        let (detail_title, detail_warning, detail_rows): (
            Option<String>,
            Option<String>,
            Vec<(String, String)>,
        ) = match self.detail_source {
            Some(DetailSource::SelectedTask(ix)) if ix < self.job.tasks.len() => {
                let t = &self.job.tasks[ix];
                let info = inspect_batch_task(t, cx);
                let mut rows = vec![
                    (
                        t!("automation.jobs.col_type").to_string(),
                        kind_label(t.kind.kind_key()),
                    ),
                    (
                        t!("automation.jobs.col_conn_type").to_string(),
                        info.driver_id,
                    ),
                    (
                        t!("automation.jobs.col_connection").to_string(),
                        info.connection_name,
                    ),
                ];
                if !info.database.is_empty() {
                    rows.push((
                        t!("automation.jobs.col_database").to_string(),
                        info.database,
                    ));
                }
                if let Some(s) = info.schema.filter(|s| !s.is_empty()) {
                    rows.push((t!("automation.jobs.col_schema").to_string(), s));
                }
                (
                    Some(t.kind.display_name().to_string()),
                    info.missing_warning,
                    rows,
                )
            }
            Some(DetailSource::Available(ix)) if ix < self.available.len() => {
                let a = &self.available[ix];
                let mut rows = vec![
                    (
                        t!("automation.jobs.col_type").to_string(),
                        kind_label(a.kind_key),
                    ),
                    (
                        t!("automation.jobs.col_conn_type").to_string(),
                        a.driver_id.clone(),
                    ),
                    (
                        t!("automation.jobs.col_connection").to_string(),
                        a.connection_name.clone(),
                    ),
                ];
                if !a.database.is_empty() {
                    rows.push((
                        t!("automation.jobs.col_database").to_string(),
                        a.database.clone(),
                    ));
                }
                if let Some(s) = a.schema.as_deref().filter(|s| !s.is_empty()) {
                    rows.push((t!("automation.jobs.col_schema").to_string(), s.to_string()));
                }
                rows.extend(a.detail_lines.clone());
                (Some(a.name.clone()), None, rows)
            }
            _ => (None, None, Vec::new()),
        };

        v_flex()
            .id("batch-job-editor-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(p.window_bg)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.modifiers.platform && ev.keystroke.key == "s" {
                    cx.stop_propagation();
                    if ev.keystroke.modifiers.shift {
                        this.open_save_as_dialog(false, None, window, cx);
                    } else {
                        this.save(window, cx);
                    }
                }
            }))
            // 1. Editor Toolbar
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .child(
                                Button::new("batch-editor-save")
                                    .small()
                                    .primary()
                                    .icon(lucide("save"))
                                    .label(t!("automation.jobs.save").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("batch-editor-save-as")
                                    .small()
                                    .outline()
                                    .label(t!("automation.jobs.save_as").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_save_as_dialog(false, None, window, cx);
                                    })),
                            )
                            .when(!self.running, |bar| {
                                bar.child(
                                    Button::new("batch-editor-start")
                                        .small()
                                        .outline()
                                        .icon(lucide("play"))
                                        .label(t!("automation.jobs.run_now").to_string())
                                        .disabled(self.job.tasks.is_empty())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_run(window, cx);
                                        })),
                                )
                            })
                            .when(self.running, |bar| {
                                bar.child(
                                    Button::new("batch-editor-stop")
                                        .small()
                                        .danger()
                                        .icon(lucide("square"))
                                        .label(t!("automation.jobs.stop").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_run(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("batch-editor-params")
                                    .small()
                                    .outline()
                                    .icon(lucide("sliders-horizontal"))
                                    .label(t!("automation.jobs.params_btn").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_params(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("batch-editor-schedule")
                                    .small()
                                    .outline()
                                    .icon(lucide("calendar-clock"))
                                    .label(t!("automation.jobs.schedule_btn").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_schedule(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when_some(self.progress, |bar, (done, total)| {
                                bar.child(
                                    div().text_xs().text_color(p.label_secondary).child(
                                        t!(
                                            "automation.jobs.running_progress",
                                            done = done,
                                            total = total
                                        )
                                        .to_string(),
                                    ),
                                )
                            })
                            .child(
                                Button::new("batch-editor-toggle-log")
                                    .small()
                                    .ghost()
                                    .icon(lucide("file-text"))
                                    .label(t!("automation.jobs.execution_log").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_logs = !this.show_logs;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("batch-editor-refresh")
                                    .small()
                                    .ghost()
                                    .icon(lucide("refresh-cw"))
                                    .label(t!("automation.jobs.refresh").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_catalog(cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.status_banner.clone(), |root, (ok, msg)| {
                let alert = if ok {
                    Alert::info("batch-editor-status", msg)
                } else {
                    Alert::error("batch-editor-status", msg)
                };
                root.child(div().px_3().pt_2().child(alert))
            })
            // 2. Top Pane: Selected Jobs (`DESIGN_TOP_HEIGHT`)
            .child(
                v_flex()
                    .w_full()
                    .h(tokens::automation::DESIGN_TOP_HEIGHT.rems())
                    .flex_none()
                    .border_b_1()
                    .border_color(p.separator)
                    .bg(p.grid)
                    .on_drop(cx.listener(|this, drag: &DragAvailableTask, _, cx| {
                        this.add_task_kind(drag.0.task_kind.clone(), cx);
                    }))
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
                            .child(div().w_6().flex_none().child("#"))
                            .child(
                                truncated(
                                    "batch-sel-hdr-name",
                                    t!("automation.jobs.col_selected_job").to_string(),
                                )
                                .flex_1()
                                .min_w_24(),
                            )
                            .child(
                                truncated(
                                    "batch-sel-hdr-kind",
                                    t!("automation.jobs.col_type").to_string(),
                                )
                                .w_16()
                                .flex_none(),
                            )
                            .child(
                                truncated(
                                    "batch-sel-hdr-attach",
                                    t!("automation.jobs.col_attach_email").to_string(),
                                )
                                .w_16()
                                .flex_none(),
                            )
                            .child(
                                truncated(
                                    "batch-sel-hdr-drv",
                                    t!("automation.jobs.col_conn_type").to_string(),
                                )
                                .w_16()
                                .flex_none(),
                            )
                            .child(
                                truncated(
                                    "batch-sel-hdr-conn",
                                    t!("automation.jobs.col_connection").to_string(),
                                )
                                .w_24()
                                .flex_none(),
                            )
                            .child(
                                truncated(
                                    "batch-sel-hdr-db",
                                    t!("automation.jobs.col_database").to_string(),
                                )
                                .w_16()
                                .flex_none(),
                            )
                            .child(
                                truncated(
                                    "batch-sel-hdr-schema",
                                    t!("automation.jobs.col_schema").to_string(),
                                )
                                .w_12()
                                .flex_none(),
                            ),
                    )
                    .when(self.job.tasks.is_empty(), |box_el| {
                        box_el.child(
                            v_flex()
                                .flex_1()
                                .items_center()
                                .justify_center()
                                .p_4()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.label_secondary)
                                        .child(t!("automation.jobs.empty_selected_hint").to_string()),
                                ),
                        )
                    })
                    .when(!self.job.tasks.is_empty(), |box_el| {
                        box_el.child(
                            v_flex()
                                .id("batch-selected-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .children(self.job.tasks.iter().enumerate().map(|(ix, task)| {
                                    let selected = self.selected_task_ix == Some(ix);
                                    let bg = if selected {
                                        p.row_selected
                                    } else if ix % 2 == 1 {
                                        p.row_alt
                                    } else {
                                        p.grid
                                    };
                                    let info = inspect_batch_task(task, cx);
                                    let kind_key = task.kind.kind_key();
                                    let attach = task.attach_to_email;
                                    let schema = info.schema.unwrap_or_else(|| "-".to_string());
                                    let db = if info.database.is_empty() {
                                        "-".to_string()
                                    } else {
                                        info.database
                                    };

                                    h_flex()
                                        .id(("batch-selected-row", ix))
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
                                        .child(
                                            div()
                                                .w_6()
                                                .flex_none()
                                                .text_color(p.label_secondary)
                                                .child(format!("{}", ix + 1)),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_24()
                                                .gap_1p5()
                                                .items_center()
                                                .child(Icon::new(lucide(kind_icon(kind_key))).xsmall())
                                                .when(info.missing_warning.is_some(), |row| {
                                                    row.child(
                                                        Icon::new(lucide("triangle-alert"))
                                                            .xsmall()
                                                            .text_color(p.danger),
                                                    )
                                                })
                                                .child(
                                                    truncated(
                                                        ("batch-sel-name", ix),
                                                        task.kind.display_name().to_string(),
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                        .child(
                                            truncated(("batch-sel-kind", ix), kind_label(kind_key))
                                                .w_16()
                                                .flex_none()
                                                .text_color(p.label_secondary),
                                        )
                                        .child(
                                            div().w_16().flex_none().child(
                                                Checkbox::new(("batch-sel-attach", ix))
                                                    .checked(attach)
                                                    .on_click(cx.listener(move |this, next, _, cx| {
                                                        if let Some(t) = this.job.tasks.get_mut(ix) {
                                                            t.attach_to_email = *next;
                                                            this.dirty = true;
                                                            cx.notify();
                                                        }
                                                    })),
                                            ),
                                        )
                                        .child(
                                            truncated(("batch-sel-drv", ix), info.driver_id)
                                                .w_16()
                                                .flex_none()
                                                .text_color(p.label_secondary),
                                        )
                                        .child(
                                            truncated(("batch-sel-conn", ix), info.connection_name)
                                                .w_24()
                                                .flex_none(),
                                        )
                                        .child(truncated(("batch-sel-db", ix), db).w_16().flex_none())
                                        .child(
                                            truncated(("batch-sel-schema", ix), schema)
                                                .w_12()
                                                .flex_none()
                                                .text_color(p.label_secondary),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                this.selected_task_ix = Some(ix);
                                                this.detail_source =
                                                    Some(DetailSource::SelectedTask(ix));
                                                window.focus(&this.focus_handle, cx);
                                                cx.notify();
                                            }),
                                        )
                                        .on_click(|_, _, _| {})
                                        .test_support()
                                })),
                        )
                    }),
            )
            // 3. Reorder / Add / Remove strip
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("batch-task-add")
                                    .small()
                                    .outline()
                                    .icon(lucide("plus"))
                                    .label(t!("automation.jobs.add_task").to_string())
                                    .disabled(!has_avail_sel)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.add_selected_available(cx);
                                    })),
                            )
                            .child(
                                Button::new("batch-task-remove")
                                    .small()
                                    .outline()
                                    .icon(lucide("trash"))
                                    .label(t!("automation.jobs.remove_task").to_string())
                                    .disabled(sel_ix.is_none())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.remove_selected_task(cx);
                                    })),
                            )
                            .child(
                                Button::new("batch-task-up")
                                    .small()
                                    .outline()
                                    .icon(lucide("arrow-up"))
                                    .label(t!("automation.jobs.move_up").to_string())
                                    .disabled(!can_up)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.move_selected_task(-1, cx);
                                    })),
                            )
                            .child(
                                Button::new("batch-task-down")
                                    .small()
                                    .outline()
                                    .icon(lucide("arrow-down"))
                                    .label(t!("automation.jobs.move_down").to_string())
                                    .disabled(!can_down)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.move_selected_task(1, cx);
                                    })),
                            ),
                    )
                    .child(
                        Checkbox::new("batch-continue-on-error")
                            .checked(self.job.continue_on_error)
                            .label(t!("automation.jobs.continue_on_error").to_string())
                            .on_click(cx.listener(|this, next, _, cx| {
                                this.job.continue_on_error = *next;
                                this.dirty = true;
                                cx.notify();
                            })),
                    ),
            )
            // 4. Lower 3-column split: Categories (`175pt`) | Available Job (`flex_1`) | Details (`264pt`)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_stretch()
                    // Column A: Categories (`DESIGN_CAT_WIDTH`)
                    .child(
                        v_flex()
                            .w(tokens::automation::DESIGN_CAT_WIDTH.rems())
                            .flex_none()
                            .min_h_0()
                            .border_r_1()
                            .border_color(p.separator)
                            .bg(p.control_bg)
                            .child(
                                div()
                                    .px_3()
                                    .py_1p5()
                                    .border_b_1()
                                    .border_color(p.separator)
                                    .text_xs()
                                    .text_color(p.label_secondary)
                                    .child(t!("automation.jobs.categories_header").to_string()),
                            )
                            .child(
                                v_flex()
                                    .id("batch-categories-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scrollbar()
                                    .child(
                                        h_flex()
                                            .id("batch-cat-all")
                                            .px_3()
                                            .h_7()
                                            .items_center()
                                            .justify_between()
                                            .text_xs()
                                            .cursor_pointer()
                                            .when(self.selected_category.is_none(), |r| {
                                                r.bg(p.row_selected)
                                            })
                                            .child(t!("automation.jobs.cat_all").to_string())
                                            .child(
                                                div()
                                                    .text_color(p.label_secondary)
                                                    .child(self.available.len().to_string()),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected_category = None;
                                                cx.notify();
                                            }))
                                            .test_support(),
                                    )
                                    .children(BatchTaskKind::ALL_KEYS.iter().enumerate().map(
                                        |(ix, key)| {
                                            let key = *key;
                                            let active = self.selected_category == Some(key);
                                            let count =
                                                kind_counts.get(key).copied().unwrap_or(0);
                                            h_flex()
                                                .id(("batch-cat", ix))
                                                .px_3()
                                                .h_7()
                                                .gap_1p5()
                                                .items_center()
                                                .justify_between()
                                                .text_xs()
                                                .cursor_pointer()
                                                .when(active, |r| r.bg(p.row_selected))
                                                .child(
                                                    h_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap_1p5()
                                                        .items_center()
                                                        .child(
                                                            Icon::new(lucide(kind_icon(key)))
                                                                .xsmall(),
                                                        )
                                                        .child(
                                                            truncated(
                                                                ("batch-cat-lbl", ix),
                                                                kind_label(key),
                                                            )
                                                            .flex_1(),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(p.label_secondary)
                                                        .child(count.to_string()),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.selected_category = Some(key);
                                                    cx.notify();
                                                }))
                                                .test_support()
                                        },
                                    )),
                            ),
                    )
                    // Column B: Available Job list (`flex_1`)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .border_r_1()
                            .border_color(p.separator)
                            .bg(p.grid)
                            .child(
                                v_flex()
                                    .border_b_1()
                                    .border_color(p.separator)
                                    .bg(p.control_bg)
                                    .child(
                                        div()
                                            .px_3()
                                            .py_1()
                                            .text_xs()
                                            .text_color(p.label_secondary)
                                            .child(
                                                t!("automation.jobs.available_jobs_header")
                                                    .to_string(),
                                            ),
                                    )
                                    .child(
                                        div().px_2().pb_1p5().child(
                                            Input::new(&self.filter_input).small().cleanable(true),
                                        ),
                                    ),
                            )
                            .when(filtered_avail.is_empty(), |col| {
                                col.child(
                                    v_flex().flex_1().items_center().justify_center().p_4().child(
                                        div()
                                            .text_xs()
                                            .text_color(p.label_secondary)
                                            .text_center()
                                            .child(t!("automation.jobs.no_available_jobs").to_string()),
                                    ),
                                )
                            })
                            .when(!filtered_avail.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .id("batch-available-scroll")
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_y_scrollbar()
                                        .children(filtered_avail.into_iter().map(
                                            |(orig_ix, entry)| {
                                                let selected =
                                                    self.selected_available_ix == Some(orig_ix);
                                                let bg = if selected {
                                                    p.row_selected
                                                } else if orig_ix % 2 == 1 {
                                                    p.row_alt
                                                } else {
                                                    p.grid
                                                };
                                                let drag = DragAvailableTask(entry.clone());
                                                let drag_name = entry.name.clone();
                                                let drag_icon = kind_icon(entry.kind_key);
                                                let scope_label = if entry.database.is_empty() {
                                                    entry.connection_name.clone()
                                                } else {
                                                    format!(
                                                        "{} / {}",
                                                        entry.connection_name, entry.database
                                                    )
                                                };

                                                h_flex()
                                                    .id(("batch-avail-row", orig_ix))
                                                    .w_full()
                                                    .h_7()
                                                    .px_3()
                                                    .gap_2()
                                                    .items_center()
                                                    .bg(bg)
                                                    .border_b_1()
                                                    .border_color(p.grid_line)
                                                    .text_xs()
                                                    .cursor_pointer()
                                                    .child(
                                                        Icon::new(lucide(kind_icon(entry.kind_key)))
                                                            .xsmall(),
                                                    )
                                                    .child(
                                                        truncated(
                                                            ("batch-avail-name", orig_ix),
                                                            entry.name.clone(),
                                                        )
                                                        .flex_1()
                                                        .min_w_16(),
                                                    )
                                                    .child(
                                                        truncated(
                                                            ("batch-avail-scope", orig_ix),
                                                            scope_label,
                                                        )
                                                        .w_24()
                                                        .flex_none()
                                                        .text_color(p.label_secondary),
                                                    )
                                                    .on_drag(drag, move |_, _, _, cx| {
                                                        cx.new(|_| DragTaskGhost {
                                                            label: drag_name.clone(),
                                                            icon: drag_icon,
                                                        })
                                                    })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                            this.selected_available_ix =
                                                                Some(orig_ix);
                                                            this.detail_source = Some(
                                                                DetailSource::Available(orig_ix),
                                                            );
                                                            window.focus(&this.focus_handle, cx);
                                                            if ev.click_count >= 2
                                                                && let Some(item) =
                                                                    this.available.get(orig_ix).cloned()
                                                            {
                                                                this.add_task_kind(item.task_kind, cx);
                                                            }
                                                            cx.notify();
                                                        }),
                                                    )
                                                    .on_click(|_, _, _| {})
                                                    .test_support()
                                            },
                                        )),
                                )
                            }),
                    )
                    // Column C: Details (`DESIGN_DETAIL_WIDTH`)
                    .child(
                        v_flex()
                            .w(tokens::automation::DESIGN_DETAIL_WIDTH.rems())
                            .flex_none()
                            .min_h_0()
                            .bg(p.window_bg)
                            .child(
                                div()
                                    .px_3()
                                    .py_1p5()
                                    .border_b_1()
                                    .border_color(p.separator)
                                    .text_xs()
                                    .text_color(p.label_secondary)
                                    .child(t!("automation.jobs.details_header").to_string()),
                            )
                            .child(
                                v_flex()
                                    .id("batch-details-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scrollbar()
                                    .p_3()
                                    .gap_2()
                                    .when_none(&detail_title, |col| {
                                        col.child(
                                            div().text_xs().text_color(p.label_secondary).child(
                                                t!("automation.jobs.no_details_selected")
                                                    .to_string(),
                                            ),
                                        )
                                    })
                                    .when_some(detail_title, |col, title| {
                                        col.child(heading(title))
                                            .when_some(detail_warning, |c, warn| {
                                                c.child(Alert::error("batch-detail-warn", warn))
                                            })
                                            .children(detail_rows.into_iter().enumerate().map(
                                                |(ix, (k, v))| {
                                                    v_flex()
                                                        .gap_0p5()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(p.label_secondary)
                                                                .child(k),
                                                        )
                                                        .child(
                                                            truncated(("batch-detail-val", ix), v)
                                                                .text_xs()
                                                                .text_color(p.label),
                                                        )
                                                },
                                            ))
                                    }),
                            ),
                    ),
            )
            // 5. Execution Log drawer
            .when(self.show_logs, |root| {
                let text = if self.logs.is_empty() {
                    "-".to_string()
                } else {
                    self.logs.join("\n")
                };
                root.child(
                    v_flex()
                        .w_full()
                        .h(tokens::automation::COMMENT_HEIGHT.rems())
                        .flex_none()
                        .border_t_1()
                        .border_color(p.separator)
                        .bg(p.grid)
                        .child(
                            h_flex()
                                .px_3()
                                .py_1()
                                .justify_between()
                                .items_center()
                                .border_b_1()
                                .border_color(p.separator)
                                .bg(p.control_bg)
                                .text_xs()
                                .child(t!("automation.jobs.execution_log").to_string()),
                        )
                        .child(
                            div()
                                .id("batch-editor-log-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .p_2()
                                .font_family("Menlo")
                                .text_xs()
                                .child(text),
                        ),
                )
            })
    }
}
