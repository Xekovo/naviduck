//! Batch Job Parameters & SMTP Notification Email dialog (`AutomationParamWindowController`,
//! `662 × 455`, footer `56pt`, `F-AUTO-004`, `90-backup-automation.md` §4.2).

use std::sync::Arc;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::automation::{
    AutomationJob, EmailNotificationConfig, SmtpSecurity, set_smtp_password,
};
use naviduck_model::crypto::machine_key_in;
use naviduck_model::paths::config_dir;
use naviduck_ui::skin::{FormRow, heading};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::ui::window_chrome::{clamped_body_height, clamped_width};

type ParamApplyCb = Arc<dyn Fn(bool, EmailNotificationConfig, &mut Window, &mut App)>;

/// Opens `AutomationParamWindowController` (`662 × 455`).
pub fn open_automation_param_dialog(
    job: AutomationJob,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(bool, EmailNotificationConfig, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|cx| AutomationParamDialog::new(job, window, cx, on_apply));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(tokens::automation::PARAM_WIDTH, window))
            .title(t!("automation.jobs.param_title").to_string())
            .child(view.clone())
    });
}

struct AutomationParamDialog {
    job: AutomationJob,
    continue_on_error: bool,
    email: EmailNotificationConfig,
    smtp_host: Entity<InputState>,
    smtp_port: Entity<InputState>,
    security_select: Entity<SelectState<Vec<SharedString>>>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    from_input: Entity<InputState>,
    to_input: Entity<InputState>,
    subject_input: Entity<InputState>,
    prefix_input: Entity<InputState>,
    error: Option<String>,
    on_apply: ParamApplyCb,
    _subs: Vec<Subscription>,
}

impl AutomationParamDialog {
    fn new(
        job: AutomationJob,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_apply: impl Fn(bool, EmailNotificationConfig, &mut Window, &mut App) + 'static,
    ) -> Self {
        let email = job.email.clone();
        let continue_on_error = job.continue_on_error;

        let smtp_host =
            cx.new(|cx| InputState::new(window, cx).default_value(email.smtp_host.clone()));
        let smtp_port =
            cx.new(|cx| InputState::new(window, cx).default_value(email.smtp_port.to_string()));
        let sec_labels: Vec<SharedString> = SmtpSecurity::ALL
            .iter()
            .map(|s| match s {
                SmtpSecurity::StartTls => t!("automation.jobs.smtp_security_starttls").to_string(),
                SmtpSecurity::Tls => t!("automation.jobs.smtp_security_tls").to_string(),
                SmtpSecurity::None => t!("automation.jobs.smtp_security_none").to_string(),
            })
            .map(SharedString::from)
            .collect();
        let sec_ix = SmtpSecurity::ALL
            .iter()
            .position(|s| *s == email.security)
            .unwrap_or(0);
        let security_select = cx.new(|cx| {
            SelectState::new(
                sec_labels,
                Some(IndexPath::default().row(sec_ix)),
                window,
                cx,
            )
        });
        let username =
            cx.new(|cx| InputState::new(window, cx).default_value(email.username.clone()));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t!("automation.jobs.smtp_password_placeholder").to_string())
        });
        let from_input = cx.new(|cx| InputState::new(window, cx).default_value(email.from.clone()));
        let to_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(email.to.join(", "))
                .placeholder(t!("automation.jobs.email_to_placeholder").to_string())
        });
        let subject_input =
            cx.new(|cx| InputState::new(window, cx).default_value(email.subject.clone()));
        let prefix_input =
            cx.new(|cx| InputState::new(window, cx).default_value(email.body_prefix.clone()));

        let sub = cx.subscribe_in(
            &security_select,
            window,
            |this, _, ev: &SelectEvent<Vec<SharedString>>, _, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = this.security_select.read(cx).selected_index(cx)
                    && let Some(sec) = SmtpSecurity::ALL.get(ix.row).copied()
                {
                    this.email.security = sec;
                    cx.notify();
                }
            },
        );

        Self {
            job,
            continue_on_error,
            email,
            smtp_host,
            smtp_port,
            security_select,
            username,
            password,
            from_input,
            to_input,
            subject_input,
            prefix_input,
            error: None,
            on_apply: Arc::new(on_apply),
            _subs: vec![sub],
        }
    }

    fn apply_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut out = self.email.clone();
        out.smtp_host = self.smtp_host.read(cx).value().trim().to_string();
        out.smtp_port = self
            .smtp_port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .unwrap_or(587);
        out.username = self.username.read(cx).value().trim().to_string();
        out.from = self.from_input.read(cx).value().trim().to_string();
        out.to = self
            .to_input
            .read(cx)
            .value()
            .split([',', ';'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        out.subject = self.subject_input.read(cx).value().to_string();
        out.body_prefix = self.prefix_input.read(cx).value().to_string();

        let new_pw = self.password.read(cx).value().to_string();
        if !new_pw.is_empty() {
            let store_key = ConnectionStore::global(cx).update(cx, |store, _| store.key().ok());
            let key = store_key.or_else(|| machine_key_in(&config_dir()).ok());
            match key {
                Some(k) => {
                    let mut tmp = self.job.clone();
                    set_smtp_password(&mut tmp, Some(&new_pw), &k);
                    out.password = tmp.email.password;
                }
                None => {
                    self.error = Some(t!("automation.jobs.smtp_locked_warning").to_string());
                    cx.notify();
                    return;
                }
            }
        }

        (self.on_apply)(self.continue_on_error, out, window, cx);
        window.close_dialog(cx);
    }
}

impl Render for AutomationParamDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body_h = clamped_body_height(tokens::automation::PARAM_HEIGHT, window) * 0.86;
        let email_enabled = self.email.enabled;

        v_flex()
            .id("automation-param-dialog")
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                div()
                    .id("auto-param-scroll")
                    .max_h(body_h)
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .child(heading(
                                t!("automation.jobs.param_execution_section").to_string(),
                            ))
                            .child(
                                Checkbox::new("auto-param-continue")
                                    .checked(self.continue_on_error)
                                    .label(t!("automation.jobs.continue_on_error").to_string())
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.continue_on_error = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .pt(tokens::form::ROW_GAP.rems())
                                    .border_t_1()
                                    .border_color(p.separator)
                                    .child(heading(
                                        t!("automation.jobs.param_email_section").to_string(),
                                    )),
                            )
                            .child(
                                Checkbox::new("auto-param-email-enable")
                                    .checked(email_enabled)
                                    .label(t!("automation.jobs.email_enable").to_string())
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.email.enabled = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap(tokens::form::MARGIN.rems())
                                    .child(
                                        Checkbox::new("auto-param-only-error")
                                            .disabled(!email_enabled)
                                            .checked(self.email.only_on_error)
                                            .label(
                                                t!("automation.jobs.email_only_on_error")
                                                    .to_string(),
                                            )
                                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                this.email.only_on_error = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("auto-param-include-log")
                                            .disabled(!email_enabled)
                                            .checked(self.email.include_log)
                                            .label(
                                                t!("automation.jobs.email_include_log").to_string(),
                                            )
                                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                this.email.include_log = *v;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                FormRow::new(
                                    t!("automation.jobs.smtp_host").to_string(),
                                    Input::new(&self.smtp_host)
                                        .small()
                                        .id("auto-param-smtp-host")
                                        .disabled(!email_enabled),
                                )
                                .compact(),
                            )
                            .child(
                                FormRow::new(
                                    t!("automation.jobs.smtp_port").to_string(),
                                    h_flex()
                                        .w_full()
                                        .gap(tokens::form::ROW_GAP.rems())
                                        .child(
                                            div().w(tokens::form::FIELD_WIDTH_SHORT.rems()).child(
                                                Input::new(&self.smtp_port)
                                                    .small()
                                                    .id("auto-param-smtp-port")
                                                    .disabled(!email_enabled),
                                            ),
                                        )
                                        .child(
                                            div()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .text_color(p.label_secondary)
                                                .child(
                                                    t!("automation.jobs.smtp_security").to_string(),
                                                ),
                                        )
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                Select::new(&self.security_select)
                                                    .small()
                                                    .disabled(!email_enabled),
                                            ),
                                        ),
                                )
                                .compact(),
                            )
                            .child(
                                FormRow::new(
                                    t!("automation.jobs.smtp_user").to_string(),
                                    Input::new(&self.username)
                                        .small()
                                        .id("auto-param-smtp-user")
                                        .disabled(!email_enabled),
                                )
                                .compact(),
                            )
                            .child(
                                FormRow::new(
                                    t!("automation.jobs.smtp_password").to_string(),
                                    Input::new(&self.password)
                                        .small()
                                        .id("auto-param-smtp-pass")
                                        .disabled(!email_enabled),
                                )
                                .compact(),
                            )
                            .child(
                                FormRow::new(
                                    t!("automation.jobs.email_from").to_string(),
                                    Input::new(&self.from_input)
                                        .small()
                                        .id("auto-param-from")
                                        .disabled(!email_enabled),
                                )
                                .compact(),
                            )
                            .child(
                                FormRow::new(
                                    t!("automation.jobs.email_to").to_string(),
                                    Input::new(&self.to_input)
                                        .small()
                                        .id("auto-param-to")
                                        .disabled(!email_enabled),
                                )
                                .compact(),
                            )
                            .child(
                                FormRow::new(
                                    t!("automation.jobs.email_subject").to_string(),
                                    Input::new(&self.subject_input)
                                        .small()
                                        .id("auto-param-subject")
                                        .disabled(!email_enabled),
                                )
                                .compact(),
                            )
                            .child(
                                FormRow::new(
                                    t!("automation.jobs.email_body_prefix").to_string(),
                                    Input::new(&self.prefix_input)
                                        .small()
                                        .id("auto-param-prefix")
                                        .disabled(!email_enabled),
                                )
                                .compact(),
                            )
                            .when_some(self.error.clone(), |col, msg| {
                                col.child(Alert::error("auto-param-err", msg).small())
                            }),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .h(tokens::automation::PARAM_FOOTER_HEIGHT.rems() * 0.7)
                    .justify_end()
                    .items_center()
                    .gap(tokens::form::ROW_GAP.rems())
                    .border_t_1()
                    .border_color(p.separator)
                    .child(
                        Button::new("auto-param-cancel")
                            .small()
                            .label(t!("automation.common.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("auto-param-ok")
                            .primary()
                            .small()
                            .label(t!("automation.common.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply_and_close(window, cx);
                            })),
                    ),
            )
    }
}
