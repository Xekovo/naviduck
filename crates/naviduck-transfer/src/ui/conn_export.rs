//! "Export Connections" dialog (`F-CONN-017`, 60-import-export.md §4.4).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::connection::{Connection, ConnectionId, Group};
use naviduck_ui::skin::{FormRow, form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::conn_bundle::{ExportSecretMode, export_connections, write_bundle_atomic};

#[derive(Clone, Debug)]
struct ConnectionRow {
    id: ConnectionId,
    name: String,
    driver: String,
    group_label: String,
    profile_count: usize,
}

#[derive(Clone, Debug)]
enum ExportConnPhase {
    Configuring,
    ConfirmPlaintext(PathBuf),
    ConfirmOverwrite {
        path: PathBuf,
        mode: ExportSecretMode,
    },
    Done {
        path: PathBuf,
        count: usize,
        unreadable_count: usize,
    },
    Failed(String),
}

/// Opens the "Export Connections" modal dialog (`480 × 422`).
pub fn open_export_connections_dialog(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| ExportConnectionsDialog::new(window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(tokens::transfer::EXPORT_CONN_WIDTH.to_pixels(window.rem_size()))
            .title(t!("transfer.conn_export.title").to_string())
            .child(view.clone())
    });
}

pub(crate) struct ExportConnectionsDialog {
    rows: Vec<ConnectionRow>,
    selected: HashSet<ConnectionId>,
    export_passwords: bool,
    passphrase_input: Entity<InputState>,
    confirm_input: Entity<InputState>,
    master_input: Entity<InputState>,
    master_error: Option<SharedString>,
    passphrase_error: Option<SharedString>,
    path_input: Entity<InputState>,
    phase: ExportConnPhase,
    _subs: Vec<Subscription>,
}

impl ExportConnectionsDialog {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = ConnectionStore::global(cx).read(cx);
        let rows = build_rows(store.groups(), store.connections());
        let selected: HashSet<ConnectionId> = rows.iter().map(|r| r.id.clone()).collect();
        let default_path = default_output_dir()
            .join("naviduck-connections.ndconn.json")
            .to_string_lossy()
            .into_owned();
        let path_input = cx.new(|cx| InputState::new(window, cx).default_value(default_path));
        let passphrase_input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let confirm_input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let master_input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let _subs = vec![
            cx.observe(&path_input, |_, _, cx| cx.notify()),
            cx.observe(&passphrase_input, |_, _, cx| cx.notify()),
            cx.observe(&confirm_input, |_, _, cx| cx.notify()),
        ];
        Self {
            rows,
            selected,
            export_passwords: false,
            passphrase_input,
            confirm_input,
            master_input,
            master_error: None,
            passphrase_error: None,
            path_input,
            phase: ExportConnPhase::Configuring,
            _subs,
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
            .unwrap_or("naviduck-connections.ndconn.json")
            .to_string();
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

    fn unlock_master(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pw = self.master_input.read(cx).value().to_string();
        let store = ConnectionStore::global(cx);
        match store.update(cx, |s, _| s.unlock(&pw)) {
            Ok(()) => {
                self.master_error = None;
                self.master_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                cx.notify();
            }
            Err(_) => {
                self.master_error =
                    Some(t!("transfer.conn_export.unlock_failed").to_string().into());
                cx.notify();
            }
        }
    }

    fn request_export(&mut self, cx: &mut Context<Self>) {
        self.passphrase_error = None;
        if self.selected.is_empty() {
            return;
        }
        let path_text = self.path_input.read(cx).value().trim().to_string();
        if path_text.is_empty() {
            return;
        }
        let path = PathBuf::from(&path_text);

        if !self.export_passwords {
            self.check_overwrite_and_run(path, ExportSecretMode::StripPasswords, cx);
            return;
        }

        if ConnectionStore::global(cx).read(cx).is_locked() {
            return;
        }

        let pass = self.passphrase_input.read(cx).value().to_string();
        let confirm = self.confirm_input.read(cx).value().to_string();
        if pass != confirm {
            self.passphrase_error = Some(
                t!("transfer.conn_export.passphrase_mismatch")
                    .to_string()
                    .into(),
            );
            cx.notify();
            return;
        }
        if pass.is_empty() {
            self.phase = ExportConnPhase::ConfirmPlaintext(path);
            cx.notify();
            return;
        }
        self.check_overwrite_and_run(path, ExportSecretMode::EncryptWithPassphrase(pass), cx);
    }

    fn check_overwrite_and_run(
        &mut self,
        path: PathBuf,
        mode: ExportSecretMode,
        cx: &mut Context<Self>,
    ) {
        if path.exists() {
            self.phase = ExportConnPhase::ConfirmOverwrite { path, mode };
            cx.notify();
            return;
        }
        self.execute_export(path, mode, cx);
    }

    fn execute_export(&mut self, path: PathBuf, mode: ExportSecretMode, cx: &mut Context<Self>) {
        let store = ConnectionStore::global(cx);
        let local_key = match mode {
            ExportSecretMode::StripPasswords => None,
            ExportSecretMode::EncryptWithPassphrase(_) | ExportSecretMode::PlaintextConfirmed => {
                match store.update(cx, |s, _| s.key()) {
                    Ok(k) => Some(k),
                    Err(err) => {
                        self.phase = ExportConnPhase::Failed(err.localized_message());
                        cx.notify();
                        return;
                    }
                }
            }
        };

        let (groups, conns): (Vec<Group>, Vec<Connection>) = {
            let s = store.read(cx);
            let conns = s
                .connections()
                .iter()
                .filter(|c| self.selected.contains(&c.id))
                .cloned()
                .collect();
            (s.groups().to_vec(), conns)
        };
        let count = conns.len();

        match export_connections(&groups, &conns, mode, local_key.as_ref()) {
            Ok(exported) => {
                let unreadable_count = exported.unreadable_secrets.len();
                match write_bundle_atomic(&path, &exported.bundle) {
                    Ok(()) => {
                        self.phase = ExportConnPhase::Done {
                            path,
                            count,
                            unreadable_count,
                        };
                    }
                    Err(err) => {
                        self.phase = ExportConnPhase::Failed(err.to_string());
                    }
                }
            }
            Err(err) => {
                self.phase = ExportConnPhase::Failed(err.to_string());
            }
        }
        cx.notify();
    }
}

fn build_rows(groups: &[Group], conns: &[Connection]) -> Vec<ConnectionRow> {
    let by_id: HashMap<&str, &Group> = groups.iter().map(|g| (g.id.as_str(), g)).collect();
    conns
        .iter()
        .map(|c| {
            let mut parts = Vec::new();
            let mut cur = c.group.as_deref();
            let mut guard = 0usize;
            while let Some(gid) = cur {
                if guard > 32 {
                    break;
                }
                guard += 1;
                if let Some(g) = by_id.get(gid) {
                    parts.push(g.name.as_str());
                    cur = g.parent.as_deref();
                } else {
                    break;
                }
            }
            parts.reverse();
            ConnectionRow {
                id: c.id.clone(),
                name: c.name.clone(),
                driver: c.driver.clone(),
                group_label: parts.join(" / "),
                profile_count: c.profiles.len(),
            }
        })
        .collect()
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

impl Render for ExportConnectionsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let is_locked = ConnectionStore::global(cx).read(cx).is_locked();
        let has_path = !self.path_input.read(cx).value().trim().is_empty();
        let can_export =
            !self.selected.is_empty() && has_path && !(self.export_passwords && is_locked);

        let plaintext_path = match &self.phase {
            ExportConnPhase::ConfirmPlaintext(p) => Some(p.clone()),
            _ => None,
        };
        let overwrite_state = match &self.phase {
            ExportConnPhase::ConfirmOverwrite { path, mode } => Some((path.clone(), mode.clone())),
            _ => None,
        };
        let done_state = match &self.phase {
            ExportConnPhase::Done {
                path,
                count,
                unreadable_count,
            } => Some((path.clone(), *count, *unreadable_count)),
            _ => None,
        };
        let failed_msg = match &self.phase {
            ExportConnPhase::Failed(err) => Some(err.clone()),
            _ => None,
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("export-conn-select-all")
                                    .small()
                                    .label(t!("transfer.conn_export.select_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected =
                                            this.rows.iter().map(|r| r.id.clone()).collect();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("export-conn-deselect-all")
                                    .small()
                                    .label(t!("transfer.conn_export.deselect_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected.clear();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(form_note(
                        t!(
                            "transfer.conn_export.selected_count",
                            selected = self.selected.len(),
                            total = self.rows.len()
                        )
                        .to_string(),
                        cx,
                    )),
            )
            .child(
                div()
                    .id("export-conn-list")
                    .w_full()
                    .h(tokens::transfer::LIST_BOX_HEIGHT.rems())
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .overflow_y_scrollbar()
                    .child(if self.rows.is_empty() {
                        div()
                            .text_color(p.label_tertiary)
                            .child(t!("transfer.conn_export.empty").to_string())
                            .into_any_element()
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .children(self.rows.iter().enumerate().map(|(ix, row)| {
                                let checked = self.selected.contains(&row.id);
                                let row_id = row.id.clone();
                                let label = if row.group_label.is_empty() {
                                    row.name.clone()
                                } else {
                                    format!("{} / {}", row.group_label, row.name)
                                };
                                let badge = if row.profile_count > 1 {
                                    format!("{} · {}p", row.driver, row.profile_count)
                                } else {
                                    row.driver.clone()
                                };
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Checkbox::new(("export-conn-item", ix))
                                            .checked(checked)
                                            .on_click(cx.listener(
                                                move |this, on: &bool, _, cx| {
                                                    if *on {
                                                        this.selected.insert(row_id.clone());
                                                    } else {
                                                        this.selected.remove(&row_id);
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            truncated(("export-conn-name", ix), label)
                                                .text_color(p.label),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(p.label_secondary)
                                            .child(badge),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            .child(
                Checkbox::new("export-conn-passwords")
                    .label(t!("transfer.conn_export.export_passwords").to_string())
                    .checked(self.export_passwords)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.export_passwords = *checked;
                        this.passphrase_error = None;
                        if matches!(this.phase, ExportConnPhase::ConfirmPlaintext(_)) {
                            this.phase = ExportConnPhase::Configuring;
                        }
                        cx.notify();
                    })),
            )
            .when(self.export_passwords && is_locked, |el| {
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
                                .child(t!("transfer.conn_export.locked_notice").to_string()),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.master_input).small()),
                                )
                                .child(
                                    Button::new("export-conn-unlock")
                                        .small()
                                        .primary()
                                        .label(t!("transfer.conn_export.unlock_btn").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.unlock_master(window, cx);
                                        })),
                                ),
                        )
                        .when_some(self.master_error.clone(), |box_el, err| {
                            box_el.child(div().text_color(p.danger).child(err))
                        }),
                )
            })
            .when(self.export_passwords && !is_locked, |el| {
                el.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            FormRow::new(
                                t!("transfer.conn_export.passphrase").to_string(),
                                Input::new(&self.passphrase_input).small(),
                            )
                            .hug_label(),
                        )
                        .child(
                            FormRow::new(
                                t!("transfer.conn_export.passphrase_confirm").to_string(),
                                Input::new(&self.confirm_input).small(),
                            )
                            .hug_label(),
                        )
                        .child(form_note(
                            t!("transfer.conn_export.passphrase_hint").to_string(),
                            cx,
                        ))
                        .when_some(self.passphrase_error.clone(), |el, err| {
                            el.child(div().text_color(p.danger).child(err))
                        }),
                )
            })
            .child(
                FormRow::new(
                    t!("transfer.conn_export.file").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.path_input).small()),
                        )
                        .child(
                            Button::new("export-conn-browse")
                                .small()
                                .label(t!("transfer.conn_export.browse").to_string())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse(window, cx);
                                })),
                        ),
                )
                .hug_label(),
            )
            .when_some(plaintext_path, |el, target_path| {
                el.child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.danger)
                        .child(
                            div()
                                .text_color(p.danger)
                                .child(t!("transfer.conn_export.plaintext_warn").to_string()),
                        )
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("export-conn-plain-cancel")
                                        .small()
                                        .label(t!("transfer.conn_export.cancel_btn").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.phase = ExportConnPhase::Configuring;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("export-conn-plain-confirm")
                                        .small()
                                        .danger()
                                        .label(
                                            t!("transfer.conn_export.plaintext_confirm")
                                                .to_string(),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.check_overwrite_and_run(
                                                target_path.clone(),
                                                ExportSecretMode::PlaintextConfirmed,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            .when_some(overwrite_state, |el, (existing, mode)| {
                let display = existing.to_string_lossy().into_owned();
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
                                    Button::new("export-conn-overwrite-cancel")
                                        .small()
                                        .label(t!("transfer.conn_export.cancel_btn").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.phase = ExportConnPhase::Configuring;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("export-conn-overwrite-confirm")
                                        .small()
                                        .danger()
                                        .label(
                                            t!("transfer.dump_sql.overwrite_confirm").to_string(),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.execute_export(existing.clone(), mode.clone(), cx);
                                        })),
                                ),
                        ),
                )
            })
            .when_some(done_state, |el, (path, count, unreadable)| {
                let path_str = path.to_string_lossy().into_owned();
                let reveal_path = path;
                el.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.success)
                        .child(
                            truncated(
                                "export-conn-done",
                                t!("transfer.conn_export.done", count = count, path = path_str)
                                    .to_string(),
                            )
                            .text_color(p.success),
                        )
                        .when(unreadable > 0, |box_el| {
                            box_el.child(
                                div().text_color(p.icon_orange).child(
                                    t!("transfer.conn_export.unreadable_warn", count = unreadable)
                                        .to_string(),
                                ),
                            )
                        })
                        .child(
                            Button::new("export-conn-reveal")
                                .small()
                                .label(t!("transfer.conn_export.reveal").to_string())
                                .on_click(move |_, _, cx| cx.reveal_path(&reveal_path)),
                        ),
                )
            })
            .when_some(failed_msg, |el, err| {
                el.child(
                    truncated(
                        "export-conn-error",
                        t!("transfer.conn_export.failed", error = err).to_string(),
                    )
                    .text_color(p.danger),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("export-conn-close")
                            .label(t!("transfer.conn_export.close_btn").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("export-conn-start")
                            .primary()
                            .label(t!("transfer.conn_export.export_btn").to_string())
                            .disabled(!can_export)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.request_export(cx);
                            })),
                    ),
            )
    }
}
