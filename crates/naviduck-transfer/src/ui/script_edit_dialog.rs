//! Reusable M8 Deployment Script Editing dialog (`SynchronizationSQLEditingPanel`,
//! `754 × 561`, `80-data-transfer-sync.md` §6.6 / §8.1).

use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div,
};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::deploy::DeployStatement;
use crate::ui::bridge::{clamped_body_height, clamped_width};
use crate::ui::xfer_window::action_dialog_footer;

/// Opens the `SynchronizationSQLEditingPanel` modal dialog to enable/disable, reorder, or edit
/// individual SQL deployment statements.
pub(crate) fn open_script_edit_dialog(
    statements: Vec<DeployStatement>,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(Vec<DeployStatement>, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|cx| ScriptEditDialog::new(statements, window, cx, on_apply));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(tokens::transfer::SCRIPT_EDIT_WIDTH, window))
            .title(t!("transfer.xfer.deploy.edit").to_string())
            .child(view.clone())
    });
}

type OnApplyStatements = Arc<dyn Fn(Vec<DeployStatement>, &mut Window, &mut App) + 'static>;

struct ScriptEditItem {
    stmt: DeployStatement,
    original_sql: String,
}

struct ScriptEditDialog {
    items: Vec<ScriptEditItem>,
    selected_idx: Option<usize>,
    sql_editor: Entity<EditorState>,
    syncing_editor: bool,
    on_apply: OnApplyStatements,
    _sub: Subscription,
}

impl ScriptEditDialog {
    fn new(
        statements: Vec<DeployStatement>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_apply: impl Fn(Vec<DeployStatement>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let items: Vec<ScriptEditItem> = statements
            .into_iter()
            .map(|stmt| {
                let original_sql = stmt.sql.clone();
                ScriptEditItem { stmt, original_sql }
            })
            .collect();
        let selected_idx = (!items.is_empty()).then_some(0);
        let initial_sql = items
            .first()
            .map(|i| i.stmt.sql.clone())
            .unwrap_or_default();
        let sql_editor = cx.new(|cx| EditorState::new(window, cx).language("sql"));
        sql_editor.update(cx, |s, cx| s.set_value(initial_sql, window, cx));

        let sub = cx.subscribe(&sql_editor, |this, ed, ev: &InputEvent, cx| {
            if this.syncing_editor || !matches!(ev, InputEvent::Change) {
                return;
            }
            if let Some(idx) = this.selected_idx
                && let Some(item) = this.items.get_mut(idx)
            {
                item.stmt.sql = ed.read(cx).value().to_string();
                cx.notify();
            }
        });

        Self {
            items,
            selected_idx,
            sql_editor,
            syncing_editor: false,
            on_apply: Arc::new(on_apply),
            _sub: sub,
        }
    }

    fn select_row(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_idx = Some(idx);
        let sql = self
            .items
            .get(idx)
            .map(|i| i.stmt.sql.clone())
            .unwrap_or_default();
        self.syncing_editor = true;
        self.sql_editor
            .update(cx, |s, cx| s.set_value(sql, window, cx));
        self.syncing_editor = false;
        cx.notify();
    }

    fn restore_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.selected_idx else {
            return;
        };
        if let Some(item) = self.items.get_mut(idx) {
            item.stmt.sql = item.original_sql.clone();
            let restored = item.stmt.sql.clone();
            self.syncing_editor = true;
            self.sql_editor
                .update(cx, |s, cx| s.set_value(restored, window, cx));
            self.syncing_editor = false;
            cx.notify();
        }
    }

    fn set_all(&mut self, enabled: bool, cx: &mut Context<Self>) {
        for item in &mut self.items {
            item.stmt.enabled = enabled;
        }
        cx.notify();
    }

    fn move_selected(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(idx) = self.selected_idx else {
            return;
        };
        let next = idx as isize + delta;
        if next < 0 || next as usize >= self.items.len() {
            return;
        }
        let next = next as usize;
        self.items.swap(idx, next);
        self.selected_idx = Some(next);
        cx.notify();
    }
}

impl Render for ScriptEditDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let list_h = clamped_body_height(tokens::transfer::SCRIPT_EDIT_HEIGHT, window) * 0.48;
        let can_up = self.selected_idx.is_some_and(|i| i > 0);
        let can_down = self.selected_idx.is_some_and(|i| i + 1 < self.items.len());
        let is_modified = self
            .selected_idx
            .and_then(|i| self.items.get(i))
            .is_some_and(|item| item.stmt.sql != item.original_sql);

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                h_flex()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(
                        Button::new("xfer-script-select-all")
                            .small()
                            .label(t!("transfer.xfer.deploy.select_all").to_string())
                            .on_click(cx.listener(|this, _, _, cx| this.set_all(true, cx))),
                    )
                    .child(
                        Button::new("xfer-script-deselect-all")
                            .small()
                            .label(t!("transfer.xfer.deploy.deselect_all").to_string())
                            .on_click(cx.listener(|this, _, _, cx| this.set_all(false, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("xfer-script-move-up")
                            .small()
                            .icon(lucide("arrow-up"))
                            .disabled(!can_up)
                            .label(t!("transfer.xfer.deploy.move_up").to_string())
                            .on_click(cx.listener(|this, _, _, cx| this.move_selected(-1, cx))),
                    )
                    .child(
                        Button::new("xfer-script-move-down")
                            .small()
                            .icon(lucide("arrow-down"))
                            .disabled(!can_down)
                            .label(t!("transfer.xfer.deploy.move_down").to_string())
                            .on_click(cx.listener(|this, _, _, cx| this.move_selected(1, cx))),
                    ),
            )
            .child(
                div()
                    .id("xfer-script-edit-list")
                    .flex()
                    .flex_col()
                    .h(list_h)
                    .w_full()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .overflow_y_scrollbar()
                    .children(self.items.iter().enumerate().map(|(idx, item)| {
                        let is_sel = self.selected_idx == Some(idx);
                        let row_bg = if is_sel {
                            p.row_selected
                        } else if idx % 2 == 1 {
                            p.row_alt
                        } else {
                            p.window_bg
                        };
                        let one_line = item
                            .stmt
                            .sql
                            .lines()
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        h_flex()
                            .id(("xfer-script-edit-row", idx))
                            .w_full()
                            .px(tokens::form::ROW_GAP.rems())
                            .py_1()
                            .gap(tokens::form::ROW_GAP.rems())
                            .items_center()
                            .bg(row_bg)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_row(idx, window, cx);
                            }))
                            .child(
                                Checkbox::new(("xfer-script-edit-chk", idx))
                                    .checked(item.stmt.enabled)
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        if let Some(it) = this.items.get_mut(idx) {
                                            it.stmt.enabled = *checked;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .w(tokens::transfer::DIFF_LINE_NUMBER_WIDTH.rems())
                                    .flex_shrink_0()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(format!("#{}", idx + 1)),
                            )
                            .child(
                                div()
                                    .w(tokens::form::LABEL_COLUMN.rems() * 1.3)
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .child(truncated(
                                        ("xfer-script-edit-lbl", idx),
                                        item.stmt.label.clone(),
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(truncated(("xfer-script-edit-sql", idx), one_line)),
                            )
                            .test_support()
                    })),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(
                                        t!("transfer.xfer.deploy.edit_selected_sql").to_string(),
                                    ),
                            )
                            .child(
                                Button::new("xfer-script-edit-restore")
                                    .xsmall()
                                    .ghost()
                                    .disabled(!is_modified)
                                    .label(t!("transfer.xfer.deploy.restore_original").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.restore_selected(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h(tokens::transfer::PREVIEW_HEIGHT.rems() * 0.75)
                            .w_full()
                            .border_1()
                            .border_color(p.separator)
                            .rounded_sm()
                            .child(Editor::new(&self.sql_editor).size_full()),
                    ),
            )
            .child(action_dialog_footer(vec![
                Button::new("xfer-script-edit-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("xfer-script-edit-ok")
                    .small()
                    .primary()
                    .label(t!("transfer.xfer.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        let out: Vec<DeployStatement> =
                            this.items.iter().map(|i| i.stmt.clone()).collect();
                        (this.on_apply)(out, window, cx);
                        window.close_dialog(cx);
                    }))
                    .into_any_element(),
            ]))
    }
}
