use super::*;

use std::time::Instant;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Context, FocusHandle, HeadlessAppContext, InteractiveElement as _, TestAppContext,
    WindowOptions, div,
};

use crate::update::download_tests::{Fixture, Response, Server, asset};

// Only the backdrop is a fixture. The overlay and download task are production code.
struct Backdrop(FocusHandle);

impl Render for Backdrop {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.0).size_full()
    }
}

fn info(package: UpdateAsset) -> UpdateInfo {
    UpdateInfo {
        version: "9.0.0".into(),
        current: "8.0.0".into(),
        notes: "Improved reliability.".into(),
        page_url: "https://example.test/releases/v9.0.0".into(),
        asset: Some(package),
    }
}

fn pump_until(cx: &mut TestAppContext, mut ready: impl FnMut(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        if ready(cx) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "update dialog did not reach the expected state"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn pause_resume_and_escape_preserve_the_download_and_installation_blocks_dismissal(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let body = vec![b'u'; 128 * 1024];
    let mut response = Response::range(&body, 4096);
    response.bytes.truncate(4096);
    let server = Server::new(vec![response]);
    let package = asset(&body, &server.url);
    fixture.seed(&package, &body[..4096]);
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (window, backdrop) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|cx| Backdrop(cx.focus_handle().tab_stop(true)))
        })
        .unwrap()
    });
    let dialog = cx
        .update_window(window, |_, window, cx| {
            let focus = backdrop.read(cx).0.clone();
            window.focus(&focus, cx);
            open_dialog_in(info(package.clone()), None, fixture.0.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    // Start from an in-flight snapshot; transport pause/kill behavior is covered
    // separately because GPUI's deterministic executor polls blocking I/O inline.
    cx.update(|cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.progress = Some((4096, package.size));
            cx.notify();
        })
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("update-pause", cx);
        assert_eq!(window.find("update-pause").disabled(), Some(true));
        assert!(dialog.read(cx).cancel.load(Ordering::Relaxed));
    })
    .unwrap();
    cx.update(|cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.progress = None;
            dialog.saved = Some(4096);
            cx.notify();
        })
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("update-go").label(),
            Some(t!("update.resume").as_ref())
        );
        window.click("update-go", cx);
    })
    .unwrap();
    pump_until(cx, |cx| cx.update(|cx| dialog.read(cx).progress.is_none()));
    let requests = server.finish();
    assert!(requests[0].contains("range: bytes=4096-"));
    let saved = cx.update(|cx| dialog.read(cx).saved.unwrap());
    assert!(saved > 4096 && saved < package.size);
    assert_eq!(saved_bytes(&fixture.0, &package), Some(saved));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!dialog.read(cx).cancel.load(Ordering::Relaxed));
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("update-go").is_none());
        assert!(dialog.read(cx).cancel.load(Ordering::Relaxed));
        assert!(backdrop.read(cx).0.is_focused(window));
    })
    .unwrap();
    assert_eq!(saved_bytes(&fixture.0, &package), Some(saved));

    // A real installation must finish before Escape can dismiss the overlay.
    let dialog = cx
        .update_window(window, |_, window, cx| {
            let dialog = open_dialog_in(info(package), Some(saved), fixture.0.clone(), window, cx);
            dialog.update(cx, |dialog, cx| {
                dialog.progress = Some((saved, saved));
                dialog.installing = true;
                cx.notify();
            });
            dialog
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
        assert!(!dialog.read(cx).cancel.load(Ordering::Relaxed));
        assert!(window.find("dialog").visible());
        dialog.update(cx, |dialog, cx| {
            dialog.installing = false;
            cx.notify();
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
        assert!(dialog.read(cx).cancel.load(Ordering::Relaxed));
    })
    .unwrap();
}

#[test]
#[ignore = "requires Metal/WGPU; run explicitly for update dialog visual QA"]
fn update_dialog_snapshots() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(&fixture.0).unwrap();
    // SAFETY: this ignored test is run alone, before background work starts.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &fixture.0) };
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(naviduck_ui::NaviduckAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        crate::init_with_settings(
            cx,
            Settings {
                language: naviduck_app_state::settings::Language::ZhCn,
                ..Settings::default()
            },
        );
        cx.set_reduce_motion(true);
    });
    let (window, _) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|cx| Backdrop(cx.focus_handle().tab_stop(true)))
        })
        .unwrap()
    });
    for (mode, theme) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
        cx.update(|cx| Theme::change(mode, None, cx));
        let package = asset(b"snapshot", "http://127.0.0.1:1/offline");
        let dialog = cx
            .update_window(window, |_, window, cx| {
                open_dialog_in(
                    info(package),
                    Some(32 * 1024 * 1024),
                    fixture.0.clone(),
                    window,
                    cx,
                )
            })
            .unwrap();
        for state in ["saved", "downloading", "pausing", "installing"] {
            cx.update(|cx| {
                dialog.update(cx, |dialog, cx| {
                    if state != "saved" {
                        dialog.progress = Some((32 * 1024 * 1024, 64 * 1024 * 1024));
                    }
                    dialog.cancel.store(state == "pausing", Ordering::Relaxed);
                    dialog.installing = state == "installing";
                    dialog.phase = Some(InstallPhase::Verifying);
                    cx.notify();
                })
            });
            for _ in 0..3 {
                cx.update_window(window, |_, window, cx| window.render_frame(cx))
                    .unwrap();
                cx.run_until_parked();
            }
            let path = out.join(format!("update-{state}-{theme}.png"));
            cx.capture_screenshot(window)
                .expect("updates require a working headless renderer")
                .save(&path)
                .unwrap();
            println!("saved {}", path.display());
        }
        cx.update_window(window, |_, window, cx| window.close_dialog(cx))
            .unwrap();
        cx.run_until_parked();
    }
}
