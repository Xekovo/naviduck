//! Integration tests for M5 Slice 3 inside `naviduck-plugin`:
//! - Panel manifest path security (`..`, absolute, symlink escape)
//! - Invalid formatter regex / non-semantic color token skipped with warning without breaking plugin
//! - Direct `ScriptView` (`PluginPanel` without nested `ShellRoot`) importing `"gpui-component"` inside `DockArea`
//! - Multi-generation isolation (`main.js` stays active when panel closes; panel dehydrates before runtime shutdown)
//! - Saved `DockAreaState` placeholder restoration + live hydration on enable

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::dock::{
    DockArea, DockAreaState, DockLayout, DockPlacement, DockSkin, panel_handle,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, WindowBounds, WindowOptions, px, size,
};
use naviduck_app_state::registry::{
    CellFormatterRegistry, CommandRegistry, PanelRegistry, plugin_panel_key,
};
use naviduck_app_state::settings::Settings;
use naviduck_model::plugins::{GrantedCapabilities, PluginPermission};
use naviduck_plugin::{
    PluginHost, PluginPanel, PluginStatus, build_plugin_panel_handle, find_open_plugin_panel,
    register_saved_panel_placeholders,
};

struct DockWindow {
    dock: Entity<DockArea>,
    _skin: Rc<DockSkin>,
}

impl DockWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (dock, skin) = DockSkin::dock_area("test-dock", Some(1), window, cx);
        let placeholder_center =
            cx.new(|cx| PluginPanel::new("plugin:placeholder.host/init", None, None, window, cx));
        dock.update(cx, |a, cx| {
            a.set_center(
                DockLayout::tabs().panel_view(panel_handle(placeholder_center), cx),
                window,
                cx,
            );
        });
        Self { dock, _skin: skin }
    }
}

impl Render for DockWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div().size_full().child(self.dock.clone())
    }
}

fn temp_config_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "naviduck-slice3-{label}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("plugins")).unwrap();
    dir
}

fn write_plugin_dir(
    plugins_dir: &Path,
    dir_name: &str,
    shell_json: &serde_json::Value,
    naviduck_json: &serde_json::Value,
    files: &[(&str, &str)],
) -> PathBuf {
    let dir = plugins_dir.join(dir_name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("gpui-shell.json"),
        serde_json::to_vec_pretty(shell_json).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("naviduck.json"),
        serde_json::to_vec_pretty(naviduck_json).unwrap(),
    )
    .unwrap();
    for (rel, body) in files {
        let target = dir.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(target, body).unwrap();
    }
    dir
}

fn init_env(
    home: &Path,
    cx: &mut TestAppContext,
) -> (gpui_kit::AnyWindowHandle, Entity<DockWindow>) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_app_state::init_with_settings(cx, Settings::default());
        naviduck_ui::theme::init(cx);
        naviduck_ui::tabs::init(cx);
        naviduck_plugin::init_in(home.to_path_buf(), cx);
    });
    let (handle, view) = cx.update(|cx| {
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                // raw-px: headless test window bounds
                size(px(900.), px(600.)),
                cx,
            ))),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, |window, cx| {
            cx.new(|cx| DockWindow::new(window, cx))
        })
        .unwrap()
    });
    handle
        .update(cx, |_, window, cx| {
            PluginHost::global(cx).update(cx, |h, cx| h.attach_window(window, cx));
        })
        .unwrap();
    (handle, view)
}

#[test]
fn manifest_rejects_panel_entry_path_escape_and_invalid_size() {
    let home = temp_config_dir("panel-escape");
    let plugins_dir = home.join("plugins");

    write_plugin_dir(
        &plugins_dir,
        "escape-dotdot",
        &serde_json::json!({
            "id": "com.example.escape1",
            "name": "Escape1",
            "version": "0.1.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": {}
        }),
        &serde_json::json!({
            "api": 1,
            "panels": [{
                "id": "bad",
                "title": "Bad",
                "entry": "../secret.js"
            }]
        }),
        &[(
            "main.js",
            "import { View } from 'gpui-kit'; export default class Main extends View { render() { return null; } }",
        )],
    );

    write_plugin_dir(
        &plugins_dir,
        "bad-size",
        &serde_json::json!({
            "id": "com.example.badsize",
            "name": "BadSize",
            "version": "0.1.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": {}
        }),
        &serde_json::json!({
            "api": 1,
            "panels": [{
                "id": "bad",
                "title": "Bad",
                "entry": "panel.js",
                "size": -10.0
            }]
        }),
        &[
            (
                "main.js",
                "import { View } from 'gpui-kit'; export default class Main extends View { render() { return null; } }",
            ),
            (
                "panel.js",
                "import { View } from 'gpui-kit'; export default class P extends View { render() { return null; } }",
            ),
        ],
    );

    let entries = naviduck_plugin::manifest::discover_plugins(&plugins_dir);
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|e| matches!(e, naviduck_plugin::DiscoveredEntry::Invalid { .. }))
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn invalid_formatter_rule_warns_without_disabling_valid_rules_or_commands(cx: &mut TestAppContext) {
    let home = temp_config_dir("bad-fmt-warning");
    write_plugin_dir(
        &home.join("plugins"),
        "fmt-plugin",
        &serde_json::json!({
            "id": "com.example.mixedfmt",
            "name": "Mixed Formatters",
            "version": "0.1.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": {}
        }),
        &serde_json::json!({
            "api": 1,
            "commands": [{ "id": "ping", "title": "Ping" }],
            "cell_formatters": [
                {
                    "id": "bad_regex",
                    "match": { "column": "[unclosed" },
                    "display": { "kind": "template", "template": "{value}" }
                },
                {
                    "id": "raw_color",
                    "match": { "types": ["varchar"] },
                    "display": { "kind": "color", "token": "#ff0000" }
                },
                {
                    "id": "good_tag",
                    "match": { "column": "^tag$" },
                    "display": { "kind": "template", "template": "[{value}]" }
                }
            ]
        }),
        &[(
            "main.js",
            "import { View } from 'gpui-kit'; export default class Main extends View { render() { return null; } }",
        )],
    );

    let (handle, _) = init_env(&home, cx);
    handle
        .update(cx, |_, window, cx| {
            PluginHost::global(cx).update(cx, |host, cx| {
                host.authorize_and_enable(
                    "com.example.mixedfmt",
                    GrantedCapabilities::default(),
                    Vec::<PluginPermission>::new(),
                    Some(window),
                    cx,
                )
                .unwrap();
                let rec = host.record("com.example.mixedfmt").unwrap();
                assert_eq!(rec.status, PluginStatus::Active);
                assert_eq!(rec.registered_commands, vec!["com.example.mixedfmt/ping"]);
                assert_eq!(
                    rec.registered_formatters,
                    vec!["com.example.mixedfmt/good_tag"]
                );
                assert_eq!(rec.shortcut_warnings.len(), 2);
                assert_eq!(cx.global::<CellFormatterRegistry>().len(), 1);
            });
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn plugin_panel_mounts_hydrates_isolates_background_and_tears_down_cleanly(
    cx: &mut TestAppContext,
) {
    let home = temp_config_dir("panel-lifecycle");
    write_plugin_dir(
        &home.join("plugins"),
        "panel-plugin",
        &serde_json::json!({
            "id": "com.example.inspector",
            "name": "Row Inspector",
            "version": "0.1.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": {}
        }),
        &serde_json::json!({
            "api": 1,
            "commands": [{ "id": "bg_ping", "title": "BG Ping" }],
            "panels": [{
                "id": "inspector",
                "title": "Row Inspector",
                "title_zh": "行检查器",
                "entry": "panels/inspector.js",
                "placement": "right",
                "size": 300.0
            }]
        }),
        &[
            (
                "main.js",
                r#"
                import { View } from "gpui-kit";
                import * as navi from "naviduck";
                export default class Main extends View {
                    init(_p, cx) {
                        cx.spawn(async () => {
                            while (true) {
                                const ev = await navi.next_event();
                                if (!ev) break;
                                navi.respond(ev.id, { ok: true, cmd: ev.command });
                            }
                        });
                    }
                    render() { return null; }
                }
                "#,
            ),
            (
                "panels/inspector.js",
                r#"
                import { View } from "gpui-kit";
                import { v_flex } from "gpui-base";
                import { Tag, Button } from "gpui-component";
                import * as navi from "naviduck";
                export default class InspectorPanel extends View {
                    render() {
                        return v_flex()
                            .gap_2()
                            .child(Tag.new().variant("info").child("api-v" + navi.api_version()))
                            .child(Button.new("inspector-btn").size("small").label("Action").on_click(() => {
                                navi.notify("info", "clicked");
                            }));
                    }
                }
                "#,
            ),
        ],
    );

    let (handle, dock_win) = init_env(&home, cx);
    let panel_key = plugin_panel_key("com.example.inspector", "inspector");

    // Mount the panel while the plugin is still Disabled -> starts in Placeholder mode.
    let saved_state: DockAreaState = handle
        .update(cx, |_, window, cx| {
            let panel_view = build_plugin_panel_handle(&panel_key, window, cx).unwrap();
            dock_win.update(cx, |dw, cx| {
                dw.dock.update(cx, |a, cx| {
                    a.add_panel_view(panel_view, DockPlacement::Right, None, window, cx);
                });
            });
            window.render_frame(cx);
            let (entity, _) = find_open_plugin_panel(&panel_key, cx).unwrap();
            assert!(!entity.read(cx).is_live());

            // Now authorize and enable: existing Placeholder hydrates into Live ScriptView!
            PluginHost::global(cx).update(cx, |host, cx| {
                host.authorize_and_enable(
                    "com.example.inspector",
                    GrantedCapabilities::default(),
                    Vec::new(),
                    Some(window),
                    cx,
                )
                .unwrap();
                assert_eq!(host.record("com.example.inspector").unwrap().status, PluginStatus::Active);
                assert!(cx.global::<PanelRegistry>().get(&panel_key).is_some());
                assert!(cx.global::<CommandRegistry>().get("com.example.inspector/panel.inspector").is_some());
            });
            window.render_frame(cx);
            assert!(
                entity.read(cx).is_live(),
                "expected panel to hydrate cleanly, err={:?}",
                entity.read(cx).mount_error()
            );
            assert!(
                window.try_find("inspector-btn").is_some(),
                "expected gpui-component Button to render inside PluginPanel without JS render error"
            );
            dock_win.read(cx).dock.read(cx).dump(cx)
        })
        .unwrap();

    // Closing only the panel tab keeps main.js background command loop alive.
    handle
        .update(cx, |_, window, cx| {
            let (entity, _) = find_open_plugin_panel(&panel_key, cx).unwrap();
            let pid = entity.entity_id().into();
            window.dispatch_action(
                Box::new(naviduck_ui::tabs::CloseTabs {
                    panel: Some(pid),
                    which: naviduck_ui::tabs::Close::This,
                }),
                cx,
            );
            window.render_frame(cx);
            let req_id = naviduck_plugin::dispatch_command("com.example.inspector", "bg_ping", cx);
            assert!(
                req_id.is_ok(),
                "closing panel must keep main.js running: {req_id:?}"
            );
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(PluginHost::global(cx).read(cx).responses().len(), 1);
    });

    // Restore layout while plugin gets disabled -> dehydrates live panel cleanly and recovers placeholder.
    handle
        .update(cx, |_, window, cx| {
            register_saved_panel_placeholders(&saved_state, cx);
            dock_win.update(cx, |dw, cx| {
                dw.dock.update(cx, |a, cx| {
                    a.load(saved_state.clone(), window, cx).unwrap();
                });
            });
            window.render_frame(cx);
            let (entity, _) = find_open_plugin_panel(&panel_key, cx).unwrap();
            assert!(
                entity.read(cx).is_live(),
                "restored panel should hydrate live, err={:?}",
                entity.read(cx).mount_error()
            );

            // Disable plugin -> PluginPanel dehydrates BEFORE ShellRuntime drops, reverting to Placeholder.
            PluginHost::global(cx).update(cx, |host, cx| {
                host.disable_plugin("com.example.inspector", cx);
            });
            window.render_frame(cx);
            assert!(!entity.read(cx).is_live());
            assert!(cx.global::<PanelRegistry>().get(&panel_key).is_none());
        })
        .unwrap();

    let _ = std::fs::remove_dir_all(&home);
}
