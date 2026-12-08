//! End-to-end headless UI tests for M5 Slice 2: declarative menu anchors + `when`
//! predicates, `grid.read` hidden-column projection, `editor.write` undoable insertion,
//! and menu/registry teardown on disable.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Focusable as _, TestAppContext};
use naviduck::main_window::MainWindow;
use naviduck::state::AppState;
use naviduck_app_state::actions::{NewQuery, OpenObject, RunPluginCommand};
use naviduck_app_state::registry::{CommandRegistry, plugin_menu_items};
use naviduck_app_state::settings::{Language, Settings};
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::{ConnectParams, Secrets, connect, runtime};
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::{ObjectKind, ObjectRef, Scope};
use naviduck_plugin::{PluginHost, PluginStatus};
use naviduck_session::sessions::Sessions;
use naviduck_sqlite::SqliteDriver;
use naviduck_ui::tokens;

fn write_plugin(dir: &Path, shell_json: &str, navi_json: &str, js: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("gpui-shell.json"), shell_json).unwrap();
    std::fs::write(dir.join("naviduck.json"), navi_json).unwrap();
    std::fs::write(dir.join("main.js"), js).unwrap();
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
fn m5_slice_2_menus_grid_read_and_editor_write_integration(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-plugins-s2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();

    let db_path = home.join("slice2.db");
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
        rel.execute("CREATE TABLE items (id INTEGER PRIMARY KEY, secret_col TEXT, title TEXT);")
            .await
            .unwrap();
        rel.execute("INSERT INTO items VALUES (1, 'CLASSIFIED', 'Visible Row');")
            .await
            .unwrap();
        s.close().await.unwrap();
    });

    write_plugin(
        &home.join("plugins/slice2-demo"),
        r#"{
            "id": "slice2-demo",
            "name": "Slice 2 Demo",
            "version": "1.0.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": { "storage": false }
        }"#,
        r#"{
            "api": 1,
            "permissions": ["grid.read", "editor.write"],
            "commands": [
                { "id": "tools-cmd", "title": "Tools Action", "menu": "tools", "when": "always" },
                { "id": "grid-cmd", "title": "Inspect Grid", "menu": "grid.context", "when": "grid.selection" },
                { "id": "query-cmd", "title": "Insert Template", "menu": "query.context", "when": "editor.active" },
                { "id": "conn-cmd", "title": "Conn Action", "menu": "navigator.connection", "when": "connection.open" }
            ]
        }"#,
        r#"
import { View } from "gpui-kit";
import { next_event, respond, grid_selection, insert_text } from "naviduck";

export default class Slice2Demo extends View {
    init(_p, cx) {
        cx.spawn(async () => {
            while (true) {
                const ev = await next_event();
                if (!ev) break;
                if (ev.type !== "command") continue;
                if (ev.command === "grid-cmd") {
                    respond(ev.id, { sel: grid_selection() });
                } else if (ev.command === "query-cmd") {
                    try {
                        const ok = insert_text("-- plugin-tag\nSELECT 99;\n");
                        respond(ev.id, { inserted: ok });
                    } catch (e) {
                        respond(ev.id, { inserted: false, error: String(e) });
                    }
                } else {
                    respond(ev.id, { cmd: ev.command });
                }
            }
        });
    }
    render() { return null; }
}
"#,
    );

    // SAFETY: one test in this integration binary; env var set before init().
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

    let conn_id = cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "Slice2SQLite".into();
            c.general.file = Some(db_path.to_string_lossy().into());
            let id = c.id.clone();
            s.upsert(c, &[], cx).unwrap();
            id
        })
    });

    let (main, main_view) = open_main(cx);
    cx.run_until_parked();

    // Authorize & enable slice2-demo directly via PluginHost.
    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| {
            let rec = host.record("slice2-demo").unwrap().clone();
            let v = rec.validated.unwrap();
            host.authorize_and_enable(
                "slice2-demo",
                v.requested_capabilities.to_granted_all(),
                v.requested_permissions.clone(),
                None,
                cx,
            )
            .unwrap();
        });
    });
    wait_until(cx, "slice2-demo active", |cx| {
        cx.update(|cx| {
            PluginHost::global(cx)
                .read(cx)
                .record("slice2-demo")
                .is_some_and(|r| r.status == PluginStatus::Active)
        })
    });

    // 1. Before any connection/grid/editor: tools enabled, grid/query/conn predicates disabled.
    cx.update(|cx| {
        let tools = plugin_menu_items("tools", cx);
        let grid = plugin_menu_items("grid.context", cx);
        let query = plugin_menu_items("query.context", cx);
        let conn = plugin_menu_items("navigator.connection", cx);
        assert_eq!(tools.len(), 1);
        assert!(tools[0].enabled);
        assert_eq!(grid.len(), 1);
        assert!(!grid[0].enabled);
        assert_eq!(query.len(), 1);
        assert!(!query[0].enabled);
        assert_eq!(conn.len(), 1);
        assert!(!conn[0].enabled);
    });

    // 2. Open SQLite connection -> navigator.connection menu item becomes enabled.
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |s, cx| s.open(conn_id.clone(), Secrets::default(), cx));
    });
    wait_until(cx, "sqlite session opens", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&conn_id).is_open())
    });
    cx.update(|cx| {
        let conn = plugin_menu_items("navigator.connection", cx);
        assert!(conn[0].enabled);
    });

    // 3. Open TableViewer -> hide `secret_col` -> select cell -> grid.read omits hidden column!
    let table = ObjectRef {
        scope: Scope::new(&conn_id, "main", None),
        kind: ObjectKind::Table,
        name: "items".into(),
    };
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&main_view.focus_handle(cx), cx);
        window.dispatch_action(Box::new(OpenObject { object: table }), cx);
    })
    .unwrap();
    wait_until(cx, "table row renders", |cx| {
        cx.update_window(main, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find(ElementId::NamedInteger("row".into(), 0))
                .is_some()
        })
        .unwrap()
    });

    // Hide `secret_col` and click visible row 0 so ResultGrid has active selection.
    cx.update(|cx| {
        let grid = naviduck_grid::active_grid(cx).expect("active table viewer grid");
        grid.update(cx, |g, cx| {
            g.set_hidden_columns(&["secret_col".into()].into(), cx);
        });
    });
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        let rem = window.rem_size();
        window.click_at(
            ElementId::NamedInteger("row".into(), 0),
            gpui_kit::point(tokens::grid::ROW_NUMBER_WIDTH.to_pixels(rem) / 2., rem / 2.),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert!(
            plugin_menu_items("grid.context", cx)[0].enabled,
            "grid.context item must enable once grid row is selected"
        );
    });

    // Select whole visible row (columns id + title, secret_col hidden) and run `grid-cmd`.
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(RunPluginCommand {
                plugin_id: "slice2-demo".into(),
                command_id: "grid-cmd".into(),
            }),
            cx,
        );
    })
    .unwrap();
    wait_until(cx, "grid.read response recorded", |cx| {
        cx.update(|cx| !PluginHost::global(cx).read(cx).responses().is_empty())
    });

    cx.update(|cx| {
        let host = PluginHost::global(cx).read(cx);
        let resp = &host.responses()[0];
        let val = naviduck_plugin::bridge::host_value_to_json(&resp.payload);
        let text = serde_json::to_string(&val).unwrap();
        assert!(
            !text.contains("secret_col") && !text.contains("CLASSIFIED"),
            "grid.read leaked hidden column! {text}"
        );
        assert!(
            text.contains("Visible Row") && text.contains("\"title\""),
            "expected visible selection values in {text}"
        );
    });

    // 4. Open QueryEditor -> query.context enabled -> editor.write inserts undoable text without running.
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&main_view.focus_handle(cx), cx);
        window.dispatch_action(Box::new(NewQuery), cx);
    })
    .unwrap();
    cx.run_until_parked();

    wait_until(cx, "active query editor mounted", |cx| {
        cx.update_window(main, |_, window, cx| {
            window.render_frame(cx);
            naviduck_query::active_editor(cx).is_some()
        })
        .unwrap()
    });

    cx.update(|cx| {
        assert!(plugin_menu_items("query.context", cx)[0].enabled);
    });

    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&main_view.focus_handle(cx), cx);
        window.dispatch_action(
            Box::new(RunPluginCommand {
                plugin_id: "slice2-demo".into(),
                command_id: "query-cmd".into(),
            }),
            cx,
        );
    })
    .unwrap();

    wait_until(cx, "query-cmd responds", |cx| {
        cx.update(|cx| PluginHost::global(cx).read(cx).responses().len() >= 2)
    });
    cx.update(|cx| {
        let resp = &PluginHost::global(cx).read(cx).responses()[1];
        let val = naviduck_plugin::bridge::host_value_to_json(&resp.payload);
        assert_eq!(val["inserted"], true, "expected insert_text ok: {val}");
        let text = naviduck_query::active_editor(cx).unwrap().read(cx).text(cx);
        assert!(
            text.contains("-- plugin-tag"),
            "editor text missing inserted snippet: `{text}`"
        );
    });

    // Verify Undo reverts the plugin insertion cleanly.
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.press("secondary-z", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let text = naviduck_query::active_editor(cx).unwrap().read(cx).text(cx);
        assert!(
            !text.contains("-- plugin-tag"),
            "Undo should revert editor.write insertion cleanly, got `{text}`"
        );
    });

    // 5. Disabling plugin clears commands from CommandRegistry and all menu projection anchors.
    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.disable_plugin("slice2-demo", cx));
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(
            cx.global::<CommandRegistry>()
                .get("slice2-demo/tools-cmd")
                .is_none()
        );
        assert!(plugin_menu_items("tools", cx).is_empty());
        assert!(plugin_menu_items("grid.context", cx).is_empty());
        assert!(plugin_menu_items("query.context", cx).is_empty());
        assert!(plugin_menu_items("navigator.connection", cx).is_empty());
        naviduck_plugin::shutdown_all(cx);
    });

    let _ = std::fs::remove_dir_all(&home);
}
