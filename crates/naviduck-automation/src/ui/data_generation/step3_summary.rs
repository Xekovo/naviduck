//! Step 3 Preview (`DataGenerationSummaryModule`) and Execution (`DataGenerationDeploymentModule`)
//! views (`91-data-generation.md` §2.3).

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div,
};
use naviduck_automation_core::datagen::DataGenerationReport;
use naviduck_model::transfer::ExportValue;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::ui::window_chrome::render_message_log_panel;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DatagenPhase {
    Preview,
    Running {
        objects_done: usize,
        objects_total: usize,
        processed_rows: u64,
        transferred_rows: u64,
        errors: u64,
        current_table: String,
    },
    Finished(DataGenerationReport),
    Cancelled,
    Failed(String),
}

impl DatagenPhase {
    pub fn is_deployment_view(&self) -> bool {
        !matches!(self, Self::Preview)
    }

    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_step3_preview(
    table_select: &Entity<SelectState<Vec<SharedString>>>,
    preview_cols: &[String],
    preview_rows: &[Vec<ExportValue>],
    preview_error: Option<&str>,
    on_regenerate: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let p = palette(cx);

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap(tokens::form::ROW_GAP.rems())
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(tokens::form::ROW_GAP.rems())
                .child(
                    h_flex()
                        .items_center()
                        .gap(tokens::form::ROW_GAP.rems())
                        .child(
                            div()
                                .text_base()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(p.label)
                                .child(t!("automation.datagen.preview_heading").to_string()),
                        )
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("automation.datagen.preview_tables").to_string()),
                        )
                        .child(
                            Select::new(table_select)
                                .small()
                                .w(tokens::query::PICKER_WIDTH.rems()),
                        ),
                )
                .child(
                    Button::new("dg-regenerate-btn")
                        .small()
                        .icon(lucide("rotate-ccw"))
                        .label(t!("automation.datagen.regenerate").to_string())
                        .on_click(move |_, window, cx| on_regenerate(window, cx)),
                ),
        )
        .when_some(preview_error, |col, err| {
            col.child(Alert::error("dg-preview-err", err.to_string()).small())
        })
        .child(if preview_cols.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p_4()
                .border_1()
                .border_color(p.separator)
                .rounded_sm()
                .bg(p.control_bg)
                .child(form_note(
                    t!("automation.datagen.preview_empty").to_string(),
                    cx,
                ))
                .into_any_element()
        } else {
            div()
                .id("dg-preview-table-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_scrollbar()
                .border_1()
                .border_color(p.separator)
                .rounded_sm()
                .bg(p.control_bg)
                .child(
                    v_flex()
                        .w_full()
                        .child(
                            h_flex()
                                .h(tokens::list::HEADER_HEIGHT.rems())
                                .bg(p.fill_tertiary)
                                .border_b_1()
                                .border_color(p.separator)
                                .children(preview_cols.iter().enumerate().map(|(cix, col)| {
                                    div()
                                        .w(tokens::grid::COLUMN_WIDTH.rems())
                                        .flex_shrink_0()
                                        .px_2()
                                        .border_r_1()
                                        .border_color(p.separator)
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .text_color(p.label_secondary)
                                        .child(truncated(("dg-prev-h", cix), col.clone()))
                                })),
                        )
                        .children(preview_rows.iter().enumerate().map(|(rix, row)| {
                            let row_bg = if rix % 2 == 1 {
                                p.row_alt
                            } else {
                                p.control_bg
                            };
                            h_flex()
                                .h(tokens::grid::ROW_HEIGHT.rems())
                                .bg(row_bg)
                                .border_b_1()
                                .border_color(p.separator)
                                .children(row.iter().enumerate().map(|(cix, val)| {
                                    let (txt, is_null) = format_preview_cell(val);
                                    div()
                                        .w(tokens::grid::COLUMN_WIDTH.rems())
                                        .flex_shrink_0()
                                        .px_2()
                                        .border_r_1()
                                        .border_color(p.separator)
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(if is_null {
                                            p.label_tertiary
                                        } else {
                                            p.label
                                        })
                                        .child(truncated(("dg-prev-c", rix * 1000 + cix), txt))
                                }))
                        })),
                )
                .into_any_element()
        })
        .into_any_element()
}

fn format_preview_cell(val: &ExportValue) -> (String, bool) {
    match val {
        ExportValue::Null => ("(NULL)".into(), true),
        ExportValue::Int(i) => (i.to_string(), false),
        ExportValue::Numeric(s) => (s.clone(), false),
        ExportValue::Bool(b) => (b.to_string(), false),
        ExportValue::Text(s) => (s.clone(), false),
        ExportValue::Bytes(b) => (format!("(BLOB {} bytes)", b.len()), true),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_step3_deployment(
    phase: &DatagenPhase,
    objects_done: usize,
    objects_total: usize,
    processed_rows: u64,
    transferred_rows: u64,
    errors: u64,
    elapsed_ms: u64,
    logs: &[SharedString],
    on_back_to_preview: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let status_line = match phase {
        DatagenPhase::Preview => t!("automation.datagen.status_idle").to_string(),
        DatagenPhase::Running {
            current_table,
            objects_done,
            objects_total,
            transferred_rows,
            ..
        } => t!(
            "automation.datagen.status_running",
            table = current_table,
            done = objects_done,
            total = objects_total,
            rows = transferred_rows
        )
        .to_string(),
        DatagenPhase::Finished(rep) => t!(
            "automation.datagen.status_finished",
            objects = rep.objects_done,
            total = rep.objects_total,
            rows = rep.transferred_rows,
            errors = rep.error_count
        )
        .to_string(),
        DatagenPhase::Cancelled => t!("automation.datagen.status_cancelled").to_string(),
        DatagenPhase::Failed(reason) => {
            t!("automation.datagen.status_failed", reason = reason).to_string()
        }
    };

    let progress_pct = if objects_total > 0 {
        Some((objects_done as f32 / objects_total as f32) * 100.0)
    } else if matches!(phase, DatagenPhase::Finished(_)) {
        Some(100.0)
    } else {
        None
    };
    let elapsed_secs = format!("{:.1}s", elapsed_ms as f64 / 1000.0);

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap(tokens::form::ROW_GAP.rems())
        .child(render_message_log_panel(
            "dg-deploy-log",
            format!("{objects_done}/{objects_total}"),
            processed_rows.to_string(),
            transferred_rows.to_string(),
            errors.to_string(),
            elapsed_secs,
            progress_pct,
            phase.is_running(),
            status_line,
            logs,
            cx,
        ))
        .when(!phase.is_running(), |col| {
            col.child(
                h_flex().w_full().justify_end().child(
                    Button::new("dg-back-to-preview")
                        .small()
                        .icon(lucide("rotate-ccw"))
                        .label(t!("automation.datagen.back_to_preview").to_string())
                        .on_click(move |_, window, cx| on_back_to_preview(window, cx)),
                ),
            )
        })
        .into_any_element()
}
