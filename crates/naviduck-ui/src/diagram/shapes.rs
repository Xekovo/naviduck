//! The 17 predefined diagram shapes (70-models-er.md §6) and their vector scene primitives.

use naviduck_util::diagram::{ConnectorStyle, Point, Rect, Size, route_free_polyline};
use serde::{Deserialize, Serialize};

use crate::diagram::scene::{Rgba, SceneItem, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Line,
    Arrow,
    Curve,
    PolylineConnector,
    CurveConnector,
    Rectangle,
    Ellipse,
    User,
    Database,
    Cloud,
    Trigger,
    Server,
    Desktop,
    Laptop,
    Mobile,
    Male,
    Female,
}

impl ShapeKind {
    pub const ALL: [Self; 17] = [
        Self::Line,
        Self::Arrow,
        Self::Curve,
        Self::PolylineConnector,
        Self::CurveConnector,
        Self::Rectangle,
        Self::Ellipse,
        Self::User,
        Self::Database,
        Self::Cloud,
        Self::Trigger,
        Self::Server,
        Self::Desktop,
        Self::Laptop,
        Self::Mobile,
        Self::Male,
        Self::Female,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Curve => "curve",
            Self::PolylineConnector => "polyline_connector",
            Self::CurveConnector => "curve_connector",
            Self::Rectangle => "rectangle",
            Self::Ellipse => "ellipse",
            Self::User => "user",
            Self::Database => "database",
            Self::Cloud => "cloud",
            Self::Trigger => "trigger",
            Self::Server => "server",
            Self::Desktop => "desktop",
            Self::Laptop => "laptop",
            Self::Mobile => "mobile",
            Self::Male => "male",
            Self::Female => "female",
        }
    }

    pub fn icon_path(self) -> &'static str {
        match self {
            Self::Line => "icons/er/line.svg",
            Self::Arrow => "icons/er/arrow.svg",
            Self::Curve => "icons/er/curve.svg",
            Self::PolylineConnector => "icons/er/polyline-connector.svg",
            Self::CurveConnector => "icons/er/curve-connector.svg",
            Self::Rectangle => "icons/er/rectangle.svg",
            Self::Ellipse => "icons/er/ellipse.svg",
            Self::User => "icons/er/user.svg",
            Self::Database => "icons/er/database.svg",
            Self::Cloud => "icons/er/cloud.svg",
            Self::Trigger => "icons/er/trigger.svg",
            Self::Server => "icons/er/server.svg",
            Self::Desktop => "icons/er/desktop.svg",
            Self::Laptop => "icons/er/laptop.svg",
            Self::Mobile => "icons/er/mobile.svg",
            Self::Male => "icons/er/male.svg",
            Self::Female => "icons/er/female.svg",
        }
    }

    pub fn is_line_like(self) -> bool {
        matches!(
            self,
            Self::Line | Self::Arrow | Self::Curve | Self::PolylineConnector | Self::CurveConnector
        )
    }

    pub fn is_connector_default(self) -> bool {
        matches!(self, Self::PolylineConnector | Self::CurveConnector)
    }

    pub fn line_style(self) -> ConnectorStyle {
        match self {
            Self::Curve | Self::CurveConnector => ConnectorStyle::Curved,
            Self::PolylineConnector => ConnectorStyle::Orthogonal,
            _ => ConnectorStyle::Straight,
        }
    }

    pub fn has_arrowhead(self) -> bool {
        matches!(
            self,
            Self::Arrow | Self::PolylineConnector | Self::CurveConnector
        )
    }

    pub fn default_size(self) -> Size {
        if self.is_line_like() {
            Size::new(120.0, 40.0)
        } else {
            Size::new(80.0, 64.0)
        }
    }

    /// Generates vector `SceneItem`s inside `rect` (or along `line_points` for line shapes).
    pub fn to_scene_items(
        self,
        rect: Rect,
        line_points: &[Point],
        fill: Rgba,
        stroke: Stroke,
        dash: Option<[f32; 2]>,
    ) -> Vec<SceneItem> {
        if self.is_line_like() {
            let pts = if line_points.len() >= 2 {
                route_free_polyline(line_points, self.line_style())
            } else {
                let raw = [
                    Point::new(rect.x, rect.bottom()),
                    Point::new(rect.right(), rect.y),
                ];
                route_free_polyline(&raw, self.line_style())
            };
            let mut out = vec![SceneItem::Path {
                points: pts.clone(),
                stroke,
                closed: false,
                dash,
            }];
            if self.has_arrowhead()
                && let (Some(&a), Some(&b)) = (pts.get(pts.len().saturating_sub(2)), pts.last())
            {
                out.push(SceneItem::Path {
                    points: arrowhead_points(a, b, 9.0),
                    stroke,
                    closed: false,
                    dash: None,
                });
            }
            return out;
        }

        let r = rect;
        let p = |nx: f32, ny: f32| Point::new(r.x + r.width * nx, r.y + r.height * ny);
        match self {
            Self::Rectangle => vec![SceneItem::Rect {
                rect: r,
                fill,
                stroke: Some(stroke),
                radius: 4.0,
            }],
            Self::Ellipse => vec![SceneItem::Ellipse {
                rect: r,
                fill,
                stroke: Some(stroke),
            }],
            Self::User => vec![
                SceneItem::Ellipse {
                    rect: Rect::new(
                        r.x + r.width * 0.30,
                        r.y + r.height * 0.08,
                        r.width * 0.40,
                        r.height * 0.40,
                    ),
                    fill,
                    stroke: Some(stroke),
                },
                SceneItem::Path {
                    points: vec![
                        p(0.15, 0.92),
                        p(0.20, 0.65),
                        p(0.35, 0.54),
                        p(0.65, 0.54),
                        p(0.80, 0.65),
                        p(0.85, 0.92),
                    ],
                    stroke,
                    closed: true,
                    dash,
                },
            ],
            Self::Database => vec![
                SceneItem::Rect {
                    rect: Rect::new(
                        r.x + r.width * 0.12,
                        r.y + r.height * 0.22,
                        r.width * 0.76,
                        r.height * 0.64,
                    ),
                    fill,
                    stroke: Some(stroke),
                    radius: 4.0,
                },
                SceneItem::Ellipse {
                    rect: Rect::new(
                        r.x + r.width * 0.12,
                        r.y + r.height * 0.08,
                        r.width * 0.76,
                        r.height * 0.28,
                    ),
                    fill,
                    stroke: Some(stroke),
                },
                SceneItem::Path {
                    points: vec![p(0.12, 0.52), p(0.50, 0.60), p(0.88, 0.52)],
                    stroke,
                    closed: false,
                    dash,
                },
            ],
            Self::Cloud => vec![SceneItem::Path {
                points: vec![
                    p(0.24, 0.78),
                    p(0.12, 0.70),
                    p(0.12, 0.50),
                    p(0.26, 0.38),
                    p(0.38, 0.22),
                    p(0.62, 0.22),
                    p(0.74, 0.36),
                    p(0.88, 0.48),
                    p(0.88, 0.70),
                    p(0.76, 0.78),
                ],
                stroke,
                closed: true,
                dash,
            }],
            Self::Trigger => vec![SceneItem::Path {
                points: vec![
                    p(0.56, 0.08),
                    p(0.20, 0.54),
                    p(0.48, 0.54),
                    p(0.40, 0.92),
                    p(0.80, 0.44),
                    p(0.52, 0.44),
                ],
                stroke,
                closed: true,
                dash,
            }],
            Self::Server => vec![
                SceneItem::Rect {
                    rect: Rect::new(
                        r.x + r.width * 0.12,
                        r.y + r.height * 0.12,
                        r.width * 0.76,
                        r.height * 0.34,
                    ),
                    fill,
                    stroke: Some(stroke),
                    radius: 3.0,
                },
                SceneItem::Rect {
                    rect: Rect::new(
                        r.x + r.width * 0.12,
                        r.y + r.height * 0.54,
                        r.width * 0.76,
                        r.height * 0.34,
                    ),
                    fill,
                    stroke: Some(stroke),
                    radius: 3.0,
                },
            ],
            Self::Desktop => vec![
                SceneItem::Rect {
                    rect: Rect::new(
                        r.x + r.width * 0.10,
                        r.y + r.height * 0.12,
                        r.width * 0.80,
                        r.height * 0.56,
                    ),
                    fill,
                    stroke: Some(stroke),
                    radius: 3.0,
                },
                SceneItem::Path {
                    points: vec![p(0.50, 0.68), p(0.50, 0.88), p(0.30, 0.88), p(0.70, 0.88)],
                    stroke,
                    closed: false,
                    dash,
                },
            ],
            Self::Laptop => vec![
                SceneItem::Rect {
                    rect: Rect::new(
                        r.x + r.width * 0.16,
                        r.y + r.height * 0.16,
                        r.width * 0.68,
                        r.height * 0.52,
                    ),
                    fill,
                    stroke: Some(stroke),
                    radius: 3.0,
                },
                SceneItem::Path {
                    points: vec![p(0.06, 0.82), p(0.94, 0.82)],
                    stroke,
                    closed: false,
                    dash,
                },
            ],
            Self::Mobile => vec![
                SceneItem::Rect {
                    rect: Rect::new(
                        r.x + r.width * 0.25,
                        r.y + r.height * 0.08,
                        r.width * 0.50,
                        r.height * 0.84,
                    ),
                    fill,
                    stroke: Some(stroke),
                    radius: 5.0,
                },
                SceneItem::Path {
                    points: vec![p(0.45, 0.80), p(0.55, 0.80)],
                    stroke,
                    closed: false,
                    dash,
                },
            ],
            Self::Male => vec![
                SceneItem::Ellipse {
                    rect: Rect::new(
                        r.x + r.width * 0.16,
                        r.y + r.height * 0.36,
                        r.width * 0.46,
                        r.height * 0.46,
                    ),
                    fill,
                    stroke: Some(stroke),
                },
                SceneItem::Path {
                    points: vec![p(0.55, 0.43), p(0.84, 0.14)],
                    stroke,
                    closed: false,
                    dash,
                },
                SceneItem::Path {
                    points: vec![p(0.64, 0.14), p(0.84, 0.14), p(0.84, 0.34)],
                    stroke,
                    closed: false,
                    dash,
                },
            ],
            Self::Female => vec![
                SceneItem::Ellipse {
                    rect: Rect::new(
                        r.x + r.width * 0.27,
                        r.y + r.height * 0.10,
                        r.width * 0.46,
                        r.height * 0.46,
                    ),
                    fill,
                    stroke: Some(stroke),
                },
                SceneItem::Path {
                    points: vec![p(0.50, 0.56), p(0.50, 0.90)],
                    stroke,
                    closed: false,
                    dash,
                },
                SceneItem::Path {
                    points: vec![p(0.35, 0.74), p(0.65, 0.74)],
                    stroke,
                    closed: false,
                    dash,
                },
            ],
            Self::Line
            | Self::Arrow
            | Self::Curve
            | Self::PolylineConnector
            | Self::CurveConnector => unreachable!(),
        }
    }
}

pub fn arrowhead_points(from: Point, tip: Point, size: f32) -> Vec<Point> {
    let dx = tip.x - from.x;
    let dy = tip.y - from.y;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;
    let back = Point::new(tip.x - ux * size, tip.y - uy * size);
    vec![
        Point::new(back.x + px * size * 0.5, back.y + py * size * 0.5),
        tip,
        Point::new(back.x - px * size * 0.5, back.y - py * size * 0.5),
    ]
}
