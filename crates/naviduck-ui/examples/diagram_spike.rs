//! Slice 0 diagram canvas check (70-models-er.md §2): 200 table cards, 200 connectors and
//! 20 shapes/images; one frame timed per drag step and per zoom step for both rendering modes.
//! Needs Metal: `cargo run --release -p naviduck-ui --example diagram_spike`.

fn main() {
    #[cfg(target_os = "macos")]
    macos::run();
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui_kit::{
        AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds, WindowOptions, px, size,
    };
    use naviduck_ui::NaviduckAssets;
    use naviduck_ui::diagram::export::{to_jpeg, to_pdf, to_png, to_svg};
    use naviduck_ui::diagram::measure::DiagramTextCache;
    use naviduck_ui::diagram::sample::{
        RenderMode, SampleDiagram, SampleEdge, SampleNode, SceneTheme,
    };
    use naviduck_ui::diagram::scene::{Rgba, Scene, SceneItem, Stroke, TextStyle};
    use naviduck_util::diagram::{Point, Rect, Viewport};

    const BUDGET: Duration = Duration::from_micros(16_667);

    fn report(name: &str, mut times: Vec<Duration>) {
        times.sort();
        let avg = times.iter().sum::<Duration>() / times.len() as u32;
        let p95 = times[times.len() * 95 / 100];
        let over = times.iter().filter(|t| **t > BUDGET).count();
        println!(
            "{name}: avg {avg:?}, p95 {p95:?}, max {:?}, frames over 16.6ms {over}/{}",
            times.last().unwrap(),
            times.len()
        );
    }

    fn open_headless_window<V: gpui_kit::Render>(
        cx: &mut HeadlessAppContext,
        options: WindowOptions,
        build: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> Entity<V> + 'static,
    ) -> (gpui_kit::AnyWindowHandle, Entity<V>) {
        use std::future::Future as _;
        let opening = cx.update(|cx| gpui_kit::open_window(options, cx, build));
        cx.run_until_parked();
        let mut task = std::pin::pin!(opening);
        match task
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        {
            std::task::Poll::Ready(output) => output.unwrap(),
            std::task::Poll::Pending => panic!("open_window did not finish"),
        }
    }

    fn run_mode(cx: &mut HeadlessAppContext, mode: RenderMode, out: &std::path::Path) {
        // raw-px: window size of the check
        let window_size = size(px(1440.), px(900.));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: window_size,
            })),
            show: false,
            focus: false,
            ..Default::default()
        };
        let (handle, view): (_, Entity<SampleDiagram>) =
            open_headless_window(cx, options, move |_, cx| {
                cx.new(|cx| SampleDiagram::benchmark(cx, mode))
            });
        cx.update(|cx| {
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Light, None, cx);
            view.update(cx, |view, cx| {
                view.viewport = Viewport::from_parts(0.75, Point::new(0.0, 0.0));
                cx.notify();
            });
        });
        let frame = |cx: &mut HeadlessAppContext| {
            let t = Instant::now();
            cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            t.elapsed()
        };
        for _ in 0..10 {
            frame(cx);
        }
        cx.run_until_parked();

        // Drag: move the first node one point per frame.
        let drag_times: Vec<Duration> = (0..120)
            .map(|i| {
                cx.update(|cx| {
                    view.update(cx, |view, cx| {
                        if let Some(node) = view.node_mut(0) {
                            node.rect.x = 40.0 + (i % 20) as f32;
                        }
                        cx.notify();
                    });
                });
                frame(cx)
            })
            .collect();
        report(&format!("{mode:?} drag"), drag_times);

        // Zoom: alternate around the viewport center.
        let zoom_times: Vec<Duration> = (0..120)
            .map(|i| {
                cx.update(|cx| {
                    view.update(cx, |view, cx| {
                        let factor = if i % 2 == 0 { 1.01 } else { 1.0 / 1.01 };
                        view.viewport.zoom_by_at(Point::new(720.0, 450.0), factor);
                        cx.notify();
                    });
                });
                frame(cx)
            })
            .collect();
        report(&format!("{mode:?} zoom"), zoom_times);

        // Pan: a small step per frame.
        let pan_times: Vec<Duration> = (0..120)
            .map(|i| {
                cx.update(|cx| {
                    view.update(cx, |view, cx| {
                        view.viewport
                            .pan_by(Point::new((i % 5) as f32, (i % 3) as f32));
                        cx.notify();
                    });
                });
                frame(cx)
            })
            .collect();
        report(&format!("{mode:?} pan"), pan_times);

        // Screenshot for a side-by-side look.
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.viewport = Viewport::from_parts(0.75, Point::new(0.0, 0.0));
                cx.notify();
            });
        });
        for _ in 0..3 {
            frame(cx);
            cx.run_until_parked();
        }
        let name = match mode {
            RenderMode::Hybrid => "hybrid",
            RenderMode::CanvasOnly => "canvas-only",
        };
        let shot = out.join(format!("diagram-spike-{name}.png"));
        cx.capture_screenshot(handle)
            .expect("needs the Metal renderer")
            .save(&shot)
            .unwrap();
        println!("screenshot: {}", shot.display());

        if mode == RenderMode::Hybrid {
            // Chinese measurement at 25% ~ 400% zoom with the real text system.
            cx.update_window(handle, |_, window, _| {
                let rem = window.rem_size();
                let style = TextStyle::new(13.0, Rgba::BLACK);
                let mut cache = DiagramTextCache::new();
                let sample = "客户订单明细表查询结果汇总统计";
                for zoom in [0.25f32, 0.5, 1.0, 2.0, 4.0] {
                    let fitted = cache.fit(window, sample, &style, 1_000.0, rem, zoom);
                    let truncated = cache.fit(window, sample, &style, 60.0, rem, zoom);
                    println!(
                        "zoom {:.0}%: full width {:.2}px, fitted(60pt) {:?} width {:.2}px",
                        zoom * 100.0,
                        fitted.width.as_f32(),
                        truncated.text,
                        truncated.width.as_f32()
                    );
                }
            })
            .unwrap();

            // Offscreen export of a small scene with Chinese text, a path and an image.
            // raw-px: window size of the check
            let window_size = size(px(800.), px(600.));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Default::default(),
                    size: window_size,
                })),
                show: false,
                focus: false,
                ..Default::default()
            };
            let (export_handle, export_view) = open_headless_window(cx, options, |_, cx| {
                cx.new(|cx| {
                    SampleDiagram::new(
                        cx,
                        vec![
                            SampleNode {
                                id: 1,
                                title: "订单 orders".into(),
                                rows: vec!["id INT PRIMARY KEY".into(), "名称 VARCHAR(255)".into()],
                                rect: Rect::new(40.0, 40.0, 180.0, 60.0),
                            },
                            SampleNode {
                                id: 2,
                                title: "客户 customer".into(),
                                rows: vec!["id INT PRIMARY KEY".into()],
                                rect: Rect::new(300.0, 200.0, 180.0, 42.0),
                            },
                        ],
                        vec![SampleEdge { from: 1, to: 2 }],
                        RenderMode::Hybrid,
                    )
                })
            });
            let scene: Scene = cx
                .update_window(export_handle, |_, window, cx| {
                    export_view
                        .read(cx)
                        .scene_with_theme(window, &SceneTheme::export())
                })
                .unwrap();
            run_export(&scene, out);
        }
    }

    fn run_export(scene: &Scene, out: &std::path::Path) {
        let t = Instant::now();
        let svg = to_svg(scene);
        std::fs::write(out.join("diagram-spike.svg"), &svg).unwrap();
        println!("svg: {} bytes ({:?})", svg.len(), t.elapsed());

        let t = Instant::now();
        let png = to_png(scene, 2.0).unwrap();
        std::fs::write(out.join("diagram-spike.png"), &png).unwrap();
        println!("png: {} bytes ({:?})", png.len(), t.elapsed());

        let t = Instant::now();
        let jpeg = to_jpeg(scene, 2.0, 90).unwrap();
        std::fs::write(out.join("diagram-spike.jpg"), &jpeg).unwrap();
        println!("jpg: {} bytes ({:?})", jpeg.len(), t.elapsed());

        let t = Instant::now();
        let pdf = to_pdf(scene, 595.0, 842.0, 2.0).unwrap();
        std::fs::write(out.join("diagram-spike.pdf"), &pdf).unwrap();
        println!("pdf: {} bytes ({:?})", pdf.len(), t.elapsed());

        // The export path must also carry shapes in a plain scene.
        let mut demo = Scene::new(120.0, 60.0);
        demo.push(SceneItem::Rect {
            rect: Rect::new(4.0, 4.0, 112.0, 52.0),
            fill: Rgba::WHITE,
            stroke: Some(Stroke::new(Rgba::BLACK, 1.0)),
            radius: 4.0,
        });
        demo.push(SceneItem::Text {
            origin: Point::new(12.0, 16.0),
            text: "hello".into(),
            style: TextStyle::new(14.0, Rgba::BLACK),
            line_height: 18.0,
        });
        println!("demo svg: {} chars", to_svg(&demo).len());
    }

    pub fn run() {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(NaviduckAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            naviduck_ui::theme::init(cx);
        });
        let out =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/diagram-spike");
        std::fs::create_dir_all(&out).unwrap();
        run_mode(&mut cx, RenderMode::Hybrid, &out);
        run_mode(&mut cx, RenderMode::CanvasOnly, &out);
    }
}
