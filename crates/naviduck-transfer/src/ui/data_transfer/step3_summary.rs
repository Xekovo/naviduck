//! Data Transfer Step 3 Summary (`DataTransferSummaryModule`) and Execution / Log view
//! (`DataTransferDeploymentModule`, 80-data-transfer-sync.md §5.4 / §5.6).

use std::path::PathBuf;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, div,
};
use naviduck_app_state::actions::OpenExternalQueryPath;
use naviduck_model::object::ObjectKind;
use naviduck_model::transfer::{RecordRangeMode, TransferAdvancedOptions};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::transfer::ResolvedTransferObject;
use crate::pipeline::type_map_ddl::convert_target_name;
use crate::ui::xfer_window::dispatch_in_main_window;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TransferPhase {
    Idle,
    Running {
        objects_done: usize,
        objects_total: usize,
        current_object: String,
        processed_rows: u64,
        transferred_rows: u64,
        errors: u64,
        elapsed_ms: u64,
    },
    Paused {
        objects_done: usize,
        objects_total: usize,
        processed_rows: u64,
        transferred_rows: u64,
        errors: u64,
        elapsed_ms: u64,
    },
    Finished {
        objects_done: usize,
        objects_total: usize,
        processed_rows: u64,
        transferred_rows: u64,
        errors: u64,
        elapsed_ms: u64,
        cancelled: bool,
        fatal_error: Option<String>,
        output_path: Option<PathBuf>,
    },
}

/// Renders Step 3 Summary view (4-column summary table + notices + continue/drop checkboxes).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_step3_summary(
    objects: &[ResolvedTransferObject],
    target_scope_label: &str,
    adv: &TransferAdvancedOptions,
    warnings: &[String],
    on_toggle_continue: impl Fn(bool, &mut App) + 'static,
    on_toggle_drop: impl Fn(bool, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let total = objects.len();

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap(tokens::form::ROW_GAP.rems())
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(p.label)
                        .child(t!("transfer.xfer.dt.summary_heading").to_string()),
                )
                .child(
                    div()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.label_secondary)
                        .child(t!("transfer.xfer.dt.summary_total", count = total).to_string()),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .border_1()
                .border_color(p.separator)
                .rounded_sm()
                .child(
                    h_flex()
                        .w_full()
                        .px(tokens::form::ROW_GAP.rems())
                        .py_1()
                        .gap(tokens::form::ROW_GAP.rems())
                        .bg(p.fill_tertiary)
                        .border_b_1()
                        .border_color(p.separator)
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(p.label_secondary)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(t!("transfer.xfer.dt.col_source_object").to_string()),
                        )
                        .child(
                            div()
                                .w(tokens::form::FIELD_WIDTH_SHORT.rems())
                                .child(t!("transfer.xfer.dt.col_object_type").to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(t!("transfer.xfer.dt.col_target").to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(t!("transfer.xfer.dt.col_transfer_mode").to_string()),
                        ),
                )
                .child(
                    div()
                        .id("dt-sum-table-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .children(objects.iter().enumerate().map(|(idx, obj)| {
                            let target_name = convert_target_name(
                                &obj.source_name,
                                adv,
                                obj.mode.target_name_overridden,
                                &obj.mode.target_name,
                            );
                            let full_target = if target_scope_label.is_empty() {
                                target_name
                            } else {
                                format!("{target_scope_label}.{target_name}")
                            };
                            let (icon, kind_lbl) = if obj.kind == ObjectKind::View {
                                ("eye", t!("transfer.xfer.dt.kind_view").to_string())
                            } else {
                                ("table", t!("transfer.xfer.dt.kind_table").to_string())
                            };
                            let mode_summary = if obj.mode.is_advanced {
                                let fc = obj
                                    .mode
                                    .custom_fields
                                    .as_ref()
                                    .map(|f| f.iter().filter(|x| x.included).count())
                                    .unwrap_or(0);
                                let sc = match &obj.mode.range {
                                    RecordRangeMode::CustomRecordsets { filters, .. } => {
                                        filters.len().max(1)
                                    }
                                    _ => 1,
                                };
                                t!(
                                    "transfer.xfer.dt.summary_mode_custom",
                                    fields = fc,
                                    sets = sc
                                )
                                .to_string()
                            } else if obj.mode.transfer_as_table {
                                t!("transfer.xfer.dt.summary_mode_view_table").to_string()
                            } else {
                                t!("transfer.xfer.dt.mode_auto").to_string()
                            };
                            let bg = if idx % 2 == 1 { p.row_alt } else { p.window_bg };
                            h_flex()
                                .w_full()
                                .px(tokens::form::ROW_GAP.rems())
                                .py_1()
                                .gap(tokens::form::ROW_GAP.rems())
                                .items_center()
                                .bg(bg)
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .items_center()
                                        .child(lucide(icon).xsmall())
                                        .child(truncated(
                                            ("dt-sum-src", idx),
                                            obj.source_name.clone(),
                                        )),
                                )
                                .child(
                                    div()
                                        .w(tokens::form::FIELD_WIDTH_SHORT.rems())
                                        .text_color(p.label_secondary)
                                        .child(kind_lbl),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(p.label_secondary)
                                        .child(truncated(("dt-sum-dst", idx), full_target)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(p.label_secondary)
                                        .child(truncated(("dt-sum-mode", idx), mode_summary)),
                                )
                        })),
                ),
        )
        .when(!warnings.is_empty(), |col| {
            col.child(
                div()
                    .id("dt-sum-warnings-scroll")
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_h(tokens::transfer::PREVIEW_HEIGHT.rems() * 0.7)
                    .p(tokens::form::ROW_GAP.rems())
                    .gap_1()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .bg(p.fill_tertiary)
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(p.icon_orange)
                            .child(t!("transfer.xfer.dt.warnings_title").to_string()),
                    )
                    .children(warnings.iter().enumerate().map(|(wi, w)| {
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(truncated(("dt-sum-warn", wi), w.clone()))
                    })),
            )
        })
        .child(
            h_flex()
                .w_full()
                .gap(tokens::form::MARGIN.rems())
                .child(
                    Checkbox::new("dt-sum-continue-on-error")
                        .checked(adv.continue_on_error)
                        .label(t!("transfer.xfer.dt.opt_continue_on_error").to_string())
                        .on_click(move |v: &bool, _, cx| on_toggle_continue(*v, cx)),
                )
                .child(
                    Checkbox::new("dt-sum-drop-before")
                        .checked(adv.drop_before_create)
                        .label(t!("transfer.xfer.dt.opt_drop_before").to_string())
                        .on_click(move |v: &bool, _, cx| on_toggle_drop(*v, cx)),
                ),
        )
}

/// Renders the `DataTransferDeploymentModule` execution & completion log screen.
pub(crate) fn render_deployment_view(
    phase: &TransferPhase,
    logs: &[String],
    _window: &mut Window,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let (done, total, proc_rows, xfer_rows, errors, elapsed_ms) = match phase {
        TransferPhase::Idle => (0, 0, 0, 0, 0, 0),
        TransferPhase::Running {
            objects_done,
            objects_total,
            processed_rows,
            transferred_rows,
            errors,
            elapsed_ms,
            ..
        } => (
            *objects_done,
            *objects_total,
            *processed_rows,
            *transferred_rows,
            *errors,
            *elapsed_ms,
        ),
        TransferPhase::Paused {
            objects_done,
            objects_total,
            processed_rows,
            transferred_rows,
            errors,
            elapsed_ms,
        } => (
            *objects_done,
            *objects_total,
            *processed_rows,
            *transferred_rows,
            *errors,
            *elapsed_ms,
        ),
        TransferPhase::Finished {
            objects_done,
            objects_total,
            processed_rows,
            transferred_rows,
            errors,
            elapsed_ms,
            ..
        } => (
            *objects_done,
            *objects_total,
            *processed_rows,
            *transferred_rows,
            *errors,
            *elapsed_ms,
        ),
    };

    let pct = if total == 0 {
        if matches!(phase, TransferPhase::Finished { .. }) {
            100.0
        } else {
            0.0
        }
    } else {
        (done as f32 / total as f32) * 100.0
    };
    let elapsed_s = elapsed_ms as f64 / 1000.0;

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap(tokens::form::ROW_GAP.rems())
        .when_some(
            match phase {
                TransferPhase::Finished {
                    fatal_error: Some(err),
                    ..
                } => Some((
                    true,
                    t!("transfer.xfer.dt.status_failed", err = err).to_string(),
                )),
                TransferPhase::Finished {
                    cancelled: true, ..
                } => Some((
                    false,
                    t!("transfer.xfer.dt.status_done_partial").to_string(),
                )),
                TransferPhase::Finished { errors, .. } if *errors > 0 => Some((
                    false,
                    t!("transfer.xfer.dt.status_done_partial").to_string(),
                )),
                TransferPhase::Finished { .. } => {
                    Some((false, t!("transfer.xfer.dt.status_done_ok").to_string()))
                }
                _ => None,
            },
            |col, (is_err, text)| {
                if is_err {
                    col.child(Alert::error("dt-deploy-status", text))
                } else if matches!(
                    phase,
                    TransferPhase::Finished {
                        cancelled: false,
                        errors: 0,
                        fatal_error: None,
                        ..
                    }
                ) {
                    col.child(Alert::success("dt-deploy-status", text))
                } else {
                    col.child(Alert::warning("dt-deploy-status", text))
                }
            },
        )
        // Metrics bar
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(tokens::form::MARGIN.rems())
                .p(tokens::form::ROW_GAP.rems())
                .border_1()
                .border_color(p.separator)
                .rounded_sm()
                .bg(p.fill_tertiary)
                .text_size(tokens::font::SIZE_SMALL.rems())
                .child(metric_cell(
                    t!("transfer.xfer.dt.stat_objects").to_string(),
                    format!("{done}/{total}"),
                    cx,
                ))
                .child(metric_cell(
                    t!("transfer.xfer.dt.stat_processed").to_string(),
                    proc_rows.to_string(),
                    cx,
                ))
                .child(metric_cell(
                    t!("transfer.xfer.dt.stat_transferred").to_string(),
                    xfer_rows.to_string(),
                    cx,
                ))
                .child(metric_cell(
                    t!("transfer.xfer.dt.stat_errors").to_string(),
                    errors.to_string(),
                    cx,
                ))
                .child(metric_cell(
                    t!("transfer.xfer.dt.stat_time").to_string(),
                    format!("{elapsed_s:.2}s"),
                    cx,
                )),
        )
        .child(Progress::new("dt-deploy-progress").value(pct))
        // SQL File completion actions (reusing M6 DumpSql completion entries)
        .when_some(
            match phase {
                TransferPhase::Finished {
                    output_path: Some(path),
                    cancelled: false,
                    fatal_error: None,
                    ..
                } => Some(path.clone()),
                _ => None,
            },
            |col, path| {
                let p_open = path.clone();
                let p_ext = path.clone();
                let p_finder = path;
                col.child(
                    h_flex()
                        .gap(tokens::form::ROW_GAP.rems())
                        .child(
                            Button::new("dt-file-open")
                                .small()
                                .icon(lucide("external-link"))
                                .label(t!("transfer.xfer.common.open_file").to_string())
                                .on_click(move |_, _, cx| cx.open_with_system(&p_open)),
                        )
                        .child(
                            Button::new("dt-file-open-ext")
                                .small()
                                .icon(lucide("file-code"))
                                .label(t!("transfer.xfer.common.open_external").to_string())
                                .on_click(move |_, _, cx| {
                                    dispatch_in_main_window(
                                        Box::new(OpenExternalQueryPath {
                                            path: p_ext.clone(),
                                        }),
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            Button::new("dt-file-show-finder")
                                .small()
                                .icon(lucide("folder-open"))
                                .label(t!("transfer.xfer.common.show_in_finder").to_string())
                                .on_click(move |_, _, cx| cx.reveal_path(&p_finder)),
                        ),
                )
            },
        )
        // Message Log
        .child(
            div()
                .id("dt-log-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(tokens::transfer::LOG_VIEW_HEIGHT.rems())
                .w_full()
                .p(tokens::form::ROW_GAP.rems())
                .gap_1()
                .border_1()
                .border_color(p.separator)
                .rounded_sm()
                .overflow_y_scrollbar()
                .children(logs.iter().enumerate().map(|(i, line)| {
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(if line.contains("ERROR") {
                            p.danger
                        } else {
                            p.label_secondary
                        })
                        .child(truncated(
                            ("dt-log-line", i),
                            SharedString::from(line.clone()),
                        ))
                })),
        )
}

fn metric_cell(label: String, value: String, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    h_flex()
        .gap_1()
        .child(div().text_color(p.label_secondary).child(label))
        .child(
            div()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(p.label)
                .child(value),
        )
}
