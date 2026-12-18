//! Pure diagram geometry, connector routing, paper pagination and automatic layout
//! shared by the model diagrams, ER viewer and query builder (70-models-er.md §2).
//! No UI types and no database drivers.

mod layout;
mod paper;
mod routing;

pub use layout::{AutoLayoutOptions, LayoutEdge, LayoutNode, auto_layout};
pub use paper::{PaperOrientation, PaperSize, PaperSpec};
pub use routing::{
    Anchor, AnchorSide, ConnectorStyle, best_anchors, bezier_control_points, hit_test_polyline,
    nearest_anchor_on_rect, nearest_segment_index, point_to_segment_distance, polyline_bounds,
    route_connector, route_free_polyline,
};

use serde::{Deserialize, Serialize};

/// A point in world (diagram) or screen coordinates, in pt at 100% zoom / pixels on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn offset(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
        }
    }

    pub fn distance_to(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

/// A width and height in diagram or screen units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// An axis-aligned rectangle with its origin at the top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_origin_size(origin: Point, size: Size) -> Self {
        Self::new(origin.x, origin.y, size.width, size.height)
    }

    pub fn origin(&self) -> Point {
        Point::new(self.x, self.y)
    }

    pub fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x
            && point.x <= self.right()
            && point.y >= self.y
            && point.y <= self.bottom()
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.x <= other.right()
            && other.x <= self.right()
            && self.y <= other.bottom()
            && other.y <= self.bottom()
    }

    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }

    pub fn translated(&self, delta: Point) -> Rect {
        Rect::new(self.x + delta.x, self.y + delta.y, self.width, self.height)
    }

    pub fn expanded(&self, pad: f32) -> Rect {
        Rect::new(
            self.x - pad,
            self.y - pad,
            (self.width + pad * 2.0).max(0.0),
            (self.height + pad * 2.0).max(0.0),
        )
    }

    pub fn inverted(&self) -> Rect {
        Rect::new(self.x, self.y, -self.width, -self.height)
    }

    /// The smallest rectangle containing both corners, regardless of their order.
    pub fn from_corners(a: Point, b: Point) -> Rect {
        Rect::new(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        )
    }
}

/// The zoom and pan of a diagram viewport.
///
/// World coordinates are multiplied by `zoom` and then shifted by `pan` to reach screen
/// coordinates, so panning is measured in screen pixels and zooming keeps world positions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    zoom: f32,
    pan: Point,
}

impl Default for Viewport {
    fn default() -> Self {
        Self::new()
    }
}

impl Viewport {
    pub const MIN_ZOOM: f32 = 0.25;
    pub const MAX_ZOOM: f32 = 4.0;

    pub const fn new() -> Self {
        Self {
            zoom: 1.0,
            pan: Point::new(0.0, 0.0),
        }
    }

    pub fn from_parts(zoom: f32, pan: Point) -> Self {
        Self {
            zoom: zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM),
            pan,
        }
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn pan(&self) -> Point {
        self.pan
    }

    pub fn world_to_screen(&self, point: Point) -> Point {
        Point::new(
            point.x * self.zoom + self.pan.x,
            point.y * self.zoom + self.pan.y,
        )
    }

    pub fn screen_to_world(&self, point: Point) -> Point {
        Point::new(
            (point.x - self.pan.x) / self.zoom,
            (point.y - self.pan.y) / self.zoom,
        )
    }

    pub fn world_rect_to_screen(&self, rect: Rect) -> Rect {
        let origin = self.world_to_screen(rect.origin());
        Rect::new(
            origin.x,
            origin.y,
            rect.width * self.zoom,
            rect.height * self.zoom,
        )
    }

    pub fn screen_rect_to_world(&self, rect: Rect) -> Rect {
        let origin = self.screen_to_world(rect.origin());
        Rect::new(
            origin.x,
            origin.y,
            rect.width / self.zoom,
            rect.height / self.zoom,
        )
    }

    pub fn pan_by(&mut self, delta: Point) {
        self.pan = Point::new(self.pan.x + delta.x, self.pan.y + delta.y);
    }

    /// Sets the zoom while keeping the world point under `anchor` (screen coordinates) fixed.
    /// Returns whether the zoom changed.
    pub fn set_zoom_at(&mut self, anchor: Point, zoom: f32) -> bool {
        let zoom = zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        if zoom == self.zoom {
            return false;
        }
        let world = self.screen_to_world(anchor);
        self.zoom = zoom;
        self.pan = Point::new(anchor.x - world.x * zoom, anchor.y - world.y * zoom);
        true
    }

    pub fn zoom_by_at(&mut self, anchor: Point, factor: f32) -> bool {
        self.set_zoom_at(anchor, self.zoom * factor)
    }

    /// Adjusts pan and zoom so `world` fits centered inside `screen_size` with `margin` px.
    pub fn fit_rect(&mut self, world: Rect, screen_size: Size, margin: f32) {
        if world.width <= 0.0
            || world.height <= 0.0
            || screen_size.width <= margin * 2.0
            || screen_size.height <= margin * 2.0
        {
            return;
        }
        let avail_w = screen_size.width - margin * 2.0;
        let avail_h = screen_size.height - margin * 2.0;
        let zoom = (avail_w / world.width)
            .min(avail_h / world.height)
            .clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        let center = world.center();
        self.zoom = zoom;
        self.pan = Point::new(
            screen_size.width / 2.0 - center.x * zoom,
            screen_size.height / 2.0 - center.y * zoom,
        );
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

/// Snaps a world coordinate to the nearest grid line.
pub fn snap_to_grid(value: f32, grid: f32) -> f32 {
    if grid <= 0.0 {
        return value;
    }
    (value / grid).round() * grid
}

pub fn snap_point_to_grid(point: Point, grid: f32) -> Point {
    Point::new(snap_to_grid(point.x, grid), snap_to_grid(point.y, grid))
}

/// Returns the topmost rectangle containing `point`. Rectangles are in paint order:
/// later entries sit above earlier ones.
pub fn hit_test<T: Copy>(rects: &[(T, Rect)], point: Point) -> Option<T> {
    rects
        .iter()
        .rev()
        .find(|(_, rect)| rect.contains(point))
        .map(|(id, _)| *id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
}

/// New origins that align `rects` to the bounding box of the whole selection.
pub fn align(rects: &[Rect], align: Align) -> Vec<Point> {
    let Some(first) = rects.first() else {
        return Vec::new();
    };
    let bounds = rects
        .iter()
        .skip(1)
        .fold(*first, |acc, rect| acc.union(rect));
    rects
        .iter()
        .map(|rect| match align {
            Align::Left => Point::new(bounds.x, rect.y),
            Align::CenterX => Point::new(bounds.x + (bounds.width - rect.width) / 2.0, rect.y),
            Align::Right => Point::new(bounds.right() - rect.width, rect.y),
            Align::Top => Point::new(rect.x, bounds.y),
            Align::CenterY => Point::new(rect.x, bounds.y + (bounds.height - rect.height) / 2.0),
            Align::Bottom => Point::new(rect.x, bounds.bottom() - rect.height),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// New origins that keep the outer edges fixed and space the gaps evenly.
/// `rects` must already be in visual order; two or fewer items have nothing to distribute.
pub fn distribute(rects: &[Rect], axis: Axis) -> Vec<Point> {
    let origins: Vec<Point> = rects.iter().map(Rect::origin).collect();
    if rects.len() < 3 {
        return origins;
    }
    let (start, end, total_extent) = match axis {
        Axis::Horizontal => {
            let start = rects.iter().map(|r| r.x).fold(f32::INFINITY, f32::min);
            let end = rects
                .iter()
                .map(Rect::right)
                .fold(f32::NEG_INFINITY, f32::max);
            let total: f32 = rects.iter().map(|r| r.width).sum();
            (start, end, total)
        }
        Axis::Vertical => {
            let start = rects.iter().map(|r| r.y).fold(f32::INFINITY, f32::min);
            let end = rects
                .iter()
                .map(Rect::bottom)
                .fold(f32::NEG_INFINITY, f32::max);
            let total: f32 = rects.iter().map(|r| r.height).sum();
            (start, end, total)
        }
    };
    let gap = (end - start - total_extent) / (rects.len() as f32 - 1.0);
    let mut cursor = start;
    rects
        .iter()
        .map(|rect| match axis {
            Axis::Horizontal => {
                let origin = Point::new(cursor, rect.y);
                cursor += rect.width + gap;
                origin
            }
            Axis::Vertical => {
                let origin = Point::new(rect.x, cursor);
                cursor += rect.height + gap;
                origin
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn assert_close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} != {b}");
    }

    #[test]
    fn viewport_round_trips_points_and_rects() {
        let viewport = Viewport {
            zoom: 2.0,
            pan: Point::new(30.0, -10.0),
        };
        let world = Point::new(12.5, 7.25);
        let screen = viewport.world_to_screen(world);
        assert_close(screen.x, 55.0);
        assert_close(screen.y, 4.5);
        let back = viewport.screen_to_world(screen);
        assert_close(back.x, world.x);
        assert_close(back.y, world.y);

        let screen_rect = viewport.world_rect_to_screen(rect(10.0, 5.0, 20.0, 8.0));
        assert_close(screen_rect.x, 50.0);
        assert_close(screen_rect.y, 0.0);
        assert_close(screen_rect.width, 40.0);
        assert_close(screen_rect.height, 16.0);
        let world_rect = viewport.screen_rect_to_world(screen_rect);
        assert_close(world_rect.x, 10.0);
        assert_close(world_rect.y, 5.0);
        assert_close(world_rect.width, 20.0);
        assert_close(world_rect.height, 8.0);
    }

    #[test]
    fn zooming_keeps_the_anchor_world_point_fixed_and_clamps() {
        let mut viewport = Viewport::new();
        viewport.pan_by(Point::new(12.0, 4.0));
        let anchor = Point::new(100.0, 80.0);
        let before = viewport.screen_to_world(anchor);
        assert!(viewport.zoom_by_at(anchor, 2.0));
        assert_close(viewport.zoom(), 2.0);
        let after = viewport.screen_to_world(anchor);
        assert_close(after.x, before.x);
        assert_close(after.y, before.y);

        assert!(viewport.set_zoom_at(anchor, 99.0));
        assert_close(viewport.zoom(), Viewport::MAX_ZOOM);
        assert!(viewport.set_zoom_at(anchor, 0.01));
        assert_close(viewport.zoom(), Viewport::MIN_ZOOM);
        assert!(!viewport.set_zoom_at(anchor, 0.01));
        let fixed = viewport.world_to_screen(before);
        assert_close(fixed.x, anchor.x);
        assert_close(fixed.y, anchor.y);

        viewport.reset();
        assert_eq!(viewport, Viewport::new());
    }

    #[test]
    fn grid_snapping_rounds_to_the_nearest_line() {
        assert_close(snap_to_grid(14.9, 10.0), 10.0);
        assert_close(snap_to_grid(15.0, 10.0), 20.0);
        assert_close(snap_to_grid(-4.0, 10.0), 0.0);
        assert_eq!(
            snap_point_to_grid(Point::new(16.0, -21.0), 10.0),
            Point::new(20.0, -20.0)
        );
        assert_eq!(snap_to_grid(3.3, 0.0), 3.3);
    }

    #[test]
    fn hit_testing_prefers_the_item_painted_last() {
        let lower = rect(0.0, 0.0, 50.0, 50.0);
        let upper = rect(30.0, 30.0, 50.0, 50.0);
        let items = [(1u32, lower), (2u32, upper)];
        assert_eq!(hit_test(&items, Point::new(10.0, 10.0)), Some(1));
        assert_eq!(hit_test(&items, Point::new(40.0, 40.0)), Some(2));
        assert_eq!(hit_test(&items, Point::new(100.0, 100.0)), None);
        assert_eq!(hit_test(&items, Point::new(50.0, 50.0)), Some(2));
    }

    #[test]
    fn rectangles_union_intersect_and_build_from_corners() {
        let a = rect(0.0, 0.0, 10.0, 10.0);
        let b = rect(5.0, 5.0, 10.0, 10.0);
        assert!(a.intersects(&b));
        assert!(!a.intersects(&rect(20.0, 20.0, 5.0, 5.0)));
        let u = a.union(&b);
        assert_eq!((u.x, u.y, u.width, u.height), (0.0, 0.0, 15.0, 15.0));
        assert_eq!(
            Rect::from_corners(Point::new(15.0, 2.0), Point::new(3.0, 9.0)),
            rect(3.0, 2.0, 12.0, 7.0)
        );
        assert_eq!(
            a.translated(Point::new(2.0, -3.0)),
            rect(2.0, -3.0, 10.0, 10.0)
        );
    }

    #[test]
    fn aligning_uses_the_selection_bounds() {
        let rects = [rect(10.0, 20.0, 40.0, 10.0), rect(100.0, 60.0, 20.0, 30.0)];
        assert_eq!(
            align(&rects, Align::Left),
            vec![Point::new(10.0, 20.0), Point::new(10.0, 60.0)]
        );
        assert_eq!(
            align(&rects, Align::Right),
            vec![Point::new(80.0, 20.0), Point::new(100.0, 60.0)]
        );
        assert_eq!(
            align(&rects, Align::CenterX),
            vec![Point::new(45.0, 20.0), Point::new(55.0, 60.0)]
        );
        assert_eq!(
            align(&rects, Align::Top),
            vec![Point::new(10.0, 20.0), Point::new(100.0, 20.0)]
        );
        assert_eq!(
            align(&rects, Align::Bottom),
            vec![Point::new(10.0, 80.0), Point::new(100.0, 60.0)]
        );
        assert_eq!(
            align(&rects, Align::CenterY),
            vec![Point::new(10.0, 50.0), Point::new(100.0, 40.0)]
        );
        assert!(align(&[], Align::Left).is_empty());
    }

    #[test]
    fn distributing_keeps_outer_edges_and_equalizes_gaps() {
        let rects = [
            rect(0.0, 0.0, 10.0, 10.0),
            rect(20.0, 5.0, 30.0, 10.0),
            rect(100.0, 30.0, 10.0, 10.0),
        ];
        let origins = distribute(&rects, Axis::Horizontal);
        assert_eq!(
            origins,
            vec![
                Point::new(0.0, 0.0),
                Point::new(40.0, 5.0),
                Point::new(100.0, 30.0)
            ]
        );
        let vertical = distribute(&rects, Axis::Vertical);
        assert_eq!(
            vertical,
            vec![
                Point::new(0.0, 0.0),
                Point::new(20.0, 15.0),
                Point::new(100.0, 30.0)
            ]
        );
        assert_eq!(
            distribute(&rects[..2], Axis::Horizontal),
            vec![Point::new(0.0, 0.0), Point::new(20.0, 5.0)]
        );
    }
}
