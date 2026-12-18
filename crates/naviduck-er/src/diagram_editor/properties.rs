//! Right-top property inspector for `DiagramEditorView` (`70-models-er.md` §6):
//! diagram defaults when nothing is selected, or selection-specific properties.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div,
};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::tokens::{CONNECTION_COLORS, connection_color};
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::{ConnectorStyle, PaperOrientation, PaperSize};
use rust_i18n::t;
use uuid::Uuid;

use crate::document::WorkspaceDoc;
use crate::document::diagram::{DiagramConnectorDoc, DiagramDoc, DiagramItemDoc, SymbolStyle};

pub struct PropertyControls {
    pub text_input: Entity<InputState>,
    pub url_input: Entity<InputState>,
    synced_selection_key: Option<(u64, u64)>,
    suppress_input_events: bool,
}

impl PropertyControls {
    pub fn new<V: 'static>(
        window: &mut Window,
        cx: &mut Context<V>,
        on_text_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + 'static,
        on_url_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + 'static,
        subs: &mut Vec<Subscription>,
    ) -> Self {
        let text_input = cx.new(|cx| InputState::new(window, cx));
        let url_input = cx.new(|cx| InputState::new(window, cx));
        subs.push(cx.subscribe_in(
            &text_input,
            window,
            move |this, state, event, window, cx| {
                if let InputEvent::Change = event {
                    let value = state.read(cx).value().to_string();
                    on_text_change(this, value, window, cx);
                }
            },
        ));
        subs.push(
            cx.subscribe_in(&url_input, window, move |this, state, event, window, cx| {
                if let InputEvent::Change = event {
                    let value = state.read(cx).value().to_string();
                    on_url_change(this, value, window, cx);
                }
            }),
        );
        Self {
            text_input,
            url_input,
            synced_selection_key: None,
            suppress_input_events: false,
        }
    }

    pub fn is_suppressed(&self) -> bool {
        self.suppress_input_events
    }

    pub fn sync_for_selection<V: 'static>(
        &mut self,
        diagram: &DiagramDoc,
        selected: &[u64],
        revision: u64,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let single_id = if selected.len() == 1 {
            Some(selected[0])
        } else {
            None
        };
        let key = single_id.map(|id| (id, revision));
        if self.synced_selection_key == key {
            return;
        }
        self.synced_selection_key = key;

        let (text_val, url_val) = match single_id {
            Some(id) => {
                if let Some(item) = diagram.items.iter().find(|i| i.id() == id) {
                    match item {
                        DiagramItemDoc::Note { text, url, .. } => {
                            (text.clone(), url.clone().unwrap_or_default())
                        }
                        DiagramItemDoc::Image { url, .. } => {
                            (String::new(), url.clone().unwrap_or_default())
                        }
                        _ => (String::new(), String::new()),
                    }
                } else if let Some(layer) = diagram.layers.iter().find(|l| l.id == id) {
                    (layer.title.clone(), String::new())
                } else {
                    (String::new(), String::new())
                }
            }
            None => (String::new(), String::new()),
        };

        self.suppress_input_events = true;
        self.text_input.update(cx, |s, cx| {
            if s.value().as_ref() != text_val {
                s.set_value(text_val, window, cx);
            }
        });
        self.url_input.update(cx, |s, cx| {
            if s.value().as_ref() != url_val {
                s.set_value(url_val, window, cx);
            }
        });
        self.suppress_input_events = false;
    }
}

fn prop_row(label: String, control: impl IntoElement, cx: &App) -> AnyElement {
    let p = palette(cx);
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .text_color(p.label_secondary)
                .flex_shrink_0()
                .child(label),
        )
        .child(div().min_w_0().child(control))
        .into_any_element()
}

fn color_swatches<V: 'static>(
    prefix: &'static str,
    current: Option<&str>,
    on_pick: impl Fn(&mut V, Option<&'static str>, &mut Window, &mut Context<V>) + Copy + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = palette(cx);
    h_flex()
        .gap_1()
        .flex_wrap()
        .child(
            div()
                .id(SharedString::from(format!("{prefix}-default")))
                .w(tokens::Pt(16.).rems())
                .h(tokens::Pt(16.).rems())
                .rounded_full()
                .border_1()
                .border_color(if current.is_none() {
                    p.accent
                } else {
                    p.separator
                })
                .bg(p.control_bg)
                .on_click(cx.listener(move |this, _, window, cx| on_pick(this, None, window, cx))),
        )
        .children(CONNECTION_COLORS.iter().copied().map(|name| {
            let active = current == Some(name);
            let fill = connection_color(name, cx).unwrap_or(p.accent);
            div()
                .id(SharedString::from(format!("{prefix}-{name}")))
                .w(tokens::Pt(16.).rems())
                .h(tokens::Pt(16.).rems())
                .rounded_full()
                .border_1()
                .border_color(if active { p.label } else { p.separator })
                .bg(fill)
                .on_click(
                    cx.listener(move |this, _, window, cx| on_pick(this, Some(name), window, cx)),
                )
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub fn render_property_inspector<V: 'static>(
    doc: &WorkspaceDoc,
    diagram: &DiagramDoc,
    selected: &[u64],
    controls: &PropertyControls,
    mutate_diagram: impl Fn(&mut V, Box<dyn FnOnce(&mut DiagramDoc) -> bool>, &mut Context<V>)
    + Copy
    + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = palette(cx);
    let single_id = if selected.len() == 1 {
        Some(selected[0])
    } else {
        None
    };

    let mut panel = v_flex()
        .id("er-diagram-properties")
        .w_full()
        .flex_1()
        .min_h_0()
        .p_3()
        .gap_2()
        .border_b_1()
        .border_color(p.separator);

    if let Some(sel_id) = single_id {
        if let Some(item) = diagram.items.iter().find(|i| i.id() == sel_id) {
            panel = panel.child(
                div()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.label_secondary)
                    .child(t!("er.diagram.prop_item_section").to_string()),
            );

            match item {
                DiagramItemDoc::Table { .. }
                | DiagramItemDoc::View { .. }
                | DiagramItemDoc::Function { .. }
                | DiagramItemDoc::Entity { .. } => {
                    let (cur_color, bold_border, style_ov, constrain, locked) = match item {
                        DiagramItemDoc::Table {
                            color,
                            bold_border,
                            style_override,
                            constrain_proportions,
                            locked,
                            ..
                        }
                        | DiagramItemDoc::View {
                            color,
                            bold_border,
                            style_override,
                            constrain_proportions,
                            locked,
                            ..
                        }
                        | DiagramItemDoc::Function {
                            color,
                            bold_border,
                            style_override,
                            constrain_proportions,
                            locked,
                            ..
                        }
                        | DiagramItemDoc::Entity {
                            color,
                            bold_border,
                            style_override,
                            constrain_proportions,
                            locked,
                            ..
                        } => (
                            color.clone(),
                            *bold_border,
                            *style_override,
                            *constrain_proportions,
                            *locked,
                        ),
                        _ => (None, false, None, false, false),
                    };

                    panel = panel
                        .child(prop_row(
                            t!("er.diagram.prop_color").to_string(),
                            color_swatches(
                                "er-prop-card-color",
                                cur_color.as_deref(),
                                move |this, next, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| {
                                            set_item_color(d, sel_id, next.map(str::to_string))
                                        }),
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            cx,
                        ))
                        .child(prop_row(
                            t!("er.diagram.prop_symbol_style").to_string(),
                            symbol_style_group(
                                "er-prop-card-style",
                                style_ov.unwrap_or(SymbolStyle::Auto),
                                move |this, next, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| {
                                            set_item_style_override(
                                                d,
                                                sel_id,
                                                (next != SymbolStyle::Auto).then_some(next),
                                            )
                                        }),
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            cx,
                        ))
                        .child(
                            Checkbox::new("er-prop-card-bold-border")
                                .small()
                                .checked(bold_border)
                                .label(t!("er.diagram.prop_bold_border").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_card_bold_border(d, sel_id)),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Checkbox::new("er-prop-card-constrain")
                                .small()
                                .checked(constrain)
                                .label(t!("er.diagram.prop_constrain").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_item_constrain(d, sel_id)),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Checkbox::new("er-prop-card-locked")
                                .small()
                                .checked(locked)
                                .label(t!("er.diagram.prop_locked").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_item_locked(d, sel_id)),
                                        cx,
                                    );
                                })),
                        );
                }
                DiagramItemDoc::Note {
                    font_size,
                    bold,
                    italic,
                    color,
                    constrain_proportions,
                    locked,
                    ..
                } => {
                    let font_size = *font_size;
                    let bold = *bold;
                    let italic = *italic;
                    let cur_color = color.clone();
                    let constrain = *constrain_proportions;
                    let locked = *locked;
                    panel = panel
                        .child(prop_row(
                            t!("er.diagram.prop_text").to_string(),
                            Input::new(&controls.text_input).small(),
                            cx,
                        ))
                        .child(prop_row(
                            t!("er.diagram.prop_url").to_string(),
                            Input::new(&controls.url_input).small(),
                            cx,
                        ))
                        .child(prop_row(
                            t!("er.diagram.prop_font_size").to_string(),
                            stepper_row(
                                "er-prop-note-font",
                                format!("{:.0}", font_size),
                                move |this, delta, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| {
                                            adjust_note_font(d, sel_id, delta as f32)
                                        }),
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            cx,
                        ))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("er-prop-note-bold")
                                        .small()
                                        .map(|b| if bold { b.primary() } else { b.outline() })
                                        .label(t!("er.diagram.prop_bold").to_string())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            mutate_diagram(
                                                this,
                                                Box::new(move |d| toggle_note_bold(d, sel_id)),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("er-prop-note-italic")
                                        .small()
                                        .map(|b| if italic { b.primary() } else { b.outline() })
                                        .label(t!("er.diagram.prop_italic").to_string())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            mutate_diagram(
                                                this,
                                                Box::new(move |d| toggle_note_italic(d, sel_id)),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .child(prop_row(
                            t!("er.diagram.prop_color").to_string(),
                            color_swatches(
                                "er-prop-note-color",
                                cur_color.as_deref(),
                                move |this, next, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| {
                                            set_item_color(d, sel_id, next.map(str::to_string))
                                        }),
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            cx,
                        ))
                        .child(
                            Checkbox::new("er-prop-note-constrain")
                                .small()
                                .checked(constrain)
                                .label(t!("er.diagram.prop_constrain").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_item_constrain(d, sel_id)),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Checkbox::new("er-prop-note-locked")
                                .small()
                                .checked(locked)
                                .label(t!("er.diagram.prop_locked").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_item_locked(d, sel_id)),
                                        cx,
                                    );
                                })),
                        );
                }
                DiagramItemDoc::Image {
                    opacity,
                    constrain_proportions,
                    locked,
                    ..
                } => {
                    let opacity = *opacity;
                    let constrain = *constrain_proportions;
                    let locked = *locked;
                    panel = panel
                        .child(prop_row(
                            t!("er.diagram.prop_opacity").to_string(),
                            stepper_row(
                                "er-prop-image-opacity",
                                format!("{}%", (opacity * 100.0).round() as i32),
                                move |this, delta, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| {
                                            adjust_image_opacity(d, sel_id, delta as f32 * 0.1)
                                        }),
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            cx,
                        ))
                        .child(prop_row(
                            t!("er.diagram.prop_url").to_string(),
                            Input::new(&controls.url_input).small(),
                            cx,
                        ))
                        .child(
                            Checkbox::new("er-prop-img-constrain")
                                .small()
                                .checked(constrain)
                                .label(t!("er.diagram.prop_constrain").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_item_constrain(d, sel_id)),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Checkbox::new("er-prop-img-locked")
                                .small()
                                .checked(locked)
                                .label(t!("er.diagram.prop_locked").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_item_locked(d, sel_id)),
                                        cx,
                                    );
                                })),
                        );
                }
                DiagramItemDoc::Shape {
                    shape,
                    fill_color,
                    dashed,
                    act_as_connector,
                    constrain_proportions,
                    locked,
                    ..
                } => {
                    let cur_color = fill_color.clone();
                    let dashed = *dashed;
                    let is_line = shape.is_line_like();
                    let act_as_connector = *act_as_connector;
                    let constrain = *constrain_proportions;
                    let locked = *locked;
                    panel = panel
                        .child(prop_row(
                            t!("er.diagram.prop_color").to_string(),
                            color_swatches(
                                "er-prop-shape-color",
                                cur_color.as_deref(),
                                move |this, next, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| {
                                            set_item_color(d, sel_id, next.map(str::to_string))
                                        }),
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            cx,
                        ))
                        .child(
                            Checkbox::new("er-prop-shape-dashed")
                                .small()
                                .checked(dashed)
                                .label(t!("er.diagram.prop_dashed").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_shape_dashed(d, sel_id)),
                                        cx,
                                    );
                                })),
                        )
                        .when(is_line, |col| {
                            col.child(
                                Checkbox::new("er-prop-shape-connector")
                                    .small()
                                    .checked(act_as_connector)
                                    .label(t!("er.diagram.prop_act_as_connector").to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        mutate_diagram(
                                            this,
                                            Box::new(move |d| {
                                                toggle_shape_act_as_connector(d, sel_id)
                                            }),
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child(
                            Checkbox::new("er-prop-shape-constrain")
                                .small()
                                .checked(constrain)
                                .label(t!("er.diagram.prop_constrain").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_item_constrain(d, sel_id)),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Checkbox::new("er-prop-shape-locked")
                                .small()
                                .checked(locked)
                                .label(t!("er.diagram.prop_locked").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    mutate_diagram(
                                        this,
                                        Box::new(move |d| toggle_item_locked(d, sel_id)),
                                        cx,
                                    );
                                })),
                        );
                }
            }
            return panel.overflow_y_scrollbar().into_any_element();
        }

        if let Some(layer) = diagram.layers.iter().find(|l| l.id == sel_id) {
            let cur_color = layer.color.clone();
            let title_top = layer.title_top;
            let font_size = layer.font_size;
            let locked = layer.locked;
            return panel
                .child(
                    div()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(p.label_secondary)
                        .child(t!("er.diagram.prop_item_section").to_string()),
                )
                .child(prop_row(
                    t!("er.diagram.prop_text").to_string(),
                    Input::new(&controls.text_input).small(),
                    cx,
                ))
                .child(
                    Checkbox::new("er-prop-layer-title-top")
                        .small()
                        .checked(title_top)
                        .label(t!("er.diagram.prop_layer_title_pos").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| toggle_layer_title_top(d, sel_id)),
                                cx,
                            );
                        })),
                )
                .child(prop_row(
                    t!("er.diagram.prop_font_size").to_string(),
                    stepper_row(
                        "er-prop-layer-font",
                        format!("{:.0}", font_size),
                        move |this, delta, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| adjust_layer_font(d, sel_id, delta as f32)),
                                cx,
                            );
                        },
                        cx,
                    ),
                    cx,
                ))
                .child(prop_row(
                    t!("er.diagram.prop_color").to_string(),
                    color_swatches(
                        "er-prop-layer-color",
                        cur_color.as_deref(),
                        move |this, next, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| {
                                    set_layer_color(d, sel_id, next.map(str::to_string))
                                }),
                                cx,
                            );
                        },
                        cx,
                    ),
                    cx,
                ))
                .child(
                    Checkbox::new("er-prop-layer-locked")
                        .small()
                        .checked(locked)
                        .label(t!("er.diagram.prop_locked").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| toggle_layer_locked(d, sel_id)),
                                cx,
                            );
                        })),
                )
                .overflow_y_scrollbar()
                .into_any_element();
        }

        if let Some(conn) = diagram.connectors.iter().find(|c| c.id == sel_id) {
            return render_connector_props(panel, sel_id, conn, mutate_diagram, cx)
                .overflow_y_scrollbar()
                .into_any_element();
        }
    }

    // Diagram-level properties (default view when no single item/connector is selected).
    let active_model_name: SharedString = diagram
        .default_model_id
        .and_then(|mid| doc.model(mid))
        .map(|m| m.name.clone())
        .unwrap_or_else(|| "—".to_string())
        .into();

    panel = panel
        .child(
            div()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(p.label_secondary)
                .child(t!("er.diagram.prop_diagram_section").to_string()),
        )
        .child(prop_row(
            t!("er.diagram.prop_default_model").to_string(),
            h_flex()
                .gap_1()
                .flex_wrap()
                .when(doc.models.is_empty(), |row| {
                    row.child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .child(active_model_name),
                    )
                })
                .children(doc.models.iter().enumerate().map(|(ix, model)| {
                    let mid: Uuid = model.id;
                    let active = diagram.default_model_id == Some(mid);
                    Button::new(("er-prop-default-model", ix))
                        .xsmall()
                        .map(|b| if active { b.primary() } else { b.outline() })
                        .child(
                            div()
                                .max_w(tokens::Pt(90.).rems())
                                .child(truncated(("er-prop-dm-lbl", ix), model.name.clone())),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| {
                                    if d.default_model_id == Some(mid) {
                                        return false;
                                    }
                                    d.default_model_id = Some(mid);
                                    true
                                }),
                                cx,
                            );
                        }))
                })),
            cx,
        ))
        .child(prop_row(
            t!("er.diagram.prop_symbol_style").to_string(),
            symbol_style_group(
                "er-prop-diag-style",
                diagram.symbol_style,
                move |this, next, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(move |d| {
                            if d.symbol_style == next {
                                return false;
                            }
                            d.symbol_style = next;
                            true
                        }),
                        cx,
                    );
                },
                cx,
            ),
            cx,
        ))
        .child(
            Checkbox::new("er-prop-diag-mono")
                .small()
                .checked(diagram.monochrome)
                .label(t!("er.diagram.prop_monochrome").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(|d| {
                            d.monochrome = !d.monochrome;
                            true
                        }),
                        cx,
                    );
                })),
        )
        .child(
            Checkbox::new("er-prop-diag-obj-comments")
                .small()
                .checked(diagram.show_object_comments)
                .label(t!("er.diagram.prop_show_obj_comments").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(|d| {
                            d.show_object_comments = !d.show_object_comments;
                            true
                        }),
                        cx,
                    );
                })),
        )
        .child(
            Checkbox::new("er-prop-diag-col-comments")
                .small()
                .checked(diagram.show_column_comments)
                .label(t!("er.diagram.prop_show_col_comments").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(|d| {
                            d.show_column_comments = !d.show_column_comments;
                            true
                        }),
                        cx,
                    );
                })),
        )
        .child(
            Checkbox::new("er-prop-diag-db-name")
                .small()
                .checked(diagram.show_database_name)
                .label(t!("er.diagram.prop_show_db_name").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(|d| {
                            d.show_database_name = !d.show_database_name;
                            true
                        }),
                        cx,
                    );
                })),
        )
        .child(prop_row(
            t!("er.diagram.prop_paper_size").to_string(),
            h_flex().gap_1().children(
                [
                    ("A4", PaperSize::A4),
                    ("Letter", PaperSize::Letter),
                    ("A3", PaperSize::A3),
                    ("A5", PaperSize::A5),
                ]
                .into_iter()
                .map(|(lbl, sz)| {
                    let active = diagram.paper.size == sz;
                    Button::new(SharedString::from(format!("er-prop-paper-{lbl}")))
                        .xsmall()
                        .map(|b| if active { b.primary() } else { b.outline() })
                        .label(lbl)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| {
                                    if d.paper.size == sz {
                                        return false;
                                    }
                                    d.paper.size = sz;
                                    true
                                }),
                                cx,
                            );
                        }))
                }),
            ),
            cx,
        ))
        .child(prop_row(
            t!("er.diagram.prop_orientation").to_string(),
            h_flex()
                .gap_1()
                .child(
                    Button::new("er-prop-orient-portrait")
                        .xsmall()
                        .map(|b| {
                            if diagram.paper.orientation == PaperOrientation::Portrait {
                                b.primary()
                            } else {
                                b.outline()
                            }
                        })
                        .label(t!("er.diagram.orient_portrait").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(|d| {
                                    if d.paper.orientation == PaperOrientation::Portrait {
                                        return false;
                                    }
                                    d.paper.orientation = PaperOrientation::Portrait;
                                    true
                                }),
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("er-prop-orient-landscape")
                        .xsmall()
                        .map(|b| {
                            if diagram.paper.orientation == PaperOrientation::Landscape {
                                b.primary()
                            } else {
                                b.outline()
                            }
                        })
                        .label(t!("er.diagram.orient_landscape").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(|d| {
                                    if d.paper.orientation == PaperOrientation::Landscape {
                                        return false;
                                    }
                                    d.paper.orientation = PaperOrientation::Landscape;
                                    true
                                }),
                                cx,
                            );
                        })),
                ),
            cx,
        ))
        .child(prop_row(
            t!("er.diagram.prop_pages").to_string(),
            h_flex()
                .gap_1p5()
                .child(stepper_row(
                    "er-prop-pages-x",
                    diagram.pages_x.to_string(),
                    move |this, delta, _, cx| {
                        mutate_diagram(
                            this,
                            Box::new(move |d| {
                                let next = d.pages_x.saturating_add_signed(delta).clamp(1, 20);
                                if next == d.pages_x {
                                    return false;
                                }
                                d.pages_x = next;
                                true
                            }),
                            cx,
                        );
                    },
                    cx,
                ))
                .child(div().text_size(tokens::font::SIZE_SMALL.rems()).child("×"))
                .child(stepper_row(
                    "er-prop-pages-y",
                    diagram.pages_y.to_string(),
                    move |this, delta, _, cx| {
                        mutate_diagram(
                            this,
                            Box::new(move |d| {
                                let next = d.pages_y.saturating_add_signed(delta).clamp(1, 20);
                                if next == d.pages_y {
                                    return false;
                                }
                                d.pages_y = next;
                                true
                            }),
                            cx,
                        );
                    },
                    cx,
                )),
            cx,
        ))
        .child(
            Checkbox::new("er-prop-diag-grid")
                .small()
                .checked(diagram.show_grid)
                .label(t!("er.diagram.grid_toggle").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(|d| {
                            d.show_grid = !d.show_grid;
                            true
                        }),
                        cx,
                    );
                })),
        )
        .child(
            Checkbox::new("er-prop-diag-borders")
                .small()
                .checked(diagram.show_page_borders)
                .label(t!("er.diagram.page_borders_toggle").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(|d| {
                            d.show_page_borders = !d.show_page_borders;
                            true
                        }),
                        cx,
                    );
                })),
        )
        .child(
            Checkbox::new("er-prop-diag-snap")
                .small()
                .checked(diagram.snap_to_grid)
                .label(t!("er.diagram.snap_grid_toggle").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(|d| {
                            d.snap_to_grid = !d.snap_to_grid;
                            true
                        }),
                        cx,
                    );
                })),
        );

    panel.overflow_y_scrollbar().into_any_element()
}

fn render_connector_props<V: 'static>(
    panel: gpui_kit::Stateful<gpui_kit::Div>,
    conn_id: u64,
    conn: &DiagramConnectorDoc,
    mutate_diagram: impl Fn(&mut V, Box<dyn FnOnce(&mut DiagramDoc) -> bool>, &mut Context<V>)
    + Copy
    + 'static,
    cx: &mut Context<V>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let p = palette(cx);
    let style = conn.style;
    let dashed = conn.dashed;
    let show_name = conn.show_name;
    let locked = conn.locked;
    let cur_color = conn.color.clone();

    panel
        .child(
            div()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(p.label_secondary)
                .child(t!("er.diagram.prop_item_section").to_string()),
        )
        .child(prop_row(
            t!("er.diagram.prop_line_style").to_string(),
            h_flex()
                .gap_1()
                .child(
                    Button::new("er-prop-conn-straight")
                        .xsmall()
                        .map(|b| {
                            if style == ConnectorStyle::Straight {
                                b.primary()
                            } else {
                                b.outline()
                            }
                        })
                        .label(t!("er.diagram.line_straight").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| {
                                    set_connector_style(d, conn_id, ConnectorStyle::Straight)
                                }),
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("er-prop-conn-orthogonal")
                        .xsmall()
                        .map(|b| {
                            if style == ConnectorStyle::Orthogonal {
                                b.primary()
                            } else {
                                b.outline()
                            }
                        })
                        .label(t!("er.diagram.line_orthogonal").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| {
                                    set_connector_style(d, conn_id, ConnectorStyle::Orthogonal)
                                }),
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("er-prop-conn-curved")
                        .xsmall()
                        .map(|b| {
                            if style == ConnectorStyle::Curved {
                                b.primary()
                            } else {
                                b.outline()
                            }
                        })
                        .label(t!("er.diagram.line_curved").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            mutate_diagram(
                                this,
                                Box::new(move |d| {
                                    set_connector_style(d, conn_id, ConnectorStyle::Curved)
                                }),
                                cx,
                            );
                        })),
                ),
            cx,
        ))
        .child(prop_row(
            t!("er.diagram.prop_color").to_string(),
            color_swatches(
                "er-prop-conn-color",
                cur_color.as_deref(),
                move |this, next, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(move |d| {
                            set_connector_color(d, conn_id, next.map(str::to_string))
                        }),
                        cx,
                    );
                },
                cx,
            ),
            cx,
        ))
        .child(
            Checkbox::new("er-prop-conn-dashed")
                .small()
                .checked(dashed)
                .label(t!("er.diagram.prop_dashed").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(move |d| toggle_connector_dashed(d, conn_id)),
                        cx,
                    );
                })),
        )
        .child(
            Checkbox::new("er-prop-conn-show-name")
                .small()
                .checked(show_name)
                .label(t!("er.diagram.prop_show_name").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(move |d| toggle_connector_show_name(d, conn_id)),
                        cx,
                    );
                })),
        )
        .child(
            Checkbox::new("er-prop-conn-locked")
                .small()
                .checked(locked)
                .label(t!("er.diagram.prop_locked").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    mutate_diagram(
                        this,
                        Box::new(move |d| toggle_connector_locked(d, conn_id)),
                        cx,
                    );
                })),
        )
}

fn symbol_style_group<V: 'static>(
    prefix: &'static str,
    current: SymbolStyle,
    on_pick: impl Fn(&mut V, SymbolStyle, &mut Window, &mut Context<V>) + Copy + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    h_flex()
        .gap_1()
        .child(
            Button::new(SharedString::from(format!("{prefix}-auto")))
                .xsmall()
                .map(|b| {
                    if current == SymbolStyle::Auto {
                        b.primary()
                    } else {
                        b.outline()
                    }
                })
                .label(t!("er.diagram.style_auto").to_string())
                .on_click(cx.listener(move |this, _, window, cx| {
                    on_pick(this, SymbolStyle::Auto, window, cx)
                })),
        )
        .child(
            Button::new(SharedString::from(format!("{prefix}-standard")))
                .xsmall()
                .map(|b| {
                    if current == SymbolStyle::Standard {
                        b.primary()
                    } else {
                        b.outline()
                    }
                })
                .label(t!("er.diagram.style_standard").to_string())
                .on_click(cx.listener(move |this, _, window, cx| {
                    on_pick(this, SymbolStyle::Standard, window, cx)
                })),
        )
        .child(
            Button::new(SharedString::from(format!("{prefix}-compact")))
                .xsmall()
                .map(|b| {
                    if current == SymbolStyle::Compact {
                        b.primary()
                    } else {
                        b.outline()
                    }
                })
                .label(t!("er.diagram.style_compact").to_string())
                .on_click(cx.listener(move |this, _, window, cx| {
                    on_pick(this, SymbolStyle::Compact, window, cx)
                })),
        )
        .into_any_element()
}

fn stepper_row<V: 'static>(
    prefix: &'static str,
    value_label: String,
    on_step: impl Fn(&mut V, i32, &mut Window, &mut Context<V>) + Copy + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    h_flex()
        .gap_1()
        .items_center()
        .child(
            Button::new(SharedString::from(format!("{prefix}-dec")))
                .xsmall()
                .outline()
                .icon(lucide("minus"))
                .on_click(cx.listener(move |this, _, window, cx| on_step(this, -1, window, cx))),
        )
        .child(
            div()
                .min_w(tokens::Pt(24.).rems())
                .text_center()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .child(value_label),
        )
        .child(
            Button::new(SharedString::from(format!("{prefix}-inc")))
                .xsmall()
                .outline()
                .icon(lucide("plus"))
                .on_click(cx.listener(move |this, _, window, cx| on_step(this, 1, window, cx))),
        )
        .into_any_element()
}

fn set_item_color(diagram: &mut DiagramDoc, id: u64, next: Option<String>) -> bool {
    let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) else {
        return false;
    };
    match item {
        DiagramItemDoc::Table { color, .. }
        | DiagramItemDoc::View { color, .. }
        | DiagramItemDoc::Function { color, .. }
        | DiagramItemDoc::Entity { color, .. }
        | DiagramItemDoc::Note { color, .. } => {
            if *color == next {
                return false;
            }
            *color = next;
            true
        }
        DiagramItemDoc::Shape {
            fill_color,
            stroke_color,
            ..
        } => {
            if *fill_color == next && *stroke_color == next {
                return false;
            }
            *fill_color = next.clone();
            *stroke_color = next;
            true
        }
        DiagramItemDoc::Image { .. } => false,
    }
}

fn set_item_style_override(diagram: &mut DiagramDoc, id: u64, next: Option<SymbolStyle>) -> bool {
    let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) else {
        return false;
    };
    match item {
        DiagramItemDoc::Table { style_override, .. }
        | DiagramItemDoc::View { style_override, .. }
        | DiagramItemDoc::Function { style_override, .. }
        | DiagramItemDoc::Entity { style_override, .. } => {
            if *style_override == next {
                return false;
            }
            *style_override = next;
            true
        }
        _ => false,
    }
}

fn toggle_card_bold_border(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) else {
        return false;
    };
    match item {
        DiagramItemDoc::Table { bold_border, .. }
        | DiagramItemDoc::View { bold_border, .. }
        | DiagramItemDoc::Function { bold_border, .. }
        | DiagramItemDoc::Entity { bold_border, .. } => {
            *bold_border = !*bold_border;
            true
        }
        _ => false,
    }
}

fn toggle_item_constrain(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) else {
        return false;
    };
    match item {
        DiagramItemDoc::Table {
            constrain_proportions,
            ..
        }
        | DiagramItemDoc::View {
            constrain_proportions,
            ..
        }
        | DiagramItemDoc::Function {
            constrain_proportions,
            ..
        }
        | DiagramItemDoc::Entity {
            constrain_proportions,
            ..
        }
        | DiagramItemDoc::Note {
            constrain_proportions,
            ..
        }
        | DiagramItemDoc::Image {
            constrain_proportions,
            ..
        }
        | DiagramItemDoc::Shape {
            constrain_proportions,
            ..
        } => {
            *constrain_proportions = !*constrain_proportions;
            true
        }
    }
}

fn toggle_item_locked(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) else {
        return false;
    };
    item.set_locked(!item.locked());
    true
}

fn adjust_note_font(diagram: &mut DiagramDoc, id: u64, delta: f32) -> bool {
    let Some(DiagramItemDoc::Note { font_size, .. }) =
        diagram.items.iter_mut().find(|i| i.id() == id)
    else {
        return false;
    };
    let next = (*font_size + delta).clamp(8.0, 48.0);
    if (next - *font_size).abs() < f32::EPSILON {
        return false;
    }
    *font_size = next;
    true
}

fn toggle_note_bold(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(DiagramItemDoc::Note { bold, .. }) = diagram.items.iter_mut().find(|i| i.id() == id)
    else {
        return false;
    };
    *bold = !*bold;
    true
}

fn toggle_note_italic(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(DiagramItemDoc::Note { italic, .. }) = diagram.items.iter_mut().find(|i| i.id() == id)
    else {
        return false;
    };
    *italic = !*italic;
    true
}

fn adjust_image_opacity(diagram: &mut DiagramDoc, id: u64, delta: f32) -> bool {
    let Some(DiagramItemDoc::Image { opacity, .. }) =
        diagram.items.iter_mut().find(|i| i.id() == id)
    else {
        return false;
    };
    let next = (*opacity + delta).clamp(0.1, 1.0);
    if (next - *opacity).abs() < 0.001 {
        return false;
    }
    *opacity = next;
    true
}

fn toggle_shape_dashed(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(DiagramItemDoc::Shape { dashed, .. }) =
        diagram.items.iter_mut().find(|i| i.id() == id)
    else {
        return false;
    };
    *dashed = !*dashed;
    true
}

fn toggle_shape_act_as_connector(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(DiagramItemDoc::Shape {
        act_as_connector, ..
    }) = diagram.items.iter_mut().find(|i| i.id() == id)
    else {
        return false;
    };
    *act_as_connector = !*act_as_connector;
    true
}

fn toggle_layer_title_top(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(layer) = diagram.layers.iter_mut().find(|l| l.id == id) else {
        return false;
    };
    layer.title_top = !layer.title_top;
    true
}

fn adjust_layer_font(diagram: &mut DiagramDoc, id: u64, delta: f32) -> bool {
    let Some(layer) = diagram.layers.iter_mut().find(|l| l.id == id) else {
        return false;
    };
    let next = (layer.font_size + delta).clamp(8.0, 48.0);
    if (next - layer.font_size).abs() < f32::EPSILON {
        return false;
    }
    layer.font_size = next;
    true
}

fn set_layer_color(diagram: &mut DiagramDoc, id: u64, next: Option<String>) -> bool {
    let Some(layer) = diagram.layers.iter_mut().find(|l| l.id == id) else {
        return false;
    };
    if layer.color == next {
        return false;
    }
    layer.color = next;
    true
}

fn set_layer_locked(diagram: &mut DiagramDoc, id: u64, next: bool) -> bool {
    let Some(layer) = diagram.layers.iter_mut().find(|l| l.id == id) else {
        return false;
    };
    if layer.locked == next {
        return false;
    }
    layer.locked = next;
    true
}

fn toggle_layer_locked(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(layer) = diagram.layers.iter().find(|l| l.id == id) else {
        return false;
    };
    set_layer_locked(diagram, id, !layer.locked)
}

fn set_connector_style(diagram: &mut DiagramDoc, id: u64, style: ConnectorStyle) -> bool {
    let Some(conn) = diagram.connectors.iter_mut().find(|c| c.id == id) else {
        return false;
    };
    if conn.style == style {
        return false;
    }
    conn.style = style;
    true
}

fn set_connector_color(diagram: &mut DiagramDoc, id: u64, color: Option<String>) -> bool {
    let Some(conn) = diagram.connectors.iter_mut().find(|c| c.id == id) else {
        return false;
    };
    if conn.color == color {
        return false;
    }
    conn.color = color;
    true
}

fn toggle_connector_dashed(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(conn) = diagram.connectors.iter_mut().find(|c| c.id == id) else {
        return false;
    };
    conn.dashed = !conn.dashed;
    true
}

fn toggle_connector_show_name(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(conn) = diagram.connectors.iter_mut().find(|c| c.id == id) else {
        return false;
    };
    conn.show_name = !conn.show_name;
    true
}

fn toggle_connector_locked(diagram: &mut DiagramDoc, id: u64) -> bool {
    let Some(conn) = diagram.connectors.iter_mut().find(|c| c.id == id) else {
        return false;
    };
    conn.locked = !conn.locked;
    true
}
