//! Independent Data Dictionary 5-step window (`F-TOOL-004`, `816 × 690`, min `655 × 492`,
//! `81-data-dictionary.md` §§4–7).

mod font_editor;
mod preview;
mod step1_scopes;
mod step2_objects;
mod step3_template;
mod step4_layout;
mod step5_generate;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::notification::Notification;
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::OpenDataDictionary;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::CancelHandle;
use naviduck_model::transfer::{DataDictionaryWizardProfileData, TransferProfile};
use naviduck_schema::dictionary::{DataDictionaryConfig, DictionaryLabels};
use naviduck_session::sessions::{Sessions, SessionsEvent};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::dictionary::{
    DictionaryErrorCopy, DictionaryProgressEvent, DictionaryScopeItem, LiveConnectionHandle,
    LiveDictionaryJob, count_renderable_objects, profile_to_wizard_items, run_live_dictionary,
};
use crate::ui::bridge::resolve_wizard_scope;
use crate::ui::data_dictionary::step1_scopes::Step1ScopesState;
use crate::ui::data_dictionary::step2_objects::Step2ObjectsState;
use crate::ui::data_dictionary::step3_template::render_step3_templates;
use crate::ui::data_dictionary::step4_layout::Step4LayoutState;
use crate::ui::data_dictionary::step5_generate::{
    GeneratePhase, GenerateStage, Step5GenerateState,
};
use crate::ui::xfer_window::{
    StepBadge, XferToolKind, XferWindowRegistry, nav_action_button, open_load_profile_dialog,
    open_save_profile_dialog, prompt_busy_close, render_xfer_footer, render_xfer_header,
    render_xfer_titlebar, xfer_window_options,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DictionaryStep {
    Scopes = 0,
    Objects = 1,
    Template = 2,
    Layout = 3,
    FileAndGenerate = 4,
}

/// Opens the independent 5-step Data Dictionary window (`816 × 690`, min `655 × 492`).
pub fn open_data_dictionary_window(action: OpenDataDictionary, cx: &mut App) {
    if XferWindowRegistry::is_opening(XferToolKind::DataDictionary, cx) {
        return;
    }
    XferWindowRegistry::begin_opening(XferToolKind::DataDictionary, cx);

    let prefill_scope = resolve_wizard_scope(action.scope.clone(), cx);

    let options = xfer_window_options(
        tokens::transfer::TRANSFER_MIN_WIDTH,
        tokens::transfer::TRANSFER_MIN_HEIGHT,
        cx,
    );
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| DataDictionaryWindow::new(prefill_scope, window, cx));
        let close_watch = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            if !close_watch.read(cx).is_busy(cx) {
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
            XferWindowRegistry::end_opening(XferToolKind::DataDictionary, cx);
            if let Ok((handle, _)) = res {
                XferWindowRegistry::register_window(XferToolKind::DataDictionary, handle, cx);
            }
        });
    })
    .detach();
}

fn default_m8_dictionary_config() -> DataDictionaryConfig {
    let mut cfg = DataDictionaryConfig::default();
    cfg.cover.cover_header = t!("transfer.dd.default_cover_header").to_string();
    cfg.cover.cover_subtitle = t!("transfer.dd.default_cover_subtitle").to_string();
    cfg.header_footer.left_footer_text = t!("transfer.dd.default_left_footer").to_string();
    cfg.model_id = None;
    cfg.body.all_objects = true;
    cfg.body.selected_object_ids.clear();
    cfg
}

fn transfer_dictionary_labels() -> DictionaryLabels {
    DictionaryLabels {
        kind_table: t!("transfer.dd.kind_table").to_string(),
        kind_view: t!("transfer.dd.kind_view").to_string(),
        kind_materialized_view: t!("transfer.dd.kind_mview").to_string(),
        kind_function: t!("transfer.dd.kind_function").to_string(),
        kind_procedure: t!("transfer.dd.kind_procedure").to_string(),
        kind_entity: t!("transfer.dd.kind_table").to_string(),
        kind_relationships: t!("transfer.dd.lbl_foreign_keys").to_string(),
        sec_attributes: t!("transfer.dd.lbl_fields").to_string(),
        fields: t!("transfer.dd.lbl_fields").to_string(),
        col_field_name: t!("transfer.dd.lbl_col_name").to_string(),
        col_field_type: t!("transfer.dd.lbl_col_type").to_string(),
        col_not_null: t!("transfer.dd.lbl_col_not_null").to_string(),
        col_default: t!("transfer.dd.lbl_col_default").to_string(),
        col_comment: t!("transfer.dd.lbl_col_comment").to_string(),
        col_indexed: t!("transfer.dd.lbl_indexes").to_string(),
        indexes: t!("transfer.dd.lbl_indexes").to_string(),
        foreign_keys: t!("transfer.dd.lbl_foreign_keys").to_string(),
        col_from: t!("transfer.dd.lbl_col_name").to_string(),
        col_to: t!("transfer.dd.lbl_col_references").to_string(),
        col_cardinality: t!("transfer.dd.lbl_col_definition").to_string(),
        checks: t!("transfer.dd.lbl_checks").to_string(),
        col_references: t!("transfer.dd.lbl_col_references").to_string(),
        col_definition: t!("transfer.dd.lbl_col_definition").to_string(),
        model_summary: t!("transfer.dd.default_cover_subtitle").to_string(),
        tab_toc: t!("transfer.dd.tab_toc").to_string(),
        definition_heading: t!("transfer.dd.lbl_col_definition").to_string(),
        generated_by: t!("transfer.dd.default_left_footer").to_string(),
    }
}

pub(crate) struct DataDictionaryWindow {
    step: DictionaryStep,
    step1: Entity<Step1ScopesState>,
    step2: Entity<Step2ObjectsState>,
    step4: Entity<Step4LayoutState>,
    step5: Entity<Step5GenerateState>,
    config: DataDictionaryConfig,
    last_loaded_scopes: Option<Vec<DictionaryScopeItem>>,
    active_profile_name: Option<String>,
    notice: Option<(bool, SharedString)>,
    run_id: u64,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    task: Option<Task<()>>,
    timer_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DataDictionaryWindow {
    fn new(
        prefill_scope: Option<naviduck_model::object::Scope>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let config = default_m8_dictionary_config();
        let step1 = cx.new(|cx| Step1ScopesState::new(prefill_scope, window, cx));
        let step2 = cx.new(|cx| Step2ObjectsState::new(window, cx));
        let this_for_s4 = cx.entity().downgrade();
        let step4 = cx.new(|cx| {
            Step4LayoutState::new(
                &config,
                move |op, cx| {
                    let _ = this_for_s4.update(cx, |w, cx| {
                        op(&mut w.config);
                        cx.notify();
                    });
                },
                window,
                cx,
            )
        });
        let step5 = cx.new(|cx| Step5GenerateState::new(window, cx));

        let window_handle = window.window_handle();
        let subs = vec![
            cx.observe(&step1, |_, _, cx| cx.notify()),
            cx.observe(&step2, |_, _, cx| cx.notify()),
            cx.observe(&step4, |_, _, cx| cx.notify()),
            cx.observe(&step5, |_, _, cx| cx.notify()),
            cx.subscribe(&Sessions::global(cx), |this, _, ev: &SessionsEvent, cx| {
                this.on_session_event(ev, cx)
            }),
            cx.on_release(move |this, cx| {
                this.cancel_flag.store(true, Ordering::Relaxed);
                if let Some(handle) = this.cancel_slot.lock().expect("cancel mutex").clone() {
                    naviduck_db::runtime::spawn(async move {
                        let _ = handle().await;
                    });
                }
                this.task = None;
                this.timer_task = None;
                XferWindowRegistry::unregister_window(window_handle, cx);
            }),
        ];

        Self {
            step: DictionaryStep::Scopes,
            step1,
            step2,
            step4,
            step5,
            config,
            last_loaded_scopes: None,
            active_profile_name: None,
            notice: None,
            run_id: 0,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            task: None,
            timer_task: None,
            _subs: subs,
        }
    }

    pub fn is_busy(&self, cx: &App) -> bool {
        matches!(self.step5.read(cx).phase, GeneratePhase::Running { .. })
    }

    fn is_busy_self(&self) -> bool {
        self.task.is_some()
    }

    fn stop_task(&mut self, cx: &mut Context<Self>) {
        self.run_id += 1;
        self.cancel_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.cancel_slot.lock().expect("cancel mutex").clone() {
            naviduck_db::runtime::spawn(async move {
                let _ = handle().await;
            });
        }
        self.task = None;
        self.timer_task = None;
        self.step5.update(cx, |s5, cx| {
            if matches!(s5.phase, GeneratePhase::Running { .. }) {
                s5.phase = GeneratePhase::Config;
                s5.cancelled_notice = true;
                cx.notify();
            }
        });
        cx.notify();
    }

    fn on_session_event(&mut self, ev: &SessionsEvent, cx: &mut Context<Self>) {
        let (SessionsEvent::Closed(id) | SessionsEvent::Reopening(id)) = ev else {
            return;
        };
        if self.is_busy_self()
            && self
                .step2
                .read(cx)
                .selected_objects
                .iter()
                .any(|o| o.connection_id == *id)
        {
            self.stop_task(cx);
            self.notice = Some((
                true,
                t!("transfer.xfer.common.session_reset_aborted")
                    .to_string()
                    .into(),
            ));
            cx.notify();
        }
    }

    fn dictionary_title(&self, cx: &App) -> String {
        if !self.config.cover.cover_title.trim().is_empty() {
            return self.config.cover.cover_title.clone();
        }
        let scopes = &self.step1.read(cx).selected_scopes;
        scopes
            .first()
            .map(|s| {
                if s.database.is_empty() {
                    s.connection_name.clone()
                } else {
                    s.database.clone()
                }
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| t!("transfer.dd.title").to_string())
    }

    fn go_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        match self.step {
            DictionaryStep::Scopes => {
                let scopes = self.step1.read(cx).selected_scopes.clone();
                if scopes.is_empty() {
                    return;
                }
                let changed = self.last_loaded_scopes.as_ref() != Some(&scopes)
                    || self.step1.read(cx).scopes_dirty;
                if changed {
                    let preserve_existing = self.last_loaded_scopes.is_some();
                    let seed_defaults = self.last_loaded_scopes.is_none();
                    self.last_loaded_scopes = Some(scopes.clone());
                    self.step1.update(cx, |s1, _| s1.scopes_dirty = false);
                    self.step2.update(cx, |s2, cx| {
                        s2.load_for_scopes(scopes, preserve_existing, seed_defaults, window, cx);
                    });
                }
                self.step = DictionaryStep::Objects;
            }
            DictionaryStep::Objects => {
                if self.step2.read(cx).valid_count() == 0 {
                    return;
                }
                self.step = DictionaryStep::Template;
            }
            DictionaryStep::Template => {
                self.step = DictionaryStep::Layout;
            }
            DictionaryStep::Layout => {
                self.step = DictionaryStep::FileAndGenerate;
            }
            DictionaryStep::FileAndGenerate => {}
        }
        cx.notify();
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        match self.step {
            DictionaryStep::Scopes => {}
            DictionaryStep::Objects => self.step = DictionaryStep::Scopes,
            DictionaryStep::Template => self.step = DictionaryStep::Objects,
            DictionaryStep::Layout => self.step = DictionaryStep::Template,
            DictionaryStep::FileAndGenerate => {
                let in_result = matches!(self.step5.read(cx).phase, GeneratePhase::Result { .. });
                if in_result {
                    self.step5.update(cx, |s5, cx| {
                        s5.phase = GeneratePhase::Config;
                        cx.notify();
                    });
                } else {
                    self.step = DictionaryStep::Layout;
                }
            }
        }
        cx.notify();
    }

    fn start_generate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy_self() {
            return;
        }
        let objects = self.step2.read(cx).selected_objects.clone();
        let renderable = count_renderable_objects(&objects, &self.config);
        let raw_path = self.step5.read(cx).raw_path(cx);
        let append_timestamp = self.step5.read(cx).append_timestamp;
        let overwrite_existing = self.step5.read(cx).overwrite_existing;
        let continue_on_error = self.step5.read(cx).continue_on_error;
        if renderable == 0 || raw_path.is_empty() || self.step5.read(cx).is_overwrite_blocked(cx) {
            return;
        }

        // Open dedicated read-only SharedSession per connection used by selected objects.
        let mut conn_tasks = Vec::new();
        {
            let sessions = Sessions::global(cx).read(cx);
            let store = ConnectionStore::global(cx).read(cx);
            let mut seen = std::collections::HashSet::new();
            for obj in &objects {
                if obj.missing || obj.conn_missing || !seen.insert(obj.connection_id.clone()) {
                    continue;
                }
                let Some(dialect) = sessions.dialect(&obj.connection_id) else {
                    continue;
                };
                let conn_name = store
                    .get(&obj.connection_id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| obj.connection_name.clone());
                let db_opt = (!obj.database.is_empty()).then_some(obj.database.as_str());
                if let Some(task) = sessions.new_session(&obj.connection_id, db_opt) {
                    conn_tasks.push((obj.connection_id.clone(), conn_name, dialect, task));
                }
            }
        }

        self.run_id += 1;
        let current_run = self.run_id;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        *self.cancel_slot.lock().expect("cancel mutex") = None;

        let total = objects.len();
        self.step5.update(cx, |s5, cx| {
            s5.cancelled_notice = false;
            s5.phase = GeneratePhase::Running {
                done: 0,
                total,
                current_label: String::new(),
                stage: GenerateStage::Fetching,
                elapsed_tenths: 0,
                cancelling: false,
            };
            cx.notify();
        });

        let cancel_for_job = Arc::clone(&self.cancel_flag);
        let cancel_slot_for_job = Arc::clone(&self.cancel_slot);
        let mut cfg = self.config.clone();
        cfg.model_id = None;
        cfg.body.all_objects = true;
        cfg.body.selected_object_ids.clear();

        let labels = transfer_dictionary_labels();
        let dict_title = self.dictionary_title(cx);
        let default_intro = t!("transfer.dd.intro_placeholder").to_string();
        let now = jiff::Zoned::now();
        let generated_at = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            now.year(),
            now.month(),
            now.day(),
            now.hour(),
            now.minute()
        );
        let copy = DictionaryErrorCopy {
            err_no_path: t!("transfer.dd.err_no_path").to_string(),
            err_no_objects: t!("transfer.dd.err_no_objects").to_string(),
            err_dir_missing: t!("transfer.dd.err_dir_missing").to_string(),
            err_file_exists: t!("transfer.dd.err_file_exists_inline").to_string(),
            err_canceled: t!("transfer.dd.cancelled_notice").to_string(),
            warn_missing_conn: t!("transfer.dd.warn_missing_conn").to_string(),
            warn_missing_obj: t!("transfer.dd.warn_missing_obj").to_string(),
            warn_hidden_views: t!("transfer.dd.warn_hidden_views").to_string(),
            warn_hidden_routines: t!("transfer.dd.warn_hidden_routines").to_string(),
            warn_table_fallback: t!("transfer.dd.warn_table_fallback").to_string(),
        };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<DictionaryProgressEvent>();

        // 100ms elapsed timer tick (advance_clock compatible in headless tests)
        let timer_task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep_going = this
                    .update(cx, |w, cx| {
                        if w.run_id != current_run {
                            return false;
                        }
                        let mut active = false;
                        w.step5.update(cx, |s5, cx| {
                            if let GeneratePhase::Running { elapsed_tenths, .. } = &mut s5.phase {
                                *elapsed_tenths += 1;
                                active = true;
                                cx.notify();
                            }
                        });
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        self.timer_task = Some(timer_task);

        let bg_task = cx.spawn_in(window, async move |this, cx| {
            let mut handle = naviduck_db::runtime::spawn(async move {
                let mut connections = HashMap::new();
                for (cid, cname, dialect, open_task) in conn_tasks {
                    if let Ok(Ok(sess)) = open_task.await {
                        connections.insert(
                            cid,
                            LiveConnectionHandle {
                                session: Arc::new(tokio::sync::Mutex::new(Some(sess))),
                                dialect,
                                connection_name: cname,
                            },
                        );
                    }
                }
                let job = LiveDictionaryJob {
                    objects,
                    connections,
                    config: cfg,
                    labels,
                    dictionary_title: dict_title,
                    default_introduction: default_intro,
                    output_path: PathBuf::from(raw_path),
                    append_timestamp,
                    overwrite_existing,
                    continue_on_error,
                    generated_at,
                };
                run_live_dictionary(job, copy, cancel_for_job, cancel_slot_for_job, move |ev| {
                    let _ = tx.send(ev);
                })
                .await
            });

            let res = loop {
                tokio::select! {
                    maybe_ev = rx.recv() => {
                        if let Some(ev) = maybe_ev {
                            let _ = this.update(cx, |w, cx| {
                                if w.run_id != current_run {
                                    return;
                                }
                                w.step5.update(cx, |s5, cx| {
                                    if let GeneratePhase::Running {
                                        done,
                                        total,
                                        current_label,
                                        stage,
                                        ..
                                    } = &mut s5.phase
                                    {
                                        match ev {
                                            DictionaryProgressEvent::ObjectLoaded {
                                                done: d,
                                                total: t,
                                                current_label: lbl,
                                            } => {
                                                *done = d;
                                                *total = t;
                                                *current_label = lbl;
                                                *stage = GenerateStage::Fetching;
                                            }
                                            DictionaryProgressEvent::RenderStarted => {
                                                *stage = GenerateStage::Rendering;
                                            }
                                            DictionaryProgressEvent::WritingStarted => {
                                                *stage = GenerateStage::Writing;
                                            }
                                        }
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    }
                    res = &mut handle => {
                        break res;
                    }
                }
            };

            let report = match res {
                Ok(r) => r,
                Err(e) => crate::pipeline::dictionary::DictionaryLiveReport {
                    output_path: PathBuf::new(),
                    section_count: 0,
                    warnings: Vec::new(),
                    bytes_written: 0,
                    elapsed_ms: 0,
                    cancelled: false,
                    fatal_error: Some(e.to_string()),
                    preflight_failed: false,
                },
            };
            let _ = this.update(cx, |w, cx| {
                if w.run_id != current_run {
                    return;
                }
                w.task = None;
                w.timer_task = None;
                w.step5.update(cx, |s5, cx| {
                    if report.cancelled {
                        s5.phase = GeneratePhase::Config;
                        s5.cancelled_notice = true;
                    } else {
                        let mut log_lines = vec![
                            t!(
                                "transfer.dd.log_summary",
                                path = report.output_path.display().to_string(),
                                sections = report.section_count,
                                bytes = report.bytes_written,
                                ms = report.elapsed_ms
                            )
                            .to_string(),
                        ];
                        if let Some(err) = &report.fatal_error {
                            log_lines.push(format!("ERROR: {err}"));
                        }
                        for warn in &report.warnings {
                            log_lines.push(format!("WARN: {warn}"));
                        }
                        s5.phase = GeneratePhase::Result {
                            report,
                            log_text: log_lines.join("\n"),
                        };
                    }
                    cx.notify();
                });
                cx.notify();
            });
        });
        self.task = Some(bg_task);
        cx.notify();
    }

    fn cancel_generation(&mut self, cx: &mut Context<Self>) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.cancel_slot.lock().expect("cancel mutex").clone() {
            naviduck_db::runtime::spawn(async move {
                let _ = handle().await;
            });
        }
        self.step5.update(cx, |s5, cx| {
            if let GeneratePhase::Running { cancelling, .. } = &mut s5.phase {
                *cancelling = true;
                cx.notify();
            }
        });
    }

    fn build_profile_data(&self, cx: &App) -> DataDictionaryWizardProfileData {
        let mut cfg = self.config.clone();
        cfg.model_id = None;
        cfg.body.all_objects = true;
        cfg.body.selected_object_ids.clear();
        let s1 = self.step1.read(cx);
        let s2 = self.step2.read(cx);
        let s5 = self.step5.read(cx);
        DataDictionaryWizardProfileData {
            scopes: s1.selected_scopes.iter().map(|s| s.to_profile()).collect(),
            objects: s2.selected_objects.iter().map(|o| o.to_profile()).collect(),
            config: cfg.apply_to_json_value(),
            output_path: s5.raw_path(cx),
            append_timestamp: s5.append_timestamp,
            overwrite_existing: s5.overwrite_existing,
            continue_on_error: s5.continue_on_error,
        }
    }

    fn apply_loaded_profile(
        &mut self,
        name: String,
        prof: TransferProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TransferProfile::DataDictionary { data, .. } = prof else {
            window.push_notification(
                Notification::error(t!("transfer.dd.wrong_kind").to_string()),
                cx,
            );
            return;
        };

        self.notice = None;
        let mut cfg = match DataDictionaryConfig::try_from_json_value(&data.config, "standard") {
            Ok(c) => c,
            Err(_) => {
                self.notice = Some((
                    false,
                    t!("transfer.dd.profile_cfg_fallback").to_string().into(),
                ));
                default_m8_dictionary_config()
            }
        };
        cfg.model_id = None;
        cfg.body.all_objects = true;
        cfg.body.selected_object_ids.clear();
        self.config = cfg.clone();

        let (scopes, objects, missing_conns) = profile_to_wizard_items(&data, |cid| {
            ConnectionStore::global(cx)
                .read(cx)
                .get(cid)
                .map(|c| c.name.clone())
        });
        if missing_conns > 0 {
            self.notice = Some((
                true,
                t!("transfer.dd.profile_invalid_objs").to_string().into(),
            ));
        }

        self.last_loaded_scopes = Some(scopes.clone());
        self.step1.update(cx, |s1, cx| {
            s1.set_scopes(scopes.clone(), cx);
            s1.scopes_dirty = false;
        });
        self.step2.update(cx, |s2, cx| {
            s2.selected_objects = objects;
            s2.selected_right_indices.clear();
            s2.load_for_scopes(scopes, false, false, window, cx);
        });
        self.step4
            .update(cx, |s4, cx| s4.sync_from_config(&cfg, window, cx));
        self.step5.update(cx, |s5, cx| {
            s5.apply_profile_fields(
                &data.output_path,
                data.append_timestamp,
                data.overwrite_existing,
                data.continue_on_error,
                window,
                cx,
            );
        });
        self.active_profile_name = Some(name);
        cx.notify();
    }

    fn header_banner_text(&self, cx: &App) -> String {
        match self.step {
            DictionaryStep::Scopes => t!("transfer.dd.banner_step1").to_string(),
            DictionaryStep::Objects => t!("transfer.dd.banner_step2").to_string(),
            DictionaryStep::Template => t!("transfer.dd.banner_step3").to_string(),
            DictionaryStep::Layout => t!("transfer.dd.banner_step4").to_string(),
            DictionaryStep::FileAndGenerate => match &self.step5.read(cx).phase {
                GeneratePhase::Config => t!("transfer.dd.banner_step5").to_string(),
                GeneratePhase::Running { .. } => t!("transfer.dd.banner_running").to_string(),
                GeneratePhase::Result { report, .. } => {
                    if report.fatal_error.is_none() && !report.cancelled {
                        t!("transfer.dd.banner_success").to_string()
                    } else if report.preflight_failed {
                        t!("transfer.dd.banner_unable").to_string()
                    } else {
                        t!("transfer.dd.banner_error").to_string()
                    }
                }
            },
        }
    }
}

impl Render for DataDictionaryWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let title = t!("transfer.dd.title").to_string();
        window.set_window_title(&title);

        let busy = self.is_busy(cx);
        let s1_count = self.step1.read(cx).selected_scopes.len();
        let s2_valid = self.step2.read(cx).valid_count();
        let s2_renderable =
            count_renderable_objects(&self.step2.read(cx).selected_objects, &self.config);
        let s5_phase = self.step5.read(cx).phase.clone();
        let s5_path_empty = self.step5.read(cx).raw_path(cx).is_empty();
        let s5_overwrite_blocked = self.step5.read(cx).is_overwrite_blocked(cx);

        let step_idx = self.step as usize;
        let badges = vec![
            StepBadge {
                number: 1,
                label: t!("transfer.dd.step1_short").to_string().into(),
                active: step_idx == 0,
                done: step_idx > 0,
            },
            StepBadge {
                number: 2,
                label: t!("transfer.dd.step2_short").to_string().into(),
                active: step_idx == 1,
                done: step_idx > 1,
            },
            StepBadge {
                number: 3,
                label: t!("transfer.dd.step3_short").to_string().into(),
                active: step_idx == 2,
                done: step_idx > 2,
            },
            StepBadge {
                number: 4,
                label: t!("transfer.dd.step4_short").to_string().into(),
                active: step_idx == 3,
                done: step_idx > 3,
            },
            StepBadge {
                number: 5,
                label: t!("transfer.dd.step5_short").to_string().into(),
                active: step_idx == 4,
                done: matches!(s5_phase, GeneratePhase::Result { .. }),
            },
        ];

        let this_nav = cx.entity().clone();
        let nav_buttons = match self.step {
            DictionaryStep::Scopes => vec![
                nav_action_button(
                    "dd-back",
                    t!("transfer.xfer.common.back").to_string(),
                    false,
                    false,
                    true,
                    |_, _| {},
                ),
                nav_action_button(
                    "dd-next",
                    t!("transfer.xfer.common.next").to_string(),
                    true,
                    false,
                    s1_count == 0,
                    move |window, cx| {
                        this_nav.update(cx, |this, cx| this.go_next(window, cx));
                    },
                ),
            ],
            DictionaryStep::Objects => {
                let this_b = this_nav.clone();
                let this_n = this_nav.clone();
                vec![
                    nav_action_button(
                        "dd-back",
                        t!("transfer.xfer.common.back").to_string(),
                        false,
                        false,
                        false,
                        move |_, cx| {
                            this_b.update(cx, |this, cx| this.go_back(cx));
                        },
                    ),
                    nav_action_button(
                        "dd-next",
                        t!("transfer.xfer.common.next").to_string(),
                        true,
                        false,
                        s2_valid == 0,
                        move |window, cx| {
                            this_n.update(cx, |this, cx| this.go_next(window, cx));
                        },
                    ),
                ]
            }
            DictionaryStep::Template | DictionaryStep::Layout => {
                let this_b = this_nav.clone();
                let this_n = this_nav.clone();
                vec![
                    nav_action_button(
                        "dd-back",
                        t!("transfer.xfer.common.back").to_string(),
                        false,
                        false,
                        false,
                        move |_, cx| {
                            this_b.update(cx, |this, cx| this.go_back(cx));
                        },
                    ),
                    nav_action_button(
                        "dd-next",
                        t!("transfer.xfer.common.next").to_string(),
                        true,
                        false,
                        false,
                        move |window, cx| {
                            this_n.update(cx, |this, cx| this.go_next(window, cx));
                        },
                    ),
                ]
            }
            DictionaryStep::FileAndGenerate => match s5_phase {
                GeneratePhase::Config => {
                    let this_b = this_nav.clone();
                    let this_s = this_nav.clone();
                    vec![
                        nav_action_button(
                            "dd-back",
                            t!("transfer.xfer.common.back").to_string(),
                            false,
                            false,
                            false,
                            move |_, cx| {
                                this_b.update(cx, |this, cx| this.go_back(cx));
                            },
                        ),
                        nav_action_button(
                            "dd-start",
                            t!("transfer.dd.start").to_string(),
                            true,
                            false,
                            s2_renderable == 0 || s5_path_empty || s5_overwrite_blocked,
                            move |window, cx| {
                                this_s.update(cx, |this, cx| this.start_generate(window, cx));
                            },
                        ),
                    ]
                }
                GeneratePhase::Running { .. } => vec![nav_action_button(
                    "dd-back",
                    t!("transfer.xfer.common.back").to_string(),
                    false,
                    false,
                    true,
                    |_, _| {},
                )],
                GeneratePhase::Result { .. } => {
                    let this_b = this_nav.clone();
                    vec![nav_action_button(
                        "dd-back",
                        t!("transfer.xfer.common.back").to_string(),
                        false,
                        false,
                        false,
                        move |_, cx| {
                            this_b.update(cx, |this, cx| this.go_back(cx));
                        },
                    )]
                }
            },
        };

        let body: gpui_kit::AnyElement = match self.step {
            DictionaryStep::Scopes => self
                .step1
                .update(cx, |s1, cx| s1.render_step(cx).into_any_element()),
            DictionaryStep::Objects => {
                let scopes = self.step1.read(cx).selected_scopes.clone();
                self.step2
                    .update(cx, |s2, cx| s2.render_step(&scopes, cx).into_any_element())
            }
            DictionaryStep::Template => render_step3_templates(
                &self.config,
                |this, tpl, window, cx| {
                    this.config.apply_template_presets(tpl);
                    let cfg_clone = this.config.clone();
                    this.step4
                        .update(cx, |s4, cx| s4.sync_from_config(&cfg_clone, window, cx));
                    cx.notify();
                },
                cx,
            )
            .into_any_element(),
            DictionaryStep::Layout => {
                let dict_title = self.dictionary_title(cx);
                let objects = self.step2.read(cx).selected_objects.clone();
                let cfg_ref = &self.config;
                self.step4.update(cx, |s4, cx| {
                    s4.render_step(cfg_ref, &dict_title, &objects, cx)
                        .into_any_element()
                })
            }
            DictionaryStep::FileAndGenerate => {
                let parent_entity = cx.entity().clone();
                self.step5.update(cx, |s5, cx| {
                    s5.render_step(
                        s1_count,
                        s2_valid,
                        s2_renderable,
                        move |_, cx| {
                            parent_entity.update(cx, |w, cx| w.cancel_generation(cx));
                        },
                        cx,
                    )
                    .into_any_element()
                })
            }
        };

        let extra_left = vec![
            div()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .text_color(p.label_secondary)
                .child(t!("transfer.dd.step_progress", step = step_idx + 1).to_string())
                .into_any_element(),
        ];

        let this_load = cx.entity().clone();
        let this_save = cx.entity().clone();
        let banner_heading = self.header_banner_text(cx);
        let subtitle = self.dictionary_title(cx);

        v_flex()
            .size_full()
            .bg(p.window_bg)
            .child(render_xfer_titlebar(
                title,
                self.active_profile_name.as_deref(),
            ))
            .child(render_xfer_header(
                banner_heading,
                subtitle,
                &badges,
                self.notice.clone(),
                cx,
            ))
            .child(div().flex_1().min_h_0().w_full().child(body))
            .child(render_xfer_footer(
                busy,
                extra_left,
                nav_buttons,
                move |window, cx| {
                    let target = this_load.clone();
                    open_load_profile_dialog(
                        XferToolKind::DataDictionary,
                        window,
                        cx,
                        move |name, prof, window, cx| {
                            target
                                .update(cx, |w, cx| w.apply_loaded_profile(name, prof, window, cx));
                        },
                    );
                },
                move |window, cx| {
                    let conn_id = this_save
                        .read(cx)
                        .step1
                        .read(cx)
                        .selected_scopes
                        .first()
                        .map(|s| s.connection_id.clone())
                        .or_else(|| {
                            this_save
                                .read(cx)
                                .step2
                                .read(cx)
                                .selected_objects
                                .first()
                                .map(|o| o.connection_id.clone())
                        })
                        .unwrap_or_default();
                    if conn_id.is_empty() {
                        window.push_notification(
                            Notification::warning(t!("transfer.dd.need_source").to_string()),
                            cx,
                        );
                        return;
                    }
                    let cur = this_save.read(cx).active_profile_name.clone();
                    let target_for_build = this_save.clone();
                    let target_for_saved = this_save.clone();
                    open_save_profile_dialog(
                        XferToolKind::DataDictionary,
                        Some(conn_id),
                        cur,
                        move |cx| {
                            let data = target_for_build.read(cx).build_profile_data(cx);
                            TransferProfile::DataDictionary {
                                version: TransferProfile::CURRENT_VERSION,
                                data,
                            }
                        },
                        move |saved_name, _, cx| {
                            target_for_saved.update(cx, |w, cx| {
                                w.active_profile_name = Some(saved_name);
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
