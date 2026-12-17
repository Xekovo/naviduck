//! Slice 0 sample diagram (70-models-er.md §2): a flat scene built from table-card nodes,
//! connectors, shapes and images, with two screen renderers (absolutely positioned child
//! elements vs. one canvas) and enough interaction to verify headless coordinate conversion,
//! click hit testing, dragging, keyboard and clipboard.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, ClipboardItem, Context, Corners, FocusHandle, Focusable,
    Font, FontStyle, FontWeight, Hsla, Image as GpuiImage, ImageFormat as GpuiImageFormat,
    ImageSource, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement as _, Path, PathBuilder,
    Pixels, Render, ScrollEvent, ShapedLine, SharedString, Styled as _, TextAlign, TextRun, Window,
    canvas, div, fill, img, point, quad, size,
};
use naviduck_util::diagram::{Point, Rect, Viewport, hit_test, snap_point_to_grid};

use crate::diagram::measure::{DiagramTextCache, FittedText};
use crate::diagram::scene::{RasterFormat, Rgba, Scene, SceneItem, Stroke, TextStyle};
use crate::tokens::{self, Pt, palette};

/// Where an element sits in the diagram; all coordinates are world pt.
#[derive(Clone, Debug, PartialEq)]
pub struct SampleNode {
    pub id: u32,
    pub title: String,
    pub rows: Vec<String>,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SampleEdge {
    pub from: u32,
    pub to: u32,
}

/// Rendering strategy compared by the slice 0 benchmark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderMode {
    /// Rects/text/images as absolutely positioned child elements; grid, connectors and shapes
    /// painted by one background canvas.
    Hybrid,
    /// Every primitive (including card rects and text) painted by one canvas.
    CanvasOnly,
}

/// Colors used to build a scene for the screen or for export (export is always light).
#[derive(Clone, Copy, Debug)]
pub struct SceneTheme {
    pub background: Rgba,
    pub card: Rgba,
    pub card_header: Rgba,
    pub card_border: Rgba,
    pub title: Rgba,
    pub text: Rgba,
    pub edge: Rgba,
    pub accent: Rgba,
    pub grid: Rgba,
    pub page: Rgba,
    pub shape_fill: Rgba,
    pub shape_stroke: Rgba,
}

impl SceneTheme {
    /// Fixed white-background palette for exports (70-models-er.md §11).
    pub fn export() -> Self {
        Self {
            background: Rgba::WHITE,
            card: Rgba::WHITE,
            card_header: Rgba(238, 242, 247, 255),
            card_border: Rgba(140, 148, 158, 255),
            title: Rgba::BLACK,
            text: Rgba(38, 42, 48, 255),
            edge: Rgba(80, 86, 94, 255),
            accent: Rgba(0, 100, 225, 255),
            grid: Rgba(230, 230, 230, 255),
            page: Rgba(200, 202, 206, 255),
            shape_fill: Rgba(242, 244, 247, 255),
            shape_stroke: Rgba(110, 116, 124, 255),
        }
    }

    pub fn for_app(cx: &App) -> Self {
        let p = palette(cx);
        let grid = Rgba::from_hsla(p.grid);
        let page = Rgba::from_hsla(p.separator);
        Self {
            background: grid,
            card: Rgba::from_hsla(p.control_bg),
            card_header: Rgba::from_hsla(p.fill_tertiary),
            card_border: Rgba::from_hsla(p.separator),
            title: Rgba::from_hsla(p.label),
            text: Rgba::from_hsla(p.label_secondary),
            edge: Rgba::from_hsla(p.label_secondary),
            accent: Rgba::from_hsla(p.accent),
            grid,
            page,
            shape_fill: Rgba::from_hsla(p.fill),
            shape_stroke: Rgba::from_hsla(p.separator),
        }
    }
}

struct Drag {
    kind: DragKind,
}

enum DragKind {
    Node {
        id: u32,
        start_screen: Point,
        start_origin: Point,
    },
    Pan {
        start_screen: Point,
        start_pan: Point,
    },
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ClipboardNode {
    title: String,
    rows: Vec<String>,
    width: f32,
    height: f32,
}

/// A prototype diagram view that exercises the shared scene, viewport and export primitives.
pub struct SampleDiagram {
    pub nodes: Vec<SampleNode>,
    pub edges: Vec<SampleEdge>,
    pub shapes: Vec<SceneItem>,
    pub viewport: Viewport,
    pub grid: f32,
    pub mode: RenderMode,
    pub selected: Option<u32>,
    pub pan_tool: bool,
    focus: FocusHandle,
    /// Last painted canvas bounds in window pixels.
    canvas_bounds: Rc<RefCell<Rect>>,
    text_cache: RefCell<DiagramTextCache>,
    screen_image: Arc<GpuiImage>,
    drag: Option<Drag>,
    space_down: bool,
    last_pointer: Point,
}

impl Focusable for SampleDiagram {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn pixels(value: f32) -> Pixels {
    // raw-px: diagram geometry comes from the world-to-screen viewport transform
    gpui_kit::px(value)
}

fn gpui_point(p: Point) -> gpui_kit::Point<Pixels> {
    point(pixels(p.x), pixels(p.y))
}

fn gpui_bounds(rect: Rect) -> Bounds<Pixels> {
    Bounds::new(
        gpui_point(rect.origin()),
        size(pixels(rect.width), pixels(rect.height)),
    )
}

fn rect_from_bounds(bounds: Bounds<Pixels>) -> Rect {
    Rect::new(
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    )
}

fn edge_points(from: Rect, to: Rect) -> Vec<Point> {
    let start = Point::new(from.right(), from.y + from.height / 2.0);
    let end = Point::new(to.x, to.y + to.height / 2.0);
    let mid_x = if end.x >= start.x + 24.0 {
        (start.x + end.x) / 2.0
    } else {
        start.x.max(end.x) + 40.0
    };
    vec![
        start,
        Point::new(mid_x, start.y),
        Point::new(mid_x, end.y),
        end,
    ]
}

fn ellipse_path(rect: Rect, builder: &mut PathBuilder) {
    let cx = rect.x + rect.width / 2.0;
    let cy = rect.y + rect.height / 2.0;
    let rx = rect.width / 2.0;
    let ry = rect.height / 2.0;
    let k = 0.5522848;
    builder.move_to(gpui_point(Point::new(cx + rx, cy)));
    builder.cubic_bezier_to(
        gpui_point(Point::new(cx, cy + ry)),
        gpui_point(Point::new(cx + rx, cy + ry * k)),
        gpui_point(Point::new(cx + rx * k, cy + ry)),
    );
    builder.cubic_bezier_to(
        gpui_point(Point::new(cx - rx, cy)),
        gpui_point(Point::new(cx - rx * k, cy + ry)),
        gpui_point(Point::new(cx - rx, cy + ry * k)),
    );
    builder.cubic_bezier_to(
        gpui_point(Point::new(cx, cy - ry)),
        gpui_point(Point::new(cx - rx, cy - ry * k)),
        gpui_point(Point::new(cx - rx * k, cy - ry)),
    );
    builder.cubic_bezier_to(
        gpui_point(Point::new(cx + rx, cy)),
        gpui_point(Point::new(cx + rx * k, cy - ry)),
        gpui_point(Point::new(cx + rx, cy - ry * k)),
    );
    builder.close();
}

fn shape_font(style: &TextStyle) -> Font {
    let mut font = Font::default();
    if style.bold {
        font.weight = FontWeight::BOLD;
    }
    if style.italic {
        font.style = FontStyle::Italic;
    }
    font
}

struct CanvasOps {
    quads: Vec<PaintQuad>,
    paths: Vec<(Path<Pixels>, Hsla)>,
    texts: Vec<(gpui_kit::Point<Pixels>, Pixels, ShapedLine)>,
}

impl SampleDiagram {
    pub fn new(
        cx: &mut Context<Self>,
        nodes: Vec<SampleNode>,
        edges: Vec<SampleEdge>,
        mode: RenderMode,
    ) -> Self {
        let image = Arc::new(GpuiImage::from_bytes(
            GpuiImageFormat::Png,
            include_bytes!("../../assets/icons/db/redis.png").to_vec(),
        ));
        Self {
            nodes,
            edges,
            shapes: Vec::new(),
            viewport: Viewport::new(),
            grid: tokens::diagram::GRID_SIZE.value(),
            mode,
            selected: None,
            pan_tool: false,
            focus: cx.focus_handle(),
            canvas_bounds: Rc::new(RefCell::new(Rect::new(0.0, 0.0, 0.0, 0.0))),
            text_cache: RefCell::new(DiagramTextCache::new()),
            screen_image: image,
            drag: None,
            space_down: false,
            last_pointer: Point::new(0.0, 0.0),
        }
    }

    /// 200 table cards, 200 connectors and 20 shapes/images (slice 0 benchmark scene).
    pub fn benchmark(cx: &mut Context<Self>, mode: RenderMode) -> Self {
        let card_w = tokens::diagram::NODE_WIDTH.value();
        let gap_x = 60.0;
        let gap_y = 70.0;
        let row_h = tokens::diagram::NODE_ROW_HEIGHT.value();
        let header = tokens::diagram::NODE_HEADER_HEIGHT.value();
        let card_h = header + 4.0 * row_h;
        let mut nodes = Vec::with_capacity(200);
        for i in 0..200u32 {
            let col = i % 20;
            let row = i / 20;
            nodes.push(SampleNode {
                id: i,
                title: format!("table_{i} orders_customer"),
                rows: vec![
                    "id INT PRIMARY KEY".to_string(),
                    "name VARCHAR(255)".to_string(),
                    "created_at DATETIME".to_string(),
                    "notes TEXT".to_string(),
                ],
                rect: Rect::new(
                    40.0 + col as f32 * (card_w + gap_x),
                    40.0 + row as f32 * (card_h + gap_y),
                    card_w,
                    card_h,
                ),
            });
        }
        let edges = (0..200u32)
            .map(|i| SampleEdge {
                from: i,
                to: (i + 7) % 200,
            })
            .collect();
        let mut diagram = Self::new(cx, nodes, edges, mode);
        let img_bytes: Arc<[u8]> =
            Arc::from(include_bytes!("../../assets/icons/db/redis.png").to_vec());
        let base_y = 40.0 + 10.0 * (card_h + gap_y);
        for i in 0..18u32 {
            let x = 40.0 + (i % 9) as f32 * 100.0;
            let y = base_y + (i / 9) as f32 * 70.0;
            let item = match i % 3 {
                0 => SceneItem::Rect {
                    rect: Rect::new(x, y, 70.0, 34.0),
                    fill: Rgba(242, 244, 247, 255),
                    stroke: Some(Stroke::new(Rgba(110, 116, 124, 255), 1.0)),
                    radius: 4.0,
                },
                1 => SceneItem::Ellipse {
                    rect: Rect::new(x, y, 64.0, 40.0),
                    fill: Rgba(232, 238, 250, 255),
                    stroke: Some(Stroke::new(Rgba(110, 116, 124, 255), 1.0)),
                },
                _ => SceneItem::Path {
                    points: vec![
                        Point::new(x, y + 20.0),
                        Point::new(x + 30.0, y),
                        Point::new(x + 60.0, y + 30.0),
                    ],
                    stroke: Stroke::new(Rgba(110, 116, 124, 255), 1.0),
                    closed: false,
                    dash: Some([4.0, 3.0]),
                },
            };
            diagram.shapes.push(item);
        }
        for i in 0..2u32 {
            diagram.shapes.push(SceneItem::Image {
                rect: Rect::new(1000.0 + i as f32 * 80.0, base_y + 80.0, 32.0, 32.0),
                format: RasterFormat::Png,
                bytes: img_bytes.clone(),
            });
        }
        diagram
    }

    pub fn node(&self, id: u32) -> Option<&SampleNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: u32) -> Option<&mut SampleNode> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    pub fn scene_bounds(&self) -> Rect {
        let mut bounds: Option<Rect> = None;
        let mut add = |rect: Rect| {
            bounds = Some(match bounds {
                Some(current) => current.union(&rect),
                None => rect,
            });
        };
        for node in &self.nodes {
            add(node.rect);
        }
        for edge in &self.edges {
            if let (Some(from), Some(to)) = (self.node(edge.from), self.node(edge.to)) {
                for point in edge_points(from.rect, to.rect) {
                    add(Rect::new(point.x, point.y, 0.0, 0.0));
                }
            }
        }
        for item in &self.shapes {
            match item {
                SceneItem::Rect { rect, .. }
                | SceneItem::Ellipse { rect, .. }
                | SceneItem::Image { rect, .. } => add(*rect),
                SceneItem::Path { points, .. } => {
                    for point in points {
                        add(Rect::new(point.x, point.y, 0.0, 0.0));
                    }
                }
                SceneItem::Text { origin, .. } => add(Rect::new(origin.x, origin.y, 0.0, 0.0)),
            }
        }
        let bounds = bounds.unwrap_or(Rect::new(0.0, 0.0, 1.0, 1.0));
        Rect::new(
            bounds.x - 20.0,
            bounds.y - 20.0,
            bounds.width + 40.0,
            bounds.height + 40.0,
        )
    }

    /// Builds the shared scene from the current nodes, connectors and shapes.
    pub fn scene_with_theme(&self, window: &Window, theme: &SceneTheme) -> Scene {
        let mut scene = Scene {
            bounds: self.scene_bounds(),
            background: theme.background,
            items: Vec::new(),
        };
        for edge in &self.edges {
            if let (Some(from), Some(to)) = (self.node(edge.from), self.node(edge.to)) {
                scene.push(SceneItem::Path {
                    points: edge_points(from.rect, to.rect),
                    stroke: Stroke::new(theme.edge, tokens::diagram::CONNECTOR_WIDTH.value()),
                    closed: false,
                    dash: None,
                });
            }
        }
        scene.items.extend(self.shapes.iter().cloned());
        let rem = window.rem_size();
        let zoom = self.viewport.zoom();
        let mut cache = self.text_cache.borrow_mut();
        let title_style = TextStyle::new(tokens::font::SIZE_BODY.value(), theme.title).bold();
        let row_style = TextStyle::new(tokens::font::SIZE_SMALL.value(), theme.text);
        let header = tokens::diagram::NODE_HEADER_HEIGHT.value();
        let row_h = tokens::diagram::NODE_ROW_HEIGHT.value();
        let pad = 6.0;
        for node in &self.nodes {
            let selected = self.selected == Some(node.id);
            let border = if selected {
                theme.accent
            } else {
                theme.card_border
            };
            let stroke = Stroke::new(border, if selected { 2.0 } else { 1.0 });
            scene.push(SceneItem::Rect {
                rect: node.rect,
                fill: theme.card,
                stroke: Some(stroke),
                radius: 4.0,
            });
            scene.push(SceneItem::Rect {
                rect: Rect::new(node.rect.x, node.rect.y, node.rect.width, header),
                fill: theme.card_header,
                stroke: None,
                radius: 4.0,
            });
            let fitted: FittedText = cache.fit(
                window,
                &node.title,
                &title_style,
                node.rect.width - pad * 2.0,
                rem,
                zoom,
            );
            scene.push(SceneItem::Text {
                origin: Point::new(node.rect.x + pad, node.rect.y + 3.0),
                text: fitted.text,
                style: title_style,
                line_height: header - 3.0,
            });
            for (index, row) in node.rows.iter().enumerate() {
                let fitted = cache.fit(
                    window,
                    row,
                    &row_style,
                    node.rect.width - pad * 2.0,
                    rem,
                    zoom,
                );
                scene.push(SceneItem::Text {
                    origin: Point::new(
                        node.rect.x + pad,
                        node.rect.y + header + index as f32 * row_h,
                    ),
                    text: fitted.text,
                    style: row_style,
                    line_height: row_h,
                });
            }
        }
        scene
    }

    pub fn scene(&self, window: &Window, cx: &App) -> Scene {
        self.scene_with_theme(window, &SceneTheme::for_app(cx))
    }

    fn local_point(&self, position: gpui_kit::Point<Pixels>) -> Point {
        let bounds = *self.canvas_bounds.borrow();
        Point::new(
            f32::from(position.x) - bounds.x,
            f32::from(position.y) - bounds.y,
        )
    }

    fn hit_node(&self, world: Point) -> Option<u32> {
        let rects: Vec<(u32, Rect)> = self.nodes.iter().map(|n| (n.id, n.rect)).collect();
        hit_test(&rects, world)
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.take() else {
            return;
        };
        self.nodes.retain(|node| node.id != id);
        self.edges.retain(|edge| edge.from != id && edge.to != id);
        cx.notify();
    }

    fn copy_selected(&self, cx: &mut Context<Self>) {
        let Some(node) = self.selected.and_then(|id| self.node(id)) else {
            return;
        };
        let payload = ClipboardNode {
            title: node.title.clone(),
            rows: node.rows.clone(),
            width: node.rect.width,
            height: node.rect.height,
        };
        if let Ok(text) = serde_json::to_string(&payload) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .and_then(|text| serde_json::from_str::<ClipboardNode>(&text).ok())
        else {
            return;
        };
        let id = self.nodes.iter().map(|node| node.id).max().unwrap_or(0) + 1;
        let world = self.viewport.screen_to_world(self.last_pointer);
        let origin = snap_point_to_grid(world, self.grid);
        self.nodes.push(SampleNode {
            id,
            title: text.title,
            rows: text.rows,
            rect: Rect::new(origin.x, origin.y, text.width, text.height),
        });
        self.selected = Some(id);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let secondary = event.keystroke.modifiers.secondary(cx);
        let shift = event.keystroke.modifiers.shift;
        match key {
            "space" => {
                self.space_down = true;
            }
            "escape" => {
                self.selected = None;
                cx.notify();
            }
            "delete" | "backspace" if self.selected.is_some() => self.delete_selected(cx),
            "left" | "right" | "up" | "down" if self.selected.is_some() && !secondary => {
                let step = if shift {
                    tokens::diagram::GRID_SIZE.value()
                } else {
                    1.0
                };
                let (dx, dy) = match key {
                    "left" => (-step, 0.0),
                    "right" => (step, 0.0),
                    "up" => (0.0, -step),
                    _ => (0.0, step),
                };
                if let Some(id) = self.selected
                    && let Some(node) = self.node_mut(id)
                {
                    node.rect.x += dx;
                    node.rect.y += dy;
                }
                cx.notify();
            }
            "0" if secondary => {
                self.viewport.reset();
                cx.notify();
            }
            "c" if secondary => self.copy_selected(cx),
            "v" if secondary => self.paste(cx),
            "x" if secondary => {
                self.copy_selected(cx);
                self.delete_selected(cx);
            }
            _ => {}
        }
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key == "space" {
            self.space_down = false;
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let local = self.local_point(event.position);
        self.last_pointer = local;
        if event.button == MouseButton::Middle || self.space_down || self.pan_tool {
            self.drag = Some(Drag {
                kind: DragKind::Pan {
                    start_screen: local,
                    start_pan: self.viewport.pan(),
                },
            });
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        let world = self.viewport.screen_to_world(local);
        match self.hit_node(world) {
            Some(id) => {
                self.selected = Some(id);
                if let Some(node) = self.node(id) {
                    self.drag = Some(Drag {
                        kind: DragKind::Node {
                            id,
                            start_screen: local,
                            start_origin: node.rect.origin(),
                        },
                    });
                }
            }
            None => {
                self.selected = None;
                self.drag = None;
            }
        }
        cx.notify();
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let local = self.local_point(event.position);
        self.last_pointer = local;
        let Some(drag) = self.drag.as_ref() else {
            return;
        };
        if event.pressed_button.is_none() {
            return;
        }
        match drag.kind {
            DragKind::Node {
                id,
                start_screen,
                start_origin,
            } => {
                let zoom = self.viewport.zoom();
                let delta = Point::new(
                    (local.x - start_screen.x) / zoom,
                    (local.y - start_screen.y) / zoom,
                );
                let origin = snap_point_to_grid(
                    Point::new(start_origin.x + delta.x, start_origin.y + delta.y),
                    self.grid,
                );
                if let Some(node) = self.node_mut(id) {
                    node.rect.x = origin.x;
                    node.rect.y = origin.y;
                }
                cx.notify();
            }
            DragKind::Pan {
                start_screen,
                start_pan,
            } => {
                let pan = Point::new(
                    start_pan.x + local.x - start_screen.x,
                    start_pan.y + local.y - start_screen.y,
                );
                self.viewport = Viewport::from_parts(self.viewport.zoom(), pan);
                cx.notify();
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag = None;
    }

    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let local = self.local_point(window.mouse_position());
        let delta = event.delta.pixel_delta(window.line_height());
        cx.stop_propagation();
        if event.modifiers.platform {
            let dy = delta.y.as_f32();
            if dy != 0.0 {
                let factor = if dy > 0.0 { 1.1 } else { 1.0 / 1.1 };
                self.viewport.zoom_by_at(local, factor);
                cx.notify();
            }
        } else {
            self.viewport
                .pan_by(Point::new(-delta.x.as_f32(), -delta.y.as_f32()));
            cx.notify();
        }
    }

    fn render_card_children(
        &self,
        scene: &Scene,
        viewport: &Viewport,
        rem: Pixels,
        zoom: f32,
    ) -> Vec<AnyElement> {
        let mut children = Vec::new();
        for item in &scene.items {
            match item {
                SceneItem::Rect {
                    rect,
                    fill,
                    stroke,
                    radius,
                } => {
                    let screen = viewport.world_rect_to_screen(*rect);
                    let mut element = div()
                        .absolute()
                        .left(pixels(screen.x))
                        .top(pixels(screen.y))
                        .w(pixels(screen.width))
                        .h(pixels(screen.height))
                        .bg(fill.to_hsla());
                    if let Some(stroke) = stroke {
                        let width = Pt(stroke.width).to_pixels(rem) * zoom;
                        element = element.border_color(stroke.color.to_hsla());
                        element = if width.as_f32() > 1.5 {
                            element.border_2()
                        } else {
                            element.border_1()
                        };
                    }
                    if *radius > 0.0 {
                        element = element.rounded(pixels(radius * zoom));
                    }
                    children.push(element.into_any_element());
                }
                SceneItem::Text {
                    origin,
                    text,
                    style,
                    line_height,
                } => {
                    let screen = viewport.world_to_screen(*origin);
                    let font_size = Pt(style.size).to_pixels(rem) * zoom;
                    let line = Pt(*line_height).to_pixels(rem) * zoom;
                    let mut element = div()
                        .absolute()
                        .left(pixels(screen.x))
                        .top(pixels(screen.y))
                        .text_size(font_size)
                        .line_height(line)
                        .text_color(style.color.to_hsla())
                        .whitespace_nowrap()
                        .child(text.clone());
                    if style.bold {
                        element = element.font_weight(FontWeight::BOLD);
                    }
                    if style.italic {
                        element = element.italic();
                    }
                    children.push(element.into_any_element());
                }
                SceneItem::Image { rect, .. } => {
                    let screen = viewport.world_rect_to_screen(*rect);
                    children.push(
                        img(ImageSource::Image(self.screen_image.clone()))
                            .absolute()
                            .left(pixels(screen.x))
                            .top(pixels(screen.y))
                            .w(pixels(screen.width))
                            .h(pixels(screen.height))
                            .into_any_element(),
                    );
                }
                _ => {}
            }
        }
        children
    }

    fn render_image_children(&self, scene: &Scene, viewport: &Viewport) -> Vec<AnyElement> {
        let mut children = Vec::new();
        for item in &scene.items {
            if let SceneItem::Image { rect, .. } = item {
                let screen = viewport.world_rect_to_screen(*rect);
                children.push(
                    img(ImageSource::Image(self.screen_image.clone()))
                        .absolute()
                        .left(pixels(screen.x))
                        .top(pixels(screen.y))
                        .w(pixels(screen.width))
                        .h(pixels(screen.height))
                        .into_any_element(),
                );
            }
        }
        children
    }
}

#[allow(clippy::too_many_arguments)]
fn build_ops(
    scene: &Scene,
    viewport: &Viewport,
    bounds: Bounds<Pixels>,
    window: &Window,
    rem: Pixels,
    mode: RenderMode,
    zoom: f32,
    grid: f32,
    grid_color: Hsla,
    page_color: Hsla,
) -> CanvasOps {
    let mut ops = CanvasOps {
        quads: Vec::new(),
        paths: Vec::new(),
        texts: Vec::new(),
    };
    let origin = bounds.origin;
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if grid > 0.0 && width > 0.0 && height > 0.0 {
        let top_left = viewport.screen_to_world(Point::new(0.0, 0.0));
        let bottom_right = viewport.screen_to_world(Point::new(width, height));
        let start_x = (top_left.x / grid).floor() * grid;
        let start_y = (top_left.y / grid).floor() * grid;
        let mut x = start_x;
        while x <= bottom_right.x {
            let screen = viewport.world_to_screen(Point::new(x, 0.0)).x;
            ops.quads.push(fill(
                Bounds::new(
                    point(origin.x + pixels(screen), origin.y),
                    size(pixels(1.0), bounds.size.height),
                ),
                grid_color,
            ));
            x += grid;
        }
        let mut y = start_y;
        while y <= bottom_right.y {
            let screen = viewport.world_to_screen(Point::new(0.0, y)).y;
            ops.quads.push(fill(
                Bounds::new(
                    point(origin.x, origin.y + pixels(screen)),
                    size(bounds.size.width, pixels(1.0)),
                ),
                grid_color,
            ));
            y += grid;
        }
    }
    let page = Rect::new(
        0.0,
        0.0,
        tokens::diagram::PAGE_A4_WIDTH.value(),
        tokens::diagram::PAGE_A4_HEIGHT.value(),
    );
    let page_screen = viewport.world_rect_to_screen(page);
    let page_bounds = gpui_bounds(page_screen);
    ops.quads.push(quad(
        Bounds::new(
            point(
                origin.x + page_bounds.origin.x,
                origin.y + page_bounds.origin.y,
            ),
            page_bounds.size,
        ),
        Corners::default(),
        Rgba(0, 0, 0, 0).to_hsla(),
        pixels(1.0),
        page_color,
        BorderStyle::Solid,
    ));
    for item in &scene.items {
        match item {
            SceneItem::Rect {
                rect,
                fill,
                stroke,
                radius,
            } => {
                if mode == RenderMode::Hybrid {
                    continue;
                }
                let screen = viewport.world_rect_to_screen(*rect);
                let screen_bounds = Bounds::new(
                    gpui_point(Point::new(
                        screen.x + f32::from(origin.x),
                        screen.y + f32::from(origin.y),
                    )),
                    size(pixels(screen.width), pixels(screen.height)),
                );
                let border = stroke
                    .map(|s| Pt(s.width).to_pixels(rem) * zoom)
                    .unwrap_or(Pixels::ZERO);
                ops.quads.push(quad(
                    screen_bounds,
                    pixels(*radius * zoom),
                    fill.to_hsla(),
                    border,
                    stroke
                        .map(|s| s.color.to_hsla())
                        .unwrap_or_else(Hsla::default),
                    BorderStyle::Solid,
                ));
            }
            SceneItem::Ellipse { rect, fill, stroke } => {
                let screen = viewport.world_rect_to_screen(*rect);
                let screen = Rect::new(
                    screen.x + f32::from(origin.x),
                    screen.y + f32::from(origin.y),
                    screen.width,
                    screen.height,
                );
                let mut builder = PathBuilder::fill();
                ellipse_path(screen, &mut builder);
                if let Ok(path) = builder.build() {
                    ops.paths.push((path, fill.to_hsla()));
                }
                if let Some(stroke) = stroke {
                    let mut builder = PathBuilder::stroke(Pt(stroke.width).to_pixels(rem) * zoom);
                    ellipse_path(screen, &mut builder);
                    if let Ok(path) = builder.build() {
                        ops.paths.push((path, stroke.color.to_hsla()));
                    }
                }
            }
            SceneItem::Path {
                points,
                stroke,
                dash,
                ..
            } => {
                let mut builder = PathBuilder::stroke(Pt(stroke.width).to_pixels(rem) * zoom);
                if let Some(dash) = dash {
                    builder = builder.dash_array(&[
                        Pt(dash[0]).to_pixels(rem) * zoom,
                        Pt(dash[1]).to_pixels(rem) * zoom,
                    ]);
                }
                for (index, point) in points.iter().enumerate() {
                    let screen = viewport.world_to_screen(*point);
                    let screen = Point::new(
                        screen.x + f32::from(origin.x),
                        screen.y + f32::from(origin.y),
                    );
                    if index == 0 {
                        builder.move_to(gpui_point(screen));
                    } else {
                        builder.line_to(gpui_point(screen));
                    }
                }
                if let Ok(path) = builder.build() {
                    ops.paths.push((path, stroke.color.to_hsla()));
                }
            }
            SceneItem::Text {
                origin: text_origin,
                text,
                style,
                line_height,
            } => {
                if mode == RenderMode::Hybrid {
                    continue;
                }
                let screen = viewport.world_to_screen(*text_origin);
                let screen = Point::new(
                    screen.x + f32::from(origin.x),
                    screen.y + f32::from(origin.y),
                );
                let font_size = Pt(style.size).to_pixels(rem) * zoom;
                let line_height_px = Pt(*line_height).to_pixels(rem) * zoom;
                let runs = [TextRun {
                    len: text.len(),
                    font: shape_font(style),
                    color: style.color.to_hsla(),
                    ..Default::default()
                }];
                let line = window.text_system().shape_line(
                    SharedString::from(text.clone()),
                    font_size,
                    &runs,
                    None,
                );
                ops.texts.push((gpui_point(screen), line_height_px, line));
            }
            SceneItem::Image { .. } => {}
        }
    }
    ops
}

impl Render for SampleDiagram {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = SceneTheme::for_app(cx);
        let rem = window.rem_size();
        let zoom = self.viewport.zoom();
        let scene = self.scene_with_theme(window, &theme);
        let viewport = self.viewport;
        let mode = self.mode;
        let grid = self.grid;
        let grid_color = theme.grid.to_hsla();
        let page_color = theme.page.to_hsla();
        let background = theme.background.to_hsla();
        let ops_scene = scene.clone();
        let canvas_bounds = self.canvas_bounds.clone();
        let children = match self.mode {
            RenderMode::Hybrid => self.render_card_children(&scene, &viewport, rem, zoom),
            RenderMode::CanvasOnly => self.render_image_children(&scene, &viewport),
        };
        let canvas = canvas(
            move |bounds, window, _| {
                *canvas_bounds.borrow_mut() = rect_from_bounds(bounds);
                build_ops(
                    &ops_scene, &viewport, bounds, window, rem, mode, zoom, grid, grid_color,
                    page_color,
                )
            },
            |_, ops, window, cx| {
                for quad in ops.quads {
                    window.paint_quad(quad);
                }
                for (path, color) in ops.paths {
                    window.paint_path(path, color);
                }
                for (origin, line_height, line) in ops.texts {
                    let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .id("diagram-canvas")
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(background)
            .test_support()
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .child(canvas)
            .children(children)
    }
}
