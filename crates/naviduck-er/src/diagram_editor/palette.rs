//! Top diagram toolbar and object/shape palettes (`70-models-er.md` §6).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, svg,
};
use naviduck_ui::assets::lucide;
use naviduck_ui::diagram::{DiagramTool, ShapeKind};
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::document::diagram::DiagramDoc;
use crate::document::model::ModelKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlacementTool {
    #[default]
    Select,
    Hand,
    Table,
    View,
    Function,
    Entity,
    Relationship,
    Note,
    Label,
    Image,
    Layer,
    Shape(ShapeKind),
}

impl PlacementTool {
    pub fn diagram_tool(self) -> DiagramTool {
        match self {
            Self::Hand => DiagramTool::Pan,
            _ => DiagramTool::Select,
        }
    }

    pub fn is_placement(self) -> bool {
        !matches!(self, Self::Select | Self::Hand | Self::Relationship)
    }
}

pub fn shape_label(kind: ShapeKind) -> String {
    match kind {
        ShapeKind::Line => t!("er.diagram.shape_line").to_string(),
        ShapeKind::Arrow => t!("er.diagram.shape_arrow").to_string(),
        ShapeKind::Curve => t!("er.diagram.shape_curve").to_string(),
        ShapeKind::PolylineConnector => t!("er.diagram.shape_polyline_connector").to_string(),
        ShapeKind::CurveConnector => t!("er.diagram.shape_curve_connector").to_string(),
        ShapeKind::Rectangle => t!("er.diagram.shape_rectangle").to_string(),
        ShapeKind::Ellipse => t!("er.diagram.shape_ellipse").to_string(),
        ShapeKind::User => t!("er.diagram.shape_user").to_string(),
        ShapeKind::Database => t!("er.diagram.shape_database").to_string(),
        ShapeKind::Cloud => t!("er.diagram.shape_cloud").to_string(),
        ShapeKind::Trigger => t!("er.diagram.shape_trigger").to_string(),
        ShapeKind::Server => t!("er.diagram.shape_server").to_string(),
        ShapeKind::Desktop => t!("er.diagram.shape_desktop").to_string(),
        ShapeKind::Laptop => t!("er.diagram.shape_laptop").to_string(),
        ShapeKind::Mobile => t!("er.diagram.shape_mobile").to_string(),
        ShapeKind::Male => t!("er.diagram.shape_male").to_string(),
        ShapeKind::Female => t!("er.diagram.shape_female").to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_toolbar<V: 'static>(
    active_tool: PlacementTool,
    default_model_kind: Option<&ModelKind>,
    diagram: &DiagramDoc,
    show_shapes: bool,
    on_tool: impl Fn(&mut V, PlacementTool, &mut Window, &mut Context<V>) + Copy + 'static,
    on_toggle_shapes: impl Fn(&mut V, &mut Window, &mut Context<V>) + Copy + 'static,
    on_auto_layout: impl Fn(&mut V, bool, &mut Window, &mut Context<V>) + Copy + 'static,
    on_toggle_grid: impl Fn(&mut V, &mut Window, &mut Context<V>) + Copy + 'static,
    on_toggle_borders: impl Fn(&mut V, &mut Window, &mut Context<V>) + Copy + 'static,
    on_toggle_snap: impl Fn(&mut V, &mut Window, &mut Context<V>) + Copy + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = palette(cx);
    let conceptual_or_logical = matches!(
        default_model_kind,
        Some(ModelKind::Conceptual | ModelKind::Logical)
    );

    let tool_btn = |id: &'static str,
                    icon: &'static str,
                    label: String,
                    tool: PlacementTool,
                    cx: &mut Context<V>| {
        let active = active_tool == tool;
        let fg = if active { p.accent } else { p.label };
        let bg = if active {
            p.chrome_active
        } else {
            p.control_bg
        };
        v_flex()
            .id(id)
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .min_w(tokens::toolbar::ITEM_MIN_WIDTH.rems())
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .bg(bg)
            .text_color(fg)
            .hover(|s| s.bg(p.fill))
            .on_click(cx.listener(move |this, _, window, cx| on_tool(this, tool, window, cx)))
            .child(lucide(icon).size(tokens::toolbar::ITEM_ICON.rems()))
            .child(
                div()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .line_height(tokens::font::LINE_SMALL.rems())
                    .max_w(tokens::toolbar::ITEM_MIN_WIDTH.rems())
                    .child(truncated(SharedString::from(format!("{id}-lbl")), label)),
            )
    };

    h_flex()
        .id("er-diagram-toolbar")
        .w_full()
        .h(tokens::model::DIAGRAM_TOOLBAR_HEIGHT.rems())
        .flex_shrink_0()
        .px_2()
        .gap_1()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(p.separator)
        .bg(p.control_bg)
        .child(
            h_flex()
                .id("er-diagram-tools-scroll")
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .gap_0p5()
                .items_center()
                .child(tool_btn(
                    "er-tool-select",
                    "mouse-pointer",
                    t!("er.diagram.select_tool").to_string(),
                    PlacementTool::Select,
                    cx,
                ))
                .child(tool_btn(
                    "er-tool-hand",
                    "hand",
                    t!("er.diagram.pan_tool").to_string(),
                    PlacementTool::Hand,
                    cx,
                ))
                .child(
                    div()
                        .h(tokens::Pt(28.).rems())
                        .w(tokens::Pt(1.).rems())
                        .mx_1()
                        .bg(p.separator),
                )
                .when(!conceptual_or_logical, |bar| {
                    bar.child(tool_btn(
                        "er-tool-table",
                        "table",
                        t!("er.diagram.add_table").to_string(),
                        PlacementTool::Table,
                        cx,
                    ))
                    .child(tool_btn(
                        "er-tool-view",
                        "eye",
                        t!("er.diagram.add_view").to_string(),
                        PlacementTool::View,
                        cx,
                    ))
                    .child(tool_btn(
                        "er-tool-function",
                        "square-function",
                        t!("er.diagram.add_function").to_string(),
                        PlacementTool::Function,
                        cx,
                    ))
                })
                .when(conceptual_or_logical, |bar| {
                    bar.child(tool_btn(
                        "er-tool-entity",
                        "box",
                        t!("er.diagram.add_entity").to_string(),
                        PlacementTool::Entity,
                        cx,
                    ))
                    .child(tool_btn(
                        "er-tool-relationship",
                        "git-commit-horizontal",
                        t!("er.diagram.add_relationship").to_string(),
                        PlacementTool::Relationship,
                        cx,
                    ))
                })
                .child(
                    div()
                        .h(tokens::Pt(28.).rems())
                        .w(tokens::Pt(1.).rems())
                        .mx_1()
                        .bg(p.separator),
                )
                .child(tool_btn(
                    "er-tool-note",
                    "sticky-note",
                    t!("er.diagram.add_note").to_string(),
                    PlacementTool::Note,
                    cx,
                ))
                .child(tool_btn(
                    "er-tool-label",
                    "tag",
                    t!("er.diagram.add_label").to_string(),
                    PlacementTool::Label,
                    cx,
                ))
                .child(tool_btn(
                    "er-tool-image",
                    "image",
                    t!("er.diagram.add_image").to_string(),
                    PlacementTool::Image,
                    cx,
                ))
                .child(tool_btn(
                    "er-tool-layer",
                    "layers",
                    t!("er.diagram.add_layer").to_string(),
                    PlacementTool::Layer,
                    cx,
                ))
                .child({
                    let shape_active =
                        show_shapes || matches!(active_tool, PlacementTool::Shape(_));
                    let fg = if shape_active { p.accent } else { p.label };
                    let bg = if shape_active {
                        p.chrome_active
                    } else {
                        p.control_bg
                    };
                    v_flex()
                        .id("er-tool-shapes")
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .min_w(tokens::toolbar::ITEM_MIN_WIDTH.rems())
                        .px_1p5()
                        .py_0p5()
                        .rounded_md()
                        .bg(bg)
                        .text_color(fg)
                        .hover(|s| s.bg(p.fill))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_toggle_shapes(this, window, cx)
                        }))
                        .child(lucide("shapes").size(tokens::toolbar::ITEM_ICON.rems()))
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .line_height(tokens::font::LINE_SMALL.rems())
                                .child(truncated(
                                    "er-tool-shapes-lbl",
                                    t!("er.diagram.shapes_btn").to_string(),
                                )),
                        )
                }),
        )
        .child(
            h_flex()
                .gap_1()
                .flex_shrink_0()
                .items_center()
                .child(
                    Button::new("er-tool-grid")
                        .small()
                        .map(|b| {
                            if diagram.show_grid {
                                b.primary()
                            } else {
                                b.ghost()
                            }
                        })
                        .icon(lucide("grid-3x3"))
                        .tooltip(t!("er.diagram.grid_toggle").to_string())
                        .on_click(
                            cx.listener(move |this, _, window, cx| {
                                on_toggle_grid(this, window, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("er-tool-borders")
                        .small()
                        .map(|b| {
                            if diagram.show_page_borders {
                                b.primary()
                            } else {
                                b.ghost()
                            }
                        })
                        .icon(lucide("square-dashed"))
                        .tooltip(t!("er.diagram.page_borders_toggle").to_string())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_toggle_borders(this, window, cx)
                        })),
                )
                .child(
                    Button::new("er-tool-snap")
                        .small()
                        .map(|b| {
                            if diagram.snap_to_grid {
                                b.primary()
                            } else {
                                b.ghost()
                            }
                        })
                        .icon(lucide("magnet"))
                        .tooltip(t!("er.diagram.snap_grid_toggle").to_string())
                        .on_click(
                            cx.listener(move |this, _, window, cx| {
                                on_toggle_snap(this, window, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("er-tool-auto-layout")
                        .small()
                        .ghost()
                        .icon(lucide("layout-grid"))
                        .label(t!("er.diagram.auto_layout").to_string())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_auto_layout(this, false, window, cx)
                        })),
                )
                .child(
                    Button::new("er-tool-auto-layout-options")
                        .small()
                        .ghost()
                        .icon(lucide("sliders-horizontal"))
                        .tooltip(t!("er.diagram.auto_layout_title").to_string())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_auto_layout(this, true, window, cx)
                        })),
                ),
        )
        .into_any_element()
}

pub fn render_shape_palette<V: 'static>(
    active_tool: PlacementTool,
    on_select: impl Fn(&mut V, ShapeKind, &mut Window, &mut Context<V>) + Copy + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = palette(cx);
    v_flex()
        .id("er-shape-palette")
        .w(tokens::model::DIAGRAM_SHAPE_PALETTE_WIDTH.rems())
        .h(tokens::model::DIAGRAM_SHAPE_PALETTE_HEIGHT.rems())
        .p_2()
        .gap_1()
        .rounded_md()
        .border_1()
        .border_color(p.separator)
        .bg(p.window_bg)
        .shadow_md()
        .child(
            div()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .text_color(p.label_secondary)
                .child(t!("er.diagram.shapes_btn").to_string()),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_1()
                .children(ShapeKind::ALL.into_iter().map(|kind| {
                    let active = active_tool == PlacementTool::Shape(kind);
                    let fg = if active { p.accent } else { p.label };
                    let bg = if active {
                        p.chrome_active
                    } else {
                        p.control_bg
                    };
                    let tip = shape_label(kind);
                    div()
                        .id(SharedString::from(format!("er-shape-btn-{}", kind.key())))
                        .w(tokens::model::DIAGRAM_PALETTE_BUTTON.rems())
                        .h(tokens::model::DIAGRAM_PALETTE_BUTTON.rems())
                        .rounded_md()
                        .border_1()
                        .border_color(if active { p.accent } else { p.separator })
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(p.fill))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                .build(window, cx)
                        })
                        .on_click(
                            cx.listener(move |this, _, window, cx| {
                                on_select(this, kind, window, cx)
                            }),
                        )
                        .child(
                            svg()
                                .path(kind.icon_path())
                                .size(tokens::Pt(18.).rems())
                                .text_color(fg),
                        )
                })),
        )
        .into_any_element()
}

#[allow(dead_code)]
pub fn shape_icon_color(cx: &App) -> gpui_kit::Hsla {
    palette(cx).label
}
