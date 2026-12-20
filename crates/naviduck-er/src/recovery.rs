//! Model workspace auto recovery (`F-PREF-008`, 70-models-er.md §14):
//! modified workspaces (including open project tabs and current selection) are atomically
//! written to `config_dir()/autosave/models/<workspace_id>.nmodel` at the configured interval
//! and flushed once on normal quit. On startup, snapshots newer than their source `.nmodel`
//! file are offered for recovery in an editable dirty state; saving clears the autosave file.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div,
};
use naviduck_app_state::settings::Settings;
use naviduck_model::paths::{config_dir, write_atomic};
use naviduck_ui::skin::{heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::document::store::load_workspace;
use crate::document::{AutosaveMeta, AutosaveTabRef, NMODEL_VERSION, WorkspaceDoc};
use crate::workspace::{ModelWorkspacePanel, WorkspaceItemRef, open_workspace_panels};

pub fn autosave_dir() -> PathBuf {
    config_dir().join("autosave").join("models")
}

pub fn autosave_path_in(dir: &Path, id: Uuid) -> PathBuf {
    dir.join(format!("{id}.nmodel"))
}

pub fn autosave_path(id: Uuid) -> PathBuf {
    autosave_path_in(&autosave_dir(), id)
}

pub fn write_snapshot(doc: &WorkspaceDoc) {
    let _ = write_snapshot_in(&autosave_dir(), doc);
}

pub fn write_snapshot_in(dir: &Path, doc: &WorkspaceDoc) -> std::io::Result<()> {
    let mut snapshot = doc.clone();
    snapshot.version = NMODEL_VERSION;
    let json = serde_json::to_vec_pretty(&snapshot).map_err(std::io::Error::other)?;
    write_atomic(&autosave_path_in(dir, doc.id), &json)
}

pub fn forget(id: Uuid) {
    forget_in(&autosave_dir(), id);
}

pub fn forget_in(dir: &Path, id: Uuid) {
    let _ = std::fs::remove_file(autosave_path_in(dir, id));
}

fn file_modified_ms(path: &Path) -> Option<i64> {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
}

fn formatted_now() -> (String, i64) {
    let t = jiff::Zoned::now();
    let label = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year(),
        t.month(),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    );
    let ms = jiff::Timestamp::now().as_millisecond();
    (label, ms)
}

fn to_tab_ref(item: WorkspaceItemRef) -> AutosaveTabRef {
    match item {
        WorkspaceItemRef::Model(id) => AutosaveTabRef::Model(id),
        WorkspaceItemRef::Diagram(id) => AutosaveTabRef::Diagram(id),
        WorkspaceItemRef::Dictionary(id) => AutosaveTabRef::Dictionary(id),
    }
}

pub(crate) fn from_tab_ref(item: AutosaveTabRef) -> WorkspaceItemRef {
    match item {
        AutosaveTabRef::Model(id) => WorkspaceItemRef::Model(id),
        AutosaveTabRef::Diagram(id) => WorkspaceItemRef::Diagram(id),
        AutosaveTabRef::Dictionary(id) => WorkspaceItemRef::Dictionary(id),
    }
}

/// Captures the live workspace document plus open inner tabs and selection for autosave.
pub fn capture_panel_snapshot(
    panel: &ModelWorkspacePanel,
    on_quit: bool,
    cx: &App,
) -> WorkspaceDoc {
    let store = panel.store.read(cx);
    let mut doc = store.doc.clone();
    let (saved_at, saved_at_ms) = formatted_now();
    let (open_tabs, active_tab, selected) = panel.autosave_view_state();
    doc.autosave = Some(AutosaveMeta {
        source_path: store.path.clone(),
        is_external: store.is_external,
        on_quit,
        saved_at,
        saved_at_ms,
        open_tabs: open_tabs.into_iter().map(to_tab_ref).collect(),
        active_tab,
        selected: selected.map(to_tab_ref),
    });
    doc
}

/// Returns recoverable autosave snapshots that are newer than their corresponding `.nmodel` file.
/// Stale autosaves (where the `.nmodel` file on disk is newer) are removed cleanly.
pub fn pending_recoveries() -> Vec<WorkspaceDoc> {
    pending_recoveries_in(&autosave_dir())
}

pub fn pending_recoveries_in(dir: &Path) -> Vec<WorkspaceDoc> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("nmodel") {
            continue;
        }
        let Ok(doc) = load_workspace(&path) else {
            continue;
        };
        let snap_ms = doc
            .autosave
            .as_ref()
            .map(|m| m.saved_at_ms)
            .filter(|&ms| ms > 0)
            .or_else(|| file_modified_ms(&path))
            .unwrap_or(0);
        if let Some(src_path) = doc
            .autosave
            .as_ref()
            .and_then(|m| m.source_path.as_ref())
            .filter(|p| p.exists())
            && let Some(src_ms) = file_modified_ms(src_path)
            && src_ms > snap_ms
        {
            forget_in(dir, doc.id);
            continue;
        }
        out.push(doc);
    }
    out.sort_by(|a, b| {
        let sa = a
            .autosave
            .as_ref()
            .map(|m| m.saved_at.as_str())
            .unwrap_or("");
        let sb = b
            .autosave
            .as_ref()
            .map(|m| m.saved_at.as_str())
            .unwrap_or("");
        sa.cmp(sb)
    });
    out
}

/// Starts the background autosave loop for modified model workspaces.
pub(crate) fn init(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let secs = cx.update(|cx| {
                cx.try_global::<Settings>()
                    .map(|s| s.model_autosave_secs)
                    .unwrap_or(Some(30))
            });
            cx.background_executor()
                .timer(Duration::from_secs(secs.unwrap_or(15).max(5) as u64))
                .await;
            let current_secs = cx.update(|cx| {
                cx.try_global::<Settings>()
                    .map(|s| s.model_autosave_secs)
                    .unwrap_or(Some(30))
            });
            if current_secs.is_none() {
                continue;
            }
            cx.update(|cx| {
                for panel in open_workspace_panels(cx) {
                    let p = panel.read(cx);
                    if p.store.read(cx).dirty {
                        let snap = capture_panel_snapshot(p, false, cx);
                        write_snapshot(&snap);
                    }
                }
            });
        }
    })
    .detach();
}

/// Normal quit: dirty workspaces are flushed once (when autosave is enabled); clean ones are cleared.
pub fn flush_on_quit(cx: &mut App) {
    let enabled = cx
        .try_global::<Settings>()
        .is_none_or(|s| s.model_autosave_secs.is_some());
    for panel in open_workspace_panels(cx) {
        let p = panel.read(cx);
        let store = p.store.read(cx);
        if store.dirty && enabled {
            let snap = capture_panel_snapshot(p, true, cx);
            write_snapshot(&snap);
        } else if !store.dirty {
            forget(store.doc.id);
        }
    }
}

type OpenWorkspaceFn = Rc<dyn Fn(Entity<ModelWorkspacePanel>, &mut Window, &mut App)>;

/// At startup, offers any model workspace autosave snapshots newer than their saved `.nmodel`
/// file in an editable recovery dialog.
pub fn check(
    window: &mut Window,
    cx: &mut App,
    open: impl Fn(Entity<ModelWorkspacePanel>, &mut Window, &mut App) + 'static,
) {
    let offered = pending_recoveries();
    if offered.is_empty() {
        return;
    }
    let checked = vec![true; offered.len()];
    let view = cx.new(|_| ModelRecoverDialog {
        entries: offered,
        checked,
        open: Rc::new(open),
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(tokens::query::RECOVERY_WIDTH.to_pixels(window.rem_size()))
            .close_button(false)
            .keyboard(false)
            .child(view.clone())
    });
}

struct ModelRecoverDialog {
    entries: Vec<WorkspaceDoc>,
    checked: Vec<bool>,
    open: OpenWorkspaceFn,
}

impl ModelRecoverDialog {
    fn ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        for (doc, on) in self.entries.iter().zip(&self.checked) {
            if !*on {
                forget(doc.id);
                continue;
            }
            let panel = ModelWorkspacePanel::restore_from_autosave(doc.clone(), window, cx);
            (self.open)(panel, window, cx);
        }
    }

    fn entry_label(doc: &WorkspaceDoc) -> String {
        match doc.autosave.as_ref().and_then(|m| m.source_path.as_ref()) {
            Some(p) => format!("{} ({})", doc.name, p.display()),
            None => doc.name.clone(),
        }
    }

    fn entry_time(doc: &WorkspaceDoc) -> String {
        doc.autosave
            .as_ref()
            .map(|m| m.saved_at.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| doc.updated_at.clone())
    }
}

impl Render for ModelRecoverDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let height = tokens::query::RECOVERY_HEIGHT.to_pixels(window.rem_size());
        v_flex()
            .id("er-recover-dialog")
            .h(height * 0.8)
            .gap(tokens::form::ROW_GAP.rems())
            .child(heading(t!("er.recovery.title").to_string()))
            .child(
                h_flex()
                    .h(tokens::list::HEADER_HEIGHT.rems())
                    .border_b_1()
                    .border_color(p.separator)
                    .child(div().w(tokens::form::LIST_BUTTON_WIDTH.rems()))
                    .child(
                        div()
                            .w(tokens::list::NAME_COLUMN_WIDTH.rems())
                            .px_2()
                            .child(t!("er.recovery.col_time").to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px_2()
                            .child(t!("er.recovery.col_name").to_string()),
                    ),
            )
            .child(
                v_flex()
                    .id("er-recover-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(self.entries.iter().enumerate().map(|(ix, doc)| {
                        h_flex()
                            .h(tokens::list::ROW_HEIGHT.rems())
                            .when(ix % 2 == 1, |d| d.bg(p.row_alt))
                            .child(
                                div().w(tokens::form::LIST_BUTTON_WIDTH.rems()).child(
                                    Checkbox::new(("er-recover-check", ix))
                                        .checked(self.checked[ix])
                                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                            this.checked[ix] = *on;
                                            cx.notify();
                                        })),
                                ),
                            )
                            .child(
                                div()
                                    .w(tokens::list::NAME_COLUMN_WIDTH.rems())
                                    .px_2()
                                    .child(Self::entry_time(doc)),
                            )
                            .child(
                                truncated(("er-recover-name", ix), Self::entry_label(doc))
                                    .flex_1()
                                    .px_2(),
                            )
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("er-recover-all")
                            .label(t!("er.dictionary.select_all").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checked.iter_mut().for_each(|c| *c = true);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("er-recover-none")
                            .label(t!("er.dictionary.deselect_all").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checked.iter_mut().for_each(|c| *c = false);
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("er-recover-cancel")
                            .label(t!("er.workspace.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("er-recover-ok")
                            .primary()
                            .label(t!("er.workspace.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.ok(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::store::save_workspace;

    #[test]
    fn snapshot_round_trips_and_skips_stale_autosave_when_source_file_is_newer() {
        let dir =
            std::env::temp_dir().join(format!("naviduck-er-autosave-{}", Uuid::new_v4().simple()));
        let auto_dir = dir.join("autosave");
        std::fs::create_dir_all(&auto_dir).unwrap();

        let src_path = dir.join("sales.nmodel");
        let mut src_doc = WorkspaceDoc::new("Sales");
        save_workspace(&src_path, &mut src_doc).unwrap();
        let src_ms = file_modified_ms(&src_path).unwrap();

        // Snapshot older than source file should be ignored and pruned.
        let mut stale = src_doc.clone();
        stale.name = "Sales (stale)".into();
        stale.autosave = Some(AutosaveMeta {
            source_path: Some(src_path.clone()),
            is_external: true,
            on_quit: false,
            saved_at: "2026-01-01 00:00:00".into(),
            saved_at_ms: src_ms.saturating_sub(5_000),
            open_tabs: Vec::new(),
            active_tab: 0,
            selected: None,
        });
        write_snapshot_in(&auto_dir, &stale).unwrap();
        assert!(pending_recoveries_in(&auto_dir).is_empty());
        assert!(!autosave_path_in(&auto_dir, src_doc.id).exists());

        // Snapshot newer than source file is offered for recovery.
        let mut fresh = src_doc.clone();
        fresh.name = "Sales (edited)".into();
        fresh.autosave = Some(AutosaveMeta {
            source_path: Some(src_path),
            is_external: true,
            on_quit: false,
            saved_at: "2026-12-20 12:00:00".into(),
            saved_at_ms: src_ms + 5_000,
            open_tabs: vec![AutosaveTabRef::Model(Uuid::new_v4())],
            active_tab: 1,
            selected: None,
        });
        write_snapshot_in(&auto_dir, &fresh).unwrap();
        let recovered = pending_recoveries_in(&auto_dir);
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].name, "Sales (edited)");
        assert_eq!(recovered[0].autosave.as_ref().unwrap().open_tabs.len(), 1);

        forget_in(&auto_dir, src_doc.id);
        assert!(pending_recoveries_in(&auto_dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
