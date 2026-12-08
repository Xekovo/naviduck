//! Preferences > Plugins management page and per-item authorization dialog.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};
use naviduck_model::plugins::{GrantedCapabilities, GrantedExecute, PluginPermission};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{form_note, heading, truncated};
use naviduck_ui::tokens::{self, palette};
use rust_i18n::t;

use crate::host::{PluginHost, PluginRecord, PluginStatus};
use crate::manifest::RequestedCapabilities;

/// Preferences > Plugins page rendered inside the Preferences window.
pub struct PluginsPage {
    _host_sub: Subscription,
}

impl PluginsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let host = PluginHost::global(cx);
        let sub = cx.observe(&host, |_, _, cx| cx.notify());
        Self { _host_sub: sub }
    }
}

impl Render for PluginsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = PluginHost::global(cx);
        let plugins_dir = host.read(cx).plugins_dir();
        let records = host.read(cx).records().to_vec();
        let p = palette(cx);

        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(heading(t!("plugin.page_title").to_string()))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("plugin-refresh")
                                    .small()
                                    .icon(lucide("refresh-cw"))
                                    .label(t!("plugin.refresh").to_string())
                                    .on_click(|_, window, cx| {
                                        PluginHost::global(cx).update(cx, |host, cx| {
                                            host.refresh_discovery(Some(window), cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new("plugin-open-folder")
                                    .small()
                                    .icon(lucide("folder-open"))
                                    .label(t!("plugin.open_folder").to_string())
                                    .on_click(move |_, _, cx| {
                                        let dir = PluginHost::global(cx).read(cx).plugins_dir();
                                        let _ = std::fs::create_dir_all(&dir);
                                        cx.open_with_system(&dir);
                                    }),
                            ),
                    ),
            )
            .child(risk_banner(cx))
            .child(truncated(
                "plugin-folder-hint",
                t!(
                    "plugin.folder_hint",
                    path = plugins_dir.display().to_string()
                )
                .to_string(),
            ))
            .when(records.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(p.separator)
                        .bg(p.fill_tertiary)
                        .child(form_note(t!("plugin.empty").to_string(), cx)),
                )
            })
            .children(
                records
                    .into_iter()
                    .map(|record| render_plugin_row(record, cx)),
            )
    }
}

fn risk_banner(cx: &App) -> impl IntoElement {
    let p = palette(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_2()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(p.separator)
        .bg(p.fill_tertiary)
        .child(
            lucide("triangle-alert")
                .size(tokens::navigator::ROW_ICON.rems())
                .text_color(p.icon_orange),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .line_height(tokens::form::NOTE_HEIGHT.rems())
                .text_color(p.label_secondary)
                .child(t!("plugin.risk_notice").to_string()),
        )
}

fn render_plugin_row(record: PluginRecord, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    let pid = record.id.clone();
    let is_valid = record.validated.is_some();
    let is_enabled = record.enabled_in_prefs;
    let has_auth = record.has_current_authorization();

    let (status_label, status_color) = match &record.status {
        PluginStatus::Active => (t!("plugin.status.active").to_string(), p.success),
        PluginStatus::Disabled => (t!("plugin.status.disabled").to_string(), p.label_secondary),
        PluginStatus::Paused => (t!("plugin.status.paused").to_string(), p.label_secondary),
        PluginStatus::NeedsAuthorization => {
            (t!("plugin.status.needs_auth").to_string(), p.icon_orange)
        }
        PluginStatus::Incompatible(_) => {
            (t!("plugin.status.incompatible").to_string(), p.icon_orange)
        }
        PluginStatus::Invalid(_) => (t!("plugin.status.invalid").to_string(), p.danger),
        PluginStatus::Failed(_) => (t!("plugin.status.failed").to_string(), p.danger),
    };

    let summary_text = grant_summary(&record);

    v_flex()
        .id(SharedString::from(format!("plugin-row-{}", record.id)))
        .w_full()
        .min_w_0()
        .gap_1()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(p.separator)
        .bg(p.control_bg)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(
                            lucide("blocks")
                                .size(tokens::navigator::ROW_ICON.rems())
                                .text_color(p.icon_blue),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .text_size(tokens::font::SIZE_BODY.rems())
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(p.label)
                                .child(truncated(
                                    SharedString::from(format!("plugin-name-{pid}")),
                                    record.name.clone(),
                                )),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(truncated(
                                    SharedString::from(format!("plugin-meta-{pid}")),
                                    format!("{} · v{}", record.id, record.version),
                                )),
                        ),
                )
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(p.fill_tertiary)
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(status_color)
                        .child(truncated(
                            SharedString::from(format!("plugin-status-{pid}")),
                            status_label,
                        )),
                ),
        )
        .when(is_valid, |row| {
            row.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label_secondary)
                    .child(truncated(
                        SharedString::from(format!("plugin-grants-{pid}")),
                        summary_text,
                    )),
            )
        })
        .when_some(record.last_error.clone(), |row, err| {
            row.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap_1()
                    .p_1p5()
                    .rounded_sm()
                    .bg(p.fill_tertiary)
                    .child(
                        lucide("circle-x")
                            .size(tokens::navigator::ROW_ICON.rems())
                            .text_color(p.danger),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("plugin-error-{pid}")))
                            .flex_1()
                            .min_w_0()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.danger)
                            .child(err),
                    ),
            )
        })
        .children(
            record
                .shortcut_warnings
                .iter()
                .enumerate()
                .map(|(ix, warn)| {
                    h_flex()
                        .id(SharedString::from(format!("plugin-warn-{pid}-{ix}")))
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap_1()
                        .child(
                            lucide("triangle-alert")
                                .size(tokens::navigator::ROW_ICON.rems())
                                .text_color(p.icon_orange),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.icon_orange)
                                .child(warn.clone()),
                        )
                }),
        )
        .child(render_action_buttons(&pid, is_valid, is_enabled, has_auth))
}

fn render_action_buttons(
    plugin_id: &str,
    is_valid: bool,
    is_enabled: bool,
    has_auth: bool,
) -> impl IntoElement {
    let pid_enable = plugin_id.to_owned();
    let pid_disable = plugin_id.to_owned();
    let pid_reload = plugin_id.to_owned();
    let pid_perms = plugin_id.to_owned();
    let pid_revoke = plugin_id.to_owned();

    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap_2()
        .pt_1()
        .when(is_valid && !is_enabled, |bar| {
            bar.child(
                Button::new(ElementId::Name(
                    format!("plugin-enable-{pid_enable}").into(),
                ))
                .small()
                .primary()
                .label(t!("plugin.action.enable").to_string())
                .on_click(move |_, window, cx| {
                    let needs_prompt = PluginHost::global(cx).update(cx, |host, cx| {
                        match host.try_enable_without_prompt(&pid_enable, Some(window), cx) {
                            Ok(true) => false,
                            Ok(false) => true,
                            Err(_) => false,
                        }
                    });
                    if needs_prompt {
                        open_authorization_dialog(&pid_enable, true, window, cx);
                    }
                }),
            )
        })
        .when(is_valid && is_enabled, |bar| {
            bar.child(
                Button::new(ElementId::Name(
                    format!("plugin-disable-{pid_disable}").into(),
                ))
                .small()
                .label(t!("plugin.action.disable").to_string())
                .on_click(move |_, _, cx| {
                    PluginHost::global(cx).update(cx, |host, cx| {
                        host.disable_plugin(&pid_disable, cx);
                    });
                }),
            )
        })
        .when(is_enabled || !is_valid, |bar| {
            bar.child(
                Button::new(ElementId::Name(
                    format!("plugin-reload-{pid_reload}").into(),
                ))
                .small()
                .label(t!("plugin.action.reload").to_string())
                .on_click(move |_, window, cx| {
                    PluginHost::global(cx).update(cx, |host, cx| {
                        host.reload_plugin(&pid_reload, Some(window), cx);
                    });
                }),
            )
        })
        .when(is_valid, |bar| {
            let prompt_enable = !is_enabled && !has_auth;
            bar.child(
                Button::new(ElementId::Name(format!("plugin-perms-{pid_perms}").into()))
                    .small()
                    .label(t!("plugin.action.permissions").to_string())
                    .on_click(move |_, window, cx| {
                        open_authorization_dialog(&pid_perms, prompt_enable, window, cx);
                    }),
            )
        })
        .when(is_valid && has_auth, |bar| {
            bar.child(
                Button::new(ElementId::Name(
                    format!("plugin-revoke-{pid_revoke}").into(),
                ))
                .small()
                .label(t!("plugin.action.revoke").to_string())
                .on_click(move |_, _, cx| {
                    PluginHost::global(cx).update(cx, |host, cx| {
                        host.revoke_permissions(&pid_revoke, cx);
                    });
                }),
            )
        })
}

fn grant_summary(record: &PluginRecord) -> String {
    if !record.has_current_authorization() && !record.enabled_in_prefs {
        return t!("plugin.grants.none").to_string();
    }

    let mut items: Vec<String> = Vec::new();
    let caps = &record.granted_capabilities;
    if caps.storage {
        items.push(t!("plugin.grants.short_storage").to_string());
    }
    if caps.clipboard_read {
        items.push(t!("plugin.grants.short_clip_read").to_string());
    }
    if caps.clipboard_write {
        items.push(t!("plugin.grants.short_clip_write").to_string());
    }
    if !caps.read_roots.is_empty() {
        items.push(t!("plugin.grants.short_fs_read", count = caps.read_roots.len()).to_string());
    }
    if !caps.write_roots.is_empty() {
        items.push(
            t!(
                "plugin.grants.short_fs_write",
                count = caps.write_roots.len()
            )
            .to_string(),
        );
    }
    if caps.execute != GrantedExecute::Denied {
        items.push(t!("plugin.grants.short_exec").to_string());
    }
    let net_count = caps.network_hosts.len() + caps.http_requests.len();
    if net_count > 0 {
        items.push(t!("plugin.grants.short_net", count = net_count).to_string());
    }
    if caps.exit {
        items.push(t!("plugin.grants.short_exit").to_string());
    }
    if !caps.env_variables.is_empty() {
        items.push(t!("plugin.grants.short_env", count = caps.env_variables.len()).to_string());
    }
    for perm in &record.granted_permissions {
        items.push(perm.as_str().to_owned());
    }

    if items.is_empty() {
        t!("plugin.grants.none").to_string()
    } else {
        t!("plugin.grants.summary_prefix", items = items.join(", ")).to_string()
    }
}

/// Opens the per-item authorization dialog showing `gpui-shell` capabilities separately from
/// `naviduck` domain permissions.
pub fn open_authorization_dialog(
    plugin_id: &str,
    enable_on_confirm: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let host = PluginHost::global(cx);
    let record = host.read(cx).record(plugin_id).cloned();
    let Some(record) = record else {
        return;
    };
    let Some(validated) = record.validated.clone() else {
        return;
    };

    let initial_caps = if record.has_current_authorization() && !enable_on_confirm {
        record.granted_capabilities.clone()
    } else {
        validated.requested_capabilities.to_granted_all()
    };
    let initial_perms = if record.has_current_authorization() && !enable_on_confirm {
        record.granted_permissions.clone()
    } else {
        validated.requested_permissions.clone()
    };

    let view = cx.new(|_| AuthorizationDialog {
        plugin_id: validated.id.clone(),
        plugin_name: validated.name.clone(),
        plugin_version: validated.version.clone(),
        api_version: validated.api_version,
        enable_on_confirm,
        was_enabled: record.enabled_in_prefs,
        has_existing_auth: record.has_current_authorization(),
        requested_caps: validated.requested_capabilities,
        requested_perms: validated.requested_permissions,
        granted_caps: initial_caps,
        granted_perms: initial_perms,
    });

    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .close_button(false)
            .entrance(DialogEntrance::None)
            .w(tokens::plugin::AUTH_DIALOG_WIDTH.to_pixels(window.rem_size()))
            .child(view.clone())
    });
}

struct AuthorizationDialog {
    plugin_id: String,
    plugin_name: String,
    plugin_version: String,
    api_version: u32,
    enable_on_confirm: bool,
    was_enabled: bool,
    has_existing_auth: bool,
    requested_caps: RequestedCapabilities,
    requested_perms: Vec<PluginPermission>,
    granted_caps: GrantedCapabilities,
    granted_perms: Vec<PluginPermission>,
}

impl AuthorizationDialog {
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = PluginHost::global(cx);
        let caps = self.granted_caps.clone();
        let perms = self.granted_perms.clone();
        let pid = self.plugin_id.clone();
        let enable_on_confirm = self.enable_on_confirm;

        host.update(cx, |host, cx| {
            if enable_on_confirm {
                let _ = host.authorize_and_enable(&pid, caps, perms, Some(window), cx);
            } else {
                let _ = host.update_permissions(&pid, caps, perms, Some(window), cx);
            }
        });
        window.close_dialog(cx);
    }
}

impl Render for AuthorizationDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let confirm_label = if self.enable_on_confirm {
            t!("plugin.auth.approve_enable").to_string()
        } else if self.was_enabled {
            t!("plugin.auth.save_reload").to_string()
        } else {
            t!("plugin.auth.save").to_string()
        };

        let pid_revoke = self.plugin_id.clone();

        v_flex()
            .id("plugin-auth-dialog")
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_0p5()
                    .child(truncated(
                        "plugin-auth-title",
                        t!("plugin.auth.title", name = self.plugin_name.clone()).to_string(),
                    ))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(truncated(
                                "plugin-auth-subtitle",
                                t!(
                                    "plugin.auth.subtitle",
                                    id = self.plugin_id.clone(),
                                    version = self.plugin_version.clone(),
                                    api = self.api_version
                                )
                                .to_string(),
                            )),
                    ),
            )
            .child(risk_banner(cx))
            .child(
                v_flex()
                    .id("plugin-auth-scroll")
                    .w_full()
                    .min_w_0()
                    .max_h(tokens::plugin::AUTH_LIST_MAX_HEIGHT.rems())
                    .overflow_y_scroll()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(self.render_system_caps_section(cx))
                    .child(self.render_navi_perms_section(cx)),
            )
            .child(form_note(t!("plugin.auth.freeze_note").to_string(), cx))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_2()
                    .child(div().when(self.has_existing_auth, |slot| {
                        slot.child(
                            Button::new("plugin-auth-revoke-all")
                                .small()
                                .label(t!("plugin.action.revoke").to_string())
                                .on_click(move |_, window, cx| {
                                    PluginHost::global(cx).update(cx, |host, cx| {
                                        host.revoke_permissions(&pid_revoke, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        )
                    }))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("cancel")
                                    .label(t!("plugin.auth.cancel").to_string())
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(Button::new("ok").primary().label(confirm_label).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.confirm(window, cx);
                                }),
                            )),
                    ),
            )
    }
}

impl AuthorizationDialog {
    fn render_system_caps_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let req = &self.requested_caps;
        let mut items: Vec<gpui_kit::AnyElement> = Vec::new();

        if req.storage {
            items.push(
                Checkbox::new("auth-cap-storage")
                    .label(t!("plugin.cap.storage").to_string())
                    .checked(self.granted_caps.storage)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.granted_caps.storage = *v;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if req.clipboard_read {
            items.push(
                Checkbox::new("auth-cap-clip-read")
                    .label(t!("plugin.cap.clipboard_read").to_string())
                    .checked(self.granted_caps.clipboard_read)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.granted_caps.clipboard_read = *v;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if req.clipboard_write {
            items.push(
                Checkbox::new("auth-cap-clip-write")
                    .label(t!("plugin.cap.clipboard_write").to_string())
                    .checked(self.granted_caps.clipboard_write)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.granted_caps.clipboard_write = *v;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        for (ix, root) in req.read_roots.iter().enumerate() {
            let checked = self.granted_caps.read_roots.contains(root);
            let val = root.clone();
            items.push(
                Checkbox::new(ElementId::Name(format!("auth-cap-fs-read-{ix}").into()))
                    .label(t!("plugin.cap.fs_read", path = root.clone()).to_string())
                    .checked(checked)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        toggle_string_grant(&mut this.granted_caps.read_roots, &val, *v);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        for (ix, root) in req.write_roots.iter().enumerate() {
            let checked = self.granted_caps.write_roots.contains(root);
            let val = root.clone();
            items.push(
                Checkbox::new(ElementId::Name(format!("auth-cap-fs-write-{ix}").into()))
                    .label(t!("plugin.cap.fs_write", path = root.clone()).to_string())
                    .checked(checked)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        toggle_string_grant(&mut this.granted_caps.write_roots, &val, *v);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if req.execute != GrantedExecute::Denied {
            let label = match &req.execute {
                GrantedExecute::Allowed(cmds) => {
                    t!("plugin.cap.execute_allowed", commands = cmds.join(", ")).to_string()
                }
                GrantedExecute::Unrestricted => t!("plugin.cap.execute_unrestricted").to_string(),
                GrantedExecute::Denied => String::new(),
            };
            let checked = self.granted_caps.execute != GrantedExecute::Denied;
            let req_exec = req.execute.clone();
            items.push(
                Checkbox::new("auth-cap-exec")
                    .label(label)
                    .checked(checked)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        this.granted_caps.execute = if *v {
                            req_exec.clone()
                        } else {
                            GrantedExecute::Denied
                        };
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        for (ix, host) in req.network_hosts.iter().enumerate() {
            let checked = self.granted_caps.network_hosts.contains(host);
            let val = host.clone();
            items.push(
                Checkbox::new(ElementId::Name(format!("auth-cap-net-{ix}").into()))
                    .label(t!("plugin.cap.network_host", host = host.clone()).to_string())
                    .checked(checked)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        toggle_string_grant(&mut this.granted_caps.network_hosts, &val, *v);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        for (ix, http) in req.http_requests.iter().enumerate() {
            let checked = self.granted_caps.http_requests.contains(http);
            let val = http.clone();
            let rule = format!(
                "{} {}://{}{}",
                http.methods.join("|"),
                http.scheme,
                http.host,
                http.port.map(|port| format!(":{port}")).unwrap_or_default()
            );
            items.push(
                Checkbox::new(ElementId::Name(format!("auth-cap-http-{ix}").into()))
                    .label(t!("plugin.cap.http", rule = rule).to_string())
                    .checked(checked)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        if *v {
                            if !this.granted_caps.http_requests.contains(&val) {
                                this.granted_caps.http_requests.push(val.clone());
                            }
                        } else {
                            this.granted_caps.http_requests.retain(|item| item != &val);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if req.exit {
            items.push(
                Checkbox::new("auth-cap-exit")
                    .label(t!("plugin.cap.exit").to_string())
                    .checked(self.granted_caps.exit)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.granted_caps.exit = *v;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        for (ix, env_var) in req.env_variables.iter().enumerate() {
            let checked = self.granted_caps.env_variables.contains(env_var);
            let val = env_var.clone();
            items.push(
                Checkbox::new(ElementId::Name(format!("auth-cap-env-{ix}").into()))
                    .label(t!("plugin.cap.env", name = env_var.clone()).to_string())
                    .checked(checked)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        toggle_string_grant(&mut this.granted_caps.env_variables, &val, *v);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(p.separator)
            .child(
                div()
                    .text_size(tokens::font::SIZE_BODY.rems())
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.label)
                    .child(t!("plugin.auth.system_caps").to_string()),
            )
            .when(items.is_empty(), |box_el| {
                box_el.child(form_note(t!("plugin.auth.no_system_caps").to_string(), cx))
            })
            .children(items)
    }

    fn render_navi_perms_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let items: Vec<gpui_kit::AnyElement> = self
            .requested_perms
            .iter()
            .copied()
            .map(|perm| {
                let checked = self.granted_perms.contains(&perm);
                let id = ElementId::Name(
                    format!("auth-perm-{}", perm.as_str().replace('.', "-")).into(),
                );
                let label = permission_label(perm);
                Checkbox::new(id)
                    .label(label)
                    .checked(checked)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        if *v {
                            if !this.granted_perms.contains(&perm) {
                                this.granted_perms.push(perm);
                            }
                        } else {
                            this.granted_perms.retain(|p| *p != perm);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(p.separator)
            .child(
                div()
                    .text_size(tokens::font::SIZE_BODY.rems())
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.label)
                    .child(t!("plugin.auth.navi_perms").to_string()),
            )
            .when(items.is_empty(), |box_el| {
                box_el.child(form_note(t!("plugin.auth.no_navi_perms").to_string(), cx))
            })
            .children(items)
    }
}

fn permission_label(perm: PluginPermission) -> String {
    match perm {
        PluginPermission::ConnectionsRead => t!("plugin.perm.connections_read").to_string(),
        PluginPermission::QueryExecute => t!("plugin.perm.query_execute").to_string(),
        PluginPermission::GridRead => t!("plugin.perm.grid_read").to_string(),
        PluginPermission::EditorWrite => t!("plugin.perm.editor_write").to_string(),
    }
}

fn toggle_string_grant(list: &mut Vec<String>, value: &str, enabled: bool) {
    if enabled {
        if !list.iter().any(|item| item == value) {
            list.push(value.to_owned());
        }
    } else {
        list.retain(|item| item != value);
    }
}
