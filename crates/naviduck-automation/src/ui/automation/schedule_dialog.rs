//! Schedule Setup modal dialog (`ScheduleSetupWindowController`, `297 × 244`, min `213 × 139`,
//! `F-AUTO-005`, `90-backup-automation.md` §4.3).

use std::sync::Arc;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window, div,
};
use naviduck_automation_core::batch::{ScheduleCredentialIssue, check_schedule_credentials};
use naviduck_automation_core::schedule::{
    ScheduleFieldKind, expand_calendar_intervals, has_day_and_weekday_and_semantics,
    parse_cron_field,
};
use naviduck_model::automation::{AutomationJob, ScheduleSpec};
use naviduck_model::paths::config_dir;
use naviduck_ui::skin::form_note;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::ui::automation::current_launchd_controller;
use crate::ui::window_chrome::clamped_width;

type ScheduleApplyCb = Arc<dyn Fn(Option<ScheduleSpec>, &mut Window, &mut App)>;

/// Opens `ScheduleSetupWindowController` (`297 × 244`, min `213 × 139`).
pub fn open_schedule_setup_dialog(
    job: AutomationJob,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(Option<ScheduleSpec>, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|cx| ScheduleSetupDialog::new(job, window, cx, on_apply));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(tokens::automation::SCHEDULE_WIDTH, window))
            .title(t!("automation.jobs.schedule_title").to_string())
            .child(view.clone())
    });
}

struct ScheduleSetupDialog {
    job: AutomationJob,
    existing_enabled: bool,
    hour_input: Entity<InputState>,
    minute_input: Entity<InputState>,
    weekday_input: Entity<InputState>,
    day_input: Entity<InputState>,
    month_input: Entity<InputState>,
    show_help: bool,
    hour_err: Option<String>,
    minute_err: Option<String>,
    weekday_err: Option<String>,
    day_err: Option<String>,
    month_err: Option<String>,
    expand_err: Option<String>,
    and_semantics: bool,
    cred_warnings: Vec<String>,
    action_error: Option<String>,
    on_apply: ScheduleApplyCb,
    _subs: Vec<Subscription>,
}

impl ScheduleSetupDialog {
    fn new(
        job: AutomationJob,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_apply: impl Fn(Option<ScheduleSpec>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let initial = job.schedule.clone().unwrap_or_default();
        let existing_enabled = job.schedule.as_ref().is_some_and(|s| s.enabled);

        let hour_input =
            cx.new(|cx| InputState::new(window, cx).default_value(initial.hour.clone()));
        let minute_input =
            cx.new(|cx| InputState::new(window, cx).default_value(initial.minute.clone()));
        let weekday_input =
            cx.new(|cx| InputState::new(window, cx).default_value(initial.weekday.clone()));
        let day_input = cx.new(|cx| InputState::new(window, cx).default_value(initial.day.clone()));
        let month_input =
            cx.new(|cx| InputState::new(window, cx).default_value(initial.month.clone()));

        let cred_warnings: Vec<String> = check_schedule_credentials(&config_dir(), &job)
            .into_iter()
            .map(|issue| match issue {
                ScheduleCredentialIssue::MasterPasswordEnabled => {
                    t!("automation.jobs.sched_cred_warn_master").to_string()
                }
                ScheduleCredentialIssue::UnsavedPassword { connection_name } => t!(
                    "automation.jobs.sched_cred_warn_unsaved",
                    name = connection_name
                )
                .to_string(),
                ScheduleCredentialIssue::MissingConnection { connection_id } => t!(
                    "automation.jobs.sched_cred_warn_missing",
                    id = connection_id
                )
                .to_string(),
            })
            .collect();

        let subs = [
            &hour_input,
            &minute_input,
            &weekday_input,
            &day_input,
            &month_input,
        ]
        .into_iter()
        .map(|ent| {
            cx.subscribe_in(ent, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.revalidate(cx);
                }
            })
        })
        .collect();

        let mut dlg = Self {
            job,
            existing_enabled,
            hour_input,
            minute_input,
            weekday_input,
            day_input,
            month_input,
            show_help: false,
            hour_err: None,
            minute_err: None,
            weekday_err: None,
            day_err: None,
            month_err: None,
            expand_err: None,
            and_semantics: false,
            cred_warnings,
            action_error: None,
            on_apply: Arc::new(on_apply),
            _subs: subs,
        };
        dlg.revalidate(cx);
        dlg
    }

    fn current_spec(&self, enabled: bool, cx: &App) -> ScheduleSpec {
        let val = |ent: &Entity<InputState>| ent.read(cx).value().trim().to_string();
        let opt = |s: String| if s.is_empty() { "*".to_string() } else { s };
        ScheduleSpec {
            enabled,
            hour: val(&self.hour_input),
            minute: val(&self.minute_input),
            weekday: opt(val(&self.weekday_input)),
            day: opt(val(&self.day_input)),
            month: opt(val(&self.month_input)),
            plist_label: self
                .job
                .schedule
                .as_ref()
                .and_then(|s| s.plist_label.clone()),
        }
    }

    fn revalidate(&mut self, cx: &mut Context<Self>) {
        let spec = self.current_spec(true, cx);
        self.hour_err = parse_cron_field(&spec.hour, ScheduleFieldKind::Hour).err();
        self.minute_err = parse_cron_field(&spec.minute, ScheduleFieldKind::Minute).err();
        self.weekday_err = parse_cron_field(&spec.weekday, ScheduleFieldKind::Weekday).err();
        self.day_err = parse_cron_field(&spec.day, ScheduleFieldKind::Day).err();
        self.month_err = parse_cron_field(&spec.month, ScheduleFieldKind::Month).err();

        if self.hour_err.is_none()
            && self.minute_err.is_none()
            && self.weekday_err.is_none()
            && self.day_err.is_none()
            && self.month_err.is_none()
        {
            self.expand_err = expand_calendar_intervals(&spec).err();
            self.and_semantics = has_day_and_weekday_and_semantics(&spec);
        } else {
            self.expand_err = None;
            self.and_semantics = false;
        }
        self.action_error = None;
        cx.notify();
    }

    fn has_validation_error(&self) -> bool {
        self.hour_err.is_some()
            || self.minute_err.is_some()
            || self.weekday_err.is_some()
            || self.day_err.is_some()
            || self.month_err.is_some()
            || self.expand_err.is_some()
    }

    fn confirm_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_validation_error() {
            return;
        }
        let mut spec = self.current_spec(true, cx);
        let ctrl = current_launchd_controller(cx);
        if !ctrl.is_supported() {
            self.action_error = Some(t!("automation.jobs.sched_unsupported_platform").to_string());
            cx.notify();
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(err) => {
                self.action_error = Some(err.to_string());
                cx.notify();
                return;
            }
        };
        let root = config_dir();
        let log_path = naviduck_model::paths::log_dir()
            .join("automation")
            .join(format!("{}.launchd.log", self.job.id));
        let cfg_arg = std::env::var_os("NAVIDUCK_HOME").map(|_| root);
        match ctrl.install_job(
            &self.job.id,
            &spec,
            &exe,
            cfg_arg.as_deref(),
            Some(&log_path),
        ) {
            Ok(label) => {
                spec.plist_label = Some(label);
                (self.on_apply)(Some(spec), window, cx);
                window.close_dialog(cx);
            }
            Err(err) => {
                self.action_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    fn remove_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ctrl = current_launchd_controller(cx);
        let prev_label = self
            .job
            .schedule
            .as_ref()
            .and_then(|s| s.plist_label.as_deref());
        let _ = ctrl.uninstall_job(&self.job.id, prev_label);
        let mut spec = self.current_spec(false, cx);
        spec.enabled = false;
        spec.plist_label = None;
        (self.on_apply)(Some(spec), window, cx);
        window.close_dialog(cx);
    }

    fn field_row(
        &self,
        id: &'static str,
        label: String,
        input: &Entity<InputState>,
        range_hint: String,
        err: Option<&str>,
        cx: &App,
    ) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .w_full()
            .gap_0p5()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(tokens::form::LABEL_GAP.rems())
                    .child(
                        div()
                            .w(tokens::form::FIELD_WIDTH_SHORT.rems())
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(if err.is_some() { p.danger } else { p.label })
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(err.is_some(), |d| {
                                d.border_1().border_color(p.danger).rounded_sm()
                            })
                            .child(Input::new(input).xsmall().id(id)),
                    )
                    .child(
                        div()
                            .w(tokens::form::FIELD_WIDTH_SHORT.rems() * 0.6)
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(range_hint),
                    ),
            )
            .when_some(err.map(ToOwned::to_owned), |col, msg| {
                col.child(
                    div()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.danger)
                        .child(msg),
                )
            })
    }
}

impl Render for ScheduleSetupDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let invalid = self.has_validation_error();
        v_flex()
            .id("schedule-setup-dialog")
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                div()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label)
                    .child(t!("automation.jobs.schedule_prompt").to_string()),
            )
            .child(self.field_row(
                "sched-hour",
                t!("automation.jobs.sched_hour").to_string(),
                &self.hour_input,
                t!("automation.jobs.sched_range_hour").to_string(),
                self.hour_err.as_deref(),
                cx,
            ))
            .child(self.field_row(
                "sched-minute",
                t!("automation.jobs.sched_minute").to_string(),
                &self.minute_input,
                t!("automation.jobs.sched_range_minute").to_string(),
                self.minute_err.as_deref(),
                cx,
            ))
            .child(self.field_row(
                "sched-weekday",
                t!("automation.jobs.sched_weekday").to_string(),
                &self.weekday_input,
                t!("automation.jobs.sched_range_weekday").to_string(),
                self.weekday_err.as_deref(),
                cx,
            ))
            .child(self.field_row(
                "sched-day",
                t!("automation.jobs.sched_day").to_string(),
                &self.day_input,
                t!("automation.jobs.sched_range_day").to_string(),
                self.day_err.as_deref(),
                cx,
            ))
            .child(self.field_row(
                "sched-month",
                t!("automation.jobs.sched_month").to_string(),
                &self.month_input,
                t!("automation.jobs.sched_range_month").to_string(),
                self.month_err.as_deref(),
                cx,
            ))
            .when_some(self.expand_err.clone(), |col, msg| {
                col.child(
                    div()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.danger)
                        .child(msg),
                )
            })
            .when(self.and_semantics, |col| {
                col.child(form_note(
                    t!("automation.jobs.sched_and_note").to_string(),
                    cx,
                ))
            })
            .when(self.show_help, |col| {
                col.child(form_note(
                    t!("automation.jobs.sched_help_text").to_string(),
                    cx,
                ))
            })
            .when(!self.cred_warnings.is_empty(), |col| {
                col.child(Alert::warning("sched-cred-warn", self.cred_warnings.join(" ")).small())
            })
            .when_some(self.action_error.clone(), |col, err| {
                col.child(Alert::error("sched-action-err", err).small())
            })
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(tokens::form::ROW_GAP.rems())
                    .pt(tokens::form::LABEL_GAP.rems())
                    .border_t_1()
                    .border_color(p.separator)
                    .child(
                        Button::new("sched-help-btn")
                            .outline()
                            .small()
                            .label("?")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_help = !this.show_help;
                                cx.notify();
                            })),
                    )
                    .when(self.existing_enabled, |row| {
                        row.child(
                            Button::new("sched-remove-btn")
                                .danger()
                                .small()
                                .label(t!("automation.jobs.sched_remove").to_string())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.remove_schedule(window, cx);
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("sched-cancel-btn")
                            .small()
                            .label(t!("automation.common.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("sched-ok-btn")
                            .primary()
                            .small()
                            .disabled(invalid)
                            .label(t!("automation.common.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_schedule(window, cx);
                            })),
                    ),
            )
    }
}
