//! Text measuring, fitting (ellipsis truncation) and caching for diagram items.
//!
//! Cache keys include `window.rem_size()` and the viewport zoom so layouts are remeasured when
//! either changes (70-models-er.md §2 verification item 2).

use std::collections::HashMap;

use gpui_kit::{Font, FontStyle, FontWeight, Pixels, SharedString, TextRun, Window, black};

use crate::diagram::scene::TextStyle;
use crate::tokens::Pt;

/// Everything that affects a fitted line's glyph layout.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextKey {
    pub text: String,
    pub font_size_bits: u32,
    pub max_width_bits: u32,
    pub rem_bits: u32,
    pub zoom_bits: u32,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FittedText {
    /// The text that fits, ending in `…` when it was truncated.
    pub text: String,
    /// Screen width of the fitted line at the key's zoom.
    pub width: Pixels,
}

#[derive(Default)]
pub struct DiagramTextCache {
    entries: HashMap<TextKey, FittedText>,
}

impl DiagramTextCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Builds the cache key for a line. Font and maximum width are given in world pt; the
    /// effective pixel sizes include both the rem scale and the viewport zoom.
    pub fn key(
        text: &str,
        style: &TextStyle,
        max_width: f32,
        rem_size: Pixels,
        zoom: f32,
    ) -> TextKey {
        let font_size = Pt(style.size).to_pixels(rem_size).as_f32() * zoom;
        let max_width = Pt(max_width).to_pixels(rem_size).as_f32() * zoom;
        TextKey {
            text: text.to_string(),
            font_size_bits: font_size.to_bits(),
            max_width_bits: max_width.to_bits(),
            rem_bits: f32::from(rem_size).to_bits(),
            zoom_bits: zoom.to_bits(),
            bold: style.bold,
            italic: style.italic,
        }
    }

    /// Fits `text` into `max_width` world pt at the given rem size and zoom, appending `…`
    /// when it does not fit. The result is cached under a key that includes rem size and zoom.
    pub fn fit(
        &mut self,
        window: &Window,
        text: &str,
        style: &TextStyle,
        max_width: f32,
        rem_size: Pixels,
        zoom: f32,
    ) -> FittedText {
        let key = Self::key(text, style, max_width, rem_size, zoom);
        if let Some(hit) = self.entries.get(&key) {
            return hit.clone();
        }
        let fitted = fit_uncached(window, text, style, max_width, rem_size, zoom);
        self.entries.insert(key, fitted.clone());
        fitted
    }
}

fn font_for(style: &TextStyle) -> Font {
    let mut font = Font::default();
    if style.bold {
        font.weight = FontWeight::BOLD;
    }
    if style.italic {
        font.style = FontStyle::Italic;
    }
    font
}

fn measure(window: &Window, text: &str, style: &TextStyle, font_size: Pixels) -> Pixels {
    if text.is_empty() {
        return Pixels::ZERO;
    }
    let font = font_for(style);
    let runs = [TextRun {
        len: text.len(),
        font,
        color: black(),
        ..Default::default()
    }];
    let line = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        font_size,
        &runs,
        None,
    );
    line.width()
}

fn fit_uncached(
    window: &Window,
    text: &str,
    style: &TextStyle,
    max_width: f32,
    rem_size: Pixels,
    zoom: f32,
) -> FittedText {
    let font_size = Pt(style.size).to_pixels(rem_size) * zoom;
    let max_width = Pt(max_width).to_pixels(rem_size) * zoom;
    let full = measure(window, text, style, font_size);
    if full <= max_width {
        return FittedText {
            text: text.to_string(),
            width: full,
        };
    }
    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect();
    let ellipsis = "…";
    let mut low = 0usize;
    let mut high = boundaries.len() - 1;
    let mut best: Option<(String, Pixels)> = None;
    while low <= high {
        let mid = (low + high) / 2;
        let cut = boundaries[mid];
        let candidate = format!("{}{}", &text[..cut], ellipsis);
        let width = measure(window, &candidate, style, font_size);
        if width <= max_width {
            best = Some((candidate, width));
            low = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            high = mid - 1;
        }
    }
    let (text, width) = best.unwrap_or_else(|| {
        let candidate = ellipsis.to_string();
        let width = measure(window, &candidate, style, font_size);
        (candidate, width)
    });
    FittedText { text, width }
}
