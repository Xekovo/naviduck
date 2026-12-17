//! A geometry-and-style description of a diagram shared by the screen renderer and the
//! offscreen exporters (70-models-er.md §2). Coordinates are world units (pt at 100% zoom).

use std::sync::Arc;

use gpui_kit::{Hsla, Rgba as GpuiRgba};
use naviduck_util::diagram::{Point, Rect};

/// A straight RGB color with an alpha byte, independent of the active GPUI theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const WHITE: Self = Self(255, 255, 255, 255);
    pub const BLACK: Self = Self(0, 0, 0, 255);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(r, g, b, a)
    }

    pub fn from_hsla(color: Hsla) -> Self {
        let rgba = GpuiRgba::from(color);
        Self(
            (rgba.r * 255.0).round() as u8,
            (rgba.g * 255.0).round() as u8,
            (rgba.b * 255.0).round() as u8,
            (rgba.a * 255.0).round() as u8,
        )
    }

    pub fn to_hsla(self) -> Hsla {
        GpuiRgba {
            r: f32::from(self.0) / 255.0,
            g: f32::from(self.1) / 255.0,
            b: f32::from(self.2) / 255.0,
            a: f32::from(self.3) / 255.0,
        }
        .into()
    }

    pub fn is_transparent(self) -> bool {
        self.3 == 0
    }

    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub color: Rgba,
    pub width: f32,
}

impl Stroke {
    pub const fn new(color: Rgba, width: f32) -> Self {
        Self { color, width }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Font size in pt (world units at 100% zoom).
    pub size: f32,
    pub color: Rgba,
    pub bold: bool,
    pub italic: bool,
}

impl TextStyle {
    pub const fn new(size: f32, color: Rgba) -> Self {
        Self {
            size,
            color,
            bold: false,
            italic: false,
        }
    }

    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterFormat {
    Png,
    Jpeg,
    Bmp,
}

impl RasterFormat {
    pub fn mime(self) -> &'static str {
        match self {
            RasterFormat::Png => "image/png",
            RasterFormat::Jpeg => "image/jpeg",
            RasterFormat::Bmp => "image/bmp",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneItem {
    Rect {
        rect: Rect,
        fill: Rgba,
        stroke: Option<Stroke>,
        radius: f32,
    },
    Ellipse {
        rect: Rect,
        fill: Rgba,
        stroke: Option<Stroke>,
    },
    Text {
        /// Top-left of the text line box in world coordinates.
        origin: Point,
        /// Final (already fitted) text; the screen renderer never re-truncates it.
        text: String,
        style: TextStyle,
        line_height: f32,
    },
    Path {
        points: Vec<Point>,
        stroke: Stroke,
        closed: bool,
        dash: Option<[f32; 2]>,
    },
    Image {
        rect: Rect,
        format: RasterFormat,
        bytes: Arc<[u8]>,
    },
}

/// A flat list of primitives in paint order (later items sit above earlier ones).
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub bounds: Rect,
    pub background: Rgba,
    pub items: Vec<SceneItem>,
}

impl Scene {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            bounds: Rect::new(0.0, 0.0, width, height),
            background: Rgba::WHITE,
            items: Vec::new(),
        }
    }

    pub fn with_background(mut self, background: Rgba) -> Self {
        self.background = background;
        self
    }

    pub fn push(&mut self, item: SceneItem) {
        self.items.push(item);
    }
}
