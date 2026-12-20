//! Offscreen export of a [`Scene`] to SVG, PNG, JPEG and PDF (70-models-er.md §11).
//!
//! The same scene description drives screen drawing and export. SVG is generated directly from
//! the scene; PNG and JPEG rasterize that SVG with resvg (system fonts for Chinese); PDF embeds
//! one JPEG page bitmap per paper page for the first version. Export output is always on a white
//! background.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result, anyhow};
use base64::Engine as _;
use image::{DynamicImage, ImageEncoder as _, RgbaImage};
use naviduck_util::diagram::Rect;
use resvg::tiny_skia;
use resvg::usvg;

use crate::diagram::scene::{Rgba, Scene, SceneItem, Stroke};

/// PNG/JPEG raster density and PDF page bitmap density (provisional default from the spec).
pub const EXPORT_SCALE: f32 = 2.0;
pub const JPEG_QUALITY: u8 = 90;

/// Font family list written into SVG `<text>`; the first family available on the system wins.
pub const EXPORT_FONT_FAMILY: &str =
    "PingFang SC, Hiragino Sans GB, Heiti SC, Microsoft YaHei, Noto Sans CJK SC, sans-serif";

const PREFERRED_FAMILIES: &[&str] = &[
    "PingFang SC",
    "Hiragino Sans GB",
    "Heiti SC",
    "Microsoft YaHei",
    "Noto Sans CJK SC",
    "WenQuanYi Micro Hei",
    "DejaVu Sans",
];

fn font_database() -> &'static Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        for family in PREFERRED_FAMILIES {
            if db
                .faces()
                .any(|face| face.families.iter().any(|(name, _)| name == family))
            {
                db.set_sans_serif_family(*family);
                break;
            }
        }
        Arc::new(db)
    })
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn paint_attrs(fill: Rgba, stroke: Option<Stroke>) -> String {
    let mut attrs = if fill.is_transparent() {
        " fill=\"none\"".to_string()
    } else {
        let mut attrs = format!(" fill=\"{}\"", fill.hex());
        if fill.3 != 255 {
            attrs.push_str(&format!(
                " fill-opacity=\"{:.3}\"",
                f32::from(fill.3) / 255.0
            ));
        }
        attrs
    };
    if let Some(stroke) = stroke {
        attrs.push_str(&format!(
            " stroke=\"{}\" stroke-width=\"{}\"",
            stroke.color.hex(),
            fmt(stroke.width)
        ));
        if stroke.color.3 != 255 {
            attrs.push_str(&format!(
                " stroke-opacity=\"{:.3}\"",
                f32::from(stroke.color.3) / 255.0
            ));
        }
    }
    attrs
}

fn fmt(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

fn rect_attrs(rect: Rect) -> String {
    format!(
        "x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"",
        fmt(rect.x),
        fmt(rect.y),
        fmt(rect.width),
        fmt(rect.height)
    )
}

/// Serializes a scene to a standalone SVG document. Text is emitted as `<text>` with a font
/// family list and images are embedded as base64 data URIs.
pub fn to_svg(scene: &Scene) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\">\n",
        fmt(scene.bounds.width),
        fmt(scene.bounds.height),
        fmt(scene.bounds.x),
        fmt(scene.bounds.y),
        fmt(scene.bounds.width),
        fmt(scene.bounds.height),
    ));
    out.push_str(&format!(
        "<rect {} fill=\"{}\"/>\n",
        rect_attrs(scene.bounds),
        scene.background.hex(),
    ));
    for item in &scene.items {
        match item {
            SceneItem::Rect {
                rect,
                fill,
                stroke,
                radius,
            } => {
                let rx = if *radius > 0.0 {
                    format!(" rx=\"{}\"", fmt(*radius))
                } else {
                    String::new()
                };
                out.push_str(&format!(
                    "<rect {}{}{}/>\n",
                    rect_attrs(*rect),
                    rx,
                    paint_attrs(*fill, *stroke),
                ));
            }
            SceneItem::Ellipse { rect, fill, stroke } => {
                out.push_str(&format!(
                    "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"{}/>\n",
                    fmt(rect.x + rect.width / 2.0),
                    fmt(rect.y + rect.height / 2.0),
                    fmt(rect.width / 2.0),
                    fmt(rect.height / 2.0),
                    paint_attrs(*fill, *stroke),
                ));
            }
            SceneItem::Text {
                origin,
                text,
                style,
                line_height,
            } => {
                // Calibrate SVG baseline to match GPUI's vertically-centered line box.
                let line = (*line_height).max(style.size);
                let baseline = origin.y + (line + style.size * 0.72) * 0.5;
                let weight = if style.bold { "bold" } else { "normal" };
                let slant = if style.italic { "italic" } else { "normal" };
                out.push_str(&format!(
                    "<text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\" font-weight=\"{}\" font-style=\"{}\" fill=\"{}\"{}>{}</text>\n",
                    fmt(origin.x),
                    fmt(baseline),
                    EXPORT_FONT_FAMILY,
                    fmt(style.size),
                    weight,
                    slant,
                    style.color.hex(),
                    if style.color.3 != 255 {
                        format!(
                            " fill-opacity=\"{:.3}\"",
                            f32::from(style.color.3) / 255.0
                        )
                    } else {
                        String::new()
                    },
                    escape_xml(text),
                ));
            }
            SceneItem::Path {
                points,
                stroke,
                closed,
                dash,
            } => {
                if points.is_empty() {
                    continue;
                }
                let mut d = format!("M {} {}", fmt(points[0].x), fmt(points[0].y));
                for point in &points[1..] {
                    d.push_str(&format!(" L {} {}", fmt(point.x), fmt(point.y)));
                }
                if *closed {
                    d.push_str(" Z");
                }
                let dash_attr = dash
                    .map(|dash| format!(" stroke-dasharray=\"{} {}\"", fmt(dash[0]), fmt(dash[1])))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{}",
                    d,
                    stroke.color.hex(),
                    fmt(stroke.width),
                    dash_attr,
                ));
                if stroke.color.3 != 255 {
                    out.push_str(&format!(
                        " stroke-opacity=\"{:.3}\"",
                        f32::from(stroke.color.3) / 255.0
                    ));
                }
                out.push_str("/>\n");
            }
            SceneItem::Image {
                rect,
                format,
                bytes,
            } => {
                let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                out.push_str(&format!(
                    "<image {} preserveAspectRatio=\"none\" href=\"data:{};base64,{}\"/>\n",
                    rect_attrs(*rect),
                    format.mime(),
                    encoded,
                ));
            }
        }
    }
    out.push_str("</svg>\n");
    out
}

/// Rasterizes the scene at `scale` pixels per pt with resvg (system fonts, embedded images).
pub fn rasterize(scene: &Scene, scale: f32) -> Result<RgbaImage> {
    if scene.bounds.width <= 0.0 || scene.bounds.height <= 0.0 {
        return Err(anyhow!("diagram has no visible area"));
    }
    let svg = to_svg(scene);
    let options = usvg::Options {
        fontdb: font_database().clone(),
        font_family: PREFERRED_FAMILIES[0].to_string(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).context("parsing generated SVG")?;
    let width = (scene.bounds.width * scale).ceil().max(1.0) as u32;
    let height = (scene.bounds.height * scale).ceil().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| anyhow!("invalid export size {width}x{height}"))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    RgbaImage::from_raw(width, height, pixmap.take())
        .ok_or_else(|| anyhow!("rasterized image size mismatch"))
}

/// Encodes the scene as PNG at `scale` pixels per pt.
pub fn to_png(scene: &Scene, scale: f32) -> Result<Vec<u8>> {
    let image = rasterize(scene, scale)?;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .context("encoding PNG")?;
    Ok(out)
}

fn encode_jpeg(image: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    let rgb = DynamicImage::ImageRgba8(image.clone()).into_rgb8();
    let mut out = Vec::new();
    let mut encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), quality);
    encoder.encode_image(&rgb).context("encoding JPEG")?;
    Ok(out)
}

/// Encodes the scene as JPEG at `scale` pixels per pt.
pub fn to_jpeg(scene: &Scene, scale: f32, quality: u8) -> Result<Vec<u8>> {
    let image = rasterize(scene, scale)?;
    encode_jpeg(&image, quality)
}

struct PdfPage {
    width_px: u32,
    height_px: u32,
    jpeg: Vec<u8>,
}

fn write_pdf(pages: &[PdfPage], paper_width: f32, paper_height: f32) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets: Vec<usize> = Vec::new();
    let mut push = |id: usize, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect();
    push(1, b"<< /Type /Catalog /Pages 2 0 R >>");
    push(
        2,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .as_bytes(),
    );
    for (i, page) in pages.iter().enumerate() {
        let page_id = 3 + i * 3;
        let image_id = page_id + 1;
        let content_id = page_id + 2;
        push(
            page_id,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /XObject << /Im0 {image_id} 0 R >> >> /Contents {content_id} 0 R >>",
                fmt(paper_width),
                fmt(paper_height),
            )
            .as_bytes(),
        );
        let mut image = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            page.width_px,
            page.height_px,
            page.jpeg.len()
        )
        .into_bytes();
        image.extend_from_slice(&page.jpeg);
        image.extend_from_slice(b"\nendstream");
        push(image_id, &image);
        let content = format!(
            "q\n{} 0 0 {} 0 0 cm\n/Im0 Do\nQ\n",
            fmt(paper_width),
            fmt(paper_height)
        );
        let mut body = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        body.extend_from_slice(content.as_bytes());
        body.extend_from_slice(b"endstream");
        push(content_id, &body);
    }
    let xref_offset = out.len();
    let count = offsets.len() + 1;
    out.extend_from_slice(format!("xref\n0 {count}\n").as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for offset in &offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n")
            .as_bytes(),
    );
    out
}

/// Renders the scene tiled onto pages of `paper_width` × `paper_height` pt and embeds one JPEG
/// bitmap per page in a minimal PDF. Pages cover the larger of the scene bounds and one page.
pub fn to_pdf(scene: &Scene, paper_width: f32, paper_height: f32, scale: f32) -> Result<Vec<u8>> {
    let cancel = AtomicBool::new(false);
    to_pdf_with_progress(scene, paper_width, paper_height, scale, &cancel, |_, _| {})
}

/// Renders the scene page by page onto `paper_width` × `paper_height` pt tiles (avoiding a single
/// full-diagram raster allocation) while checking `cancel` and reporting `(done, total)` pages.
pub fn to_pdf_with_progress(
    scene: &Scene,
    paper_width: f32,
    paper_height: f32,
    scale: f32,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<Vec<u8>> {
    if paper_width <= 0.0 || paper_height <= 0.0 {
        return Err(anyhow!("paper size must be positive"));
    }
    if scene.bounds.width <= 0.0 || scene.bounds.height <= 0.0 {
        return Err(anyhow!("diagram has no visible area"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("export canceled"));
    }
    let svg = to_svg(scene);
    let options = usvg::Options {
        fontdb: font_database().clone(),
        font_family: PREFERRED_FAMILIES[0].to_string(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).context("parsing generated SVG")?;

    let cols = (scene.bounds.width.max(paper_width) / paper_width)
        .ceil()
        .max(1.0) as u32;
    let rows = (scene.bounds.height.max(paper_height) / paper_height)
        .ceil()
        .max(1.0) as u32;
    let total_pages = (cols * rows) as usize;
    let page_px_w = (paper_width * scale).round().max(1.0) as u32;
    let page_px_h = (paper_height * scale).round().max(1.0) as u32;
    let mut pages = Vec::with_capacity(total_pages);
    for row in 0..rows {
        for col in 0..cols {
            if cancel.load(Ordering::Relaxed) {
                return Err(anyhow!("export canceled"));
            }
            let mut pixmap = tiny_skia::Pixmap::new(page_px_w, page_px_h)
                .ok_or_else(|| anyhow!("invalid PDF page size {page_px_w}x{page_px_h}"))?;
            pixmap.fill(tiny_skia::Color::WHITE);
            let tx = -(col as f32 * paper_width * scale);
            let ty = -(row as f32 * paper_height * scale);
            resvg::render(
                &tree,
                tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty),
                &mut pixmap.as_mut(),
            );
            let page_img = RgbaImage::from_raw(page_px_w, page_px_h, pixmap.take())
                .ok_or_else(|| anyhow!("rasterized PDF page size mismatch"))?;
            let jpeg = encode_jpeg(&page_img, JPEG_QUALITY)?;
            pages.push(PdfPage {
                width_px: page_px_w,
                height_px: page_px_h,
                jpeg,
            });
            on_progress(pages.len(), total_pages);
        }
    }
    Ok(write_pdf(&pages, paper_width, paper_height))
}
