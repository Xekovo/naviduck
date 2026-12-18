use serde::{Deserialize, Serialize};

use super::{Point, Rect};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorStyle {
    Straight,
    #[default]
    Orthogonal,
    Curved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorSide {
    Top,
    Right,
    Bottom,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub side: AnchorSide,
    /// Normalized position along the side in `[0.0, 1.0]`.
    pub t: f32,
}

impl Anchor {
    pub fn world_point(self, rect: Rect) -> Point {
        let t = self.t.clamp(0.05, 0.95);
        match self.side {
            AnchorSide::Top => Point::new(rect.x + rect.width * t, rect.y),
            AnchorSide::Right => Point::new(rect.right(), rect.y + rect.height * t),
            AnchorSide::Bottom => Point::new(rect.x + rect.width * t, rect.bottom()),
            AnchorSide::Left => Point::new(rect.x, rect.y + rect.height * t),
        }
    }

    pub fn outward_normal(self) -> Point {
        match self.side {
            AnchorSide::Top => Point::new(0.0, -1.0),
            AnchorSide::Right => Point::new(1.0, 0.0),
            AnchorSide::Bottom => Point::new(0.0, 1.0),
            AnchorSide::Left => Point::new(-1.0, 0.0),
        }
    }
}

/// Returns the anchor on `rect`'s perimeter closest to `target`.
pub fn nearest_anchor_on_rect(rect: Rect, target: Point) -> Anchor {
    let clamped_x = target.x.clamp(rect.x, rect.right());
    let clamped_y = target.y.clamp(rect.y, rect.bottom());
    let candidates = [
        (
            AnchorSide::Top,
            Point::new(clamped_x, rect.y),
            if rect.width > 0.0 {
                (clamped_x - rect.x) / rect.width
            } else {
                0.5
            },
        ),
        (
            AnchorSide::Right,
            Point::new(rect.right(), clamped_y),
            if rect.height > 0.0 {
                (clamped_y - rect.y) / rect.height
            } else {
                0.5
            },
        ),
        (
            AnchorSide::Bottom,
            Point::new(clamped_x, rect.bottom()),
            if rect.width > 0.0 {
                (clamped_x - rect.x) / rect.width
            } else {
                0.5
            },
        ),
        (
            AnchorSide::Left,
            Point::new(rect.x, clamped_y),
            if rect.height > 0.0 {
                (clamped_y - rect.y) / rect.height
            } else {
                0.5
            },
        ),
    ];
    let mut best = Anchor {
        side: AnchorSide::Right,
        t: 0.5,
    };
    let mut best_dist = f32::INFINITY;
    for (side, pt, t) in candidates {
        let d = pt.distance_to(target);
        if d < best_dist {
            best_dist = d;
            best = Anchor {
                side,
                t: t.clamp(0.1, 0.9),
            };
        }
    }
    best
}

/// Chooses facing perimeter anchors between `from` and `to`.
pub fn best_anchors(from: Rect, to: Rect) -> (Anchor, Anchor) {
    let fc = from.center();
    let tc = to.center();
    let dx = tc.x - fc.x;
    let dy = tc.y - fc.y;
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            (
                Anchor {
                    side: AnchorSide::Right,
                    t: 0.5,
                },
                Anchor {
                    side: AnchorSide::Left,
                    t: 0.5,
                },
            )
        } else {
            (
                Anchor {
                    side: AnchorSide::Left,
                    t: 0.5,
                },
                Anchor {
                    side: AnchorSide::Right,
                    t: 0.5,
                },
            )
        }
    } else if dy >= 0.0 {
        (
            Anchor {
                side: AnchorSide::Bottom,
                t: 0.5,
            },
            Anchor {
                side: AnchorSide::Top,
                t: 0.5,
            },
        )
    } else {
        (
            Anchor {
                side: AnchorSide::Top,
                t: 0.5,
            },
            Anchor {
                side: AnchorSide::Bottom,
                t: 0.5,
            },
        )
    }
}

fn apply_side_offset(anchor: Anchor, offset: f32) -> Anchor {
    let shifted = (anchor.t + offset).clamp(0.08, 0.92);
    Anchor {
        side: anchor.side,
        t: shifted,
    }
}

/// Cubic Bezier control points `[p0, c1, c2, p3]` for a curved connector between `from` and `to`.
pub fn bezier_control_points(
    from: Rect,
    to: Rect,
    start_offset: f32,
    end_offset: f32,
) -> [Point; 4] {
    let (a, b) = best_anchors(from, to);
    let a = apply_side_offset(a, start_offset);
    let b = apply_side_offset(b, end_offset);
    let p0 = a.world_point(from);
    let p3 = b.world_point(to);
    let dist = p0.distance_to(p3);
    let handle = (dist * 0.45).clamp(24.0, 120.0);
    let na = a.outward_normal();
    let nb = b.outward_normal();
    let c1 = Point::new(p0.x + na.x * handle, p0.y + na.y * handle);
    let c2 = Point::new(p3.x + nb.x * handle, p3.y + nb.y * handle);
    [p0, c1, c2, p3]
}

fn sample_cubic_bezier(pts: [Point; 4], segments: usize) -> Vec<Point> {
    let [p0, c1, c2, p3] = pts;
    let mut out = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let u = 1.0 - t;
        let uu = u * u;
        let tt = t * t;
        let x = uu * u * p0.x + 3.0 * uu * t * c1.x + 3.0 * u * tt * c2.x + tt * t * p3.x;
        let y = uu * u * p0.y + 3.0 * uu * t * c1.y + 3.0 * u * tt * c2.y + tt * t * p3.y;
        out.push(Point::new(x, y));
    }
    out
}

fn route_orthogonal_pair(a: Point, na: Point, b: Point, nb: Point) -> Vec<Point> {
    const STUB: f32 = 20.0;
    let sa = Point::new(a.x + na.x * STUB, a.y + na.y * STUB);
    let sb = Point::new(b.x + nb.x * STUB, b.y + nb.y * STUB);
    let mut pts = vec![a, sa];
    if na.x.abs() > 0.5 && nb.x.abs() > 0.5 {
        // Horizontal exit & entry
        let forward = (na.x > 0.0 && sb.x >= sa.x) || (na.x < 0.0 && sb.x <= sa.x);
        if forward && na.x * nb.x < 0.0 {
            let mid_x = (sa.x + sb.x) / 2.0;
            pts.push(Point::new(mid_x, sa.y));
            pts.push(Point::new(mid_x, sb.y));
        } else {
            let mid_y = (sa.y + sb.y) / 2.0;
            let detour_y = if (sa.y - sb.y).abs() < 40.0 {
                sa.y.min(sb.y) - 36.0
            } else {
                mid_y
            };
            pts.push(Point::new(sa.x, detour_y));
            pts.push(Point::new(sb.x, detour_y));
        }
    } else if na.y.abs() > 0.5 && nb.y.abs() > 0.5 {
        // Vertical exit & entry
        let forward = (na.y > 0.0 && sb.y >= sa.y) || (na.y < 0.0 && sb.y <= sa.y);
        if forward && na.y * nb.y < 0.0 {
            let mid_y = (sa.y + sb.y) / 2.0;
            pts.push(Point::new(sa.x, mid_y));
            pts.push(Point::new(sb.x, mid_y));
        } else {
            let mid_x = (sa.x + sb.x) / 2.0;
            let detour_x = if (sa.x - sb.x).abs() < 40.0 {
                sa.x.max(sb.x) + 36.0
            } else {
                mid_x
            };
            pts.push(Point::new(detour_x, sa.y));
            pts.push(Point::new(detour_x, sb.y));
        }
    } else if na.x.abs() > 0.5 {
        pts.push(Point::new(sb.x, sa.y));
    } else {
        pts.push(Point::new(sa.x, sb.y));
    }
    pts.push(sb);
    pts.push(b);
    dedup_collinear(pts)
}

fn dedup_collinear(points: Vec<Point>) -> Vec<Point> {
    let mut clean: Vec<Point> = Vec::with_capacity(points.len());
    for pt in points {
        if clean.last().is_some_and(|prev| prev.distance_to(pt) < 0.5) {
            continue;
        }
        while clean.len() >= 2 {
            let a = clean[clean.len() - 2];
            let b = clean[clean.len() - 1];
            let same_x = (a.x - b.x).abs() < 0.5 && (b.x - pt.x).abs() < 0.5;
            let same_y = (a.y - b.y).abs() < 0.5 && (b.y - pt.y).abs() < 0.5;
            if same_x || same_y {
                clean.pop();
            } else {
                break;
            }
        }
        clean.push(pt);
    }
    clean
}

/// Computes world polyline points for a connector between two node rectangles.
pub fn route_connector(
    from: Rect,
    to: Rect,
    style: ConnectorStyle,
    start_offset: f32,
    end_offset: f32,
    waypoints: &[Point],
) -> Vec<Point> {
    // Self-loop when both ends refer to the same rect and no explicit waypoints were placed.
    if (from.x - to.x).abs() < 0.5
        && (from.y - to.y).abs() < 0.5
        && (from.width - to.width).abs() < 0.5
        && (from.height - to.height).abs() < 0.5
        && waypoints.is_empty()
    {
        let start = Point::new(from.right(), from.y + from.height * 0.35);
        let end = Point::new(from.x + from.width * 0.65, from.y);
        return vec![
            start,
            Point::new(from.right() + 28.0, start.y),
            Point::new(from.right() + 28.0, from.y - 28.0),
            Point::new(end.x, from.y - 28.0),
            end,
        ];
    }

    if !waypoints.is_empty() {
        let a = apply_side_offset(nearest_anchor_on_rect(from, waypoints[0]), start_offset);
        let b = apply_side_offset(
            nearest_anchor_on_rect(to, waypoints[waypoints.len() - 1]),
            end_offset,
        );
        let start = a.world_point(from);
        let end = b.world_point(to);
        let mut raw = Vec::with_capacity(waypoints.len() + 2);
        raw.push(start);
        raw.extend_from_slice(waypoints);
        raw.push(end);
        return route_free_polyline(&raw, style);
    }

    match style {
        ConnectorStyle::Straight => {
            let (a, b) = best_anchors(from, to);
            let a = apply_side_offset(a, start_offset);
            let b = apply_side_offset(b, end_offset);
            vec![a.world_point(from), b.world_point(to)]
        }
        ConnectorStyle::Orthogonal => {
            let (a, b) = best_anchors(from, to);
            let a = apply_side_offset(a, start_offset);
            let b = apply_side_offset(b, end_offset);
            route_orthogonal_pair(
                a.world_point(from),
                a.outward_normal(),
                b.world_point(to),
                b.outward_normal(),
            )
        }
        ConnectorStyle::Curved => sample_cubic_bezier(
            bezier_control_points(from, to, start_offset, end_offset),
            18,
        ),
    }
}

/// Converts a sequence of control points into a rendered polyline according to `style`.
pub fn route_free_polyline(points: &[Point], style: ConnectorStyle) -> Vec<Point> {
    if points.len() < 2 {
        return points.to_vec();
    }
    match style {
        ConnectorStyle::Straight => points.to_vec(),
        ConnectorStyle::Orthogonal => {
            let mut out = vec![points[0]];
            for pair in points.windows(2) {
                let a = pair[0];
                let b = pair[1];
                if (a.x - b.x).abs() > 0.5 && (a.y - b.y).abs() > 0.5 {
                    let mid_x = (a.x + b.x) / 2.0;
                    out.push(Point::new(mid_x, a.y));
                    out.push(Point::new(mid_x, b.y));
                }
                out.push(b);
            }
            dedup_collinear(out)
        }
        ConnectorStyle::Curved => {
            if points.len() == 2 {
                let a = points[0];
                let b = points[1];
                let dx = (b.x - a.x) * 0.5;
                return sample_cubic_bezier(
                    [a, Point::new(a.x + dx, a.y), Point::new(b.x - dx, b.y), b],
                    16,
                );
            }
            let mut out = Vec::new();
            for i in 0..points.len() - 1 {
                let p0 = if i == 0 { points[0] } else { points[i - 1] };
                let p1 = points[i];
                let p2 = points[i + 1];
                let p3 = if i + 2 < points.len() {
                    points[i + 2]
                } else {
                    p2
                };
                let c1 = Point::new(p1.x + (p2.x - p0.x) / 6.0, p1.y + (p2.y - p0.y) / 6.0);
                let c2 = Point::new(p2.x - (p3.x - p1.x) / 6.0, p2.y - (p3.y - p1.y) / 6.0);
                let seg = sample_cubic_bezier([p1, c1, c2, p2], 10);
                if out.is_empty() {
                    out.extend(seg);
                } else {
                    out.extend(seg.into_iter().skip(1));
                }
            }
            out
        }
    }
}

pub fn point_to_segment_distance(p: Point, a: Point, b: Point) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        return p.distance_to(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq).clamp(0.0, 1.0);
    let proj = Point::new(a.x + t * dx, a.y + t * dy);
    p.distance_to(proj)
}

pub fn nearest_segment_index(points: &[Point], point: Point, tolerance: f32) -> Option<usize> {
    if points.len() < 2 {
        return None;
    }
    let mut best_ix = None;
    let mut best_dist = tolerance;
    for (ix, seg) in points.windows(2).enumerate() {
        let dist = point_to_segment_distance(point, seg[0], seg[1]);
        if dist <= best_dist {
            best_dist = dist;
            best_ix = Some(ix);
        }
    }
    best_ix
}

pub fn hit_test_polyline(points: &[Point], point: Point, tolerance: f32) -> bool {
    nearest_segment_index(points, point, tolerance).is_some()
}

pub fn polyline_bounds(points: &[Point]) -> Option<Rect> {
    let first = *points.first()?;
    let mut rect = Rect::new(first.x, first.y, 0.0, 0.0);
    for pt in &points[1..] {
        rect = rect.union(&Rect::new(pt.x, pt.y, 0.0, 0.0));
    }
    Some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orthogonal_routing_connects_anchors_and_handles_self_loops() {
        let a = Rect::new(0.0, 0.0, 180.0, 100.0);
        let b = Rect::new(300.0, 80.0, 180.0, 100.0);
        let pts = route_connector(a, b, ConnectorStyle::Orthogonal, 0.0, 0.0, &[]);
        assert!(pts.len() >= 4);
        assert_eq!(pts[0], Point::new(180.0, 50.0));
        assert_eq!(pts[pts.len() - 1], Point::new(300.0, 130.0));
        for seg in pts.windows(2) {
            let horiz = (seg[0].y - seg[1].y).abs() < 0.1;
            let vert = (seg[0].x - seg[1].x).abs() < 0.1;
            assert!(horiz || vert, "non-orthogonal segment: {seg:?}");
        }

        let self_loop = route_connector(a, a, ConnectorStyle::Orthogonal, 0.0, 0.0, &[]);
        assert_eq!(self_loop.len(), 5);
        assert!(self_loop.iter().any(|p| p.x > a.right() && p.y < a.y));
    }

    #[test]
    fn polyline_hit_testing_and_segment_index() {
        let line = vec![
            Point::new(0.0, 0.0),
            Point::new(100.0, 0.0),
            Point::new(100.0, 100.0),
        ];
        assert_eq!(
            nearest_segment_index(&line, Point::new(50.0, 3.0), 5.0),
            Some(0)
        );
        assert_eq!(
            nearest_segment_index(&line, Point::new(98.0, 60.0), 5.0),
            Some(1)
        );
        assert_eq!(
            nearest_segment_index(&line, Point::new(50.0, 50.0), 5.0),
            None
        );
        assert!(hit_test_polyline(&line, Point::new(50.0, 2.0), 5.0));
    }
}
