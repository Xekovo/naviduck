//! Side-by-side aligned DDL Comparison viewer (`StructureSynchronizationCompareModule`,
//! `80-data-transfer-sync.md` §7.4).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, div,
};
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use naviduck_util::text_diff::{AlignedLine, LineDiffKind, compute_line_diff};
use rust_i18n::t;

/// Renders side-by-side aligned Source / Target DDL with line numbers, non-wrapping horizontal
/// scroll, and 3-color semantic legend (`grid_inserted`, `grid_deleted`, `grid_edited`).
pub(crate) fn render_ddl_diff_view(
    object_name: &str,
    source_ddl: &str,
    target_ddl: &str,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let mono = cx.theme().mono_font_family.clone();
    let lines = compute_line_diff(source_ddl, target_ddl);

    let obj_suffix = if object_name.is_empty() {
        String::new()
    } else {
        format!(" - {object_name}")
    };

    v_flex()
        .flex_1()
        .min_h(tokens::transfer::DDL_DIFF_HEIGHT.rems())
        .min_h_0()
        .w_full()
        .border_1()
        .border_color(p.separator)
        .rounded_sm()
        .bg(p.window_bg)
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .border_b_1()
                .border_color(p.separator)
                .bg(p.fill_tertiary)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(tokens::form::ROW_GAP.rems())
                        .py_1()
                        .border_r_1()
                        .border_color(p.separator)
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(p.label)
                        .child(truncated(
                            "ss-ddl-hdr-src",
                            SharedString::from(format!(
                                "{}{obj_suffix}",
                                t!("transfer.xfer.ss.ddl_source_header")
                            )),
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(tokens::form::ROW_GAP.rems())
                        .py_1()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(p.label)
                        .child(truncated(
                            "ss-ddl-hdr-dst",
                            SharedString::from(format!(
                                "{}{obj_suffix}",
                                t!("transfer.xfer.ss.ddl_target_header")
                            )),
                        )),
                ),
        )
        .child(
            div()
                .id("ss-ddl-diff-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(if lines.is_empty() {
                    div()
                        .p(tokens::form::MARGIN.rems())
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.label_secondary)
                        .child(t!("transfer.xfer.ss.ddl_empty").to_string())
                        .into_any_element()
                } else {
                    h_flex()
                        .w_full()
                        .items_start()
                        .child(
                            div()
                                .id("ss-ddl-left")
                                .flex_1()
                                .min_w_0()
                                .test_support()
                                .child(render_diff_pane(
                                    "ss-ddl-left-scroll",
                                    &lines,
                                    true,
                                    &mono,
                                    cx,
                                )),
                        )
                        .child(div().w_px().self_stretch().bg(p.separator))
                        .child(
                            div()
                                .id("ss-ddl-right")
                                .flex_1()
                                .min_w_0()
                                .test_support()
                                .child(render_diff_pane(
                                    "ss-ddl-right-scroll",
                                    &lines,
                                    false,
                                    &mono,
                                    cx,
                                )),
                        )
                        .into_any_element()
                }),
        )
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(tokens::form::ROW_GAP.rems())
                .py_1()
                .border_t_1()
                .border_color(p.separator)
                .bg(p.fill_tertiary)
                .gap(tokens::form::MARGIN.rems())
                .items_center()
                .child(legend_chip(
                    p.grid_inserted,
                    t!("transfer.xfer.ss.legend_add").to_string(),
                    cx,
                ))
                .child(legend_chip(
                    p.grid_deleted,
                    t!("transfer.xfer.ss.legend_remove").to_string(),
                    cx,
                ))
                .child(legend_chip(
                    p.grid_edited,
                    t!("transfer.xfer.ss.legend_change").to_string(),
                    cx,
                )),
        )
}

fn render_diff_pane(
    id: &'static str,
    lines: &[AlignedLine],
    is_left: bool,
    mono: &SharedString,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    v_flex()
        .id(id)
        .w_full()
        .overflow_x_scrollbar()
        .font_family(mono.clone())
        .text_size(tokens::font::SIZE_SMALL.rems())
        .children(lines.iter().map(|line| {
            let (line_no, text, bg) = if is_left {
                let bg = match line.kind {
                    LineDiffKind::Same => p.control_bg,
                    LineDiffKind::Removed => p.grid_inserted,
                    LineDiffKind::Added => p.fill_tertiary,
                    LineDiffKind::Changed => p.grid_edited,
                };
                (line.left_line_no, line.left.as_str(), bg)
            } else {
                let bg = match line.kind {
                    LineDiffKind::Same => p.control_bg,
                    LineDiffKind::Removed => p.fill_tertiary,
                    LineDiffKind::Added => p.grid_deleted,
                    LineDiffKind::Changed => p.grid_edited,
                };
                (line.right_line_no, line.right.as_str(), bg)
            };
            let no_txt = line_no.map(|n| n.to_string()).unwrap_or_default();
            h_flex()
                .w_full()
                .min_w_full()
                .bg(bg)
                .items_center()
                .child(
                    div()
                        .w(tokens::transfer::DIFF_LINE_NUMBER_WIDTH.rems())
                        .flex_shrink_0()
                        .px_1()
                        .text_right()
                        .text_color(p.label_secondary)
                        .border_r_1()
                        .border_color(p.separator)
                        .child(no_txt),
                )
                .child(
                    div()
                        .flex_1()
                        .px(tokens::form::ROW_GAP.rems())
                        .whitespace_nowrap()
                        .text_color(p.label)
                        .child(if text.is_empty() {
                            " ".to_string()
                        } else {
                            text.to_string()
                        }),
                )
        }))
}

fn legend_chip(color: gpui_kit::Hsla, label: String, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    h_flex()
        .gap_1()
        .items_center()
        .child(
            div()
                .w(tokens::font::SIZE_SMALL.rems())
                .h(tokens::font::SIZE_SMALL.rems())
                .rounded_xs()
                .border_1()
                .border_color(p.separator)
                .bg(color),
        )
        .child(
            div()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .text_color(p.label_secondary)
                .child(label),
        )
}
