//! End-to-end headless UI tests for M5 Slice 1: discovery, manifest validation,
//! authorization dialog, minimal JS command loop, Preferences > Plugins management,
//! shortcut conflicts, and window/quit lifecycle.

use std::path::Path;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Focusable as _, TestAppContext};
use naviduck::actions::{OpenCommandPalette, Preferences};
use naviduck::main_window::MainWindow;
use naviduck::state::AppState;
use naviduck_app_state::actions::RunPluginCommand;
use naviduck_app_state::registry::CommandRegistry;
use naviduck_app_state::settings::{Language, Settings};
use naviduck_model::plugins::PluginsFile;
use naviduck_plugin::{PluginHost, PluginStatus};
use naviduck_ui::tabs::CloseTab;

fn write_plugin(dir: &Path, shell_json: &str, navi_json: &str, js: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("gpui-shell.json"), shell_json).unwrap();
    std::fs::write(dir.join("naviduck.json"), navi_json).unwrap();
    std::fs::write(dir.join("main.js"), js).unwrap();
}

fn seed_test_plugins(home: &Path) {
    let plugins_dir = home.join("plugins");

    // 1. Sanitized sample plugin requesting zero fs/network/clipboard/db permissions.
    write_plugin(
        &plugins_dir.join("hello-sample"),
        r#"{
            "id": "hello-sample",
            "name": "Sample Hello Plugin",
            "version": "1.0.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": { "storage": false }
        }"#,
        r#"{
            "api": 1,
            "permissions": [],
            "commands": [
                {
                    "id": "say-hello",
                    "title": "Sample Hello Command",
                    "title_zh": "示例插件命令",
                    "group": "tools",
                    "keywords": ["hello", "greeting", "sample"],
                    "shortcut": "ctrl-alt-7",
                    "icon": "blocks"
                }
            ]
        }"#,
        r#"
import { View } from "gpui-kit";
import { api_version, next_event, notify, respond } from "naviduck";

export default class HelloSample extends View {
    init(_props, cx) {
        cx.spawn(async () => {
            while (true) {
                const ev = await next_event();
                if (!ev) break;
                if (ev.type === "command" && ev.command === "say-hello") {
                    notify("success", "Hello from sample plugin");
                    respond(ev.id, { ok: true, api: api_version() });
                }
            }
        });
    }
    render() { return null; }
}
"#,
    );

    // 2. Permissioned + runtime-failing plugin used to verify partial uncheck and JS failure isolation.
    write_plugin(
        &plugins_dir.join("broken-js"),
        r#"{
            "id": "broken-js",
            "name": "Broken Init Plugin",
            "version": "0.2.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": { "storage": true, "clipboard": { "read": true } }
        }"#,
        r#"{
            "api": 1,
            "permissions": ["connections.read"],
            "commands": [{ "id": "broken-cmd", "title": "Broken Cmd" }]
        }"#,
        r#"
import { View } from "gpui-kit";
export default class BrokenPlugin extends View {
    constructor() {
        super();
        throw new Error("boom on init");
    }
    render() { return null; }
}
"#,
    );

    // 3. Shortcut conflict plugin: `cmd-w` collides with built-in CloseTab.
    write_plugin(
        &plugins_dir.join("shortcut-clash"),
        r#"{
            "id": "shortcut-clash",
            "name": "Shortcut Clash Plugin",
            "version": "1.0.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": { "storage": false }
        }"#,
        r#"{
            "api": 1,
            "permissions": [],
            "commands": [
                { "id": "steal-close", "title": "Attempt Close Override", "shortcut": "cmd-w" },
                { "id": "safe-cmd", "title": "Safe Plugin Command", "shortcut": "ctrl-alt-6" }
            ]
        }"#,
        r#"
import { View } from "gpui-kit";
export default class Clash extends View {
    render() { return null; }
}
"#,
    );

    // 4. Invalid gpui-shell.json (unknown field).
    write_plugin(
        &plugins_dir.join("bad-manifest"),
        r#"{"id":"bad-manifest","name":"Bad Manifest","version":"0.1.0","shell-version":"0.8.1","entry":"main.js","capabilites":{}}"#,
        r#"{"api":1}"#,
        "import { View } from 'gpui-kit'; export default class X extends View { render() { return null; } }",
    );

    // 5. Incompatible naviduck API v2.
    write_plugin(
        &plugins_dir.join("future-api"),
        r#"{"id":"future-api","name":"Future API Plugin","version":"2.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
        r#"{"api":2,"future_option":true}"#,
        "import { View } from 'gpui-kit'; export default class X extends View { render() { return null; } }",
    );
}

fn scroll_prefs_to_bottom(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    window.render_frame(cx);
    // raw-px: scroll past the bottom of the Preferences plugins list in test viewport
    let dy = gpui_kit::px(-10000.);
    window.scroll(
        "prefs-page",
        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::Pixels::ZERO, dy)),
        cx,
    );
    window.render_frame(cx);
}

fn find_prefs_window(main: AnyWindowHandle, cx: &mut TestAppContext) -> AnyWindowHandle {
    cx.update(|cx| {
        cx.windows()
            .into_iter()
            .find(|w| *w != main)
            .expect("preferences window must be open")
    })
}

fn open_main(cx: &mut TestAppContext) -> (AnyWindowHandle, gpui_kit::Entity<MainWindow>) {
    cx.update(|cx| {
        let mut options = naviduck::main_window_options(&AppState::default(), cx);
        options.show = false;
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| MainWindow::new(AppState::default(), window, cx))
        })
        .unwrap()
    })
}

#[gpui_kit::test]
fn m5_slice_1_plugin_lifecycle_auth_and_command_loop(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-plugins-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    seed_test_plugins(&home);
    // SAFETY: one test inside this integration test binary; no background env readers yet.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };

    cx.executor().allow_parking();
    cx.update(|cx| {
        naviduck::init_with_settings(
            cx,
            Settings {
                language: Language::En,
                ..Settings::default()
            },
        );
        cx.set_reduce_motion(true);
        naviduck::register_app_menus(cx);
        naviduck::register_app_actions(cx);
    });

    let (main, main_view) = open_main(cx);
    cx.run_until_parked();

    // Verify invalid/incompatible plugins do not block startup, and valid plugins stay disabled.
    cx.update(|cx| {
        let host = PluginHost::global(cx);
        let h = host.read(cx);
        assert_eq!(h.records().len(), 5);
        assert_eq!(
            h.record("hello-sample").unwrap().status,
            PluginStatus::Disabled
        );
        assert!(matches!(
            h.record("bad-manifest").unwrap().status,
            PluginStatus::Invalid(_)
        ));
        assert!(matches!(
            h.record("future-api").unwrap().status,
            PluginStatus::Incompatible(_)
        ));
        assert!(
            cx.global::<CommandRegistry>()
                .get("hello-sample/say-hello")
                .is_none()
        );
    });

    // Open Preferences and switch to Plugins page.
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&main_view.focus_handle(cx), cx);
        window.dispatch_action(Box::new(Preferences), cx);
    })
    .unwrap();
    cx.run_until_parked();

    let prefs = find_prefs_window(main, cx);
    cx.update_window(prefs, |_, window, cx| {
        window.render_frame(cx);
        window.click("prefs-page-plugins", cx);
        window.render_frame(cx);
        assert!(window.try_find("plugin-enable-hello-sample").is_some());
    })
    .unwrap();
    cx.run_until_parked();

    // 1. Test first-time authorization dialog with per-item uncheck + JS init error isolation.
    cx.update_window(prefs, |_, window, cx| {
        window.render_frame(cx);
        window.click("plugin-enable-broken-js", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(prefs, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        // Both gpui-shell capability checkboxes and naviduck permission checkboxes are distinct & interactive.
        window.click("auth-cap-storage", cx);
        window.click("auth-perm-connections-read", cx);
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let host = PluginHost::global(cx);
        let rec = host.read(cx).record("broken-js").unwrap().clone();
        assert!(!rec.granted_capabilities.storage);
        assert!(rec.granted_capabilities.clipboard_read);
        assert!(rec.granted_permissions.is_empty());
        assert!(
            matches!(rec.status, PluginStatus::Failed(ref err) if err.contains("boom on init")),
            "expected Failed with JS error, got {:?}",
            rec.status
        );
        // Persisted plugins.json v1 has version 1 and stores frozen grants without secrets.
        let saved = PluginsFile::load_from(&home);
        assert_eq!(saved.version, 1);
        let saved_broken = saved.plugins.get("broken-js").unwrap();
        assert!(!saved_broken.granted_capabilities.storage);
        assert!(
            saved_broken
                .last_error
                .as_deref()
                .unwrap()
                .contains("boom on init")
        );
    });

    // 2. Test shortcut conflict: `cmd-w` is refused and never overrides built-in CloseTab.
    cx.update_window(prefs, |_, window, cx| {
        scroll_prefs_to_bottom(window, cx);
        window.click("plugin-enable-shortcut-clash", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(prefs, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let host = PluginHost::global(cx);
        let clash = host.read(cx).record("shortcut-clash").unwrap();
        assert_eq!(clash.status, PluginStatus::Active);
        assert!(!clash.shortcut_warnings.is_empty());

        let bindings = cx.key_bindings();
        let keymap = bindings.borrow();
        // Built-in cmd-w remains CloseTab; plugin's cmd-w was rejected; ctrl-alt-6 was accepted.
        let has_plugin_close_w = keymap.bindings().any(|b| {
            b.action()
                .as_any()
                .downcast_ref::<RunPluginCommand>()
                .is_some_and(|a| {
                    a.plugin_id.as_ref() == "shortcut-clash"
                        && a.command_id.as_ref() == "steal-close"
                })
        });
        assert!(!has_plugin_close_w);
        let has_builtin_close_w = keymap
            .bindings()
            .any(|b| b.action().as_any().is::<CloseTab>());
        assert!(has_builtin_close_w);
        let has_safe_binding = keymap.bindings().any(|b| {
            b.action()
                .as_any()
                .downcast_ref::<RunPluginCommand>()
                .is_some_and(|a| {
                    a.plugin_id.as_ref() == "shortcut-clash" && a.command_id.as_ref() == "safe-cmd"
                })
        });
        assert!(has_safe_binding);
    });

    cx.update_window(prefs, |_, window, cx| {
        window.render_frame(cx);
        window.click("plugin-disable-shortcut-clash", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // 3. Authorize & enable sample command plugin (`hello-sample`).
    cx.update_window(prefs, |_, window, cx| {
        scroll_prefs_to_bottom(window, cx);
        window.click("plugin-enable-hello-sample", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(prefs, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let host = PluginHost::global(cx);
        assert_eq!(
            host.read(cx).record("hello-sample").unwrap().status,
            PluginStatus::Active
        );
        let reg = cx.global::<CommandRegistry>();
        assert!(reg.get("hello-sample/say-hello").is_some());
    });

    // 4. Execute command via Command Palette -> JS receives event, calls respond() and notify().
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&main_view.focus_handle(cx), cx);
        window.dispatch_action(Box::new(OpenCommandPalette), cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.input("Sample Hello", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("palette-cmd-hello-sample/say-hello")
                .is_some()
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let host = PluginHost::global(cx).read(cx);
        assert!(
            host.notifications()
                .iter()
                .any(|n| n.plugin_id == "hello-sample" && n.message == "Hello from sample plugin"),
            "expected sample notification, got {:?}",
            host.notifications()
        );
        assert!(
            host.responses()
                .iter()
                .any(|r| r.plugin_id == "hello-sample"),
            "expected sample respond() payload"
        );
    });

    // 5. Closing and reopening Preferences does NOT reload the active plugin.
    cx.update_window(prefs, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    cx.update(naviduck::preferences::open);
    cx.run_until_parked();
    let prefs2 = find_prefs_window(main, cx);
    cx.update_window(prefs2, |_, window, cx| {
        window.render_frame(cx);
        window.click("prefs-page-plugins", cx);
        scroll_prefs_to_bottom(window, cx);
        assert!(window.find("plugin-disable-hello-sample").visible());
    })
    .unwrap();
    cx.run_until_parked();

    // 6. Disabling removes command & keybinding immediately; re-enabling restores without re-prompting.
    cx.update_window(prefs2, |_, window, cx| {
        window.click("plugin-disable-hello-sample", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(
            PluginHost::global(cx)
                .read(cx)
                .record("hello-sample")
                .unwrap()
                .status,
            PluginStatus::Disabled
        );
        assert!(
            cx.global::<CommandRegistry>()
                .get("hello-sample/say-hello")
                .is_none()
        );
        let bindings = cx.key_bindings();
        let keymap = bindings.borrow();
        assert!(!keymap.bindings().any(|b| {
            b.action()
                .as_any()
                .downcast_ref::<RunPluginCommand>()
                .is_some_and(|a| a.plugin_id.as_ref() == "hello-sample")
        }));
    });

    cx.update_window(prefs2, |_, window, cx| {
        window.render_frame(cx);
        window.click("plugin-enable-hello-sample", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(prefs2, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !window.has_active_dialog(cx),
            "re-enabling with unchanged manifest hash should not re-prompt"
        );
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(
            PluginHost::global(cx)
                .read(cx)
                .record("hello-sample")
                .unwrap()
                .status,
            PluginStatus::Active
        );
        assert!(
            cx.global::<CommandRegistry>()
                .get("hello-sample/say-hello")
                .is_some()
        );
    });

    // 7. Revoking clears authorization hash and disables; clicking Enable again re-prompts.
    cx.update_window(prefs2, |_, window, cx| {
        window.click("plugin-revoke-hello-sample", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(prefs2, |_, window, cx| {
        window.render_frame(cx);
        window.click("plugin-enable-hello-sample", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(prefs2, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // 8. Closing last MainWindow pauses active plugins; reopening resumes them; shutdown_all cleans up.
    drop(main_view);
    cx.update_window(main, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let host = PluginHost::global(cx).read(cx);
        assert_eq!(
            host.record("hello-sample").unwrap().status,
            PluginStatus::Paused
        );
        assert!(
            cx.global::<CommandRegistry>()
                .get("hello-sample/say-hello")
                .is_none()
        );
        assert!(
            PluginsFile::load_from(&home)
                .plugins
                .get("hello-sample")
                .unwrap()
                .enabled
        );
    });

    let (_main2, _) = open_main(cx);
    cx.run_until_parked();
    cx.update(|cx| {
        let host = PluginHost::global(cx).read(cx);
        assert_eq!(
            host.record("hello-sample").unwrap().status,
            PluginStatus::Active
        );
        assert!(
            cx.global::<CommandRegistry>()
                .get("hello-sample/say-hello")
                .is_some()
        );
    });

    // 9. Expanding manifest capabilities triggers re-authorization on reload and removes active commands.
    std::fs::write(
        home.join("plugins/hello-sample/naviduck.json"),
        r#"{
            "api": 1,
            "permissions": ["connections.read"],
            "commands": [
                { "id": "say-hello", "title": "Sample Hello Command", "shortcut": "ctrl-alt-7" }
            ]
        }"#,
    )
    .unwrap();
    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| {
            host.reload_plugin("hello-sample", None, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let host = PluginHost::global(cx).read(cx);
        assert_eq!(
            host.record("hello-sample").unwrap().status,
            PluginStatus::NeedsAuthorization
        );
        assert!(
            cx.global::<CommandRegistry>()
                .get("hello-sample/say-hello")
                .is_none()
        );
        naviduck_plugin::shutdown_all(cx);
    });

    let _ = std::fs::remove_dir_all(&home);
}
