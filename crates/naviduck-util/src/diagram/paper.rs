use serde::{Deserialize, Serialize};

use super::{Rect, Size};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperSize {
    #[default]
    A4,
    Letter,
    A3,
    A5,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperOrientation {
    #[default]
    Portrait,
    Landscape,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaperSpec {
    pub size: PaperSize,
    pub orientation: PaperOrientation,
    pub custom_width: f32,
    pub custom_height: f32,
}

impl Default for PaperSpec {
    fn default() -> Self {
        Self {
            size: PaperSize::A4,
            orientation: PaperOrientation::Portrait,
            custom_width: 595.0,
            custom_height: 842.0,
        }
    }
}

impl PaperSpec {
    pub fn dimensions_pt(&self) -> Size {
        let (w, h) = match self.size {
            PaperSize::A4 => (595.0, 842.0),
            PaperSize::Letter => (612.0, 792.0),
            PaperSize::A3 => (842.0, 1191.0),
            PaperSize::A5 => (420.0, 595.0),
            PaperSize::Custom => (self.custom_width.max(100.0), self.custom_height.max(100.0)),
        };
        match self.orientation {
            PaperOrientation::Portrait => Size::new(w, h),
            PaperOrientation::Landscape => Size::new(h, w),
        }
    }

    pub fn page_bounds(&self, col: u32, row: u32) -> Rect {
        let dims = self.dimensions_pt();
        Rect::new(
            col as f32 * dims.width,
            row as f32 * dims.height,
            dims.width,
            dims.height,
        )
    }

    pub fn all_page_bounds(&self, cols: u32, rows: u32) -> Vec<Rect> {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let mut pages = Vec::with_capacity((cols * rows) as usize);
        for row in 0..rows {
            for col in 0..cols {
                pages.push(self.page_bounds(col, row));
            }
        }
        pages
    }

    pub fn required_pages(&self, content: Rect) -> (u32, u32) {
        let dims = self.dimensions_pt();
        let cols = (content.right() / dims.width).ceil().max(1.0) as u32;
        let rows = (content.bottom() / dims.height).ceil().max(1.0) as u32;
        (cols, rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_dimensions_and_pagination_match_standard_pt() {
        let a4 = PaperSpec::default();
        assert_eq!(a4.dimensions_pt(), Size::new(595.0, 842.0));
        let landscape = PaperSpec {
            orientation: PaperOrientation::Landscape,
            ..a4
        };
        assert_eq!(landscape.dimensions_pt(), Size::new(842.0, 595.0));
        assert_eq!(a4.all_page_bounds(2, 2).len(), 4);
        assert_eq!(a4.required_pages(Rect::new(0.0, 0.0, 700.0, 900.0)), (2, 2));
    }
}
