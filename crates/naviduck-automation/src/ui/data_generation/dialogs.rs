//! Modal sub-dialogs for Data Generation:
//! - Options (`DataGenerationOptionModule`, `590 × 600`)
//! - Table Generation Order (`DataGenerationTableGenerateOrderModule`, `480 × 270`)
//! - SQL Preview (`DataGenerationSQLPreviewDialog`, `600 × 400`)

use std::sync::Arc;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, EditorState, Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div,
};
use naviduck_automation_core::datagen::{TableGenerationSpec, compute_generation_order};
use naviduck_model::datagen::DataGenerationOptions;
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::ui::window_chrome::{action_dialog_footer, clamped_body_height, clamped_width};

/// Opens `DataGenerationOptionModule` (`590 × 600`).
pub(crate) fn open_datagen_options_dialog(
    initial: DataGenerationOptions,
    dialect: Option<&Arc<dyn Dialect>>,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(DataGenerationOptions, &mut Window, &mut App) + 'static,
) {
    let supports_extended = dialect
        .as_ref()
        .is_none_or(|d| d.features().supports_extended_insert);
    let supports_multi = dialect
        .as_ref()
        .is_some_and(|d| d.features().supports_multi_statement_batch);

    let view = cx.new(|cx| {
        DatagenOptionsDialog::new(
            initial,
            supports_extended,
            supports_multi,
            window,
            cx,
            on_apply,
        )
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::automation::DATAGEN_OPTION_WIDTH,
                window,
            ))
            .title(t!("automation.datagen.options_title").to_string())
            .child(view.clone())
    });
}

type OnApplyOptions = Arc<dyn Fn(DataGenerationOptions, &mut Window, &mut App) + 'static>;

struct DatagenOptionsDialog {
    opts: DataGenerationOptions,
    supports_extended: bool,
    supports_multi: bool,
    batch_input: Entity<InputState>,
    on_apply: OnApplyOptions,
}

impl DatagenOptionsDialog {
    fn new(
        mut opts: DataGenerationOptions,
        supports_extended: bool,
        supports_multi: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_apply: impl Fn(DataGenerationOptions, &mut Window, &mut App) + 'static,
    ) -> Self {
        if !supports_extended {
            opts.extended_insert = false;
        }
        if !supports_multi {
            opts.multiple_insert_statements = false;
        }
        let batch_input =
            cx.new(|cx| InputState::new(window, cx).default_value(opts.batch_size.to_string()));
        Self {
            opts,
            supports_extended,
            supports_multi,
            batch_input,
            on_apply: Arc::new(on_apply),
        }
    }

    fn apply_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parsed = self
            .batch_input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(self.opts.batch_size)
            .clamp(1, 10_000);
        self.opts.batch_size = parsed;
        (self.on_apply)(self.opts.clone(), window, cx);
        window.close_dialog(cx);
    }
}

impl Render for DatagenOptionsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body_h = clamped_body_height(tokens::automation::DATAGEN_OPTION_HEIGHT, window) * 0.72;
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                div()
                    .id("dg-options-scroll")
                    .max_h(body_h)
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .gap(tokens::form::ROW_GAP.rems())
                            .child(
                                Checkbox::new("dg-opt-continue")
                                    .checked(self.opts.continue_on_error)
                                    .label(
                                        t!("automation.datagen.opt_continue_on_error").to_string(),
                                    )
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.opts.continue_on_error = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("dg-opt-empty")
                                    .checked(self.opts.empty_tables)
                                    .label(t!("automation.datagen.opt_empty_tables").to_string())
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.opts.empty_tables = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("dg-opt-tx")
                                    .checked(self.opts.use_transaction)
                                    .label(t!("automation.datagen.opt_use_transaction").to_string())
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.opts.use_transaction = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("dg-opt-extended")
                                    .checked(self.opts.extended_insert)
                                    .disabled(!self.supports_extended)
                                    .label(t!("automation.datagen.opt_extended_insert").to_string())
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.opts.extended_insert = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("dg-opt-multi")
                                    .checked(self.opts.multiple_insert_statements)
                                    .disabled(!self.supports_multi)
                                    .label(t!("automation.datagen.opt_multiple_insert").to_string())
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.opts.multiple_insert_statements = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .child(
                                        div()
                                            .text_size(tokens::font::SIZE_BODY.rems())
                                            .text_color(p.label)
                                            .child(
                                                t!("automation.datagen.opt_batch_size").to_string(),
                                            ),
                                    )
                                    .child(
                                        Input::new(&self.batch_input)
                                            .small()
                                            .w(tokens::form::FIELD_WIDTH_SHORT.rems()),
                                    ),
                            ),
                    ),
            )
            .child(action_dialog_footer(vec![
                Button::new("dg-opt-cancel")
                    .small()
                    .label(t!("automation.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("dg-opt-ok")
                    .small()
                    .primary()
                    .label(t!("automation.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| this.apply_and_close(window, cx)))
                    .into_any_element(),
            ]))
    }
}

/// Opens `DataGenerationTableGenerateOrderModule` (`480 × 270`).
pub(crate) fn open_datagen_order_dialog(
    order: Vec<String>,
    specs: Vec<TableGenerationSpec>,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(Vec<String>, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|_| DatagenOrderDialog::new(order, specs, on_apply));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::automation::DATAGEN_ORDER_WIDTH,
                window,
            ))
            .title(t!("automation.datagen.order_title").to_string())
            .child(view.clone())
    });
}

type OnApplyOrder = Arc<dyn Fn(Vec<String>, &mut Window, &mut App) + 'static>;

struct DatagenOrderDialog {
    order: Vec<String>,
    specs: Vec<TableGenerationSpec>,
    cyclic_tables: Vec<String>,
    selected_idx: Option<usize>,
    on_apply: OnApplyOrder,
}

impl DatagenOrderDialog {
    fn new(
        order: Vec<String>,
        specs: Vec<TableGenerationSpec>,
        on_apply: impl Fn(Vec<String>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let (_, cyclic) = compute_generation_order(&specs);
        let selected_idx = (!order.is_empty()).then_some(0);
        Self {
            order,
            specs,
            cyclic_tables: cyclic,
            selected_idx,
            on_apply: Arc::new(on_apply),
        }
    }

    fn move_selected(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(idx) = self.selected_idx else {
            return;
        };
        let target = idx as isize + delta;
        if target < 0 || target >= self.order.len() as isize {
            return;
        }
        let target = target as usize;
        self.order.swap(idx, target);
        self.selected_idx = Some(target);
        cx.notify();
    }

    fn auto_sort(&mut self, cx: &mut Context<Self>) {
        let selected_specs: Vec<TableGenerationSpec> =
            self.specs.iter().filter(|s| s.selected).cloned().collect();
        let (sorted, cyclic) = compute_generation_order(&selected_specs);
        self.order = sorted;
        self.cyclic_tables = cyclic;
        self.selected_idx = (!self.order.is_empty()).then_some(0);
        cx.notify();
    }
}

impl Render for DatagenOrderDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let list_h = clamped_body_height(tokens::automation::DATAGEN_ORDER_HEIGHT, window) * 0.56;
        let can_up = self.selected_idx.is_some_and(|i| i > 0);
        let can_down = self.selected_idx.is_some_and(|i| i + 1 < self.order.len());

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .when(!self.cyclic_tables.is_empty(), |col| {
                col.child(
                    Alert::warning(
                        "dg-order-cycle-warn",
                        t!(
                            "automation.datagen.order_cycle_warn",
                            tables = self.cyclic_tables.join(", ")
                        )
                        .to_string(),
                    )
                    .small(),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(
                        div()
                            .id("dg-order-list")
                            .flex_1()
                            .min_w_0()
                            .h(list_h)
                            .overflow_y_scrollbar()
                            .border_1()
                            .border_color(p.separator)
                            .rounded_sm()
                            .bg(p.control_bg)
                            .children(self.order.iter().enumerate().map(|(ix, name)| {
                                let selected = self.selected_idx == Some(ix);
                                div()
                                    .id(("dg-order-row", ix))
                                    .px_2()
                                    .py_1()
                                    .cursor_pointer()
                                    .bg(if selected { p.selection } else { p.control_bg })
                                    .text_color(if selected { p.selection_text } else { p.label })
                                    .text_size(tokens::font::SIZE_BODY.rems())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_idx = Some(ix);
                                        cx.notify();
                                    }))
                                    .child(truncated(
                                        ("dg-order-name", ix),
                                        format!("{}. {name}", ix + 1),
                                    ))
                            })),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                Button::new("dg-order-up")
                                    .small()
                                    .icon(lucide("arrow-up"))
                                    .disabled(!can_up)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.move_selected(-1, cx);
                                    })),
                            )
                            .child(
                                Button::new("dg-order-down")
                                    .small()
                                    .icon(lucide("arrow-down"))
                                    .disabled(!can_down)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.move_selected(1, cx);
                                    })),
                            )
                            .child(
                                Button::new("dg-order-auto")
                                    .small()
                                    .icon(lucide("sparkles"))
                                    .tooltip(t!("automation.datagen.order_auto_sort").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.auto_sort(cx);
                                    })),
                            ),
                    ),
            )
            .child(action_dialog_footer(vec![
                Button::new("dg-order-cancel")
                    .small()
                    .label(t!("automation.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("dg-order-ok")
                    .small()
                    .primary()
                    .label(t!("automation.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        (this.on_apply)(this.order.clone(), window, cx);
                        window.close_dialog(cx);
                    }))
                    .into_any_element(),
            ]))
    }
}

/// Opens `DataGenerationSQLPreviewDialog` (`600 × 400`).
pub(crate) fn open_datagen_sql_preview_dialog(
    table_name: String,
    sql: String,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .default_value(sql.clone())
        });
        editor.update(cx, |s, cx| s.set_readonly(true, cx));
        DatagenSqlPreviewDialog { editor, sql }
    });
    let title = format!(
        "{} — {table_name}",
        t!("automation.datagen.sql_preview_title")
    );
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::SQL_PREVIEW_DIALOG_WIDTH,
                window,
            ))
            .title(title.clone())
            .child(view.clone())
    });
}

struct DatagenSqlPreviewDialog {
    editor: Entity<EditorState>,
    sql: String,
}

impl Render for DatagenSqlPreviewDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let preview_h =
            clamped_body_height(tokens::transfer::SQL_PREVIEW_DIALOG_HEIGHT, window) * 0.72;
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(if self.sql.trim().is_empty() {
                div()
                    .h(preview_h)
                    .w_full()
                    .p_3()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .child(form_note(
                        t!("automation.datagen.preview_empty").to_string(),
                        cx,
                    ))
                    .into_any_element()
            } else {
                div()
                    .h(preview_h)
                    .w_full()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .child(Editor::new(&self.editor).size_full())
                    .into_any_element()
            })
            .child(action_dialog_footer(vec![
                Button::new("dg-preview-copy")
                    .small()
                    .icon(lucide("copy"))
                    .label(t!("automation.datagen.copy_sql").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(this.sql.clone()));
                        window.push_notification(
                            gpui_kit::component::notification::Notification::info(
                                t!("automation.datagen.copied").to_string(),
                            ),
                            cx,
                        );
                    }))
                    .into_any_element(),
                Button::new("dg-preview-ok")
                    .small()
                    .primary()
                    .label(t!("automation.common.ok").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
            ]))
    }
}
