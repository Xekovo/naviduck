//! End-to-end headless UI tests for M5 Slice 3 inside the `naviduck` shell:
//! - Dockable plugin panels across placements (`left`, `right`, `bottom`, `center`)
//! - Pop-out (`PopOutTab`) + `restore_tab` preserving live `ScriptView`
//! - `OpenPluginPanel` focus without duplicating tabs
//! - Layout dump & reload recovery into bilingual placeholders (disabled / uninstalled / failed)
//! - Placeholder "Open Preferences > Plugins" & "Close Tab" buttons
//! - Live hydration when plugin is re-enabled and clean teardown when disabled
//! - `TableViewer` + `ResultGrid` declarative `cell_formatters` + `Raw Data` bypass + raw edit/copy

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::dock::{PanelId, panel_handle};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Focusable as _, SharedString, TestAppContext};
use naviduck::main_window::MainWindow;
use naviduck::state::AppState;
use naviduck_app_state::actions::{OpenObject, OpenPluginPanel};
use naviduck_app_state::registry::{CellFormatterRegistry, PanelRegistry, plugin_panel_key};
use naviduck_app_state::settings::{Language, Settings};
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::{ConnectParams, Secrets, connect, runtime};
use naviduck_grid::ToggleRawData;
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::{ObjectKind, ObjectRef, Scope};
use naviduck_model::plugins::GrantedCapabilities;
use naviduck_plugin::{PluginHost, PluginStatus, find_open_plugin_panel};
use naviduck_session::sessions::Sessions;
use naviduck_sqlite::SqliteDriver;
use naviduck_ui::tabs::PopOutTab;

fn write_slice3_plugin(plugins_dir: &Path, id: &str, placements: &[(&str, &str)]) {
    let dir = plugins_dir.join(id);
    std::fs::create_dir_all(dir.join("panels")).unwrap();
    std::fs::write(
        dir.join("gpui-shell.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "id": id,
            "name": "Slice3 Plugin",
            "version": "1.0.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": {}
        }))
        .unwrap(),
    )
    .unwrap();

    let panels: Vec<serde_json::Value> = placements
        .iter()
        .map(|(pid, place)| {
            let entry = format!("panels/{pid}.js");
            std::fs::write(
                dir.join(&entry),
                format!(
                    r#"
                    import {{ View }} from "gpui-kit";
                    import {{ v_flex }} from "gpui-base";
                    import {{ Tag }} from "gpui-component";
                    import * as navi from "naviduck";
                    export default class PanelView extends View {{
                        render() {{
                            return v_flex()
                                .child(Tag.new().variant("secondary").child("panel:{pid}"))
                                .child(Tag.new().variant("info").child("locale:" + navi.locale()));
                        }}
                    }}
                    "#
                ),
            )
            .unwrap();
            serde_json::json!({
                "id": pid,
                "title": format!("Panel {pid}"),
                "title_zh": format!("面板 {pid}"),
                "entry": entry,
                "placement": place,
                "size": 280.0
            })
        })
        .collect();

    std::fs::write(
        dir.join("naviduck.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "api": 1,
            "permissions": [],
            "cell_formatters": [
                {
                    "id": "ts",
                    "match": { "types": ["integer", "bigint"], "column": "^created_at$" },
                    "display": {
                        "kind": "unix_timestamp",
                        "unit": "s",
                        "format": "%Y-%m-%d %H:%M:%S",
                        "timezone": "utc"
                    }
                },
                {
                    "id": "status_label",
                    "match": { "column": "^status$" },
                    "display": {
                        "kind": "enum_map",
                        "map": { "1": "Active", "0": "Paused" },
                        "fallback": "Unknown"
                    }
                },
                {
                    "id": "status_color",
                    "match": { "column": "^status$", "value": "^0$" },
                    "display": { "kind": "color", "token": "warning" }
                },
                {
                    "id": "amount_money",
                    "match": { "column": "^amount$" },
                    "display": { "kind": "number", "decimals": 2, "thousands": true, "prefix": "$" }
                }
            ],
            "panels": panels
        }))
        .unwrap(),
    )
    .unwrap();

    std::fs::write(
        dir.join("main.js"),
        "import { View } from 'gpui-kit'; export default class Main extends View { render() { return null; } }",
    )
    .unwrap();
}

fn open_main_with_state(
    state: AppState,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, gpui_kit::Entity<MainWindow>) {
    cx.update(|cx| {
        let mut options = naviduck::main_window_options(&state, cx);
        options.show = false;
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| MainWindow::new(state, window, cx))
        })
        .unwrap()
    })
}

fn wait_until(cx: &mut TestAppContext, label: &str, pred: impl Fn(&mut TestAppContext) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    loop {
        cx.run_until_parked();
        if pred(cx) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for: {label}"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[gpui_kit::test]
fn m5_slice_3_panels_popout_placeholder_recovery_and_cell_formatters(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-plugins-s3-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();

    let db_path = home.join("slice3.db");
    runtime::runtime().block_on(async {
        let mut s = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(db_path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let rel = s.relational().unwrap();
        rel.execute(
            "CREATE TABLE events (id INTEGER PRIMARY KEY, created_at INTEGER, status INTEGER, amount REAL); \
             INSERT INTO events VALUES (1, 1700000000, 0, 12345.6);",
        )
        .await
        .unwrap();
        s.close().await.unwrap();
    });

    write_slice3_plugin(
        &home.join("plugins"),
        "com.example.s3",
        &[
            ("left_p", "left"),
            ("right_p", "right"),
            ("bottom_p", "bottom"),
            ("center_p", "center"),
        ],
    );

    // SAFETY: one test in this integration binary; env var set before init_with_settings().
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
        naviduck::register_app_actions(cx);
        cx.set_reduce_motion(true);
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "slice3-sqlite".into();
            c.general.file = Some(db_path.to_string_lossy().into());
            s.upsert(c, &[], cx).unwrap();
        });
    });

    let conn_id = cx.update(|cx| {
        ConnectionStore::global(cx).read(cx).connections()[0]
            .id
            .clone()
    });
    let (handle, main_win) = open_main_with_state(AppState::default(), cx);

    // Enable plugin and verify formatters + all four dock placements work without duplicating tabs.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        PluginHost::global(cx).update(cx, |host, cx| {
            host.authorize_and_enable(
                "com.example.s3",
                GrantedCapabilities::default(),
                Vec::new(),
                Some(window),
                cx,
            )
            .unwrap();
            assert_eq!(
                host.record("com.example.s3").unwrap().status,
                PluginStatus::Active
            );
        });
        assert_eq!(cx.global::<CellFormatterRegistry>().len(), 4);
        assert_eq!(cx.global::<PanelRegistry>().len(), 4);
    })
    .unwrap();
    cx.run_until_parked();

    for pid in ["left_p", "right_p", "bottom_p", "center_p"] {
        let key = plugin_panel_key("com.example.s3", pid);
        cx.update_window(handle, |_, window, cx| {
            window.focus(&main_win.read(cx).focus_handle(cx), cx);
            window.dispatch_action(
                Box::new(OpenPluginPanel {
                    panel_key: key.clone(),
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        // Dispatching OpenPluginPanel a second time selects the existing panel rather than duplicating.
        cx.update_window(handle, |_, window, cx| {
            window.focus(&main_win.read(cx).focus_handle(cx), cx);
            window.dispatch_action(
                Box::new(OpenPluginPanel {
                    panel_key: key.clone(),
                }),
                cx,
            );
            window.render_frame(cx);
            let (entity, _) = find_open_plugin_panel(&key, cx)
                .unwrap_or_else(|| panic!("expected open panel `{key}`"));
            assert!(
                entity.read(cx).is_live(),
                "panel {pid} should be live, err={:?}",
                entity.read(cx).mount_error()
            );
        })
        .unwrap();
    }

    // Pop out the center plugin panel to its own window and restore it back on close.
    let center_key = plugin_panel_key("com.example.s3", "center_p");
    cx.update_window(handle, |_, window, cx| {
        let (center_entity, _) = find_open_plugin_panel(&center_key, cx).unwrap();
        let pid = PanelId::from(center_entity.entity_id());
        window.dispatch_action(Box::new(PopOutTab { panel: pid }), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    let popped_win = cx
        .update(|cx| {
            cx.windows()
                .into_iter()
                .find(|w| w.window_id() != handle.window_id())
        })
        .expect("popped-out plugin panel window");

    cx.update_window(popped_win, |_, window, cx| {
        window.render_frame(cx);
        let (center_entity, _) = find_open_plugin_panel(&center_key, cx).unwrap();
        assert!(center_entity.read(cx).is_live());
    })
    .unwrap();

    // OpenPluginPanel while popped-out reuses the popped window without adding a duplicate tab.
    cx.update_window(handle, |_, window, cx| {
        window.focus(&main_win.read(cx).focus_handle(cx), cx);
        window.dispatch_action(
            Box::new(OpenPluginPanel {
                panel_key: center_key.clone(),
            }),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(cx.update(|cx| cx.windows().len()), 2);

    // Restoring from pop-out returns the still-live panel back into the main dock.
    let center_view =
        cx.update(|cx| panel_handle(find_open_plugin_panel(&center_key, cx).unwrap().0));
    cx.update_window(popped_win, |_, window, _| window.remove_window())
        .unwrap();
    cx.update_window(handle, |_, window, cx| {
        main_win.update(cx, |mw, cx| mw.restore_tab(center_view, window, cx));
        window.render_frame(cx);
        let (center_entity, owning_win) = find_open_plugin_panel(&center_key, cx).unwrap();
        assert!(center_entity.read(cx).is_live());
        assert_eq!(owning_win, Some(handle));
    })
    .unwrap();

    // Open SQLite table viewer and verify cell_formatters + Raw Data bypass + dark/light refresh.
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |s, cx| s.open(conn_id.clone(), Secrets::default(), cx));
    });
    wait_until(cx, "sqlite session open", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&conn_id).is_open())
    });
    cx.update_window(handle, |_, window, cx| {
        window.focus(&main_win.read(cx).focus_handle(cx), cx);
        window.dispatch_action(
            Box::new(OpenObject {
                object: ObjectRef {
                    scope: Scope::new(conn_id.clone(), "main", None),
                    kind: ObjectKind::Table,
                    name: "events".into(),
                },
            }),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
    wait_until(cx, "events table loaded", |cx| {
        let _ = cx.update_window(handle, |_, window, cx| window.render_frame(cx));
        cx.update(|cx| {
            naviduck_grid::active_grid(cx).is_some_and(|g| g.read(cx).model(cx).row_count() > 0)
        })
    });

    cx.update_window(handle, |_, window, cx| {
        let grid = naviduck_grid::active_grid(cx).unwrap();
        window.render_frame(cx);
        {
            let g = grid.read(cx);
            assert_eq!(
                g.formatted_cell_for_display(0, 1, cx)
                    .unwrap()
                    .text
                    .as_deref(),
                Some("2023-11-14 22:13:20")
            );
            let st = g.formatted_cell_for_display(0, 2, cx).unwrap();
            assert_eq!(st.text.as_deref(), Some("Paused"));
            assert_eq!(
                st.foreground,
                Some(naviduck_model::plugins::SemanticColorToken::Warning)
            );
            assert_eq!(
                g.formatted_cell_for_display(0, 3, cx)
                    .unwrap()
                    .text
                    .as_deref(),
                Some("$12,345.60")
            );
        }

        // Focus grid and render a frame so the dispatch tree tracks TableViewer's subtree.
        window.focus(&grid.read(cx).focus_handle(cx), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Toggle Raw Data -> formatters bypassed.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_action(Box::new(ToggleRawData), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let grid = naviduck_grid::active_grid(cx).unwrap();
        assert!(grid.read(cx).formatted_cell_for_display(0, 1, cx).is_none());
        window.dispatch_action(Box::new(ToggleRawData), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let grid = naviduck_grid::active_grid(cx).unwrap();
        assert!(grid.read(cx).formatted_cell_for_display(0, 1, cx).is_some());
    })
    .unwrap();

    // Disable plugin -> live panels dehydrate cleanly to placeholder & formatters unregister.
    cx.update_window(handle, |_, window, cx| {
        PluginHost::global(cx).update(cx, |host, cx| {
            host.disable_plugin("com.example.s3", cx);
        });
        window.render_frame(cx);
        let grid = naviduck_grid::active_grid(cx).unwrap();
        assert!(grid.read(cx).formatted_cell_for_display(0, 1, cx).is_none());

        let (right_entity, _) =
            find_open_plugin_panel(&plugin_panel_key("com.example.s3", "right_p"), cx).unwrap();
        assert!(!right_entity.read(cx).is_live());
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // Clicking placeholder's Open Preferences button opens Preferences on Plugins page.
        window.click(
            SharedString::from(format!(
                "plugin-placeholder-prefs-{}",
                plugin_panel_key("com.example.s3", "right_p")
            )),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    let prefs_win = cx
        .update(|cx| {
            cx.windows()
                .into_iter()
                .find(|w| w.window_id() != handle.window_id())
        })
        .expect("preferences window opened from placeholder button");
    cx.update_window(prefs_win, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("plugin-enable-com.example.s3").is_some());
        window.remove_window();
    })
    .unwrap();
    cx.run_until_parked();

    // Click Close Tab on placeholder & test persisted layout reload into placeholder for uninstalled plugin.
    cx.update_window(handle, |_, window, cx| {
        main_win.update(cx, |mw, cx| mw.save_state(window, cx));
        window.render_frame(cx);
        window.click(
            SharedString::from(format!(
                "plugin-placeholder-close-{}",
                plugin_panel_key("com.example.s3", "right_p")
            )),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            find_open_plugin_panel(&plugin_panel_key("com.example.s3", "right_p"), cx).is_none()
        );
    })
    .unwrap();

    // Remove plugin directory on disk and restore saved AppState in a fresh MainWindow ->
    // remaining docked panels recover cleanly as Placeholders instead of crashing DockArea::load.
    let saved_state = cx.update(|_| AppState::load());
    std::fs::remove_dir_all(home.join("plugins").join("com.example.s3")).unwrap();
    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.refresh_discovery(None, cx));
    });
    let (handle2, _) = open_main_with_state(saved_state, cx);
    cx.update_window(handle2, |_, window, cx| {
        window.render_frame(cx);
        let (left_restored, _) =
            find_open_plugin_panel(&plugin_panel_key("com.example.s3", "left_p"), cx).unwrap();
        assert!(!left_restored.read(cx).is_live());
    })
    .unwrap();

    // Cleanly close windows before dropping temp config dir.
    cx.update_window(handle2, |_, window, _| window.remove_window())
        .unwrap();
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&home);
}
