//! Headless UI tests for Preferences > AI and Select Model dialog (M11 Batch A).

use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    Window, WindowBounds, WindowOptions, div,
};
use naviduck_app_state::ai_bridge::AiStore;
use naviduck_app_state::settings::{AiEnterAction, Language, Settings};
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::ai::{AiConfigFile, AiProviderKind};
use naviduck_model::crypto::Key;
use naviduck_test_support::wait_with;
use naviduck_ui::tokens;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use naviduck_ai::AiPreferencesPage;

struct Host {
    page: Entity<AiPreferencesPage>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("ai-prefs-host")
            .test_support()
            .size_full()
            .p(tokens::form::MARGIN.rems())
            .overflow_y_scroll()
            .child(self.page.clone())
    }
}

fn spawn_mock_models_server() -> (String, tokio::task::JoinHandle<()>) {
    naviduck_db::runtime::runtime().block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}/v1", addr.port());
        let handle = naviduck_db::runtime::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status, body) = if req.contains("Bearer sk-bad") {
                    ("401 Unauthorized", r#"{"error":{"message":"Bad key"}}"#)
                } else {
                    (
                        "200 OK",
                        r#"{"data":[{"id":"gpt-4.1"},{"id":"gpt-4o-mini"}]}"#,
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.flush().await;
            }
        });
        (base, handle)
    })
}

fn wait(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    wait_with(
        cx,
        what,
        Duration::from_secs(5),
        Duration::from_millis(20),
        false,
        done,
    );
}

#[gpui_kit::test]
fn ai_preferences_and_model_chooser_lifecycle(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-ai-ui-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: single-test integration binary; set before app init.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };

    cx.executor().allow_parking();
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        gpui_kit::init(cx);
        naviduck_app_state::init_with_settings(
            cx,
            Settings {
                language: Language::En,
                ..Settings::default()
            },
        );
        rust_i18n::set_locale("en");
        gpui_kit::component::set_locale("en");
        naviduck_ui::theme::init(cx);
        naviduck_ai::init(cx);
        ConnectionStore::global(cx).update(cx, |s, _| s.set_key(Key::random()));
    });

    let options = cx.update(|cx| WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            tokens::preferences_window_size(),
            cx,
        ))),
        show: false,
        ..Default::default()
    });
    let page_holder: std::rc::Rc<std::cell::RefCell<Option<Entity<AiPreferencesPage>>>> =
        Default::default();
    let page_holder_inner = page_holder.clone();
    let (handle, _root) = naviduck_test_support::open_window(cx, options, move |window, cx| {
        let page = cx.new(|cx| AiPreferencesPage::new(window, cx));
        *page_holder_inner.borrow_mut() = Some(page.clone());
        let host = cx.new(|_| Host { page });
        cx.new(|cx| Root::new(host, window, cx))
    });
    let page = page_holder.borrow().as_ref().unwrap().clone();

    let (mock_host, server_handle) = spawn_mock_models_server();

    // 1. Add an assistant via the "+" button.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ai-add-assistant", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let assistant_id = cx.update(|cx| {
        let store = AiStore::global(cx).read(cx);
        assert_eq!(store.assistants().len(), 1);
        assert_eq!(store.assistants()[0].provider, AiProviderKind::OpenAi);
        store.assistants()[0].id.clone()
    });

    // 2. Set custom mock host and API key, then verify key is encrypted on disk.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("ai-host").click("input-state", cx);
        window.input(&mock_host, cx);
        window.press("enter", cx);
        window.within("ai-api-key").click("input-state", cx);
        window.input("sk-good-secret", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let ai_json = std::fs::read_to_string(home.join("ai.json")).unwrap();
    assert!(
        !ai_json.contains("sk-good-secret"),
        "plaintext API key must never be written to disk"
    );
    cx.update(|cx| {
        let conn = ConnectionStore::global(cx);
        let revealed = conn.update(cx, |conn, cx| {
            AiStore::global(cx)
                .read(cx)
                .reveal_api_key(&assistant_id, conn)
                .unwrap()
        });
        assert_eq!(revealed.as_deref(), Some("sk-good-secret"));
    });

    // 3. Open Select Model dialog, filter models, and confirm selection.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ai-select-model", cx);
    })
    .unwrap();
    wait(cx, "model chooser loads models", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(("ai-model-row", 0usize)).is_some()
        })
        .unwrap_or(false)
    });

    cx.update_window(handle, |_, window, cx| {
        window.within("ai-model-search").click("input-state", cx);
        window.input("mini", cx);
        window.render_frame(cx);
        window.click(("ai-model-row", 0usize), cx);
        window.render_frame(cx);
        window.click("ai-model-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let model = AiStore::global(cx)
            .read(cx)
            .get(&assistant_id)
            .unwrap()
            .model
            .clone();
        assert_eq!(model, "gpt-4o-mini");
    });

    // 4. Test connection succeeds against mock server, and fails clearly on 401.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ai-test-connection", cx);
    })
    .unwrap();
    wait(cx, "test connection succeeds", |cx| {
        cx.update(|cx| {
            page.read(cx)
                .test_status_summary()
                .is_some_and(|(kind, msg)| kind == "ok" && msg.contains("2 models"))
        })
    });

    cx.update_window(handle, |_, window, cx| {
        window.within("ai-api-key").click("input-state", cx);
        window.press("secondary-a", cx);
        window.input("sk-bad", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        window.click("ai-test-connection", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let conn = ConnectionStore::global(cx);
        let revealed = conn.update(cx, |conn, cx| {
            AiStore::global(cx)
                .read(cx)
                .reveal_api_key(&assistant_id, conn)
                .unwrap()
        });
        assert_eq!(revealed.as_deref(), Some("sk-bad"));
    });
    wait(cx, "test connection fails with 401", |cx| {
        cx.update(|cx| {
            page.read(cx)
                .test_status_summary()
                .is_some_and(|(kind, msg)| kind == "failed" && msg.contains("401"))
        })
    });

    // 5. Scroll down to AI Assistant UI section, toggle Enter key action & compare setting.
    cx.update_window(handle, |_, window, cx| {
        window.scroll(
            "ai-prefs-host",
            // raw-px: fixed wheel scroll delta to bring AI Assistant UI toggles into view
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-320.))),
            cx,
        );
        window.render_frame(cx);
        window.click("ai-enter-newline", cx);
        window.click("ai-enable-compare", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let ai = &Settings::global(cx).ai;
        assert_eq!(ai.enter_action, AiEnterAction::NewLine);
        assert!(ai.enable_compare);
    });

    // 6. Remove assistant with confirmation.
    cx.update_window(handle, |_, window, cx| {
        window.click("ai-remove-assistant", cx);
        window.render_frame(cx);
        window.click("ai-remove-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(AiStore::global(cx).read(cx).assistants().is_empty());
        let on_disk = AiConfigFile::load(&home.join("ai.json"));
        assert!(on_disk.assistants.is_empty());
    });

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&home);
}
