//! Slice 0 verification tests (70-models-er.md §2):
//! text measuring/truncation across zoom levels, offscreen export, and headless interaction.

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, AssetSource as _, Bounds, Empty, Entity, Font, FontId, FontMetrics, FontRun,
    GlyphId, LineLayout, Pixels, PlatformTextSystem, RenderGlyphParams, Size, TestAppContext,
    TestDispatcher, TextRenderingMode, WindowBounds, WindowOptions, point, size,
};
use image::ImageEncoder as _;
use naviduck_ui::diagram::export::{to_jpeg, to_pdf, to_png, to_svg};
use naviduck_ui::diagram::measure::DiagramTextCache;
use naviduck_ui::diagram::sample::{RenderMode, SampleDiagram, SampleEdge, SampleNode};
use naviduck_ui::diagram::scene::{RasterFormat, Rgba, Scene, SceneItem, Stroke, TextStyle};
use naviduck_ui::tokens::Pt;
use naviduck_util::diagram::{Point, Rect, Viewport};

fn pixels(value: f32) -> Pixels {
    // raw-px: pixel coordinates of the headless test interactions
    gpui_kit::px(value)
}

fn pixel_point(x: f32, y: f32) -> gpui_kit::Point<Pixels> {
    point(pixels(x), pixels(y))
}

fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("the task has not finished; run the executor first"),
    }
}

fn open_test_window<V: gpui_kit::Render>(
    cx: &mut TestAppContext,
    options: WindowOptions,
    build: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> Entity<V> + 'static,
) -> (gpui_kit::AnyWindowHandle, Entity<V>) {
    let opening = cx.update(|cx| gpui_kit::open_window(options, cx, build));
    cx.run_until_parked();
    ready(opening).unwrap()
}

/// Whether the system has a CJK font that resvg can use for Chinese text.
fn has_cjk_font() -> bool {
    const FAMILIES: [&str; 6] = [
        "PingFang SC",
        "Hiragino Sans GB",
        "Microsoft YaHei",
        "Noto Sans CJK SC",
        "WenQuanYi Micro Hei",
        "Heiti SC",
    ];
    let mut db = resvg::usvg::fontdb::Database::new();
    db.load_system_fonts();
    db.faces().any(|face| {
        face.families
            .iter()
            .any(|(name, _)| FAMILIES.contains(&name.as_str()))
    })
}

/// Deterministic text system for headless tests: ASCII is 0.6em wide, every other character
/// (including `…` and Chinese) is 1em wide, so widths scale linearly with zoom and rem size.
struct LinearTextSystem;

impl PlatformTextSystem for LinearTextSystem {
    fn add_fonts(&self, _fonts: Vec<Cow<'static, [u8]>>) -> anyhow::Result<()> {
        Ok(())
    }

    fn all_font_names(&self) -> Vec<String> {
        vec!["Linear".into()]
    }

    fn font_id(&self, _descriptor: &Font) -> anyhow::Result<FontId> {
        Ok(FontId(1))
    }

    fn font_metrics(&self, _font_id: FontId) -> FontMetrics {
        FontMetrics {
            units_per_em: 1000,
            ascent: 800.0,
            descent: -200.0,
            line_gap: 0.0,
            underline_position: -100.0,
            underline_thickness: 50.0,
            cap_height: 700.0,
            x_height: 500.0,
            bounding_box: Bounds {
                origin: point(0.0, -200.0),
                size: size(1000.0, 1000.0),
            },
        }
    }

    fn typographic_bounds(
        &self,
        _font_id: FontId,
        _glyph_id: GlyphId,
    ) -> anyhow::Result<Bounds<f32>> {
        Ok(Bounds::default())
    }

    fn advance(&self, _font_id: FontId, _glyph_id: GlyphId) -> anyhow::Result<Size<f32>> {
        Ok(size(0.0, 0.0))
    }

    fn glyph_for_char(&self, _font_id: FontId, ch: char) -> Option<GlyphId> {
        Some(GlyphId(ch as u32))
    }

    fn glyph_raster_bounds(
        &self,
        _params: &RenderGlyphParams,
    ) -> anyhow::Result<Bounds<gpui_kit::DevicePixels>> {
        Ok(Bounds::default())
    }

    fn rasterize_glyph(
        &self,
        _params: &RenderGlyphParams,
        raster_bounds: Bounds<gpui_kit::DevicePixels>,
    ) -> anyhow::Result<(Size<gpui_kit::DevicePixels>, Vec<u8>)> {
        Ok((raster_bounds.size, Vec::new()))
    }

    fn layout_line(&self, text: &str, font_size: Pixels, _runs: &[FontRun]) -> LineLayout {
        let mut width = 0.0f32;
        for ch in text.chars() {
            width += if ch.is_ascii() { 0.6 } else { 1.0 } * font_size.as_f32();
        }
        LineLayout {
            font_size,
            width: Pixels::from(width),
            ascent: font_size * 0.8,
            descent: font_size * 0.2,
            runs: Vec::new(),
            len: text.len(),
        }
    }

    fn recommended_rendering_mode(
        &self,
        _font_id: FontId,
        _font_size: Pixels,
    ) -> TextRenderingMode {
        TextRenderingMode::Grayscale
    }
}

#[test]
fn text_fitting_truncates_across_zoom_and_keys_cache_by_rem_and_zoom() {
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        Some("text_fitting"),
        Arc::new(LinearTextSystem),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_ui::theme::init(cx);
    });
    let (handle, _view) =
        open_test_window(&mut cx, WindowOptions::default(), |_, cx| cx.new(|_| Empty));
    let mut cache = DiagramTextCache::new();
    cx.update_window(handle, |_, window, _| {
        let rem = window.rem_size();
        let style = TextStyle::new(13.0, Rgba::BLACK);
        let long = "客户订单明细表查询结果汇总统计";
        let mut keys = Vec::new();
        for zoom in [0.25f32, 0.5, 1.0, 2.0, 4.0] {
            let key = DiagramTextCache::key(long, &style, 60.0, rem, zoom);
            keys.push(key.clone());
            let fitted = cache.fit(window, long, &style, 60.0, rem, zoom);
            let max_width = Pt(60.0).to_pixels(rem).as_f32() * zoom;
            assert!(
                fitted.width.as_f32() <= max_width + 0.5,
                "zoom {zoom}: fitted width {} exceeds {max_width}",
                fitted.width.as_f32()
            );
            assert!(fitted.text.ends_with('…'), "zoom {zoom}: {:?}", fitted.text);
            assert!(fitted.text.chars().count() < long.chars().count());
            assert!(fitted.width.as_f32() > 0.0);
        }
        keys.dedup();
        assert_eq!(keys.len(), 5, "every zoom level has its own cache key");
        assert_eq!(cache.len(), 5);

        // A second lookup at an existing zoom hits the cache.
        let _ = cache.fit(window, long, &style, 60.0, rem, 1.0);
        assert_eq!(cache.len(), 5);

        // Cache keys change when rem size or zoom changes.
        let base = DiagramTextCache::key(long, &style, 60.0, rem, 1.0);
        assert_ne!(base, DiagramTextCache::key(long, &style, 60.0, rem, 2.0));
        assert_ne!(
            base,
            DiagramTextCache::key(long, &style, 60.0, rem * 2.0, 1.0)
        );

        // Short Chinese + Latin text is not truncated and scales linearly with zoom.
        let short = "订单 Order";
        let at_one = cache.fit(window, short, &style, 500.0, rem, 1.0);
        let at_four = cache.fit(window, short, &style, 500.0, rem, 4.0);
        assert_eq!(at_one.text, short);
        assert_eq!(at_four.text, short);
        assert!(
            (at_four.width.as_f32() - at_one.width.as_f32() * 4.0).abs() <= 1.5,
            "widths {} vs {}",
            at_one.width.as_f32(),
            at_four.width.as_f32()
        );
        // A full line of Chinese is wider than the same number of ASCII characters.
        let chinese = cache.fit(window, "订单明细", &style, 500.0, rem, 1.0);
        let ascii = cache.fit(window, "abcd", &style, 500.0, rem, 1.0);
        assert!(chinese.width > ascii.width);
    })
    .unwrap();
}

fn png_bytes(rgba: [u8; 4], width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            image.as_raw(),
            width,
            height,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    out
}

fn export_scene() -> Scene {
    let mut scene = Scene::new(240.0, 140.0);
    scene.push(SceneItem::Rect {
        rect: Rect::new(10.0, 10.0, 220.0, 120.0),
        fill: Rgba::WHITE,
        stroke: Some(Stroke::new(Rgba::BLACK, 1.0)),
        radius: 6.0,
    });
    scene.push(SceneItem::Text {
        origin: Point::new(20.0, 20.0),
        text: "订单表 Orders".to_string(),
        style: TextStyle::new(16.0, Rgba::BLACK).bold(),
        line_height: 22.0,
    });
    scene.push(SceneItem::Path {
        points: vec![Point::new(20.0, 60.0), Point::new(100.0, 90.0)],
        stroke: Stroke::new(Rgba(0, 100, 225, 255), 2.0),
        closed: false,
        dash: Some([4.0, 3.0]),
    });
    scene.push(SceneItem::Image {
        rect: Rect::new(180.0, 80.0, 32.0, 32.0),
        format: RasterFormat::Png,
        bytes: Arc::from(png_bytes([200, 30, 30, 255], 4, 4)),
    });
    scene
}

fn text_only_scene(text: &str) -> Scene {
    let mut scene = Scene::new(120.0, 40.0);
    scene.push(SceneItem::Text {
        origin: Point::new(8.0, 8.0),
        text: text.to_string(),
        style: TextStyle::new(18.0, Rgba::BLACK),
        line_height: 24.0,
    });
    scene
}

#[test]
fn export_writes_svg_png_jpeg_and_pdf_with_chinese_text_and_images() {
    let scene = export_scene();
    let svg = to_svg(&scene);
    assert!(svg.contains("<svg"), "{svg}");
    assert!(svg.contains("<text "), "{svg}");
    assert!(svg.contains("订单表 Orders"), "{svg}");
    assert!(
        svg.contains("font-family=\"PingFang SC, Hiragino Sans GB"),
        "{svg}"
    );
    assert!(svg.contains("font-size=\"16\""), "{svg}");
    assert!(svg.contains("font-weight=\"bold\""), "{svg}");
    assert!(svg.contains("<image "), "{svg}");
    assert!(svg.contains("data:image/png;base64,"), "{svg}");
    assert!(svg.contains("stroke-dasharray="), "{svg}");

    let png = to_png(&scene, 2.0).unwrap();
    let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(decoded.dimensions(), (480, 280));
    let ink = decoded
        .pixels()
        .filter(|pixel| pixel.0 != [255, 255, 255, 255])
        .count();
    assert!(ink > 1000, "expected visible ink, got {ink} pixels");
    // The embedded PNG image sits at world (180, 80, 32, 32) → 2× pixel (392, 192) inside.
    let image_pixel = decoded.get_pixel(392, 192);
    assert!(
        image_pixel.0[0] > 150 && image_pixel.0[0] > image_pixel.0[2] + 60,
        "embedded image pixel {image_pixel:?}"
    );

    let jpeg = to_jpeg(&scene, 2.0, 90).unwrap();
    assert!(jpeg.starts_with(&[0xFF, 0xD8]));
    let decoded_jpeg = image::load_from_memory(&jpeg).unwrap().to_rgba8();
    assert_eq!(decoded_jpeg.dimensions(), (480, 280));

    // Chinese glyphs render with ink, and different characters produce different pixels
    // (proves real glyphs rather than missing-glyph boxes, where CJK fonts are available).
    let first = image::load_from_memory(&to_png(&text_only_scene("订单"), 2.0).unwrap())
        .unwrap()
        .to_rgba8();
    let second = image::load_from_memory(&to_png(&text_only_scene("客户"), 2.0).unwrap())
        .unwrap()
        .to_rgba8();
    if has_cjk_font() {
        for image in [&first, &second] {
            let ink = image.pixels().filter(|pixel| pixel.0[0] < 128).count();
            assert!(ink > 50, "Chinese text drew no ink");
        }
        assert_ne!(first.as_raw(), second.as_raw());
    }

    let pdf = to_pdf(&scene, 100.0, 100.0, 2.0).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf.ends_with(b"%%EOF\n"));
    let pdf_text = String::from_utf8_lossy(&pdf);
    assert!(pdf_text.contains("/Count 6"), "{pdf_text}");
    assert_eq!(pdf_text.matches("/Type /Page ").count(), 6);
    assert!(pdf_text.contains("/MediaBox [0 0 100 100]"));
    assert!(pdf_text.contains("/DCTDecode"));
    assert!(pdf_text.contains("startxref"));

    let one_page = to_pdf(&scene, 300.0, 200.0, 1.0).unwrap();
    let one_text = String::from_utf8_lossy(&one_page);
    assert!(one_text.contains("/Count 1"));
    assert_eq!(one_text.matches("/Type /Page ").count(), 1);
}

#[gpui_kit::test]
fn headless_click_drag_keyboard_and_clipboard_hit_the_diagram(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_ui::theme::init(cx);
    });
    for mode in [RenderMode::Hybrid, RenderMode::CanvasOnly] {
        let nodes = vec![
            SampleNode {
                id: 1,
                title: "订单 orders".into(),
                rows: vec!["id INT".into(), "name VARCHAR(255)".into()],
                rect: Rect::new(40.0, 40.0, 120.0, 60.0),
            },
            SampleNode {
                id: 2,
                title: "客户 customer".into(),
                rows: vec!["id INT".into()],
                rect: Rect::new(300.0, 200.0, 120.0, 60.0),
            },
        ];
        let edges = vec![SampleEdge { from: 1, to: 2 }];
        let window_size = size(pixels(800.), pixels(600.));
        let bounds = Bounds {
            origin: Default::default(),
            size: window_size,
        };
        let (handle, view): (_, Entity<SampleDiagram>) = open_test_window(
            cx,
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| cx.new(|cx| SampleDiagram::new(cx, nodes.clone(), edges.clone(), mode)),
        );
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.viewport = Viewport::from_parts(2.0, Point::new(30.0, 20.0));
                cx.notify();
            });
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();

        // Zoom 2, pan (30, 20): node 1's world center (100, 70) is local screen (230, 160).
        cx.update_window(handle, |_, window, cx| {
            window.click_at("diagram-canvas", pixel_point(230., 160.), cx);
        })
        .unwrap();
        let selected = cx.update(|cx| view.read(cx).selected);
        assert_eq!(selected, Some(1), "{mode:?}");

        // Drag 20×10 px → 10×5 world units at zoom 2 → origin (50, 45) snaps to (50, 50).
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let origin = window.find("diagram-canvas").bounds().origin;
            window.drag(
                origin + pixel_point(230., 160.),
                origin + pixel_point(250., 170.),
                cx,
            );
        })
        .unwrap();
        let node = cx.update(|cx| view.read(cx).node(1).cloned().unwrap());
        assert_eq!((node.rect.x, node.rect.y), (50.0, 50.0), "{mode:?}");
        let selected = cx.update(|cx| view.read(cx).selected);
        assert_eq!(selected, Some(1));

        // Arrow keys nudge 1pt; Shift+arrow nudges 10pt.
        cx.update_window(handle, |_, window, cx| {
            window.press("right", cx);
            window.press("shift-right", cx);
            window.press("down", cx);
        })
        .unwrap();
        let node = cx.update(|cx| view.read(cx).node(1).cloned().unwrap());
        assert_eq!((node.rect.x, node.rect.y), (61.0, 51.0), "{mode:?}");

        // Clicking blank space clears the selection.
        cx.update_window(handle, |_, window, cx| {
            window.click_at("diagram-canvas", pixel_point(5., 560.), cx);
        })
        .unwrap();
        let selected = cx.update(|cx| view.read(cx).selected);
        assert_eq!(selected, None, "{mode:?}");

        // Select node 2 (world center 360,230 → screen 750,480), copy via ⌘C, paste via ⌘V.
        cx.update_window(handle, |_, window, cx| {
            window.click_at("diagram-canvas", pixel_point(750., 480.), cx);
            window.press("secondary-c", cx);
        })
        .unwrap();
        let selected = cx.update(|cx| view.read(cx).selected);
        assert_eq!(selected, Some(2), "{mode:?}");
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .expect("copy writes JSON to the clipboard");
        assert!(copied.contains("客户 customer"), "{copied}");

        cx.update_window(handle, |_, window, cx| {
            window.press("secondary-v", cx);
        })
        .unwrap();
        let (node_count, pasted) = cx.update(|cx| {
            let diagram = view.read(cx);
            let pasted = diagram.selected.and_then(|id| diagram.node(id)).cloned();
            (diagram.nodes.len(), pasted)
        });
        assert_eq!(node_count, 3, "{mode:?}");
        let pasted = pasted.unwrap();
        assert_eq!(pasted.id, 3);
        assert_eq!(pasted.title, "客户 customer");
        // Pasted at the pointer's world position (360, 230), snapped to the 10pt grid.
        assert_eq!((pasted.rect.x, pasted.rect.y), (360.0, 230.0));

        // Delete removes the selected node and every connector that references it.
        cx.update_window(handle, |_, window, cx| {
            window.press("delete", cx);
        })
        .unwrap();
        let (has_node, edge_count) = cx.update(|cx| {
            let diagram = view.read(cx);
            (diagram.node(3).is_some(), diagram.edges.len())
        });
        assert!(!has_node, "{mode:?}");
        assert_eq!(edge_count, 1, "{mode:?}");
    }
}

#[gpui_kit::test]
fn sample_scene_contains_all_primitives_and_both_modes_render(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_ui::theme::init(cx);
    });
    for mode in [RenderMode::Hybrid, RenderMode::CanvasOnly] {
        let window_size = size(pixels(1000.), pixels(700.));
        let bounds = Bounds {
            origin: Default::default(),
            size: window_size,
        };
        let (handle, view) = open_test_window(
            cx,
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| cx.new(|cx| SampleDiagram::benchmark(cx, mode)),
        );
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            let bounds = window.find("diagram-canvas").bounds();
            assert!(bounds.size.width.as_f32() > 0.0);
            assert!(bounds.size.height.as_f32() > 0.0);
            let scene = view.read(cx).scene(window, cx);
            assert_eq!(scene.items.len(), 200 + 20 + 200 * 7);
            let text_items = scene
                .items
                .iter()
                .filter(|item| matches!(item, SceneItem::Text { .. }))
                .count();
            assert_eq!(text_items, 200 * 5);
            assert!(scene.bounds.width > 4000.0);
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn diagram_view_supports_shapes_selection_snap_resize_and_overview(cx: &mut TestAppContext) {
    use naviduck_ui::diagram::{
        ConnectorCap, DiagramCard, DiagramCardRow, DiagramConnector, DiagramItem, DiagramOverview,
        DiagramShape, DiagramView, ShapeKind,
    };
    use naviduck_util::diagram::ConnectorStyle;

    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_ui::theme::init(cx);
    });
    assert_eq!(ShapeKind::ALL.len(), 17);
    for shape in ShapeKind::ALL {
        assert!(
            naviduck_ui::NaviduckAssets
                .load(shape.icon_path())
                .unwrap()
                .is_some(),
            "missing shape icon {}",
            shape.icon_path()
        );
    }

    let bounds = Bounds {
        origin: Default::default(),
        size: size(pixels(900.), pixels(600.)),
    };
    let (handle, view) = open_test_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        },
        |window, cx| {
            let diag = cx.new(|cx| {
                let mut d = DiagramView::new(cx);
                d.items.push(DiagramItem::Card(DiagramCard {
                    id: 1,
                    rect: Rect::new(40.0, 40.0, 180.0, 80.0),
                    title: "orders".into(),
                    badge: Some("Fact".into()),
                    header_color: None,
                    bold_border: false,
                    compact: false,
                    icon: None,
                    rows: vec![DiagramCardRow {
                        checkbox: None,
                        text: "id".into(),
                        detail: Some("INT".into()),
                        is_pk: true,
                        is_fk: false,
                        is_index: false,
                        highlighted: false,
                    }],
                    locked: false,
                    constrain_proportions: false,
                    z_index: 0,
                }));
                d.items.push(DiagramItem::Shape(DiagramShape {
                    id: 2,
                    rect: Rect::new(300.0, 60.0, 80.0, 64.0),
                    kind: ShapeKind::Cloud,
                    fill: None,
                    stroke: None,
                    stroke_width: 1.5,
                    dash: None,
                    points: Vec::new(),
                    from_item: None,
                    to_item: None,
                    act_as_connector: false,
                    constrain_proportions: false,
                    locked: false,
                    z_index: 1,
                }));
                d.connectors.push(DiagramConnector {
                    id: 3,
                    from_item: 1,
                    to_item: 2,
                    style: ConnectorStyle::Orthogonal,
                    waypoints: Vec::new(),
                    start_offset: 0.0,
                    end_offset: 0.0,
                    color: None,
                    width: 1.0,
                    dash: None,
                    label: Some("fk".into()),
                    start_label: Some("1".into()),
                    end_label: Some("0..N".into()),
                    bold: false,
                    italic: false,
                    font_size: 11.0,
                    start_cap: ConnectorCap::CrowOne,
                    end_cap: ConnectorCap::CrowZeroOrMany,
                    locked: false,
                    z_index: 0,
                });
                d
            });
            let _overview = cx.new(|cx| DiagramOverview::new(diag.clone(), window, cx));
            diag
        },
    );

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click_at("diagram-view", pixel_point(100., 60.), cx);
        let selected = view.read(cx).selected.clone();
        assert_eq!(selected, vec![1]);

        window.drag(pixel_point(100., 60.), pixel_point(133., 94.), cx);
        let origin = view.read(cx).item(1).unwrap().rect().origin();
        // Snapped to 10pt grid: (40+33=73 -> 70, 40+34=74 -> 70).
        assert_eq!(origin, Point::new(70.0, 70.0));

        window.press("shift-right", cx);
        let origin = view.read(cx).item(1).unwrap().rect().origin();
        assert_eq!(origin, Point::new(80.0, 70.0));

        let scene = view
            .read(cx)
            .to_scene(window, &naviduck_ui::diagram::sample::SceneTheme::export());
        let svg = to_svg(&scene);
        assert!(svg.contains("orders"), "{svg}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn card_row_checkbox_click_emits_dedicated_event_without_card_drag(cx: &mut TestAppContext) {
    use naviduck_ui::diagram::{
        DiagramCard, DiagramCardRow, DiagramItem, DiagramView, DiagramViewEvent,
    };
    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_ui::theme::init(cx);
    });
    let hits = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(u64, usize)>::new()));
    let sub_slot: std::rc::Rc<std::cell::RefCell<Option<gpui_kit::Subscription>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let hits_cb = hits.clone();
    let sub_cb = sub_slot.clone();
    let (handle, view) = open_test_window(cx, WindowOptions::default(), move |_, cx| {
        let diag = cx.new(|cx| {
            let mut d = DiagramView::new(cx);
            d.items.push(DiagramItem::Card(DiagramCard {
                id: 1,
                rect: Rect::new(40.0, 40.0, 180.0, 100.0),
                title: "orders".into(),
                badge: None,
                header_color: None,
                bold_border: false,
                compact: false,
                icon: None,
                rows: vec![
                    DiagramCardRow {
                        checkbox: Some(true),
                        text: "*".into(),
                        detail: None,
                        is_pk: false,
                        is_fk: false,
                        is_index: false,
                        highlighted: false,
                    },
                    DiagramCardRow {
                        checkbox: Some(false),
                        text: "id".into(),
                        detail: Some("INT".into()),
                        is_pk: true,
                        is_fk: false,
                        is_index: false,
                        highlighted: false,
                    },
                ],
                locked: false,
                constrain_proportions: false,
                z_index: 0,
            }));
            d
        });
        *sub_cb.borrow_mut() = Some(cx.subscribe(&diag, {
            let hits = hits_cb.clone();
            move |_, ev: &DiagramViewEvent, _| {
                if let DiagramViewEvent::CardRowCheckboxClicked { item_id, row_ix } = ev {
                    hits.borrow_mut().push((*item_id, *row_ix));
                }
            }
        }));
        diag
    });
    let r = view
        .read_with(cx, |v, _| v.card_row_world_rect(1, 1))
        .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click_at(
            "diagram-view",
            pixel_point(r.x + 12.0, r.y + r.height / 2.0),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(hits.borrow().as_slice(), &[(1, 1)]);
    assert!(
        !view.read_with(cx, |v, _| v.selected.contains(&1)),
        "checkbox click must not drag/select card"
    );
}
