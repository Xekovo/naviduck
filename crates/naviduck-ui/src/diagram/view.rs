//! Reusable production diagram canvas (`DiagramView`) shared across model diagrams,
//! database ER view and query builder (70-models-er.md §2, §6).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, Context, Corners, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, Image as GpuiImage, ImageFormat as GpuiImageFormat, ImageSource,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement as _, Path, PathBuilder, Pixels, Render,
    ScrollEvent, SharedString, Styled as _, Window, canvas, div, fill, img, point, quad, size,
};
use naviduck_util::diagram::{
    ConnectorStyle, PaperSpec, Point, Rect, Size, Viewport, hit_test, hit_test_polyline,
    nearest_segment_index, route_connector, route_free_polyline, snap_point_to_grid, snap_to_grid,
};
use serde::{Deserialize, Serialize};

use crate::diagram::measure::DiagramTextCache;
use crate::diagram::sample::SceneTheme;
use crate::diagram::scene::{RasterFormat, Rgba, Scene, SceneItem, Stroke, TextStyle};
use crate::diagram::shapes::{ShapeKind, arrowhead_points};
use crate::tokens::{self, Pt, palette};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiagramTool {
    #[default]
    Select,
    Pan,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorCap {
    #[default]
    None,
    Arrow,
    CrowOne,
    CrowZeroOrOne,
    CrowMany,
    CrowOneOrMany,
    CrowZeroOrMany,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramCardRow {
    pub checkbox: Option<bool>,
    pub text: String,
    pub detail: Option<String>,
    pub is_pk: bool,
    pub is_fk: bool,
    pub is_index: bool,
    pub highlighted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramCard {
    pub id: u64,
    pub rect: Rect,
    pub title: String,
    pub badge: Option<String>,
    pub header_color: Option<Rgba>,
    pub bold_border: bool,
    pub compact: bool,
    pub icon: Option<String>,
    pub rows: Vec<DiagramCardRow>,
    pub locked: bool,
    pub constrain_proportions: bool,
    pub z_index: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramNote {
    pub id: u64,
    pub rect: Rect,
    pub is_label: bool,
    pub text: String,
    pub url: Option<String>,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub fill: Option<Rgba>,
    pub locked: bool,
    pub constrain_proportions: bool,
    pub z_index: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramImage {
    pub id: u64,
    pub rect: Rect,
    pub format: RasterFormat,
    pub bytes: Arc<[u8]>,
    pub opacity: f32,
    pub url: Option<String>,
    pub constrain_proportions: bool,
    pub locked: bool,
    pub z_index: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramShape {
    pub id: u64,
    pub rect: Rect,
    pub kind: ShapeKind,
    pub fill: Option<Rgba>,
    pub stroke: Option<Rgba>,
    pub stroke_width: f32,
    pub dash: Option<[f32; 2]>,
    pub points: Vec<Point>,
    pub from_item: Option<u64>,
    pub to_item: Option<u64>,
    pub act_as_connector: bool,
    pub constrain_proportions: bool,
    pub locked: bool,
    pub z_index: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramLayer {
    pub id: u64,
    pub rect: Rect,
    pub title: String,
    pub title_top: bool,
    pub fill: Option<Rgba>,
    pub font_size: f32,
    pub locked: bool,
    pub constrain_proportions: bool,
    pub z_index: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DiagramItem {
    Card(DiagramCard),
    Note(DiagramNote),
    Image(DiagramImage),
    Shape(DiagramShape),
    Layer(DiagramLayer),
}

impl DiagramItem {
    pub fn id(&self) -> u64 {
        match self {
            Self::Card(v) => v.id,
            Self::Note(v) => v.id,
            Self::Image(v) => v.id,
            Self::Shape(v) => v.id,
            Self::Layer(v) => v.id,
        }
    }

    pub fn rect(&self) -> Rect {
        match self {
            Self::Card(v) => v.rect,
            Self::Note(v) => v.rect,
            Self::Image(v) => v.rect,
            Self::Shape(v) => v.rect,
            Self::Layer(v) => v.rect,
        }
    }

    pub fn set_origin(&mut self, origin: Point) {
        match self {
            Self::Card(v) => {
                v.rect.x = origin.x;
                v.rect.y = origin.y;
            }
            Self::Note(v) => {
                v.rect.x = origin.x;
                v.rect.y = origin.y;
            }
            Self::Image(v) => {
                v.rect.x = origin.x;
                v.rect.y = origin.y;
            }
            Self::Shape(v) => {
                let dx = origin.x - v.rect.x;
                let dy = origin.y - v.rect.y;
                v.rect.x = origin.x;
                v.rect.y = origin.y;
                for pt in &mut v.points {
                    pt.x += dx;
                    pt.y += dy;
                }
            }
            Self::Layer(v) => {
                v.rect.x = origin.x;
                v.rect.y = origin.y;
            }
        }
    }

    pub fn set_rect(&mut self, rect: Rect) {
        match self {
            Self::Card(v) => v.rect = rect,
            Self::Note(v) => v.rect = rect,
            Self::Image(v) => v.rect = rect,
            Self::Shape(v) => v.rect = rect,
            Self::Layer(v) => v.rect = rect,
        }
    }

    pub fn locked(&self) -> bool {
        match self {
            Self::Card(v) => v.locked,
            Self::Note(v) => v.locked,
            Self::Image(v) => v.locked,
            Self::Shape(v) => v.locked,
            Self::Layer(v) => v.locked,
        }
    }

    pub fn constrain_proportions(&self) -> bool {
        match self {
            Self::Card(v) => v.constrain_proportions,
            Self::Note(v) => v.constrain_proportions,
            Self::Image(v) => v.constrain_proportions,
            Self::Shape(v) => v.constrain_proportions,
            Self::Layer(v) => v.constrain_proportions,
        }
    }

    pub fn z_index(&self) -> i32 {
        match self {
            Self::Card(v) => v.z_index,
            Self::Note(v) => v.z_index,
            Self::Image(v) => v.z_index,
            Self::Shape(v) => v.z_index,
            Self::Layer(v) => v.z_index,
        }
    }

    pub fn is_layer(&self) -> bool {
        matches!(self, Self::Layer(_))
    }

    pub fn is_line_shape(&self) -> bool {
        matches!(self, Self::Shape(s) if s.kind.is_line_like())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramConnector {
    pub id: u64,
    pub from_item: u64,
    pub to_item: u64,
    pub style: ConnectorStyle,
    pub waypoints: Vec<Point>,
    pub start_offset: f32,
    pub end_offset: f32,
    pub color: Option<Rgba>,
    pub width: f32,
    pub dash: Option<[f32; 2]>,
    pub label: Option<String>,
    pub start_label: Option<String>,
    pub end_label: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub font_size: f32,
    pub start_cap: ConnectorCap,
    pub end_cap: ConnectorCap,
    pub locked: bool,
    pub z_index: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramGroup {
    pub id: u64,
    pub members: Vec<u64>,
}

#[derive(Clone, Debug)]
pub enum DiagramViewEvent {
    SelectionChanged(Vec<u64>),
    ItemsMoved(Vec<(u64, Point)>),
    ItemResized(u64, Rect),
    ShapeLineEdited {
        id: u64,
        points: Vec<Point>,
        from_item: Option<u64>,
        to_item: Option<u64>,
    },
    ConnectorWaypointsChanged {
        id: u64,
        waypoints: Vec<Point>,
    },
    CanvasClicked {
        world: Point,
        shift: bool,
    },
    ItemDoubleClicked(u64),
    CardTitleClicked(u64),
    CardRowClicked {
        item_id: u64,
        row_ix: usize,
    },
    CardRowDoubleClicked {
        item_id: u64,
        row_ix: usize,
    },
    CardRowCheckboxClicked {
        item_id: u64,
        row_ix: usize,
    },
    InlineKeyPressed {
        item_id: u64,
        key: String,
    },
    ContextMenu {
        target: Option<u64>,
        world: Point,
        position: gpui_kit::Point<gpui_kit::Pixels>,
    },
    DeleteRequested {
        with_model: bool,
    },
    CopyRequested,
    CutRequested,
    PasteRequested(Point),
    HoverChanged(Option<u64>),
    UrlClicked(String),
    ViewportChanged(Viewport),
    RowDragConnected {
        from_item: u64,
        from_row: usize,
        to_item: u64,
        to_row: usize,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HandleKind {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl HandleKind {
    const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    fn point_on(self, rect: Rect) -> Point {
        match self {
            Self::TopLeft => Point::new(rect.x, rect.y),
            Self::Top => Point::new(rect.x + rect.width / 2.0, rect.y),
            Self::TopRight => Point::new(rect.right(), rect.y),
            Self::Right => Point::new(rect.right(), rect.y + rect.height / 2.0),
            Self::BottomRight => Point::new(rect.right(), rect.bottom()),
            Self::Bottom => Point::new(rect.x + rect.width / 2.0, rect.bottom()),
            Self::BottomLeft => Point::new(rect.x, rect.bottom()),
            Self::Left => Point::new(rect.x, rect.y + rect.height / 2.0),
        }
    }
}

enum DragKind {
    Pan {
        start_screen: Point,
        start_pan: Point,
    },
    MoveItems {
        start_screen: Point,
        items: Vec<(u64, Point)>,
    },
    ResizeItem {
        id: u64,
        handle: HandleKind,
        start_screen: Point,
        start_rect: Rect,
        constrain: bool,
    },
    Marquee {
        start_world: Point,
    },
    ShapeEndpoint {
        id: u64,
        endpoint_ix: usize,
        original_points: Vec<Point>,
    },
    ConnectorWaypoint {
        id: u64,
        waypoint_ix: usize,
    },
    RowConnect {
        from_item: u64,
        from_row: usize,
        start_world: Point,
        current_world: Point,
        target: Option<(u64, usize)>,
    },
}

struct ActiveDrag {
    kind: DragKind,
    moved: bool,
}

/// Interactive GPUI diagram canvas supporting hybrid rendering, viewport culling,
/// multi-select, marquee, snapping, resize handles, layers, groups, and connectors.
pub struct DiagramView {
    pub items: Vec<DiagramItem>,
    pub connectors: Vec<DiagramConnector>,
    pub groups: Vec<DiagramGroup>,
    pub viewport: Viewport,
    pub paper: PaperSpec,
    pub pages_x: u32,
    pub pages_y: u32,
    pub show_grid: bool,
    pub show_page_borders: bool,
    pub snap_to_grid: bool,
    pub grid_size: f32,
    pub monochrome: bool,
    pub tool: DiagramTool,
    pub selected: Vec<u64>,
    pub hovered: Option<u64>,
    pub snap_highlight: Option<u64>,
    pub placement_active: bool,
    pub row_drag_connect: bool,
    marquee: Option<Rect>,
    inline_overlay: Option<AnyElement>,
    focus_handle: FocusHandle,
    canvas_bounds: Rc<RefCell<Rect>>,
    text_cache: RefCell<DiagramTextCache>,
    image_cache: RefCell<std::collections::HashMap<(u64, usize), Arc<GpuiImage>>>,
    drag: Option<ActiveDrag>,
    space_down: bool,
    last_pointer: Point,
}

impl EventEmitter<DiagramViewEvent> for DiagramView {}

impl Focusable for DiagramView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn pixels(value: f32) -> Pixels {
    // raw-px: diagram canvas coordinates come from the world-to-screen viewport transform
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

fn cap_paths(from: Point, tip: Point, cap: ConnectorCap) -> Vec<Vec<Point>> {
    let dx = tip.x - from.x;
    let dy = tip.y - from.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return Vec::new();
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;
    let s = 10.0;
    match cap {
        ConnectorCap::None => Vec::new(),
        ConnectorCap::Arrow => vec![arrowhead_points(from, tip, 9.0)],
        ConnectorCap::CrowOne => {
            let p1 = Point::new(tip.x - ux * 6.0, tip.y - uy * 6.0);
            vec![vec![
                Point::new(p1.x + px * 5.0, p1.y + py * 5.0),
                Point::new(p1.x - px * 5.0, p1.y - py * 5.0),
            ]]
        }
        ConnectorCap::CrowZeroOrOne => {
            let bar = Point::new(tip.x - ux * 6.0, tip.y - uy * 6.0);
            let ring = Point::new(tip.x - ux * 13.0, tip.y - uy * 13.0);
            vec![
                vec![
                    Point::new(bar.x + px * 5.0, bar.y + py * 5.0),
                    Point::new(bar.x - px * 5.0, bar.y - py * 5.0),
                ],
                diamond_ring(ring, 3.5),
            ]
        }
        ConnectorCap::CrowMany => {
            let base = Point::new(tip.x - ux * s, tip.y - uy * s);
            vec![
                vec![base, Point::new(tip.x + px * 5.0, tip.y + py * 5.0)],
                vec![base, Point::new(tip.x - px * 5.0, tip.y - py * 5.0)],
            ]
        }
        ConnectorCap::CrowOneOrMany => {
            let base = Point::new(tip.x - ux * s, tip.y - uy * s);
            vec![
                vec![base, Point::new(tip.x + px * 5.0, tip.y + py * 5.0)],
                vec![base, Point::new(tip.x - px * 5.0, tip.y - py * 5.0)],
                vec![
                    Point::new(base.x + px * 5.0, base.y + py * 5.0),
                    Point::new(base.x - px * 5.0, base.y - py * 5.0),
                ],
            ]
        }
        ConnectorCap::CrowZeroOrMany => {
            let base = Point::new(tip.x - ux * s, tip.y - uy * s);
            let ring = Point::new(tip.x - ux * 14.0, tip.y - uy * 14.0);
            vec![
                vec![base, Point::new(tip.x + px * 5.0, tip.y + py * 5.0)],
                vec![base, Point::new(tip.x - px * 5.0, tip.y - py * 5.0)],
                diamond_ring(ring, 3.5),
            ]
        }
    }
}

fn diamond_ring(center: Point, r: f32) -> Vec<Point> {
    vec![
        Point::new(center.x, center.y - r),
        Point::new(center.x + r, center.y),
        Point::new(center.x, center.y + r),
        Point::new(center.x - r, center.y),
        Point::new(center.x, center.y - r),
    ]
}

impl DiagramView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            items: Vec::new(),
            connectors: Vec::new(),
            groups: Vec::new(),
            viewport: Viewport::new(),
            paper: PaperSpec::default(),
            pages_x: 1,
            pages_y: 1,
            show_grid: true,
            show_page_borders: true,
            snap_to_grid: true,
            grid_size: tokens::diagram::GRID_SIZE.value(),
            monochrome: false,
            tool: DiagramTool::Select,
            selected: Vec::new(),
            hovered: None,
            snap_highlight: None,
            placement_active: false,
            row_drag_connect: false,
            marquee: None,
            inline_overlay: None,
            focus_handle: cx.focus_handle().tab_stop(true),
            canvas_bounds: Rc::new(RefCell::new(Rect::new(0.0, 0.0, 0.0, 0.0))),
            text_cache: RefCell::new(DiagramTextCache::new()),
            image_cache: RefCell::new(std::collections::HashMap::new()),
            drag: None,
            space_down: false,
            last_pointer: Point::new(0.0, 0.0),
        }
    }

    pub fn set_inline_overlay(&mut self, overlay: Option<AnyElement>) {
        self.inline_overlay = overlay;
    }

    pub fn canvas_size(&self) -> Size {
        self.canvas_bounds.borrow().size()
    }

    pub fn item(&self, id: u64) -> Option<&DiagramItem> {
        self.items.iter().find(|item| item.id() == id)
    }

    pub fn item_mut(&mut self, id: u64) -> Option<&mut DiagramItem> {
        self.items.iter_mut().find(|item| item.id() == id)
    }

    pub fn connector(&self, id: u64) -> Option<&DiagramConnector> {
        self.connectors.iter().find(|c| c.id == id)
    }

    pub fn connector_mut(&mut self, id: u64) -> Option<&mut DiagramConnector> {
        self.connectors.iter_mut().find(|c| c.id == id)
    }

    pub fn set_viewport(&mut self, viewport: Viewport, cx: &mut Context<Self>) {
        if self.viewport != viewport {
            self.viewport = viewport;
            cx.emit(DiagramViewEvent::ViewportChanged(viewport));
            cx.notify();
        }
    }

    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        let mut next = self.viewport;
        let center = Point::new(
            self.canvas_bounds.borrow().width / 2.0,
            self.canvas_bounds.borrow().height / 2.0,
        );
        if next.set_zoom_at(center, 1.0) {
            self.set_viewport(next, cx);
        } else if next != Viewport::new() {
            next.reset();
            self.set_viewport(next, cx);
        }
    }

    pub fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let mut next = self.viewport;
        let bounds = *self.canvas_bounds.borrow();
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        if next.zoom_by_at(center, factor) {
            self.set_viewport(next, cx);
        }
    }

    pub fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let mut next = self.viewport;
        let bounds = *self.canvas_bounds.borrow();
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        if next.set_zoom_at(center, zoom) {
            self.set_viewport(next, cx);
        }
    }

    pub fn pan_center_to(&mut self, world: Point, cx: &mut Context<Self>) {
        let bounds = *self.canvas_bounds.borrow();
        let zoom = self.viewport.zoom();
        let next = Viewport::from_parts(
            zoom,
            Point::new(
                bounds.width / 2.0 - world.x * zoom,
                bounds.height / 2.0 - world.y * zoom,
            ),
        );
        self.set_viewport(next, cx);
    }

    pub fn focus_item(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(rect) = self.item(id).map(DiagramItem::rect) {
            self.selected = vec![id];
            self.pan_center_to(rect.center(), cx);
            cx.emit(DiagramViewEvent::SelectionChanged(self.selected.clone()));
            cx.notify();
        }
    }

    pub fn scene_bounds(&self) -> Rect {
        let mut bounds: Option<Rect> = None;
        let mut add = |rect: Rect| {
            bounds = Some(match bounds {
                Some(current) => current.union(&rect),
                None => rect,
            });
        };
        for item in &self.items {
            add(item.rect());
        }
        for conn in &self.connectors {
            for pt in self.connector_points(conn) {
                add(Rect::new(pt.x, pt.y, 0.0, 0.0));
            }
        }
        for page in self.paper.all_page_bounds(self.pages_x, self.pages_y) {
            add(page);
        }
        let bounds = bounds.unwrap_or(Rect::new(0.0, 0.0, 595.0, 842.0));
        bounds.expanded(20.0)
    }

    pub fn connector_points(&self, conn: &DiagramConnector) -> Vec<Point> {
        let Some(from) = self.item(conn.from_item) else {
            return Vec::new();
        };
        let Some(to) = self.item(conn.to_item) else {
            return Vec::new();
        };
        route_connector(
            from.rect(),
            to.rect(),
            conn.style,
            conn.start_offset,
            conn.end_offset,
            &conn.waypoints,
        )
    }

    fn shape_points(&self, shape: &DiagramShape) -> Vec<Point> {
        let raw = if shape.points.len() >= 2 {
            let mut pts = shape.points.clone();
            if shape.act_as_connector {
                if let Some(from_id) = shape.from_item
                    && let Some(from_item) = self.item(from_id)
                {
                    let target = pts
                        .get(1)
                        .copied()
                        .unwrap_or_else(|| from_item.rect().center());
                    let anchor =
                        naviduck_util::diagram::nearest_anchor_on_rect(from_item.rect(), target);
                    pts[0] = anchor.world_point(from_item.rect());
                }
                if let Some(to_id) = shape.to_item
                    && let Some(to_item) = self.item(to_id)
                {
                    let last = pts.len() - 1;
                    let target = pts
                        .get(last.saturating_sub(1))
                        .copied()
                        .unwrap_or_else(|| to_item.rect().center());
                    let anchor =
                        naviduck_util::diagram::nearest_anchor_on_rect(to_item.rect(), target);
                    pts[last] = anchor.world_point(to_item.rect());
                }
            }
            pts
        } else {
            vec![
                Point::new(shape.rect.x, shape.rect.bottom()),
                Point::new(shape.rect.right(), shape.rect.y),
            ]
        };
        route_free_polyline(&raw, shape.kind.line_style())
    }

    /// Exports the full diagram as a theme-independent [`Scene`] for offscreen SVG/PNG/JPEG/PDF.
    pub fn to_scene(&self, window: &Window, theme: &SceneTheme) -> Scene {
        let mut scene = Scene {
            bounds: self.scene_bounds(),
            background: theme.background,
            items: Vec::new(),
        };
        let mut sorted: Vec<&DiagramItem> = self.items.iter().collect();
        sorted.sort_by_key(|item| (if item.is_layer() { 0 } else { 1 }, item.z_index()));

        let rem = window.rem_size();
        let zoom = 1.0f32;
        let mut cache = self.text_cache.borrow_mut();

        // Draw layers first.
        for item in sorted.iter().filter(|i| i.is_layer()) {
            if let DiagramItem::Layer(layer) = item {
                let fill = layer.fill.unwrap_or(Rgba(240, 244, 248, 120));
                scene.push(SceneItem::Rect {
                    rect: layer.rect,
                    fill,
                    stroke: Some(Stroke::new(theme.card_border, 1.0)),
                    radius: 4.0,
                });
                let title_y = if layer.title_top {
                    layer.rect.y + 4.0
                } else {
                    layer.rect.bottom() - layer.font_size - 6.0
                };
                scene.push(SceneItem::Text {
                    origin: Point::new(layer.rect.x + 8.0, title_y),
                    text: layer.title.clone(),
                    style: TextStyle::new(layer.font_size, theme.title).bold(),
                    line_height: layer.font_size + 3.0,
                });
            }
        }

        // Draw connectors.
        for conn in &self.connectors {
            let pts = self.connector_points(conn);
            if pts.len() < 2 {
                continue;
            }
            let color = if self.monochrome {
                theme.edge
            } else {
                conn.color.unwrap_or(theme.edge)
            };
            let stroke = Stroke::new(color, conn.width);
            scene.push(SceneItem::Path {
                points: pts.clone(),
                stroke,
                closed: false,
                dash: conn.dash,
            });
            for cap in cap_paths(pts[1], pts[0], conn.start_cap) {
                scene.push(SceneItem::Path {
                    points: cap,
                    stroke,
                    closed: false,
                    dash: None,
                });
            }
            let n = pts.len();
            for cap in cap_paths(pts[n - 2], pts[n - 1], conn.end_cap) {
                scene.push(SceneItem::Path {
                    points: cap,
                    stroke,
                    closed: false,
                    dash: None,
                });
            }
            if let Some(label) = conn.label.as_deref().filter(|s| !s.is_empty()) {
                let mid = pts[pts.len() / 2];
                let mut st = TextStyle::new(conn.font_size, theme.text);
                if conn.bold {
                    st = st.bold();
                }
                if conn.italic {
                    st = st.italic();
                }
                scene.push(SceneItem::Text {
                    origin: Point::new(mid.x + 4.0, mid.y - conn.font_size - 2.0),
                    text: label.to_string(),
                    style: st,
                    line_height: conn.font_size + 3.0,
                });
            }
            if let Some(start_lbl) = conn.start_label.as_deref().filter(|s| !s.is_empty()) {
                let p0 = pts[0];
                scene.push(SceneItem::Text {
                    origin: Point::new(p0.x + 4.0, p0.y - conn.font_size - 2.0),
                    text: start_lbl.to_string(),
                    style: TextStyle::new(conn.font_size, theme.text),
                    line_height: conn.font_size + 3.0,
                });
            }
            if let Some(end_lbl) = conn.end_label.as_deref().filter(|s| !s.is_empty()) {
                let pn = pts[n - 1];
                scene.push(SceneItem::Text {
                    origin: Point::new(pn.x + 4.0, pn.y - conn.font_size - 2.0),
                    text: end_lbl.to_string(),
                    style: TextStyle::new(conn.font_size, theme.text),
                    line_height: conn.font_size + 3.0,
                });
            }
        }

        // Draw remaining items (cards, notes, images, shapes).
        for item in sorted.into_iter().filter(|i| !i.is_layer()) {
            match item {
                DiagramItem::Card(card) => {
                    let header_h = tokens::diagram::NODE_HEADER_HEIGHT.value();
                    let row_h = tokens::diagram::NODE_ROW_HEIGHT.value();
                    let pad = 6.0;
                    let stroke_w = if card.bold_border { 2.0 } else { 1.0 };
                    let header_bg = if self.monochrome {
                        theme.card_header
                    } else {
                        card.header_color.unwrap_or(theme.card_header)
                    };
                    let header_fg = Rgba::from_hsla(contrasting_label(
                        (!self.monochrome).then_some(header_bg),
                        self.monochrome,
                        theme.title.to_hsla(),
                    ));
                    scene.push(SceneItem::Rect {
                        rect: card.rect,
                        fill: theme.card,
                        stroke: Some(Stroke::new(theme.card_border, stroke_w)),
                        radius: 4.0,
                    });
                    scene.push(SceneItem::Rect {
                        rect: Rect::new(
                            card.rect.x,
                            card.rect.y,
                            card.rect.width,
                            header_h.min(card.rect.height),
                        ),
                        fill: header_bg,
                        stroke: None,
                        radius: 4.0,
                    });
                    let title_style =
                        TextStyle::new(tokens::font::SIZE_BODY.value(), header_fg).bold();
                    let badge_reserve = if card.badge.is_some() { 42.0 } else { 0.0 };
                    let fitted = cache.fit(
                        window,
                        &card.title,
                        &title_style,
                        (card.rect.width - pad * 2.0 - badge_reserve).max(16.0),
                        rem,
                        zoom,
                    );
                    let title_text = match &card.badge {
                        Some(b) if !b.is_empty() => format!("[{b}] {}", fitted.text),
                        _ => fitted.text,
                    };
                    scene.push(SceneItem::Text {
                        origin: Point::new(card.rect.x + pad, card.rect.y + 3.0),
                        text: title_text,
                        style: title_style,
                        line_height: header_h - 4.0,
                    });
                    if !card.compact {
                        let row_style =
                            TextStyle::new(tokens::font::SIZE_SMALL.value(), theme.text);
                        for (ix, row) in card.rows.iter().enumerate() {
                            let y = card.rect.y + header_h + ix as f32 * row_h;
                            if y + row_h > card.rect.bottom() {
                                break;
                            }
                            let prefix = if row.is_pk {
                                "PK "
                            } else if row.is_fk {
                                "FK "
                            } else if row.is_index {
                                "• "
                            } else {
                                ""
                            };
                            let label = match &row.detail {
                                Some(d) if !d.is_empty() => format!("{prefix}{}  {d}", row.text),
                                _ => format!("{prefix}{}", row.text),
                            };
                            let fitted = cache.fit(
                                window,
                                &label,
                                &row_style,
                                (card.rect.width - pad * 2.0).max(16.0),
                                rem,
                                zoom,
                            );
                            scene.push(SceneItem::Text {
                                origin: Point::new(card.rect.x + pad, y),
                                text: fitted.text,
                                style: row_style,
                                line_height: row_h,
                            });
                        }
                    }
                }
                DiagramItem::Note(note) => {
                    let fill = if self.monochrome {
                        theme.card
                    } else {
                        note.fill.unwrap_or(theme.card_header)
                    };
                    if !note.is_label {
                        scene.push(SceneItem::Rect {
                            rect: note.rect,
                            fill,
                            stroke: Some(Stroke::new(theme.card_border, 1.0)),
                            radius: 4.0,
                        });
                    }
                    let mut style = TextStyle::new(note.font_size, theme.title);
                    if note.bold {
                        style = style.bold();
                    }
                    if note.italic {
                        style = style.italic();
                    }
                    scene.push(SceneItem::Text {
                        origin: Point::new(note.rect.x + 6.0, note.rect.y + 4.0),
                        text: note.text.clone(),
                        style,
                        line_height: note.font_size + 4.0,
                    });
                }
                DiagramItem::Image(image) => {
                    scene.push(SceneItem::Image {
                        rect: image.rect,
                        format: image.format,
                        bytes: image.bytes.clone(),
                    });
                }
                DiagramItem::Shape(shape) => {
                    let fill = if self.monochrome {
                        theme.shape_fill
                    } else {
                        shape.fill.unwrap_or(theme.shape_fill)
                    };
                    let stroke_col = if self.monochrome {
                        theme.shape_stroke
                    } else {
                        shape.stroke.unwrap_or(theme.shape_stroke)
                    };
                    let pts = if shape.kind.is_line_like() {
                        self.shape_points(shape)
                    } else {
                        Vec::new()
                    };
                    scene.items.extend(shape.kind.to_scene_items(
                        shape.rect,
                        &pts,
                        fill,
                        Stroke::new(stroke_col, shape.stroke_width),
                        shape.dash,
                    ));
                }
                DiagramItem::Layer(_) => {}
            }
        }
        scene
    }

    fn local_point(&self, position: gpui_kit::Point<Pixels>) -> Point {
        let bounds = *self.canvas_bounds.borrow();
        Point::new(
            f32::from(position.x) - bounds.x,
            f32::from(position.y) - bounds.y,
        )
    }

    fn hit_target(&self, world: Point) -> Option<u64> {
        let tol = (6.0 / self.viewport.zoom()).clamp(4.0, 14.0);
        // Check non-layer items top-to-bottom first.
        let mut sorted: Vec<&DiagramItem> = self.items.iter().collect();
        sorted.sort_by_key(|i| (if i.is_layer() { 0 } else { 1 }, i.z_index()));
        for item in sorted.iter().rev() {
            if item.is_layer() {
                continue;
            }
            if let DiagramItem::Shape(s) = item
                && s.kind.is_line_like()
            {
                let pts = self.shape_points(s);
                if hit_test_polyline(&pts, world, tol) {
                    return Some(s.id);
                }
                continue;
            }
            if item.rect().contains(world) {
                return Some(item.id());
            }
        }
        // Then connectors.
        for conn in self.connectors.iter().rev() {
            let pts = self.connector_points(conn);
            if hit_test_polyline(&pts, world, tol) {
                return Some(conn.id);
            }
        }
        // Finally layers (behind everything else).
        let layer_rects: Vec<(u64, Rect)> = sorted
            .iter()
            .filter(|i| i.is_layer())
            .map(|i| (i.id(), i.rect()))
            .collect();
        hit_test(&layer_rects, world)
    }

    pub fn card_row_world_rect(&self, item_id: u64, row_ix: usize) -> Option<Rect> {
        let DiagramItem::Card(card) = self.item(item_id)? else {
            return None;
        };
        if card.compact || row_ix >= card.rows.len() {
            return None;
        }
        let header_h = tokens::diagram::NODE_HEADER_HEIGHT.value();
        let row_h = tokens::diagram::NODE_ROW_HEIGHT.value();
        let y = card.rect.y + header_h + row_ix as f32 * row_h;
        if y + row_h > card.rect.bottom() + 0.5 {
            return None;
        }
        Some(Rect::new(card.rect.x, y, card.rect.width, row_h))
    }

    pub fn hit_card_row(&self, world: Point) -> Option<(u64, usize)> {
        let mut sorted: Vec<&DiagramItem> = self.items.iter().collect();
        sorted.sort_by_key(|i| (if i.is_layer() { 0 } else { 1 }, i.z_index()));
        let header_h = tokens::diagram::NODE_HEADER_HEIGHT.value();
        let row_h = tokens::diagram::NODE_ROW_HEIGHT.value();
        for item in sorted.iter().rev() {
            let DiagramItem::Card(card) = item else {
                continue;
            };
            if card.compact || !card.rect.contains(world) {
                continue;
            }
            let rel_y = world.y - card.rect.y - header_h;
            if rel_y < 0.0 {
                continue;
            }
            let row_ix = (rel_y / row_h).floor() as usize;
            if row_ix < card.rows.len()
                && card.rect.y + header_h + (row_ix as f32 + 1.0) * row_h
                    <= card.rect.bottom() + 0.5
            {
                return Some((card.id, row_ix));
            }
        }
        None
    }

    fn hit_resize_handle(&self, world: Point) -> Option<(u64, HandleKind, Rect, bool)> {
        if self.selected.len() != 1 {
            return None;
        }
        let id = self.selected[0];
        let item = self.item(id)?;
        if item.locked() || item.is_line_shape() {
            return None;
        }
        let rect = item.rect();
        let tol = (8.0 / self.viewport.zoom()).clamp(5.0, 16.0);
        for handle in HandleKind::ALL {
            if handle.point_on(rect).distance_to(world) <= tol {
                return Some((id, handle, rect, item.constrain_proportions()));
            }
        }
        None
    }

    fn hit_line_endpoint(&self, world: Point) -> Option<(u64, usize, Vec<Point>)> {
        if self.selected.len() != 1 {
            return None;
        }
        let id = self.selected[0];
        let DiagramItem::Shape(shape) = self.item(id)? else {
            return None;
        };
        if !shape.kind.is_line_like() || shape.locked {
            return None;
        }
        let pts = if shape.points.len() >= 2 {
            shape.points.clone()
        } else {
            vec![
                Point::new(shape.rect.x, shape.rect.bottom()),
                Point::new(shape.rect.right(), shape.rect.y),
            ]
        };
        let tol = (8.0 / self.viewport.zoom()).clamp(5.0, 16.0);
        if pts[0].distance_to(world) <= tol {
            return Some((id, 0, pts));
        }
        let last = pts.len() - 1;
        if pts[last].distance_to(world) <= tol {
            return Some((id, last, pts));
        }
        None
    }

    fn expand_move_ids(&self, seeds: &[u64]) -> Vec<u64> {
        let mut set: HashSet<u64> = seeds.iter().copied().collect();
        // Expand group memberships.
        let mut changed = true;
        while changed {
            changed = false;
            for group in &self.groups {
                if group.members.iter().any(|m| set.contains(m)) {
                    for &m in &group.members {
                        if set.insert(m) {
                            changed = true;
                        }
                    }
                }
            }
        }
        // Expand layer containment: moving a layer moves all non-locked items contained in it.
        let layer_rects: Vec<Rect> = self
            .items
            .iter()
            .filter_map(|item| match item {
                DiagramItem::Layer(l) if set.contains(&l.id) => Some(l.rect),
                _ => None,
            })
            .collect();
        for layer_rect in layer_rects {
            for item in &self.items {
                if !item.is_layer() && !item.locked() && layer_rect.contains(item.rect().center()) {
                    set.insert(item.id());
                }
            }
        }
        set.into_iter()
            .filter(|id| self.item(*id).is_some_and(|i| !i.locked()))
            .collect()
    }

    fn apply_snap(&self, pt: Point) -> Point {
        if self.snap_to_grid {
            snap_point_to_grid(pt, self.grid_size)
        } else {
            pt
        }
    }

    fn decode_image(
        &self,
        id: u64,
        format: RasterFormat,
        bytes: &Arc<[u8]>,
    ) -> Option<Arc<GpuiImage>> {
        let key = (id, bytes.len());
        if let Some(hit) = self.image_cache.borrow().get(&key) {
            return Some(hit.clone());
        }
        let gpui_fmt = match format {
            RasterFormat::Png => GpuiImageFormat::Png,
            RasterFormat::Jpeg => GpuiImageFormat::Jpeg,
            RasterFormat::Bmp => GpuiImageFormat::Bmp,
        };
        let image = Arc::new(GpuiImage::from_bytes(gpui_fmt, bytes.to_vec()));
        self.image_cache.borrow_mut().insert(key, image.clone());
        Some(image)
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
                self.selected.clear();
                self.marquee = None;
                self.drag = None;
                cx.emit(DiagramViewEvent::SelectionChanged(Vec::new()));
                cx.notify();
            }
            "delete" | "backspace" if !self.selected.is_empty() => {
                cx.emit(DiagramViewEvent::DeleteRequested { with_model: shift });
            }
            "down" if self.selected.len() == 1 && !secondary && !shift => {
                if let Some(DiagramItem::Card(card)) = self.item(self.selected[0]) {
                    cx.emit(DiagramViewEvent::InlineKeyPressed {
                        item_id: card.id,
                        key: "down".into(),
                    });
                }
            }
            "left" | "right" | "up" | "down" if !self.selected.is_empty() && !secondary => {
                let step = if shift { self.grid_size } else { 1.0 };
                let (dx, dy) = match key {
                    "left" => (-step, 0.0),
                    "right" => (step, 0.0),
                    "up" => (0.0, -step),
                    _ => (0.0, step),
                };
                let ids = self.expand_move_ids(&self.selected);
                let mut moves = Vec::new();
                for id in ids {
                    if let Some(item) = self.item_mut(id) {
                        let next = item.rect().origin().offset(dx, dy);
                        item.set_origin(next);
                        moves.push((id, next));
                    }
                }
                if !moves.is_empty() {
                    cx.emit(DiagramViewEvent::ItemsMoved(moves));
                    cx.notify();
                }
            }
            "0" if secondary => self.reset_zoom(cx),
            "c" if secondary => cx.emit(DiagramViewEvent::CopyRequested),
            "x" if secondary => cx.emit(DiagramViewEvent::CutRequested),
            "v" if secondary => {
                let world = self.viewport.screen_to_world(self.last_pointer);
                cx.emit(DiagramViewEvent::PasteRequested(self.apply_snap(world)));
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
        window.focus(&self.focus_handle, cx);
        let local = self.local_point(event.position);
        self.last_pointer = local;
        let world = self.viewport.screen_to_world(local);

        if event.button == MouseButton::Middle || self.space_down || self.tool == DiagramTool::Pan {
            self.drag = Some(ActiveDrag {
                kind: DragKind::Pan {
                    start_screen: local,
                    start_pan: self.viewport.pan(),
                },
                moved: false,
            });
            return;
        }

        if event.button == MouseButton::Right {
            let hit = self.hit_target(world);
            if let Some(id) = hit
                && !self.selected.contains(&id)
            {
                self.selected = vec![id];
                cx.emit(DiagramViewEvent::SelectionChanged(self.selected.clone()));
                cx.notify();
            }
            cx.stop_propagation();
            cx.emit(DiagramViewEvent::ContextMenu {
                target: hit,
                world,
                position: event.position,
            });
            return;
        }

        if event.button != MouseButton::Left {
            return;
        }

        if self.placement_active {
            cx.emit(DiagramViewEvent::CanvasClicked {
                world: self.apply_snap(world),
                shift: event.modifiers.shift,
            });
            return;
        }

        // Shift+click on selected line shape or connector inserts/removes a waypoint vertex.
        if event.modifiers.shift && self.selected.len() == 1 {
            let sel_id = self.selected[0];
            let tol = (8.0 / self.viewport.zoom()).clamp(5.0, 16.0);
            if let Some(conn) = self.connector(sel_id).cloned() {
                if let Some(ix) = conn
                    .waypoints
                    .iter()
                    .position(|wp| wp.distance_to(world) <= tol)
                {
                    let mut next = conn.waypoints;
                    next.remove(ix);
                    if let Some(c) = self.connector_mut(sel_id) {
                        c.waypoints = next.clone();
                    }
                    cx.emit(DiagramViewEvent::ConnectorWaypointsChanged {
                        id: sel_id,
                        waypoints: next,
                    });
                    cx.notify();
                    return;
                }
                let pts = self.connector_points(&conn);
                if nearest_segment_index(&pts, world, tol).is_some() {
                    let mut next = conn.waypoints;
                    next.push(self.apply_snap(world));
                    if let Some(c) = self.connector_mut(sel_id) {
                        c.waypoints = next.clone();
                    }
                    cx.emit(DiagramViewEvent::ConnectorWaypointsChanged {
                        id: sel_id,
                        waypoints: next,
                    });
                    cx.notify();
                    return;
                }
            }
            if let Some(DiagramItem::Shape(shape)) = self.item(sel_id).cloned()
                && shape.kind.is_line_like()
                && !shape.locked
            {
                let mut pts = if shape.points.len() >= 2 {
                    shape.points
                } else {
                    vec![
                        Point::new(shape.rect.x, shape.rect.bottom()),
                        Point::new(shape.rect.right(), shape.rect.y),
                    ]
                };
                if pts.len() > 2
                    && let Some(ix) = pts[1..pts.len() - 1]
                        .iter()
                        .position(|p| p.distance_to(world) <= tol)
                {
                    pts.remove(ix + 1);
                    if let Some(DiagramItem::Shape(s)) = self.item_mut(sel_id) {
                        s.points = pts.clone();
                    }
                    cx.emit(DiagramViewEvent::ShapeLineEdited {
                        id: sel_id,
                        points: pts,
                        from_item: shape.from_item,
                        to_item: shape.to_item,
                    });
                    cx.notify();
                    return;
                }
                if let Some(seg_ix) = nearest_segment_index(&pts, world, tol) {
                    pts.insert((seg_ix + 1).min(pts.len()), self.apply_snap(world));
                    if let Some(DiagramItem::Shape(s)) = self.item_mut(sel_id) {
                        s.points = pts.clone();
                    }
                    cx.emit(DiagramViewEvent::ShapeLineEdited {
                        id: sel_id,
                        points: pts,
                        from_item: shape.from_item,
                        to_item: shape.to_item,
                    });
                    cx.notify();
                    return;
                }
            }
        }

        // Resize handles on single selected item.
        if let Some((id, handle, start_rect, constrain)) = self.hit_resize_handle(world) {
            self.drag = Some(ActiveDrag {
                kind: DragKind::ResizeItem {
                    id,
                    handle,
                    start_screen: local,
                    start_rect,
                    constrain,
                },
                moved: false,
            });
            return;
        }

        // Line endpoint drag on single selected line shape.
        if let Some((id, endpoint_ix, original_points)) = self.hit_line_endpoint(world) {
            self.drag = Some(ActiveDrag {
                kind: DragKind::ShapeEndpoint {
                    id,
                    endpoint_ix,
                    original_points,
                },
                moved: false,
            });
            return;
        }

        // Connector waypoint drag.
        if self.selected.len() == 1
            && let Some(conn) = self.connector(self.selected[0])
            && !conn.locked
        {
            let tol = (8.0 / self.viewport.zoom()).clamp(5.0, 16.0);
            if let Some(wp_ix) = conn
                .waypoints
                .iter()
                .position(|wp| wp.distance_to(world) <= tol)
            {
                self.drag = Some(ActiveDrag {
                    kind: DragKind::ConnectorWaypoint {
                        id: conn.id,
                        waypoint_ix: wp_ix,
                    },
                    moved: false,
                });
                return;
            }
        }

        let toggle = event.modifiers.shift || event.modifiers.secondary(cx);
        let hit = self.hit_target(world);
        match hit {
            Some(id) => {
                if event.click_count >= 2 {
                    self.drag = None;
                    cx.emit(DiagramViewEvent::ItemDoubleClicked(id));
                    return;
                }

                let was_sole_selected = self.selected.len() == 1 && self.selected[0] == id;
                if toggle {
                    if let Some(pos) = self.selected.iter().position(|&s| s == id) {
                        self.selected.remove(pos);
                    } else {
                        self.selected.push(id);
                    }
                } else if !self.selected.contains(&id) {
                    self.selected = vec![id];
                }
                cx.emit(DiagramViewEvent::SelectionChanged(self.selected.clone()));

                // Clicking an already-selected card's header triggers inline title edit.
                if was_sole_selected
                    && !toggle
                    && let Some(DiagramItem::Card(card)) = self.item(id)
                {
                    let header_h = tokens::diagram::NODE_HEADER_HEIGHT.value();
                    if world.y <= card.rect.y + header_h {
                        cx.emit(DiagramViewEvent::CardTitleClicked(id));
                    }
                }

                // Check if note/image has URL clicked while Cmd/Ctrl or single click on URL region.
                if let Some(DiagramItem::Note(note)) = self.item(id)
                    && let Some(url) = note.url.as_ref().filter(|u| !u.is_empty())
                    && event.modifiers.secondary(cx)
                {
                    cx.emit(DiagramViewEvent::UrlClicked(url.clone()));
                }

                if self.row_drag_connect
                    && !toggle
                    && let Some((from_item, from_row)) = self.hit_card_row(world)
                    && from_item == id
                    && self.item(from_item).is_some_and(|i| !i.locked())
                {
                    self.drag = Some(ActiveDrag {
                        kind: DragKind::RowConnect {
                            from_item,
                            from_row,
                            start_world: world,
                            current_world: world,
                            target: None,
                        },
                        moved: false,
                    });
                    cx.notify();
                    return;
                }

                let move_ids = self.expand_move_ids(&self.selected);
                let origins: Vec<(u64, Point)> = move_ids
                    .into_iter()
                    .filter_map(|mid| self.item(mid).map(|i| (mid, i.rect().origin())))
                    .collect();
                if !origins.is_empty() && self.item(id).is_some_and(|i| !i.locked()) {
                    self.drag = Some(ActiveDrag {
                        kind: DragKind::MoveItems {
                            start_screen: local,
                            items: origins,
                        },
                        moved: false,
                    });
                }
            }
            None => {
                if !toggle {
                    self.selected.clear();
                    cx.emit(DiagramViewEvent::SelectionChanged(Vec::new()));
                }
                self.marquee = Some(Rect::new(world.x, world.y, 0.0, 0.0));
                self.drag = Some(ActiveDrag {
                    kind: DragKind::Marquee { start_world: world },
                    moved: false,
                });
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
        let world = self.viewport.screen_to_world(local);

        if self.drag.is_none() || event.pressed_button.is_none() {
            let next_hover = self.hit_target(world);
            if self.hovered != next_hover {
                self.hovered = next_hover;
                cx.emit(DiagramViewEvent::HoverChanged(next_hover));
                cx.notify();
            }
            return;
        }

        let Some(mut drag) = self.drag.take() else {
            return;
        };
        let zoom = self.viewport.zoom();
        match &mut drag.kind {
            DragKind::Pan {
                start_screen,
                start_pan,
            } => {
                let pan = Point::new(
                    start_pan.x + local.x - start_screen.x,
                    start_pan.y + local.y - start_screen.y,
                );
                let next = Viewport::from_parts(zoom, pan);
                self.viewport = next;
                drag.moved = true;
                cx.emit(DiagramViewEvent::ViewportChanged(next));
            }
            DragKind::MoveItems {
                start_screen,
                items,
            } => {
                let dx = (local.x - start_screen.x) / zoom;
                let dy = (local.y - start_screen.y) / zoom;
                if dx.abs() > 0.5 || dy.abs() > 0.5 {
                    drag.moved = true;
                }
                for (id, start_origin) in items.iter() {
                    let target =
                        self.apply_snap(Point::new(start_origin.x + dx, start_origin.y + dy));
                    if let Some(item) = self.item_mut(*id) {
                        item.set_origin(target);
                    }
                }
            }
            DragKind::ResizeItem {
                id,
                handle,
                start_screen,
                start_rect,
                constrain,
            } => {
                let dx = (local.x - start_screen.x) / zoom;
                let dy = (local.y - start_screen.y) / zoom;
                drag.moved = true;
                let min_w = tokens::diagram::NODE_MIN_WIDTH.value();
                let min_h = tokens::diagram::NODE_MIN_HEIGHT.value();
                let mut r = *start_rect;
                match handle {
                    HandleKind::TopLeft => {
                        let nx = if self.snap_to_grid {
                            snap_to_grid(r.x + dx, self.grid_size)
                        } else {
                            r.x + dx
                        };
                        let ny = if self.snap_to_grid {
                            snap_to_grid(r.y + dy, self.grid_size)
                        } else {
                            r.y + dy
                        };
                        let right = r.right();
                        let bottom = r.bottom();
                        r.x = nx.min(right - min_w);
                        r.y = ny.min(bottom - min_h);
                        r.width = right - r.x;
                        r.height = bottom - r.y;
                    }
                    HandleKind::Top => {
                        let ny = if self.snap_to_grid {
                            snap_to_grid(r.y + dy, self.grid_size)
                        } else {
                            r.y + dy
                        };
                        let bottom = r.bottom();
                        r.y = ny.min(bottom - min_h);
                        r.height = bottom - r.y;
                    }
                    HandleKind::TopRight => {
                        let nw = if self.snap_to_grid {
                            snap_to_grid(r.width + dx, self.grid_size)
                        } else {
                            r.width + dx
                        };
                        let ny = if self.snap_to_grid {
                            snap_to_grid(r.y + dy, self.grid_size)
                        } else {
                            r.y + dy
                        };
                        let bottom = r.bottom();
                        r.width = nw.max(min_w);
                        r.y = ny.min(bottom - min_h);
                        r.height = bottom - r.y;
                    }
                    HandleKind::Right => {
                        let nw = if self.snap_to_grid {
                            snap_to_grid(r.width + dx, self.grid_size)
                        } else {
                            r.width + dx
                        };
                        r.width = nw.max(min_w);
                    }
                    HandleKind::BottomRight => {
                        let nw = if self.snap_to_grid {
                            snap_to_grid(r.width + dx, self.grid_size)
                        } else {
                            r.width + dx
                        };
                        let nh = if self.snap_to_grid {
                            snap_to_grid(r.height + dy, self.grid_size)
                        } else {
                            r.height + dy
                        };
                        r.width = nw.max(min_w);
                        r.height = nh.max(min_h);
                    }
                    HandleKind::Bottom => {
                        let nh = if self.snap_to_grid {
                            snap_to_grid(r.height + dy, self.grid_size)
                        } else {
                            r.height + dy
                        };
                        r.height = nh.max(min_h);
                    }
                    HandleKind::BottomLeft => {
                        let nx = if self.snap_to_grid {
                            snap_to_grid(r.x + dx, self.grid_size)
                        } else {
                            r.x + dx
                        };
                        let nh = if self.snap_to_grid {
                            snap_to_grid(r.height + dy, self.grid_size)
                        } else {
                            r.height + dy
                        };
                        let right = r.right();
                        r.x = nx.min(right - min_w);
                        r.width = right - r.x;
                        r.height = nh.max(min_h);
                    }
                    HandleKind::Left => {
                        let nx = if self.snap_to_grid {
                            snap_to_grid(r.x + dx, self.grid_size)
                        } else {
                            r.x + dx
                        };
                        let right = r.right();
                        r.x = nx.min(right - min_w);
                        r.width = right - r.x;
                    }
                }
                if *constrain && start_rect.height > 0.0 {
                    let ratio = start_rect.width / start_rect.height;
                    r.height = (r.width / ratio).max(min_h);
                }
                if let Some(item) = self.item_mut(*id) {
                    item.set_rect(r);
                }
            }
            DragKind::Marquee { start_world } => {
                drag.moved = true;
                self.marquee = Some(Rect::from_corners(*start_world, world));
            }
            DragKind::ShapeEndpoint {
                id,
                endpoint_ix,
                original_points,
            } => {
                drag.moved = true;
                let snapped_world = self.apply_snap(world);
                let act_as_conn = matches!(
                    self.item(*id),
                    Some(DiagramItem::Shape(s)) if s.act_as_connector
                );
                let mut target_node = None;
                let mut endpoint_pt = snapped_world;
                if act_as_conn {
                    for item in &self.items {
                        if item.id() == *id || item.is_layer() || item.is_line_shape() {
                            continue;
                        }
                        if item.rect().expanded(14.0).contains(world) {
                            target_node = Some(item.id());
                            let anchor =
                                naviduck_util::diagram::nearest_anchor_on_rect(item.rect(), world);
                            endpoint_pt = anchor.world_point(item.rect());
                            break;
                        }
                    }
                }
                self.snap_highlight = target_node;
                let mut pts = original_points.clone();
                if *endpoint_ix < pts.len() {
                    pts[*endpoint_ix] = endpoint_pt;
                }
                let last_ix = pts.len().saturating_sub(1);
                if let Some(DiagramItem::Shape(shape)) = self.item_mut(*id) {
                    shape.points = pts;
                    if *endpoint_ix == 0 {
                        shape.from_item = target_node;
                    } else if *endpoint_ix == last_ix {
                        shape.to_item = target_node;
                    }
                }
            }
            DragKind::ConnectorWaypoint { id, waypoint_ix } => {
                drag.moved = true;
                let snapped = self.apply_snap(world);
                if let Some(conn) = self.connector_mut(*id)
                    && let Some(wp) = conn.waypoints.get_mut(*waypoint_ix)
                {
                    *wp = snapped;
                }
            }
            DragKind::RowConnect {
                from_item,
                start_world,
                current_world,
                target,
                ..
            } => {
                if start_world.distance_to(world) > 2.0 {
                    drag.moved = true;
                }
                *current_world = world;
                let hit = self
                    .hit_card_row(world)
                    .filter(|(to_item, _)| to_item != from_item);
                *target = hit;
                self.snap_highlight = hit.map(|(to_item, _)| to_item);
            }
        }
        self.drag = Some(drag);
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.snap_highlight = None;
        match drag.kind {
            DragKind::MoveItems { items, .. } if drag.moved => {
                let moves: Vec<(u64, Point)> = items
                    .into_iter()
                    .filter_map(|(id, _)| self.item(id).map(|i| (id, i.rect().origin())))
                    .collect();
                if !moves.is_empty() {
                    cx.emit(DiagramViewEvent::ItemsMoved(moves));
                }
            }
            DragKind::ResizeItem { id, .. } if drag.moved => {
                if let Some(rect) = self.item(id).map(DiagramItem::rect) {
                    cx.emit(DiagramViewEvent::ItemResized(id, rect));
                }
            }
            DragKind::Marquee { .. } => {
                if let Some(box_rect) = self.marquee.take() {
                    let hits: Vec<u64> = self
                        .items
                        .iter()
                        .filter(|i| !i.is_layer() && i.rect().intersects(&box_rect))
                        .map(DiagramItem::id)
                        .collect();
                    self.selected = hits;
                    cx.emit(DiagramViewEvent::SelectionChanged(self.selected.clone()));
                    cx.notify();
                }
            }
            DragKind::ShapeEndpoint { id, .. } => {
                if let Some(DiagramItem::Shape(shape)) = self.item(id) {
                    cx.emit(DiagramViewEvent::ShapeLineEdited {
                        id,
                        points: shape.points.clone(),
                        from_item: shape.from_item,
                        to_item: shape.to_item,
                    });
                }
            }
            DragKind::ConnectorWaypoint { id, .. } => {
                if let Some(conn) = self.connector(id) {
                    cx.emit(DiagramViewEvent::ConnectorWaypointsChanged {
                        id,
                        waypoints: conn.waypoints.clone(),
                    });
                }
            }
            DragKind::RowConnect {
                from_item,
                from_row,
                target,
                ..
            } if drag.moved => {
                if let Some((to_item, to_row)) = target {
                    cx.emit(DiagramViewEvent::RowDragConnected {
                        from_item,
                        from_row,
                        to_item,
                        to_row,
                    });
                }
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let local = self.local_point(window.mouse_position());
        let delta = event.delta.pixel_delta(window.line_height());
        cx.stop_propagation();
        if event.modifiers.platform {
            let dy = delta.y.as_f32();
            if dy != 0.0 {
                let factor = if dy > 0.0 { 1.1 } else { 1.0 / 1.1 };
                let mut next = self.viewport;
                if next.zoom_by_at(local, factor) {
                    self.set_viewport(next, cx);
                }
            }
        } else {
            let mut next = self.viewport;
            next.pan_by(Point::new(-delta.x.as_f32(), -delta.y.as_f32()));
            self.set_viewport(next, cx);
        }
    }

    fn visible_world_rect(&self) -> Rect {
        let bounds = *self.canvas_bounds.borrow();
        let screen = Rect::new(0.0, 0.0, bounds.width.max(1200.0), bounds.height.max(900.0));
        self.viewport.screen_rect_to_world(screen).expanded(60.0)
    }

    fn render_overlays(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        let theme = SceneTheme::for_app(cx);
        let rem = window.rem_size();
        let zoom = self.viewport.zoom();
        let visible_world = self.visible_world_rect();
        let mut children = Vec::new();
        let mut cache = self.text_cache.borrow_mut();

        let mut sorted: Vec<&DiagramItem> = self.items.iter().collect();
        sorted.sort_by_key(|i| (if i.is_layer() { 0 } else { 1 }, i.z_index()));

        for item in sorted {
            if !item.rect().intersects(&visible_world) {
                continue;
            }
            match item {
                DiagramItem::Layer(layer) => {
                    let screen = self.viewport.world_rect_to_screen(layer.rect);
                    let font_size = Pt(layer.font_size).to_pixels(rem) * zoom;
                    let top_offset = if layer.title_top {
                        pixels(4.0 * zoom)
                    } else {
                        pixels((layer.rect.height - layer.font_size - 8.0).max(4.0) * zoom)
                    };
                    let title_fg = contrasting_label(layer.fill, self.monochrome, p.label);
                    children.push(
                        div()
                            .absolute()
                            .left(pixels(screen.x + 8.0 * zoom))
                            .top(pixels(screen.y) + top_offset)
                            .text_size(font_size)
                            .font_weight(FontWeight::BOLD)
                            .text_color(title_fg)
                            .whitespace_nowrap()
                            .child(layer.title.clone())
                            .into_any_element(),
                    );
                }
                DiagramItem::Card(card) => {
                    let screen = self.viewport.world_rect_to_screen(card.rect);
                    let header_h = tokens::diagram::NODE_HEADER_HEIGHT.value();
                    let row_h = tokens::diagram::NODE_ROW_HEIGHT.value();
                    let pad = 6.0;
                    let title_style =
                        TextStyle::new(tokens::font::SIZE_BODY.value(), theme.title).bold();
                    let fitted_title = cache.fit(
                        window,
                        &card.title,
                        &title_style,
                        (card.rect.width
                            - pad * 2.0
                            - if card.badge.is_some() { 42.0 } else { 0.0 })
                        .max(16.0),
                        rem,
                        zoom,
                    );
                    let title_text = match &card.badge {
                        Some(b) if !b.is_empty() => format!("[{b}] {}", fitted_title.text),
                        _ => fitted_title.text,
                    };
                    let header_fg = contrasting_label(card.header_color, self.monochrome, p.label);
                    children.push(
                        div()
                            .absolute()
                            .left(pixels(screen.x + pad * zoom))
                            .top(pixels(screen.y + 3.0 * zoom))
                            .text_size(Pt(tokens::font::SIZE_BODY.value()).to_pixels(rem) * zoom)
                            .line_height(Pt(header_h - 4.0).to_pixels(rem) * zoom)
                            .font_weight(FontWeight::BOLD)
                            .text_color(header_fg)
                            .whitespace_nowrap()
                            .child(title_text)
                            .into_any_element(),
                    );

                    if !card.compact {
                        let row_style =
                            TextStyle::new(tokens::font::SIZE_SMALL.value(), theme.text);
                        let row_font = Pt(tokens::font::SIZE_SMALL.value()).to_pixels(rem) * zoom;
                        let row_line = Pt(row_h).to_pixels(rem) * zoom;
                        for (ix, row) in card.rows.iter().enumerate() {
                            let world_y = card.rect.y + header_h + ix as f32 * row_h;
                            if world_y + row_h > card.rect.bottom() {
                                break;
                            }
                            let prefix = if row.is_pk {
                                "🔑 "
                            } else if row.is_fk {
                                "↗ "
                            } else if row.is_index {
                                "• "
                            } else {
                                ""
                            };
                            let text = match &row.detail {
                                Some(d) if !d.is_empty() => format!("{prefix}{}  {d}", row.text),
                                _ => format!("{prefix}{}", row.text),
                            };
                            let fitted = cache.fit(
                                window,
                                &text,
                                &row_style,
                                (card.rect.width - pad * 2.0).max(16.0),
                                rem,
                                zoom,
                            );
                            let screen_y = self
                                .viewport
                                .world_to_screen(Point::new(card.rect.x, world_y))
                                .y;
                            let mut row_el = div()
                                .id(SharedString::from(format!(
                                    "diag-card-{}-row-{ix}",
                                    card.id
                                )))
                                .absolute()
                                .left(pixels(screen.x + 1.0))
                                .top(pixels(screen_y))
                                .w(pixels((screen.width - 2.0).max(1.0)))
                                .h(pixels(row_h * zoom))
                                .px(pixels((pad - 1.0) * zoom))
                                .text_size(row_font)
                                .line_height(row_line)
                                .text_color(if row.highlighted {
                                    p.accent
                                } else {
                                    p.label_secondary
                                })
                                .whitespace_nowrap()
                                .child(fitted.text);
                            if row.highlighted {
                                row_el = row_el.bg(p.row_selected);
                            }
                            if row.checkbox.is_some() {
                                row_el = row_el.pl(pixels((pad + 14.0) * zoom));
                            }
                            let card_id = card.id;
                            row_el = row_el.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |_, ev: &MouseDownEvent, _, cx| {
                                    if ev.click_count >= 2 {
                                        cx.stop_propagation();
                                        cx.emit(DiagramViewEvent::CardRowDoubleClicked {
                                            item_id: card_id,
                                            row_ix: ix,
                                        });
                                    } else {
                                        cx.emit(DiagramViewEvent::CardRowClicked {
                                            item_id: card_id,
                                            row_ix: ix,
                                        });
                                    }
                                }),
                            );
                            children.push(row_el.into_any_element());
                            if let Some(checked) = row.checkbox {
                                let box_pt = 11.0_f32;
                                let left_x = screen.x + (pad + 1.0) * zoom;
                                let top_y = screen_y + ((row_h - box_pt) / 2.0) * zoom;
                                let mut check_el = div()
                                    .id(SharedString::from(format!(
                                        "diag-card-{card_id}-row-{ix}-check"
                                    )))
                                    .absolute()
                                    .left(pixels(left_x))
                                    .top(pixels(top_y))
                                    .size(pixels(box_pt * zoom))
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(if checked {
                                        p.accent
                                    } else {
                                        p.label_secondary
                                    })
                                    .bg(p.control_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer();
                                if checked {
                                    check_el = check_el.child(
                                        crate::assets::lucide("check")
                                            .size(pixels((box_pt - 2.0) * zoom))
                                            .text_color(p.accent),
                                    );
                                }
                                let check_el = check_el.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |_, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        if ev.click_count < 2 {
                                            cx.emit(DiagramViewEvent::CardRowCheckboxClicked {
                                                item_id: card_id,
                                                row_ix: ix,
                                            });
                                        }
                                    }),
                                );
                                children.push(check_el.into_any_element());
                            }
                        }
                    }
                }
                DiagramItem::Note(note) => {
                    let screen = self.viewport.world_rect_to_screen(note.rect);
                    let font_size = Pt(note.font_size).to_pixels(rem) * zoom;
                    let has_url = note.url.as_ref().is_some_and(|u| !u.is_empty());
                    let note_fg = if has_url {
                        p.accent
                    } else if note.is_label {
                        p.label
                    } else {
                        contrasting_label(note.fill, self.monochrome, p.label)
                    };
                    let mut el = div()
                        .id(SharedString::from(format!("diag-note-{}", note.id)))
                        .absolute()
                        .left(pixels(screen.x + 6.0 * zoom))
                        .top(pixels(screen.y + 4.0 * zoom))
                        .w(pixels((screen.width - 12.0 * zoom).max(10.0)))
                        .h(pixels((screen.height - 8.0 * zoom).max(10.0)))
                        .overflow_hidden()
                        .text_size(font_size)
                        .text_color(note_fg)
                        .when_else(note.is_label, |d| d.whitespace_nowrap(), |d| d)
                        .child(note.text.clone());
                    if note.bold {
                        el = el.font_weight(FontWeight::BOLD);
                    }
                    if note.italic {
                        el = el.italic();
                    }
                    if has_url {
                        el = el.underline();
                    }
                    children.push(el.into_any_element());
                }
                DiagramItem::Image(image) => {
                    if let Some(decoded) = self.decode_image(image.id, image.format, &image.bytes) {
                        let screen = self.viewport.world_rect_to_screen(image.rect);
                        let mut el = img(ImageSource::Image(decoded))
                            .absolute()
                            .left(pixels(screen.x))
                            .top(pixels(screen.y))
                            .w(pixels(screen.width))
                            .h(pixels(screen.height));
                        if image.opacity < 0.99 {
                            el = el.opacity(image.opacity);
                        }
                        children.push(el.into_any_element());
                    }
                }
                DiagramItem::Shape(_) => {}
            }
        }

        // Connector labels.
        for conn in &self.connectors {
            let pts = self.connector_points(conn);
            if pts.len() < 2 {
                continue;
            }
            if let Some(label) = conn.label.as_deref().filter(|s| !s.is_empty()) {
                let mid = pts[pts.len() / 2];
                let screen = self.viewport.world_to_screen(mid);
                let mut el = div()
                    .absolute()
                    .left(pixels(screen.x + 4.0 * zoom))
                    .top(pixels(screen.y - (conn.font_size + 2.0) * zoom))
                    .text_size(Pt(conn.font_size).to_pixels(rem) * zoom)
                    .text_color(p.label_secondary)
                    .whitespace_nowrap()
                    .child(label.to_string());
                if conn.bold {
                    el = el.font_weight(FontWeight::BOLD);
                }
                if conn.italic {
                    el = el.italic();
                }
                children.push(el.into_any_element());
            }
            if let Some(start_label) = conn.start_label.as_deref().filter(|s| !s.is_empty()) {
                let screen = self.viewport.world_to_screen(pts[0]);
                children.push(
                    div()
                        .absolute()
                        .left(pixels(screen.x + 4.0 * zoom))
                        .top(pixels(screen.y - 14.0 * zoom))
                        .text_size(Pt(tokens::font::SIZE_SMALL.value()).to_pixels(rem) * zoom)
                        .text_color(p.label_secondary)
                        .whitespace_nowrap()
                        .child(start_label.to_string())
                        .into_any_element(),
                );
            }
            if let Some(end_label) = conn.end_label.as_deref().filter(|s| !s.is_empty()) {
                let screen = self.viewport.world_to_screen(pts[pts.len() - 1]);
                children.push(
                    div()
                        .absolute()
                        .left(pixels(screen.x + 4.0 * zoom))
                        .top(pixels(screen.y + 2.0 * zoom))
                        .text_size(Pt(tokens::font::SIZE_SMALL.value()).to_pixels(rem) * zoom)
                        .text_color(p.label_secondary)
                        .whitespace_nowrap()
                        .child(end_label.to_string())
                        .into_any_element(),
                );
            }
        }
        children
    }
}

struct PaintOps {
    quads: Vec<PaintQuad>,
    paths: Vec<(Path, Hsla)>,
}

impl Render for DiagramView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let theme = SceneTheme::for_app(cx);
        let zoom = self.viewport.zoom();
        let viewport = self.viewport;
        let visible_world = self.visible_world_rect();

        let overlays = self.render_overlays(window, cx);
        let inline = self.inline_overlay.take();

        let mut sorted: Vec<DiagramItem> = self.items.clone();
        sorted.sort_by_key(|i| (if i.is_layer() { 0 } else { 1 }, i.z_index()));
        let connectors = self.connectors.clone();
        let groups = self.groups.clone();
        let selected_set: HashSet<u64> = self.selected.iter().copied().collect();
        let single_selected = (self.selected.len() == 1).then(|| self.selected[0]);
        let hovered = self.hovered;
        let snap_highlight = self.snap_highlight;
        let marquee = self.marquee;
        let show_grid = self.show_grid;
        let grid_size = self.grid_size;
        let show_pages = self.show_page_borders;
        let page_rects = if show_pages {
            self.paper.all_page_bounds(self.pages_x, self.pages_y)
        } else {
            Vec::new()
        };
        let monochrome = self.monochrome;
        let canvas_bounds = self.canvas_bounds.clone();
        let row_connect_preview = match self.drag.as_ref().map(|d| (&d.kind, d.moved)) {
            Some((
                DragKind::RowConnect {
                    from_item,
                    from_row,
                    current_world,
                    target,
                    ..
                },
                true,
            )) => self
                .card_row_world_rect(*from_item, *from_row)
                .map(|src_rect| {
                    let dst_rect = target
                        .and_then(|(to_item, to_row)| self.card_row_world_rect(to_item, to_row));
                    let end_pt = dst_rect
                        .map(|r| {
                            if r.center().x >= src_rect.center().x {
                                Point::new(r.x, r.center().y)
                            } else {
                                Point::new(r.right(), r.center().y)
                            }
                        })
                        .unwrap_or(*current_world);
                    let start_pt = if end_pt.x >= src_rect.center().x {
                        Point::new(src_rect.right(), src_rect.center().y)
                    } else {
                        Point::new(src_rect.x, src_rect.center().y)
                    };
                    (start_pt, end_pt, src_rect, dst_rect)
                }),
            _ => None,
        };

        // Precompute connector polyline points so paint closure stays pure and fast.
        let conn_paths: Vec<(DiagramConnector, Vec<Point>)> = connectors
            .into_iter()
            .filter_map(|c| {
                let pts = self.connector_points(&c);
                (pts.len() >= 2).then_some((c, pts))
            })
            .collect();
        let shape_paths: Vec<(u64, Vec<Point>)> = sorted
            .iter()
            .filter_map(|i| match i {
                DiagramItem::Shape(s) if s.kind.is_line_like() => {
                    Some((s.id, self.shape_points(s)))
                }
                _ => None,
            })
            .collect();

        let bg_canvas = canvas(
            move |bounds, _, _| {
                *canvas_bounds.borrow_mut() = rect_from_bounds(bounds);
                let mut ops = PaintOps {
                    quads: Vec::new(),
                    paths: Vec::new(),
                };
                let origin_x = f32::from(bounds.origin.x);
                let origin_y = f32::from(bounds.origin.y);
                let to_win = |pt: Point| {
                    let s = viewport.world_to_screen(pt);
                    Point::new(origin_x + s.x, origin_y + s.y)
                };
                let rect_to_win = |r: Rect| {
                    let s = viewport.world_rect_to_screen(r);
                    Rect::new(origin_x + s.x, origin_y + s.y, s.width, s.height)
                };

                // 1. Canvas background
                ops.quads.push(fill(bounds, p.window_bg));

                // 2. Grid lines (clipped to visible bounds)
                if show_grid && grid_size * zoom >= 4.0 {
                    let mut builder = PathBuilder::stroke(pixels(0.5));
                    let left = (visible_world.x / grid_size).floor() * grid_size;
                    let right = visible_world.right();
                    let top = (visible_world.y / grid_size).floor() * grid_size;
                    let bottom = visible_world.bottom();
                    let mut x = left;
                    while x <= right {
                        let a = to_win(Point::new(x, top));
                        let b = to_win(Point::new(x, bottom));
                        builder.move_to(gpui_point(a));
                        builder.line_to(gpui_point(b));
                        x += grid_size;
                    }
                    let mut y = top;
                    while y <= bottom {
                        let a = to_win(Point::new(left, y));
                        let b = to_win(Point::new(right, y));
                        builder.move_to(gpui_point(a));
                        builder.line_to(gpui_point(b));
                        y += grid_size;
                    }
                    if let Ok(path) = builder.build() {
                        ops.paths.push((path, p.grid));
                    }
                }

                // 3. Page borders
                for page in &page_rects {
                    let win_page = rect_to_win(*page);
                    ops.quads.push(quad(
                        gpui_bounds(win_page),
                        Corners::default(),
                        gpui_kit::transparent_black(),
                        gpui_kit::Edges::all(pixels(1.0)),
                        p.separator,
                        BorderStyle::Dashed,
                    ));
                }

                // 4. Layers (behind cards)
                for item in sorted.iter().filter(|i| i.is_layer()) {
                    if !item.rect().intersects(&visible_world) {
                        continue;
                    }
                    if let DiagramItem::Layer(layer) = item {
                        let wr = rect_to_win(layer.rect);
                        let is_sel = selected_set.contains(&layer.id);
                        let fill_col = layer
                            .fill
                            .map(Rgba::to_hsla)
                            .unwrap_or_else(|| p.fill_tertiary);
                        ops.quads.push(quad(
                            gpui_bounds(wr),
                            Corners::all(pixels(4.0 * zoom)),
                            fill_col,
                            gpui_kit::Edges::all(pixels(if is_sel { 2.0 } else { 1.0 })),
                            if is_sel { p.accent } else { p.separator },
                            BorderStyle::Dashed,
                        ));
                    }
                }

                // 5. Connectors
                for (conn, pts) in &conn_paths {
                    let is_sel = selected_set.contains(&conn.id);
                    let is_hov = hovered == Some(conn.id);
                    let stroke_col = if is_sel || is_hov {
                        p.accent
                    } else if monochrome {
                        theme.edge.to_hsla()
                    } else {
                        conn.color.map(Rgba::to_hsla).unwrap_or(p.label_secondary)
                    };
                    let width =
                        pixels(((conn.width + if is_sel { 1.0 } else { 0.0 }) * zoom).max(1.0));
                    let mut builder = PathBuilder::stroke(width);
                    if let Some(dash) = conn.dash {
                        builder =
                            builder.dash_array(&[pixels(dash[0] * zoom), pixels(dash[1] * zoom)]);
                    }
                    builder.move_to(gpui_point(to_win(pts[0])));
                    for pt in &pts[1..] {
                        builder.line_to(gpui_point(to_win(*pt)));
                    }
                    if let Ok(path) = builder.build() {
                        ops.paths.push((path, stroke_col));
                    }
                    for cap in
                        cap_paths(pts[1], pts[0], conn.start_cap)
                            .into_iter()
                            .chain(cap_paths(
                                pts[pts.len() - 2],
                                pts[pts.len() - 1],
                                conn.end_cap,
                            ))
                    {
                        let mut cb = PathBuilder::stroke(width);
                        cb.move_to(gpui_point(to_win(cap[0])));
                        for pt in &cap[1..] {
                            cb.line_to(gpui_point(to_win(*pt)));
                        }
                        if let Ok(path) = cb.build() {
                            ops.paths.push((path, stroke_col));
                        }
                    }
                    if is_sel {
                        for wp in &conn.waypoints {
                            let sw = to_win(*wp);
                            ops.quads.push(quad(
                                gpui_bounds(Rect::new(sw.x - 4.0, sw.y - 4.0, 8.0, 8.0)),
                                Corners::all(pixels(4.0)),
                                p.accent,
                                gpui_kit::Edges::all(pixels(1.0)),
                                p.window_bg,
                                BorderStyle::Solid,
                            ));
                        }
                    }
                }

                // 6. Cards, notes, images & shapes
                for item in sorted.iter().filter(|i| !i.is_layer()) {
                    if !item.rect().intersects(&visible_world) {
                        continue;
                    }
                    let id = item.id();
                    let is_sel = selected_set.contains(&id);
                    let is_hov = hovered == Some(id);
                    let is_snap = snap_highlight == Some(id);

                    match item {
                        DiagramItem::Card(card) => {
                            let wr = rect_to_win(card.rect);
                            let border_col = if is_snap || is_sel {
                                p.accent
                            } else if is_hov {
                                p.label_secondary
                            } else {
                                p.separator
                            };
                            let border_w = if is_snap || is_sel || card.bold_border {
                                2.0
                            } else {
                                1.0
                            };
                            ops.quads.push(quad(
                                gpui_bounds(wr),
                                Corners::all(pixels(4.0 * zoom)),
                                p.control_bg,
                                gpui_kit::Edges::all(pixels(border_w)),
                                border_col,
                                BorderStyle::Solid,
                            ));
                            let hh = tokens::diagram::NODE_HEADER_HEIGHT
                                .value()
                                .min(card.rect.height);
                            let header_rect = rect_to_win(Rect::new(
                                card.rect.x,
                                card.rect.y,
                                card.rect.width,
                                hh,
                            ));
                            let header_fill = if monochrome {
                                p.fill_tertiary
                            } else {
                                card.header_color
                                    .map(Rgba::to_hsla)
                                    .unwrap_or(p.fill_tertiary)
                            };
                            ops.quads.push(quad(
                                gpui_bounds(header_rect),
                                Corners::all(pixels(4.0 * zoom)),
                                header_fill,
                                gpui_kit::Edges::default(),
                                gpui_kit::transparent_black(),
                                BorderStyle::Solid,
                            ));
                        }
                        DiagramItem::Note(note) => {
                            let wr = rect_to_win(note.rect);
                            if !note.is_label || is_sel {
                                let fill_col = if note.is_label {
                                    gpui_kit::transparent_black()
                                } else if monochrome {
                                    p.control_bg
                                } else {
                                    note.fill.map(Rgba::to_hsla).unwrap_or(p.fill_tertiary)
                                };
                                ops.quads.push(quad(
                                    gpui_bounds(wr),
                                    Corners::all(pixels(4.0 * zoom)),
                                    fill_col,
                                    gpui_kit::Edges::all(pixels(if is_sel { 2.0 } else { 1.0 })),
                                    if is_sel { p.accent } else { p.separator },
                                    BorderStyle::Solid,
                                ));
                            }
                        }
                        DiagramItem::Image(image) => {
                            if is_sel || is_snap {
                                let wr = rect_to_win(image.rect);
                                ops.quads.push(quad(
                                    gpui_bounds(wr),
                                    Corners::default(),
                                    gpui_kit::transparent_black(),
                                    gpui_kit::Edges::all(pixels(2.0)),
                                    p.accent,
                                    BorderStyle::Solid,
                                ));
                            }
                        }
                        DiagramItem::Shape(shape) => {
                            let line_pts = shape_paths
                                .iter()
                                .find(|(sid, _)| *sid == shape.id)
                                .map(|(_, pts)| pts.as_slice())
                                .unwrap_or(&[]);
                            let fill_col = if monochrome {
                                theme.shape_fill
                            } else {
                                shape.fill.unwrap_or(theme.shape_fill)
                            };
                            let stroke_col = if is_sel {
                                Rgba::from_hsla(p.accent)
                            } else if monochrome {
                                theme.shape_stroke
                            } else {
                                shape.stroke.unwrap_or(theme.shape_stroke)
                            };
                            let items = shape.kind.to_scene_items(
                                shape.rect,
                                line_pts,
                                fill_col,
                                Stroke::new(stroke_col, shape.stroke_width),
                                shape.dash,
                            );
                            for prim in items {
                                match prim {
                                    SceneItem::Rect {
                                        rect,
                                        fill,
                                        stroke,
                                        radius,
                                    } => {
                                        let wr = rect_to_win(rect);
                                        let (bw, bc) = match stroke {
                                            Some(s) => (s.width, s.color.to_hsla()),
                                            None => (0.0, gpui_kit::transparent_black()),
                                        };
                                        ops.quads.push(quad(
                                            gpui_bounds(wr),
                                            Corners::all(pixels(radius * zoom)),
                                            fill.to_hsla(),
                                            gpui_kit::Edges::all(pixels(bw)),
                                            bc,
                                            BorderStyle::Solid,
                                        ));
                                    }
                                    SceneItem::Ellipse { rect, fill, stroke } => {
                                        let wr = rect_to_win(rect);
                                        if !fill.is_transparent() {
                                            let mut fb = PathBuilder::fill();
                                            ellipse_path(wr, &mut fb);
                                            if let Ok(path) = fb.build() {
                                                ops.paths.push((path, fill.to_hsla()));
                                            }
                                        }
                                        if let Some(s) = stroke {
                                            let mut sb =
                                                PathBuilder::stroke(pixels(s.width * zoom));
                                            ellipse_path(wr, &mut sb);
                                            if let Ok(path) = sb.build() {
                                                ops.paths.push((path, s.color.to_hsla()));
                                            }
                                        }
                                    }
                                    SceneItem::Path {
                                        points,
                                        stroke,
                                        closed,
                                        dash,
                                    } if points.len() >= 2 => {
                                        let mut pb = PathBuilder::stroke(pixels(
                                            (stroke.width * zoom).max(1.0),
                                        ));
                                        if let Some(d) = dash {
                                            pb = pb.dash_array(&[
                                                pixels(d[0] * zoom),
                                                pixels(d[1] * zoom),
                                            ]);
                                        }
                                        pb.move_to(gpui_point(to_win(points[0])));
                                        for pt in &points[1..] {
                                            pb.line_to(gpui_point(to_win(*pt)));
                                        }
                                        if closed {
                                            pb.close();
                                        }
                                        if let Ok(path) = pb.build() {
                                            ops.paths.push((path, stroke.color.to_hsla()));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if is_sel && shape.kind.is_line_like() {
                                let pts = if shape.points.len() >= 2 {
                                    shape.points.as_slice()
                                } else {
                                    line_pts
                                };
                                for pt in pts {
                                    let sw = to_win(*pt);
                                    ops.quads.push(quad(
                                        gpui_bounds(Rect::new(sw.x - 4.0, sw.y - 4.0, 8.0, 8.0)),
                                        Corners::all(pixels(4.0)),
                                        p.accent,
                                        gpui_kit::Edges::all(pixels(1.0)),
                                        p.window_bg,
                                        BorderStyle::Solid,
                                    ));
                                }
                            }
                        }
                        DiagramItem::Layer(_) => {}
                    }
                }

                // 7. Group frames when any member is selected
                for group in &groups {
                    if group.members.iter().any(|m| selected_set.contains(m)) {
                        let mut gb: Option<Rect> = None;
                        for &mid in &group.members {
                            if let Some(item) = sorted.iter().find(|i| i.id() == mid) {
                                gb = Some(match gb {
                                    Some(acc) => acc.union(&item.rect()),
                                    None => item.rect(),
                                });
                            }
                        }
                        if let Some(grect) = gb {
                            let wr = rect_to_win(grect.expanded(6.0));
                            ops.quads.push(quad(
                                gpui_bounds(wr),
                                Corners::all(pixels(4.0)),
                                gpui_kit::transparent_black(),
                                gpui_kit::Edges::all(pixels(1.0)),
                                p.accent,
                                BorderStyle::Dashed,
                            ));
                        }
                    }
                }

                // 8. Resize handles for single selected resizable item
                if let Some(sel_id) = single_selected
                    && let Some(item) = sorted.iter().find(|i| i.id() == sel_id)
                    && !item.locked()
                    && !item.is_line_shape()
                {
                    let hs = tokens::diagram::HANDLE_SIZE.value();
                    let rect = item.rect();
                    for h in HandleKind::ALL {
                        let pt = to_win(h.point_on(rect));
                        ops.quads.push(quad(
                            gpui_bounds(Rect::new(pt.x - hs / 2.0, pt.y - hs / 2.0, hs, hs)),
                            Corners::all(pixels(1.0)),
                            p.window_bg,
                            gpui_kit::Edges::all(pixels(1.0)),
                            p.accent,
                            BorderStyle::Solid,
                        ));
                    }
                }

                // 9. Marquee selection box
                if let Some(m) = marquee {
                    let wm = rect_to_win(m);
                    ops.quads.push(quad(
                        gpui_bounds(wm),
                        Corners::default(),
                        p.row_selected.alpha(0.25),
                        gpui_kit::Edges::all(pixels(1.0)),
                        p.accent,
                        BorderStyle::Dashed,
                    ));
                }

                // 10. Row-to-row drag connection preview
                if let Some((start_pt, end_pt, src_rect, dst_rect)) = row_connect_preview {
                    ops.quads.push(quad(
                        gpui_bounds(rect_to_win(src_rect)),
                        Corners::default(),
                        p.row_selected.alpha(0.45),
                        gpui_kit::Edges::all(pixels(1.0)),
                        p.accent,
                        BorderStyle::Solid,
                    ));
                    if let Some(dr) = dst_rect {
                        ops.quads.push(quad(
                            gpui_bounds(rect_to_win(dr)),
                            Corners::default(),
                            p.row_selected.alpha(0.55),
                            gpui_kit::Edges::all(pixels(1.5)),
                            p.accent,
                            BorderStyle::Solid,
                        ));
                    }
                    let mut pb = PathBuilder::stroke(pixels((2.0 * zoom).max(1.5)));
                    pb = pb.dash_array(&[pixels(5.0 * zoom), pixels(3.0 * zoom)]);
                    pb.move_to(gpui_point(to_win(start_pt)));
                    pb.line_to(gpui_point(to_win(end_pt)));
                    if let Ok(path) = pb.build() {
                        ops.paths.push((path, p.accent));
                    }
                    let arrow = arrowhead_points(start_pt, end_pt, 8.0);
                    let mut ab = PathBuilder::stroke(pixels((2.0 * zoom).max(1.5)));
                    ab.move_to(gpui_point(to_win(arrow[0])));
                    for pt in &arrow[1..] {
                        ab.line_to(gpui_point(to_win(*pt)));
                    }
                    if let Ok(path) = ab.build() {
                        ops.paths.push((path, p.accent));
                    }
                }

                ops
            },
            move |_bounds, ops, window, _cx| {
                for q in ops.quads {
                    window.paint_quad(q);
                }
                for (path, color) in ops.paths {
                    window.paint_path(path, color);
                }
            },
        )
        .size_full();

        div()
            .id("diagram-view")
            .test_support()
            .relative()
            .size_full()
            .overflow_hidden()
            .key_context("DiagramView")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(bg_canvas)
            .children(overlays)
            .children(inline)
    }
}

fn contrasting_label(fill: Option<Rgba>, monochrome: bool, fallback: Hsla) -> Hsla {
    if monochrome {
        return fallback;
    }
    let Some(Rgba(r, g, b, a)) = fill else {
        return fallback;
    };
    if a < 128 {
        return fallback;
    }
    let lum = (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.0;
    if lum > 0.58 {
        Rgba(24, 24, 27, 238).to_hsla()
    } else {
        Rgba(248, 250, 252, 245).to_hsla()
    }
}
