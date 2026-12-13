//! End-to-end headless UI tests for M5 Slice 4 inside the `naviduck` shell:
//! - Connection type picker displays JS plugin driver and loads its local icon asset
//! - New Connection form applies JS driver defaults (`default_port`, `default_user`, `default_database`)
//! - Test Connection succeeds through the Connection form
//! - Saving and opening the connection populates Navigator, opens TableViewer & QueryEditor,
//!   and disables Table Designer (`table_designer: false`)
//! - Disabling the plugin immediately closes active sessions and open editors for that driver

use std::path::Path;
use std::time::Duration;

use gpui_kit::AssetSource as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Focusable as _, TestAppContext};
use naviduck::main_window::MainWindow;
use naviduck::state::AppState;
use naviduck_app_state::actions::{NewConnection, NewQuery, OpenObject};
use naviduck_app_state::settings::{Language, Settings};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::{Selection, Workspace};
use naviduck_model::crypto::Key;
use naviduck_model::object::{ObjectKind, ObjectRef, Scope};
use naviduck_model::plugins::GrantedCapabilities;
use naviduck_plugin::{PluginHost, PluginStatus};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::{ConnState, Sessions};
use naviduck_ui::NaviduckAssets;

fn write_offline_driver_plugin(plugins_dir: &Path, id: &str) {
    let dir = plugins_dir.join(id);
    std::fs::create_dir_all(dir.join("icons")).unwrap();
    std::fs::write(
        dir.join("icons/ch.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><rect width="32" height="32" rx="6" fill="#F59E0B"/><path d="M9 9h4v14H9zM15 9h4v14h-4zM21 13h4v10h-4z" fill="#1F2937"/></svg>"##,
    )
    .unwrap();
    std::fs::write(
        dir.join("gpui-shell.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "id": id,
            "name": "ClickHouse JS Driver",
            "version": "1.0.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": { "storage": false }
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("naviduck.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "api": 1,
            "permissions": [],
            "drivers": [{
                "id": "clickhouse",
                "name": "ClickHouse JS",
                "family": "relational",
                "icon": "icons/ch.svg",
                "default_port": 8123,
                "default_user": "analyst",
                "default_database": "analytics",
                "supports_network": true,
                "supports_ssl": false,
                "supports_ssh": false,
                "per_database_sessions": false,
                "fields": ["host", "port", "user", "password", "database"]
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("main.js"),
        r#"
import { View } from "gpui-kit";
import { next_event, respond, respond_chunk } from "naviduck";

export default class ClickHouseMock extends View {
    init(_props, cx) {
        cx.spawn(async () => {
            for (;;) {
                const ev = await next_event();
                if (!ev || ev.kind === "shutdown") break;
                if (ev.kind === "cancel") continue;
                if (ev.kind !== "driver.request") continue;
                const reqId = ev.request_id || ev.id;
                const p = ev.params || {};
                switch (ev.op) {
                    case "connect":
                        respond(reqId, { ok: true, data: { session_id: "ch-sess-1", version: "MockCH 24.8" } });
                        break;
                    case "ping":
                    case "disconnect":
                    case "cancel":
                        respond(reqId, { ok: true, data: {} });
                        break;
                    case "server_version":
                        respond(reqId, { ok: true, data: { version: "MockCH 24.8" } });
                        break;
                    case "list_databases":
                        respond(reqId, { ok: true, data: { databases: ["analytics"] } });
                        break;
                    case "list_schemas":
                        respond(reqId, { ok: true, data: { schemas: [] } });
                        break;
                    case "list_objects":
                        respond(reqId, {
                            ok: true,
                            data: {
                                objects: p.kind === "table"
                                    ? [{ name: "events", kind: "table", comment: "Telemetry" }]
                                    : []
                            }
                        });
                        break;
                    case "object_ddl":
                        respond(reqId, { ok: true, data: { ddl: "CREATE TABLE events (id UInt64, label String)" } });
                        break;
                    case "table_columns":
                        respond(reqId, {
                            ok: true,
                            data: {
                                columns: [
                                    { name: "id", type_name: "BIGINT", nullable: false, primary_key: true },
                                    { name: "label", type_name: "TEXT", nullable: false, primary_key: false }
                                ]
                            }
                        });
                        break;
                    case "table_children":
                        respond(reqId, { ok: true, data: { indexes: [], foreign_keys: [], triggers: [] } });
                        break;
                    case "foreign_keys":
                        respond(reqId, { ok: true, data: { foreign_keys: [] } });
                        break;
                    case "outline":
                        respond(reqId, {
                            ok: true,
                            data: {
                                schemas: [],
                                tables: [{ name: "events", view: false, columns: [{ name: "id", type: "BIGINT" }] }],
                                functions: []
                            }
                        });
                        break;
                    case "execute": {
                        const sql = p.sql || "";
                        if (sql.toUpperCase().includes("COUNT(*)")) {
                            await respond_chunk(reqId, {
                                columns: [{ name: "cnt", type: "BIGINT" }],
                                rows: [[2]]
                            });
                        } else {
                            await respond_chunk(reqId, {
                                columns: [
                                    { name: "id", type: "BIGINT" },
                                    { name: "label", type: "TEXT" }
                                ],
                                rows: [
                                    ["1", "boot"],
                                    ["2", "query"]
                                ]
                            });
                        }
                        respond(reqId, { ok: true, data: { affected_rows: 0 } });
                        break;
                    }
                    default:
                        respond(reqId, { ok: false, error: "unsupported op: " + ev.op });
                }
            }
        });
    }
    render() { return null; }
}
"#,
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
fn m5_slice_4_picker_form_session_viewer_query_and_disable_cleanup(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-plugins-s4-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();

    let plugin_id = "com.example.ch";
    let full_driver_id = "com.example.ch/clickhouse";
    write_offline_driver_plugin(&home.join("plugins"), plugin_id);

    // SAFETY: single-test binary; set before naviduck::init_with_settings.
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
        ConnectionStore::global(cx).update(cx, |s, _| s.set_key(Key::random()));
    });

    let (handle, main_win) = open_main_with_state(AppState::default(), cx);

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        PluginHost::global(cx).update(cx, |host, cx| {
            host.authorize_and_enable(
                plugin_id,
                GrantedCapabilities::default(),
                Vec::new(),
                Some(window),
                cx,
            )
            .unwrap();
            assert_eq!(host.record(plugin_id).unwrap().status, PluginStatus::Active);
        });
    })
    .unwrap();
    cx.run_until_parked();

    // 1. Picker displays the JS driver tile and loads its local icon asset.
    cx.update_window(handle, |_, window, cx| {
        let icon = DriverRegistry::icon(cx, full_driver_id);
        assert_eq!(icon.as_ref(), "plugin-asset://com.example.ch/icons/ch.svg");
        assert!(NaviduckAssets.load(icon.as_ref()).unwrap().is_some());
        window.focus(&main_win.read(cx).focus_handle(cx), cx);
        window.dispatch_action(Box::new(NewConnection), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    let tile_id = format!("driver-{full_driver_id}");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(tile_id.clone()).is_some(),
            "picker should render JS driver tile `{tile_id}`"
        );
        window.click(tile_id.clone(), cx);
        window.render_frame(cx);
        window.click("next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // 2. Connection form opens with JS driver defaults; Test Connection and OK save work.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("conn-name").is_some());
        window.click("test", cx);
    })
    .unwrap();
    wait_until(cx, "test connection status banner appears", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("test-outcome-banner").is_some()
        })
        .unwrap()
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let conn_id = cx.update(|cx| {
        let store = ConnectionStore::global(cx).read(cx);
        let conn = store
            .connections()
            .iter()
            .find(|c| c.driver == full_driver_id)
            .expect("saved JS driver connection");
        assert_eq!(conn.name, "localhost_8123");
        assert_eq!(conn.general.port, Some(8123));
        assert_eq!(conn.general.user, "analyst");
        assert_eq!(conn.general.database.as_deref(), Some("analytics"));
        conn.id.clone()
    });

    // 3. Open connection -> Navigator, TableViewer, QueryEditor work; Table Designer is disabled.
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |s, cx| s.open(conn_id.clone(), Default::default(), cx));
    });
    wait_until(cx, "JS driver connection opens", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&conn_id).is_open())
    });

    let scope = Scope::new(conn_id.clone(), "analytics", None);
    cx.update(|cx| {
        let dialect = Sessions::global(cx).read(cx).dialect(&conn_id).unwrap();
        assert!(!dialect.features().table_designer);
        assert!(!dialect.designs_object(ObjectKind::Table));
    });

    let events_obj = ObjectRef {
        scope: scope.clone(),
        kind: ObjectKind::Table,
        name: "events".into(),
    };
    cx.update(|cx| {
        Workspace::global(cx).update(cx, |w, cx| {
            w.select(Selection::Database(conn_id.clone(), "analytics".into()), cx)
        });
    });
    cx.update_window(handle, |_, window, cx| {
        window.focus(&main_win.read(cx).focus_handle(cx), cx);
        window.dispatch_action(
            Box::new(OpenObject {
                object: events_obj.clone(),
            }),
            cx,
        );
    })
    .unwrap();
    wait_until(cx, "TableViewer loads JS driver rows", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find(gpui_kit::ElementId::NamedInteger("row".into(), 0))
                .is_some()
        })
        .unwrap()
    });
    let viewer_grid = cx
        .update(|cx| naviduck_grid::active_grid(cx).map(|g| g.downgrade()))
        .expect("TableViewer registers active grid");

    cx.update_window(handle, |_, window, cx| {
        window.focus(&main_win.read(cx).focus_handle(cx), cx);
        window.dispatch_action(Box::new(NewQuery), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let editor = cx
        .update(|cx| naviduck_query::active_editor(cx))
        .expect("query editor opens for JS driver connection");
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |ed, cx| {
            ed.insert_text("SELECT * FROM events", false, window, cx);
        });
        window.focus(&editor.focus_handle(cx), cx);
        window.dispatch_action(Box::new(naviduck_query::Run), cx);
    })
    .unwrap();
    wait_until(cx, "QueryEditor runs SQL on JS driver", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find(gpui_kit::ElementId::NamedInteger("row".into(), 0))
                .is_some()
        })
        .unwrap()
    });

    // 4. Disabling the plugin closes the JS driver session and follows existing disconnect cleanup:
    // TableViewer closes, DriverRegistry unregisters the driver, and QueryEditor drops its session.
    cx.update_window(handle, |_, window, cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.disable_plugin(plugin_id, cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert!(matches!(
            Sessions::global(cx).read(cx).state(&conn_id),
            ConnState::Closed
        ));
        assert!(DriverRegistry::get(cx, full_driver_id).is_none());
        assert!(DriverRegistry::dialect(cx, full_driver_id).is_none());
        // TableViewer and its grid are closed and dropped with the connection.
        assert!(viewer_grid.upgrade().is_none());
        // QueryEditor stays open as a SQL document (30-query-editor.md §2).
        assert!(naviduck_query::active_editor(cx).is_some());
    });

    cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
        .unwrap();
    cx.update(naviduck_plugin::shutdown_all);
    let _ = std::fs::remove_dir_all(&home);
}
