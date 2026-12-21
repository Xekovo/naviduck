//! Diagram minimap overview and zoom slider bar (`VFNavigationTools`, 70-models-er.md §6).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue, ValueMapping};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, BorderStyle, Context, Corners, Entity, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, PaintQuad, ParentElement as _,
    Render, Styled as _, Subscription, Window, canvas, div, fill, quad,
};
use naviduck_util::diagram::{Point, Rect, Viewport};

use crate::assets::lucide;
use crate::diagram::view::{DiagramView, DiagramViewEvent};
use crate::tokens::{self, palette};

pub struct DiagramOverview {
    diagram: Entity<DiagramView>,
    zoom_slider: Entity<SliderState>,
    dragging: bool,
    syncing_slider: bool,
    map_bounds: Rc<RefCell<Rect>>,
    _subs: Vec<Subscription>,
}

fn pixels(value: f32) -> gpui_kit::Pixels {
    // raw-px: minimap geometry derives from world-to-minimap scale transform
    gpui_kit::px(value)
}

impl DiagramOverview {
    pub fn new(diagram: Entity<DiagramView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_zoom = diagram.read(cx).viewport.zoom();
        let zoom_slider = cx.new(|_| {
            SliderState::new()
                .min(Viewport::MIN_ZOOM)
                .max(Viewport::MAX_ZOOM)
                .step(0.05)
                .mapping(ValueMapping::Linear)
                .default_value(SliderValue::Single(initial_zoom))
        });

        let diagram_for_slider = diagram.clone();
        let sub_slider = cx.subscribe(&zoom_slider, move |this, _, event: &SliderEvent, cx| {
            if this.syncing_slider {
                return;
            }
            let (SliderEvent::Change(val) | SliderEvent::Release(val)) = event;
            let target = val.start();
            diagram_for_slider.update(cx, |d, cx| d.set_zoom(target, cx));
        });

        let sub_diagram = cx.subscribe_in(
            &diagram,
            window,
            |this, _, event: &DiagramViewEvent, window, cx| {
                if let DiagramViewEvent::ViewportChanged(vp) = event {
                    this.syncing_slider = true;
                    let zoom = vp.zoom();
                    this.zoom_slider.update(cx, |s, cx| {
                        s.set_value(SliderValue::Single(zoom), window, cx);
                    });
                    this.syncing_slider = false;
                    cx.notify();
                }
            },
        );

        let obs_diagram = cx.observe_in(&diagram, window, |this, diagram, window, cx| {
            let zoom = diagram.read(cx).viewport.zoom();
            if (this.zoom_slider.read(cx).value().start() - zoom).abs() > 0.01 {
                this.syncing_slider = true;
                this.zoom_slider.update(cx, |s, cx| {
                    s.set_value(SliderValue::Single(zoom), window, cx);
                });
                this.syncing_slider = false;
            }
            cx.notify();
        });

        Self {
            diagram,
            zoom_slider,
            dragging: false,
            syncing_slider: false,
            map_bounds: Rc::new(RefCell::new(Rect::new(0.0, 0.0, 1.0, 1.0))),
            _subs: vec![sub_slider, sub_diagram, obs_diagram],
        }
    }

    fn minimap_transform(&self, cx: &App) -> (Rect, f32, Point) {
        let map = *self.map_bounds.borrow();
        let scene = self.diagram.read(cx).scene_bounds();
        let pad = 8.0;
        let avail_w = (map.width - pad * 2.0).max(1.0);
        let avail_h = (map.height - pad * 2.0).max(1.0);
        let scale = (avail_w / scene.width.max(1.0)).min(avail_h / scene.height.max(1.0));
        let offset = Point::new(
            (map.width - scene.width * scale) / 2.0 - scene.x * scale,
            (map.height - scene.height * scale) / 2.0 - scene.y * scale,
        );
        (scene, scale, offset)
    }

    fn pan_to_pointer(&self, position: gpui_kit::Point<gpui_kit::Pixels>, cx: &mut Context<Self>) {
        let map = *self.map_bounds.borrow();
        let local_x = f32::from(position.x) - map.x;
        let local_y = f32::from(position.y) - map.y;
        let (_, scale, offset) = self.minimap_transform(cx);
        let world = Point::new((local_x - offset.x) / scale, (local_y - offset.y) / scale);
        self.diagram.update(cx, |d, cx| d.pan_center_to(world, cx));
    }
}

impl Render for DiagramOverview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let d = self.diagram.read(cx);
        let zoom = d.viewport.zoom();
        let zoom_pct = format!("{}%", (zoom * 100.0).round() as i32);
        let items: Vec<Rect> = d.items.iter().map(|i| i.rect()).collect();
        let canvas_size = d.canvas_size();
        let vp = d.viewport;
        let (_, scale, offset) = self.minimap_transform(cx);
        let map_bounds = self.map_bounds.clone();
        let scene_bounds = d.scene_bounds();

        let minimap = canvas(
            move |bounds, _, _| {
                let b = Rect::new(
                    f32::from(bounds.origin.x),
                    f32::from(bounds.origin.y),
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                );
                *map_bounds.borrow_mut() = b;
                let mut quads: Vec<PaintQuad> = Vec::new();
                quads.push(fill(bounds, p.window_bg));

                let to_win = |r: Rect| {
                    gpui_kit::Bounds::new(
                        gpui_kit::point(
                            pixels(b.x + r.x * scale + offset.x),
                            pixels(b.y + r.y * scale + offset.y),
                        ),
                        gpui_kit::size(
                            pixels((r.width * scale).max(2.0)),
                            pixels((r.height * scale).max(2.0)),
                        ),
                    )
                };

                // Scene border
                quads.push(quad(
                    to_win(scene_bounds),
                    Corners::default(),
                    p.fill_tertiary,
                    gpui_kit::Edges::all(pixels(1.0)),
                    p.separator,
                    BorderStyle::Solid,
                ));

                for item in &items {
                    quads.push(quad(
                        to_win(*item),
                        Corners::default(),
                        p.fill,
                        gpui_kit::Edges::all(pixels(0.5)),
                        p.label_tertiary,
                        BorderStyle::Solid,
                    ));
                }

                // Current viewport rectangle
                if canvas_size.width > 0.0 && canvas_size.height > 0.0 {
                    let visible = vp.screen_rect_to_world(Rect::new(
                        0.0,
                        0.0,
                        canvas_size.width,
                        canvas_size.height,
                    ));
                    quads.push(quad(
                        to_win(visible),
                        Corners::default(),
                        p.row_selected.alpha(0.25),
                        gpui_kit::Edges::all(pixels(1.5)),
                        p.accent,
                        BorderStyle::Solid,
                    ));
                }
                quads
            },
            move |_bounds, quads, window, _cx| {
                for q in quads {
                    window.paint_quad(q);
                }
            },
        )
        .size_full();

        v_flex()
            .size_full()
            .bg(p.window_bg)
            .border_t_1()
            .border_color(p.separator)
            .child(
                div()
                    .id("diagram-overview-map")
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            this.dragging = true;
                            this.pan_to_pointer(ev.position, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if this.dragging && ev.pressed_button.is_some() {
                            this.pan_to_pointer(ev.position, cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.dragging = false;
                        }),
                    )
                    .child(minimap),
            )
            .child(
                h_flex()
                    .h(tokens::diagram::OVERVIEW_ZOOM_BAR_HEIGHT.rems())
                    .px_2()
                    .gap_1()
                    .items_center()
                    .border_t_1()
                    .border_color(p.separator)
                    .child(
                        Button::new("diagram-zoom-out")
                            .ghost()
                            .xsmall()
                            .icon(lucide("zoom-out"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.diagram.update(cx, |d, cx| d.zoom_by(1.0 / 1.15, cx));
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Slider::new(&self.zoom_slider)),
                    )
                    .child(
                        Button::new("diagram-zoom-in")
                            .ghost()
                            .xsmall()
                            .icon(lucide("zoom-in"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.diagram.update(cx, |d, cx| d.zoom_by(1.15, cx));
                            })),
                    )
                    .child(
                        Button::new("diagram-zoom-reset")
                            .ghost()
                            .xsmall()
                            .label(zoom_pct)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.diagram.update(cx, |d, cx| d.reset_zoom(cx));
                            })),
                    ),
            )
    }
}
