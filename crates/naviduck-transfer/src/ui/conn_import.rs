//! "Import Connections" dialog for `.ndconn.json` (`F-CONN-017`) and Navicat `.ncx` (`F-CONN-018`).

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, SharedString, Styled as _, Subscription, Window,
    div,
};
use naviduck_app_state::actions::ReopenConnectionId;
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::connection::{ConnectionId, SecretField};
use naviduck_session::sessions::Sessions;
use naviduck_ui::skin::{FormRow, form_note, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::conn_bundle::{
    BundleError, ConflictResolution, ImportPreview, ImportedConnection, apply_import_plan,
    find_name_conflict, parse_bundle, unlock_bundle_secrets,
};
use crate::ncx::parse_ncx;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnreadablePolicy {
    ClearAndImport,
    SkipAffected,
}

#[derive(Clone, Debug)]
struct ConflictQueue {
    selected_items: Vec<ImportedConnection>,
    resolutions: Vec<Option<ConflictResolution>>,
    conflict_indices: Vec<usize>,
    cursor: usize,
    apply_all: bool,
}

#[derive(Clone, Debug)]
enum ImportPhase {
    ChooseFile,
    Preview,
    ResolveConflict(ConflictQueue),
    Done {
        imported: usize,
        replaced: usize,
        skipped: usize,
        open_replaced: Vec<(ConnectionId, String)>,
    },
}

/// Opens the "Import Connections" modal dialog (`540 × 440`, or `480 × 117` in conflict prompt).
pub fn open_import_connections_dialog(window: &mut Window, cx: &mut App) {
    open_import_connections_dialog_with_path(None, window, cx);
}

/// Opens the "Import Connections" dialog optionally pre-loading a file path (used by tests/snapshots).
pub fn open_import_connections_dialog_with_path(
    prefill_path: Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| ImportConnectionsDialog::new(prefill_path, window, cx));
    let watch = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let is_conflict = matches!(watch.read(cx).phase, ImportPhase::ResolveConflict(_));
        let width = if is_conflict {
            tokens::transfer::IMPORT_CONFLICT_WIDTH
        } else {
            tokens::transfer::IMPORT_CONN_WIDTH
        };
        let title = if is_conflict {
            t!("transfer.conn_import.conflict_title").to_string()
        } else {
            t!("transfer.conn_import.title").to_string()
        };
        dialog
            .w(width.to_pixels(window.rem_size()))
            .title(title)
            .child(view.clone())
    });
}

pub(crate) struct ImportConnectionsDialog {
    path_input: Entity<InputState>,
    passphrase_input: Entity<InputState>,
    master_input: Entity<InputState>,
    passphrase_needed: bool,
    master_error: Option<SharedString>,
    error: Option<SharedString>,
    preview: Option<ImportPreview>,
    selected: HashSet<usize>,
    unreadable_policy: Option<UnreadablePolicy>,
    phase: ImportPhase,
    _subs: Vec<Subscription>,
}

impl ImportConnectionsDialog {
    fn new(prefill_path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = prefill_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial)
                .placeholder(t!("transfer.conn_import.file_placeholder").to_string())
        });
        let passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t!("transfer.conn_import.passphrase_optional").to_string())
        });
        let master_input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let _subs = vec![
            cx.observe(&path_input, |_, _, cx| cx.notify()),
            cx.observe(&passphrase_input, |_, _, cx| cx.notify()),
        ];

        let mut this = Self {
            path_input,
            passphrase_input,
            master_input,
            passphrase_needed: false,
            master_error: None,
            error: None,
            preview: None,
            selected: HashSet::new(),
            unreadable_policy: None,
            phase: ImportPhase::ChooseFile,
            _subs,
        };
        if prefill_path.is_some() {
            this.load_file(cx);
        }
        this
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("transfer.conn_import.file").to_string().into()),
        });
        let input = self.path_input.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.first()
            {
                let text = path.to_string_lossy().into_owned();
                let _ = input.update_in(cx, |s, window, cx| s.set_value(text, window, cx));
                let _ = this.update(cx, |this, cx| this.load_file(cx));
            }
        })
        .detach();
    }

    fn load_file(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.passphrase_needed = false;
        self.unreadable_policy = None;
        let path_text = self.path_input.read(cx).value().trim().to_string();
        if path_text.is_empty() {
            return;
        }
        let path = PathBuf::from(&path_text);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(err) => {
                self.error = Some(err.to_string().into());
                cx.notify();
                return;
            }
        };

        let pass_raw = self.passphrase_input.read(cx).value().to_string();
        let passphrase = (!pass_raw.is_empty()).then_some(pass_raw.as_str());

        let is_ncx = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ncx"))
            || bytes
                .iter()
                .find(|b| !b.is_ascii_whitespace())
                .is_some_and(|&b| b == b'<');

        if is_ncx {
            match parse_ncx(&bytes, passphrase) {
                Ok(preview) => {
                    self.selected = (0..preview.items.len()).collect();
                    self.preview = Some(preview);
                    self.phase = ImportPhase::Preview;
                }
                Err(err) => {
                    self.preview = None;
                    self.phase = ImportPhase::ChooseFile;
                    self.error = Some(err.to_string().into());
                }
            }
        } else {
            match parse_bundle(&bytes) {
                Ok(bundle) => match unlock_bundle_secrets(&bundle, passphrase) {
                    Ok(preview) => {
                        self.selected = (0..preview.items.len()).collect();
                        self.preview = Some(preview);
                        self.phase = ImportPhase::Preview;
                    }
                    Err(BundleError::PassphraseRequired) => {
                        self.passphrase_needed = true;
                        self.phase = ImportPhase::ChooseFile;
                        self.error = Some(
                            t!("transfer.conn_import.passphrase_needed")
                                .to_string()
                                .into(),
                        );
                    }
                    Err(err) => {
                        self.passphrase_needed = matches!(err, BundleError::WrongPassphrase);
                        self.phase = ImportPhase::ChooseFile;
                        self.error = Some(err.to_string().into());
                    }
                },
                Err(err) => {
                    self.preview = None;
                    self.phase = ImportPhase::ChooseFile;
                    self.error = Some(err.to_string().into());
                }
            }
        }
        cx.notify();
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

    fn selected_unreadable_names(&self) -> Vec<String> {
        let Some(preview) = &self.preview else {
            return Vec::new();
        };
        preview
            .items
            .iter()
            .enumerate()
            .filter(|(ix, item)| {
                self.selected.contains(ix) && !item.unreadable_secret_fields.is_empty()
            })
            .map(|(_, item)| item.connection.name.clone())
            .collect()
    }

    fn begin_import(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let Some(preview) = self.preview.clone() else {
            return;
        };
        let unreadable_names = self.selected_unreadable_names();
        if !unreadable_names.is_empty() && self.unreadable_policy.is_none() {
            return;
        }
        if ConnectionStore::global(cx).read(cx).is_locked() {
            return;
        }

        let mut chosen: Vec<ImportedConnection> = Vec::new();
        for (ix, mut item) in preview.items.into_iter().enumerate() {
            if !self.selected.contains(&ix) {
                continue;
            }
            if !item.unreadable_secret_fields.is_empty() {
                match self.unreadable_policy {
                    Some(UnreadablePolicy::SkipAffected) => continue,
                    Some(UnreadablePolicy::ClearAndImport) => {
                        for (p_ix, profile) in item.connection.profiles.iter_mut().enumerate() {
                            for (f_ix, field) in SecretField::ALL.into_iter().enumerate() {
                                let has_plain = item
                                    .profile_secrets
                                    .get(p_ix)
                                    .and_then(|arr| arr[f_ix].as_deref())
                                    .is_some_and(|s| !s.is_empty());
                                if !has_plain {
                                    *field.slot_mut(profile) = None;
                                    *field.saved_mut(profile) = false;
                                }
                            }
                        }
                        item.unreadable_secret_fields.clear();
                    }
                    None => return,
                }
            }
            chosen.push(item);
        }

        if chosen.is_empty() {
            self.phase = ImportPhase::Done {
                imported: 0,
                replaced: 0,
                skipped: self.selected.len(),
                open_replaced: Vec::new(),
            };
            cx.notify();
            return;
        }

        let conflict_indices: Vec<usize> = {
            let store = ConnectionStore::global(cx).read(cx);
            chosen
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    find_name_conflict(
                        store.groups(),
                        store.connections(),
                        &item.group_path,
                        &item.connection.name,
                    )
                    .is_some()
                })
                .map(|(i, _)| i)
                .collect()
        };

        if conflict_indices.is_empty() {
            let resolutions = vec![ConflictResolution::KeepBoth; chosen.len()];
            self.commit_import(&chosen, &resolutions, cx);
        } else {
            let len = chosen.len();
            self.phase = ImportPhase::ResolveConflict(ConflictQueue {
                selected_items: chosen,
                resolutions: vec![None; len],
                conflict_indices,
                cursor: 0,
                apply_all: false,
            });
            cx.notify();
        }
    }

    fn answer_conflict(&mut self, choice: ConflictResolution, cx: &mut Context<Self>) {
        let ImportPhase::ResolveConflict(mut queue) =
            std::mem::replace(&mut self.phase, ImportPhase::Preview)
        else {
            return;
        };
        if queue.apply_all {
            for &idx in &queue.conflict_indices[queue.cursor..] {
                queue.resolutions[idx] = Some(choice);
            }
            queue.cursor = queue.conflict_indices.len();
        } else if let Some(&idx) = queue.conflict_indices.get(queue.cursor) {
            queue.resolutions[idx] = Some(choice);
            queue.cursor += 1;
        }

        if queue.cursor >= queue.conflict_indices.len() {
            let resolutions: Vec<ConflictResolution> = queue
                .resolutions
                .into_iter()
                .map(|r| r.unwrap_or(ConflictResolution::KeepBoth))
                .collect();
            self.commit_import(&queue.selected_items, &resolutions, cx);
        } else {
            self.phase = ImportPhase::ResolveConflict(queue);
            cx.notify();
        }
    }

    fn commit_import(
        &mut self,
        items: &[ImportedConnection],
        resolutions: &[ConflictResolution],
        cx: &mut Context<Self>,
    ) {
        let store = ConnectionStore::global(cx);
        let needs_key = items.iter().any(|item| {
            item.profile_secrets.iter().any(|p| {
                p.iter()
                    .any(|v| v.as_deref().is_some_and(|s| !s.is_empty()))
            })
        });
        let local_key = if needs_key {
            match store.update(cx, |s, _| s.key()) {
                Ok(k) => Some(k),
                Err(err) => {
                    self.error = Some(err.localized_message().into());
                    self.phase = ImportPhase::Preview;
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };

        let existing_file = store.read(cx).file().clone();
        let applied = match apply_import_plan(
            &existing_file.groups,
            &existing_file.connections,
            items,
            resolutions,
            local_key.as_ref(),
        ) {
            Ok(res) => res,
            Err(err) => {
                self.error = Some(err.to_string().into());
                self.phase = ImportPhase::Preview;
                cx.notify();
                return;
            }
        };

        let mut candidate = existing_file;
        candidate.groups = applied.groups;
        candidate.connections = applied.connections;

        if let Err(err) = store.update(cx, |s, cx| s.replace_file(candidate, cx)) {
            self.error = Some(err.localized_message().into());
            self.phase = ImportPhase::Preview;
            cx.notify();
            return;
        }

        let open_replaced: Vec<(ConnectionId, String)> = {
            let sessions = Sessions::global(cx).read(cx);
            let s = store.read(cx);
            applied
                .replaced_ids
                .into_iter()
                .filter(|id| sessions.state(id).is_open())
                .map(|id| {
                    let name = s
                        .get(&id)
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| id.clone());
                    (id, name)
                })
                .collect()
        };

        self.phase = ImportPhase::Done {
            imported: applied.imported_count,
            replaced: applied.replaced_count,
            skipped: applied.skipped_count,
            open_replaced,
        };
        cx.notify();
    }
}

impl Render for ImportConnectionsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);

        if let ImportPhase::ResolveConflict(queue) = &self.phase {
            let conflict_item_idx = queue.conflict_indices[queue.cursor];
            let conflict_name = queue.selected_items[conflict_item_idx]
                .connection
                .name
                .clone();
            let apply_all = queue.apply_all;
            return v_flex()
                .w_full()
                .min_w_0()
                .gap(tokens::form::ROW_GAP.rems())
                .child(div().text_color(p.label).child(
                    t!("transfer.conn_import.conflict_body", name = conflict_name).to_string(),
                ))
                .child(
                    Checkbox::new("import-conflict-apply-all")
                        .label(t!("transfer.conn_import.conflict_apply_all").to_string())
                        .checked(apply_all)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            if let ImportPhase::ResolveConflict(ref mut q) = this.phase {
                                q.apply_all = *on;
                                cx.notify();
                            }
                        })),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .pt_2()
                        .child(
                            Button::new("import-conflict-cancel")
                                .small()
                                .label(t!("transfer.conn_import.cancel_btn").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.phase = ImportPhase::Preview;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("import-conflict-skip")
                                .small()
                                .label(t!("transfer.conn_import.conflict_skip").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.answer_conflict(ConflictResolution::Skip, cx);
                                })),
                        )
                        .child(
                            Button::new("import-conflict-keep-both")
                                .small()
                                .label(t!("transfer.conn_import.conflict_keep_both").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.answer_conflict(ConflictResolution::KeepBoth, cx);
                                })),
                        )
                        .child(
                            Button::new("import-conflict-replace")
                                .small()
                                .primary()
                                .label(t!("transfer.conn_import.conflict_replace").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.answer_conflict(ConflictResolution::Replace, cx);
                                })),
                        ),
                )
                .into_any_element();
        }

        let is_locked = ConnectionStore::global(cx).read(cx).is_locked();
        let has_path = !self.path_input.read(cx).value().trim().is_empty();
        let unreadable_names = self.selected_unreadable_names();
        let needs_unreadable_choice =
            !unreadable_names.is_empty() && self.unreadable_policy.is_none();
        let can_import = matches!(self.phase, ImportPhase::Preview)
            && !self.selected.is_empty()
            && !needs_unreadable_choice
            && !is_locked;

        let done_state = match &self.phase {
            ImportPhase::Done {
                imported,
                replaced,
                skipped,
                open_replaced,
            } => Some((*imported, *replaced, *skipped, open_replaced.clone())),
            _ => None,
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                FormRow::new(
                    t!("transfer.conn_import.file").to_string(),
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
                            Button::new("import-conn-browse")
                                .small()
                                .label(t!("transfer.conn_import.browse").to_string())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse(window, cx);
                                })),
                        )
                        .child(
                            Button::new("import-conn-load")
                                .small()
                                .primary()
                                .disabled(!has_path)
                                .label(t!("transfer.conn_import.load_btn").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.load_file(cx);
                                })),
                        ),
                )
                .hug_label(),
            )
            .when(
                self.passphrase_needed
                    || !unreadable_names.is_empty()
                    || matches!(self.phase, ImportPhase::ChooseFile),
                |el| {
                    el.child(
                        FormRow::new(
                            t!("transfer.conn_import.passphrase").to_string(),
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.passphrase_input).small()),
                                )
                                .when(!unreadable_names.is_empty(), |row| {
                                    row.child(
                                        Button::new("import-conn-retry-decrypt")
                                            .small()
                                            .label(
                                                t!("transfer.conn_import.retry_decrypt")
                                                    .to_string(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.load_file(cx);
                                            })),
                                    )
                                }),
                        )
                        .hug_label(),
                    )
                },
            )
            .when_some(self.error.clone(), |el, err| {
                el.child(
                    div()
                        .w_full()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.danger)
                        .text_color(p.danger)
                        .child(err),
                )
            })
            .when_some(
                self.preview
                    .as_ref()
                    .filter(|_| matches!(self.phase, ImportPhase::Preview))
                    .cloned(),
                |el, preview| {
                    let ready_count = preview.items.len();
                    let skipped_count = preview.skipped.len();
                    el.child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(heading(
                                t!(
                                    "transfer.conn_import.summary",
                                    source = preview.source_label,
                                    ready = ready_count,
                                    skipped = skipped_count
                                )
                                .to_string(),
                            ))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("import-conn-select-all")
                                            .small()
                                            .label(
                                                t!("transfer.conn_import.select_all").to_string(),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected = (0..ready_count).collect();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("import-conn-deselect-all")
                                            .small()
                                            .label(
                                                t!("transfer.conn_import.deselect_all").to_string(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected.clear();
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("import-conn-list")
                            .w_full()
                            .h(tokens::transfer::LIST_BOX_HEIGHT.rems())
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(p.separator)
                            .bg(p.control_bg)
                            .overflow_y_scrollbar()
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_1()
                                    .children(preview.items.iter().enumerate().map(|(ix, item)| {
                                        let checked = self.selected.contains(&ix);
                                        let name_label = if item.group_path.is_empty() {
                                            item.connection.name.clone()
                                        } else {
                                            format!(
                                                "{} / {}",
                                                item.group_path.join(" / "),
                                                item.connection.name
                                            )
                                        };
                                        let driver_badge = if item.connection.profiles.len() > 1 {
                                            format!(
                                                "{} · {}",
                                                item.connection.driver,
                                                t!(
                                                    "transfer.conn_import.profiles_badge",
                                                    count = item.connection.profiles.len()
                                                )
                                            )
                                        } else {
                                            item.connection.driver.clone()
                                        };
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        Checkbox::new(("import-conn-item", ix))
                                                            .checked(checked)
                                                            .on_click(cx.listener(
                                                                move |this, on: &bool, _, cx| {
                                                                    if *on {
                                                                        this.selected.insert(ix);
                                                                    } else {
                                                                        this.selected.remove(&ix);
                                                                    }
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        div().flex_1().min_w_0().child(
                                                            truncated(
                                                                ("import-conn-name", ix),
                                                                name_label,
                                                            )
                                                            .text_color(p.label),
                                                        ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .text_color(p.label_secondary)
                                                            .child(driver_badge),
                                                    ),
                                            )
                                            .children(item.warnings.iter().enumerate().map(
                                                |(w_ix, warn)| {
                                                    div().w_full().min_w_0().pl_6().child(
                                                        truncated(
                                                            ("import-conn-warn", ix * 32 + w_ix),
                                                            warn.clone(),
                                                        )
                                                        .text_color(p.icon_orange),
                                                    )
                                                },
                                            ))
                                    }))
                                    .children(preview.skipped.iter().enumerate().map(
                                        |(s_ix, s)| {
                                            div().w_full().min_w_0().child(
                                                truncated(
                                                    ("import-conn-skip", s_ix),
                                                    t!(
                                                        "transfer.conn_import.skipped_label",
                                                        name = s.name,
                                                        reason = s.reason
                                                    )
                                                    .to_string(),
                                                )
                                                .text_color(p.danger),
                                            )
                                        },
                                    ))
                                    .children(preview.warnings.iter().enumerate().map(
                                        |(g_ix, w)| {
                                            div().w_full().min_w_0().child(
                                                truncated(("import-conn-gwarn", g_ix), w.clone())
                                                    .text_color(p.icon_orange),
                                            )
                                        },
                                    )),
                            ),
                    )
                    .when(!unreadable_names.is_empty(), |el| {
                        let names = unreadable_names.join(", ");
                        let count = unreadable_names.len();
                        el.child(
                            v_flex()
                                .w_full()
                                .gap_2()
                                .p_2()
                                .rounded_md()
                                .border_1()
                                .border_color(p.danger)
                                .child(
                                    div().text_color(p.danger).child(
                                        t!(
                                            "transfer.conn_import.unreadable_title",
                                            count = count,
                                            names = names
                                        )
                                        .to_string(),
                                    ),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(
                                            Button::new("import-unreadable-clear")
                                                .small()
                                                .when(
                                                    self.unreadable_policy
                                                        == Some(UnreadablePolicy::ClearAndImport),
                                                    |b| b.primary(),
                                                )
                                                .label(
                                                    t!("transfer.conn_import.unreadable_clear")
                                                        .to_string(),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.unreadable_policy =
                                                        Some(UnreadablePolicy::ClearAndImport);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("import-unreadable-skip")
                                                .small()
                                                .when(
                                                    self.unreadable_policy
                                                        == Some(UnreadablePolicy::SkipAffected),
                                                    |b| b.primary(),
                                                )
                                                .label(
                                                    t!("transfer.conn_import.unreadable_skip")
                                                        .to_string(),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.unreadable_policy =
                                                        Some(UnreadablePolicy::SkipAffected);
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                    })
                    .when(is_locked, |el| {
                        el.child(
                            v_flex()
                                .w_full()
                                .gap_2()
                                .p_2()
                                .rounded_md()
                                .border_1()
                                .border_color(p.icon_orange)
                                .child(
                                    div().text_color(p.icon_orange).child(
                                        t!("transfer.conn_import.locked_notice").to_string(),
                                    ),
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
                                            Button::new("import-conn-unlock")
                                                .small()
                                                .primary()
                                                .label(
                                                    t!("transfer.conn_export.unlock_btn")
                                                        .to_string(),
                                                )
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
                },
            )
            .when_some(
                done_state,
                |el, (imported, replaced, skipped, open_replaced)| {
                    let open_names: String = open_replaced
                        .iter()
                        .map(|(_, n)| n.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let reopen_ids: Vec<ConnectionId> =
                        open_replaced.iter().map(|(id, _)| id.clone()).collect();
                    el.child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(p.success)
                            .child(
                                div().text_color(p.success).child(
                                    t!(
                                        "transfer.conn_import.done",
                                        imported = imported,
                                        replaced = replaced,
                                        skipped = skipped
                                    )
                                    .to_string(),
                                ),
                            )
                            .when(!reopen_ids.is_empty(), |box_el| {
                                box_el
                                    .child(
                                        div().text_color(p.icon_orange).child(
                                            t!(
                                                "transfer.conn_import.reopen_notice",
                                                names = open_names
                                            )
                                            .to_string(),
                                        ),
                                    )
                                    .child(
                                        Button::new("import-conn-reopen")
                                            .small()
                                            .primary()
                                            .label(
                                                t!("transfer.conn_import.reopen_now").to_string(),
                                            )
                                            .on_click(move |_, window, cx| {
                                                window.close_dialog(cx);
                                                for id in &reopen_ids {
                                                    window.dispatch_action(
                                                        Box::new(ReopenConnectionId::new(
                                                            id.clone(),
                                                        )),
                                                        cx,
                                                    );
                                                }
                                            }),
                                    )
                            }),
                    )
                },
            )
            .when(
                matches!(self.phase, ImportPhase::ChooseFile) && self.error.is_none(),
                |el| {
                    el.child(form_note(
                        t!("transfer.conn_import.file_placeholder").to_string(),
                        cx,
                    ))
                },
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("import-conn-close")
                            .label(t!("transfer.conn_import.close_btn").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .when(matches!(self.phase, ImportPhase::Preview), |row| {
                        row.child(
                            Button::new("import-conn-start")
                                .primary()
                                .label(t!("transfer.conn_import.import_btn").to_string())
                                .disabled(!can_import)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.begin_import(cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    }
}
