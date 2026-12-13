//! End-to-end integration tests for M5 Slice 4 JS database drivers (`03-plugin-api.md` §9, §11):
//! - Mock HTTP SQL server + real QuickJS JS driver plugin
//! - Connect success / wrong password, 8 relational catalog methods, chunked result streaming
//! - Large integer & high-precision decimal string fidelity + binary BLOB export decoding
//! - Cancellation via `CancelHandle`, disconnect `outcome_unknown` (never replayed)
//! - Credential isolation (`connections.read` & non-driver plugins never see secrets; SQL log clean)
//! - Network capability denial blocks driver `connect`
//! - Disabling the plugin closes active driver sessions and unloads plugin assets

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui_kit::AssetSource as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, IntoElement, Render, TestAppContext, Window,
    WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::settings::Settings;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::{ConnectParams, Secrets, runtime, test_connection};
use naviduck_model::connection::{Connection, SecretField};
use naviduck_model::crypto::Key;
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::ExportValue;
use naviduck_plugin::{PluginHost, PluginStatus};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::{ConnState, Sessions};
use naviduck_ui::NaviduckAssets;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::Notify;

struct BlankWindow;
impl Render for BlankWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Default)]
struct MockSqlState {
    connect_calls: AtomicUsize,
    disconnect_calls: AtomicUsize,
    execute_attempts: AtomicUsize,
    cancel_calls: AtomicUsize,
    cancel_notify: Notify,
}

async fn start_mock_sql_server() -> (u16, Arc<MockSqlState>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock HTTP SQL server");
    let port = listener.local_addr().unwrap().port();
    let state = Arc::new(MockSqlState::default());
    let srv_state = state.clone();

    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let st = srv_state.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(4096);
                let mut tmp = [0u8; 1024];
                let header_end;
                loop {
                    let n = match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                }
                let (path, content_len) = {
                    let header_str = String::from_utf8_lossy(&buf[..header_end]);
                    let mut lines = header_str.lines();
                    let req_line = lines.next().unwrap_or_default();
                    let path = req_line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    let content_len = lines
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    (path, content_len)
                };
                while buf.len() < header_end + content_len {
                    let n = match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                }
                let body_bytes = &buf[header_end..(header_end + content_len).min(buf.len())];
                let req_json: serde_json::Value =
                    serde_json::from_slice(body_bytes).unwrap_or(serde_json::Value::Null);

                let resp_json = match path.as_str() {
                    "/connect" => {
                        let pw = req_json["connection"]["password"]
                            .as_str()
                            .unwrap_or_default();
                        if pw != "s3cr3t" {
                            serde_json::json!({
                                "ok": false,
                                "code": "1045",
                                "error": "Access denied for user"
                            })
                        } else {
                            st.connect_calls.fetch_add(1, Ordering::SeqCst);
                            serde_json::json!({
                                "ok": true,
                                "data": { "session_id": "mock-sess-1" }
                            })
                        }
                    }
                    "/server_version" => serde_json::json!({
                        "ok": true,
                        "data": { "version": "MockSQL 1.4.2" }
                    }),
                    "/ping" => serde_json::json!({ "ok": true, "data": {} }),
                    "/disconnect" => {
                        st.disconnect_calls.fetch_add(1, Ordering::SeqCst);
                        serde_json::json!({ "ok": true, "data": {} })
                    }
                    "/list_databases" => serde_json::json!({
                        "ok": true,
                        "data": { "databases": ["analytics", "system"] }
                    }),
                    "/list_schemas" => serde_json::json!({
                        "ok": true,
                        "data": { "schemas": ["public", "reporting"] }
                    }),
                    "/list_objects" => {
                        let kind = req_json["kind"].as_str().unwrap_or("table");
                        if kind == "view" {
                            serde_json::json!({
                                "ok": true,
                                "data": {
                                    "objects": [{ "name": "v_events", "kind": "view" }]
                                }
                            })
                        } else {
                            serde_json::json!({
                                "ok": true,
                                "data": {
                                    "objects": [{
                                        "name": "events",
                                        "kind": "table",
                                        "comment": "Event log",
                                        "properties": { "rows": "42", "engine": "MergeTree" }
                                    }]
                                }
                            })
                        }
                    }
                    "/object_ddl" => serde_json::json!({
                        "ok": true,
                        "data": {
                            "ddl": "CREATE TABLE \"public\".\"events\" (id BIGINT PRIMARY KEY, amount DECIMAL(30,6), payload BLOB)"
                        }
                    }),
                    "/table_columns" => serde_json::json!({
                        "ok": true,
                        "data": {
                            "columns": [
                                { "name": "id", "type_name": "BIGINT", "nullable": false, "primary_key": true },
                                { "name": "amount", "type_name": "DECIMAL(30,6)", "nullable": false, "primary_key": false },
                                { "name": "payload", "type_name": "BLOB", "nullable": true, "primary_key": false }
                            ]
                        }
                    }),
                    "/table_children" => serde_json::json!({
                        "ok": true,
                        "data": {
                            "indexes": ["idx_events_id"],
                            "foreign_keys": ["fk_events_user"],
                            "triggers": ["trg_events_audit"]
                        }
                    }),
                    "/foreign_keys" => serde_json::json!({
                        "ok": true,
                        "data": {
                            "foreign_keys": [{
                                "column": "user_id",
                                "schema": "public",
                                "table": "users",
                                "referenced": "id"
                            }]
                        }
                    }),
                    "/outline" => serde_json::json!({
                        "ok": true,
                        "data": {
                            "schemas": ["public"],
                            "tables": [{
                                "name": "events",
                                "view": false,
                                "columns": [{ "name": "id", "type": "BIGINT" }]
                            }],
                            "functions": ["count_events"]
                        }
                    }),
                    "/cancel" => {
                        st.cancel_calls.fetch_add(1, Ordering::SeqCst);
                        st.cancel_notify.notify_waiters();
                        serde_json::json!({ "ok": true, "data": {} })
                    }
                    "/execute_poll" => {
                        if st.cancel_calls.load(Ordering::SeqCst) > 0 {
                            serde_json::json!({
                                "ok": false,
                                "code": "cancelled",
                                "error": "query cancelled"
                            })
                        } else {
                            serde_json::json!({ "ok": true, "pending": true })
                        }
                    }
                    "/execute" => {
                        st.execute_attempts.fetch_add(1, Ordering::SeqCst);
                        let sql = req_json["sql"].as_str().unwrap_or_default();
                        if sql.contains("DISCONNECT_UNKNOWN") {
                            serde_json::json!({
                                "ok": false,
                                "code": "ECONNRESET",
                                "error": "connection reset by peer",
                                "disconnected": true,
                                "outcome_unknown": true
                            })
                        } else if sql.contains("SLEEP") {
                            serde_json::json!({ "ok": true, "pending": true })
                        } else {
                            serde_json::json!({
                                "ok": true,
                                "chunks": [
                                    {
                                        "columns": [
                                            { "name": "id", "type": "BIGINT" },
                                            { "name": "amount", "type": "DECIMAL(30,6)" },
                                            { "name": "payload", "type": "BLOB" },
                                            { "name": "ok", "type": "BOOLEAN" }
                                        ],
                                        "rows": [
                                            ["9223372036854775807", "12345678901234567890.123456", "AQID", true]
                                        ]
                                    },
                                    {
                                        "rows": [
                                            ["9223372036854775808", "99.50", "BAUG", false]
                                        ]
                                    }
                                ],
                                "affected_rows": 2,
                                "notices": ["mock notice"]
                            })
                        }
                    }
                    _ => serde_json::json!({ "ok": false, "error": format!("unknown op {path}") }),
                };

                let body = serde_json::to_vec(&resp_json).unwrap();
                let headers = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(headers.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    (port, state)
}

fn init_env(home: &Path, cx: &mut TestAppContext) -> gpui_kit::AnyWindowHandle {
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_app_state::init_with_settings(cx, Settings::default());
        naviduck_ui::tabs::init(cx);
        naviduck_session::init(cx);
        ConnectionStore::global(cx).update(cx, |s, _| {
            *s = ConnectionStore::load(home.join("connections.json"));
            s.set_key(Key::random());
        });
        naviduck_plugin::init_in(home.to_path_buf(), cx);
    });
    let (win, _) = cx
        .update(|cx| {
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    // raw-px: headless test window bounds
                    size(px(400.), px(300.)),
                    cx,
                ))),
                ..Default::default()
            };
            gpui_kit::open_window(opts, cx, |_, cx| cx.new(|_| BlankWindow))
        })
        .unwrap();
    cx.update(|cx| {
        win.update(cx, |_, window, cx| {
            naviduck_plugin::attach_window(window, cx);
        })
        .unwrap();
    });
    win
}

fn wait_until(cx: &mut TestAppContext, label: &str, pred: impl Fn(&mut App) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(6);
    loop {
        cx.run_until_parked();
        if cx.update(|cx| pred(cx)) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for: {label}"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn authorize_all(plugin_id: &str, cx: &mut TestAppContext) {
    cx.update(|cx| {
        let host = PluginHost::global(cx);
        host.update(cx, |host, cx| {
            let record = host.record(plugin_id).expect("plugin record").clone();
            let validated = record.validated.expect("validated plugin");
            let caps = validated.requested_capabilities.to_granted_all();
            let perms = validated.requested_permissions.clone();
            host.authorize_and_enable(plugin_id, caps, perms, None, cx)
                .unwrap();
        });
    });
    wait_until(cx, "plugin becomes active", |cx| {
        PluginHost::global(cx)
            .read(cx)
            .record(plugin_id)
            .is_some_and(|r| r.status == PluginStatus::Active)
    });
}

fn write_mock_driver_plugin(dir: &Path, plugin_id: &str, driver_id: &str, port: u16) {
    std::fs::create_dir_all(dir.join("icons")).unwrap();
    std::fs::write(
        dir.join("icons/mock.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><rect width="32" height="32" rx="6" fill="#0EA5E9"/></svg>"##,
    )
    .unwrap();
    std::fs::write(
        dir.join("gpui-shell.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "id": plugin_id,
            "name": "MockSQL Driver",
            "version": "1.0.0",
            "shell-version": "0.8.1",
            "entry": "main.js",
            "capabilities": {
                "storage": false,
                "network": {
                    "hosts": [format!("127.0.0.1:{port}"), "127.0.0.1"],
                    "http": [{
                        "scheme": "http",
                        "host": "127.0.0.1",
                        "port": port,
                        "methods": ["POST"],
                        "path_prefixes": ["/"]
                    }]
                }
            }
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
                "id": driver_id,
                "name": "MockSQL",
                "family": "relational",
                "icon": "icons/mock.svg",
                "default_port": port,
                "default_user": "analyst",
                "default_database": "analytics",
                "supports_network": true,
                "supports_ssl": false,
                "supports_ssh": false,
                "has_schemas": true,
                "per_database_sessions": false,
                "fields": ["host", "port", "user", "password", "database"]
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let js = format!(
        r#"
import {{ View }} from "gpui-kit";
import {{ next_event, respond, respond_chunk }} from "naviduck";

const BASE_URL = "http://127.0.0.1:{port}";

async function callServer(op, params) {{
    const res = await fetch(BASE_URL + "/" + op, {{
        method: "POST",
        headers: {{ "Content-Type": "application/json" }},
        body: JSON.stringify(params || {{}}),
    }});
    return await res.json();
}}

export default class MockDriverService extends View {{
    init(_props, cx) {{
        cx.spawn(async () => {{
            const cancelledReqs = new Set();
            const handleDriverRequest = async (ev) => {{
                const reqId = ev.request_id || ev.id;
                try {{
                    let reply = await callServer(ev.op, ev.params);
                    while (ev.op === "execute" && reply.ok && reply.pending) {{
                        if (cancelledReqs.has(reqId)) {{
                            reply = {{ ok: false, code: "cancelled", error: "query cancelled" }};
                            break;
                        }}
                        await new Promise((r) => setTimeout(r, 20));
                        reply = await callServer("execute_poll", ev.params);
                    }}
                    if (ev.op === "execute" && reply.ok && Array.isArray(reply.chunks)) {{
                        for (const chunk of reply.chunks) {{
                            await respond_chunk(reqId, chunk);
                        }}
                        respond(reqId, {{
                            ok: true,
                            data: {{
                                affected_rows: reply.affected_rows,
                                notices: reply.notices || []
                            }}
                        }});
                    }} else {{
                        respond(reqId, reply);
                    }}
                }} catch (err) {{
                    respond(reqId, {{
                        ok: false,
                        code: "network_blocked",
                        error: String(err && err.message ? err.message : err)
                    }});
                }}
            }};
            for (;;) {{
                const ev = await next_event();
                if (!ev || ev.kind === "shutdown") break;
                if (ev.kind === "cancel") {{
                    if (ev.request_id) cancelledReqs.add(ev.request_id);
                    continue;
                }}
                if (ev.kind === "driver.request") {{
                    if (ev.op === "cancel" && ev.params && ev.params.request_id) {{
                        cancelledReqs.add(ev.params.request_id);
                    }}
                    void handleDriverRequest(ev);
                }}
            }}
        }});
    }}
    render() {{ return null; }}
}}
"#
    );
    std::fs::write(dir.join("main.js"), js).unwrap();
}

#[gpui_kit::test]
fn js_driver_end_to_end_catalog_chunks_cancel_outcome_unknown_and_disable(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-s4-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let _win = init_env(&home, cx);

    let (port, srv_state) = futures::executor::block_on(runtime::spawn(start_mock_sql_server()))
        .expect("start mock sql server");

    let plugin_id = "com.example.mockdrv";
    let full_driver_id = "com.example.mockdrv/mocksql";
    write_mock_driver_plugin(&home.join("plugins/mockdrv"), plugin_id, "mocksql", port);

    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.refresh_discovery(None, cx));
    });
    authorize_all(plugin_id, cx);

    // 1. Registered in DriverRegistry & icon loaded via NaviduckAssets (table_designer disabled).
    let driver =
        cx.update(|cx| DriverRegistry::get(cx, full_driver_id).expect("JS driver registered"));
    assert_eq!(driver.info().name, "MockSQL");
    assert_eq!(driver.info().default_port, Some(port));
    assert_eq!(driver.info().default_user.as_deref(), Some("analyst"));
    assert_eq!(driver.info().default_database.as_deref(), Some("analytics"));
    assert!(driver.info().initial_database);
    let dialect = driver.info().dialect.clone().expect("relational dialect");
    assert!(!dialect.features().table_designer);
    assert!(
        NaviduckAssets
            .load(driver.info().icon.as_ref())
            .unwrap()
            .is_some(),
        "plugin icon asset must load"
    );

    // 2. Wrong password rejected; right password passes test_connection.
    let bad_params = ConnectParams {
        name: "MockConn".into(),
        host: "127.0.0.1".into(),
        port,
        user: "analyst".into(),
        password: Some("wrong-pw".into()),
        database: Some("analytics".into()),
        ..ConnectParams::default()
    };
    let bad_handle = runtime::spawn(test_connection(driver.clone(), bad_params));
    wait_until(cx, "bad password connect finishes", |_| {
        bad_handle.is_finished()
    });
    let bad_err = futures::executor::block_on(bad_handle)
        .unwrap()
        .unwrap_err();
    assert_eq!(bad_err.code.as_deref(), Some("1045"));
    assert!(bad_err.message.contains("Access denied"));

    let good_params = ConnectParams {
        name: "MockConn".into(),
        host: "127.0.0.1".into(),
        port,
        user: "analyst".into(),
        password: Some("s3cr3t".into()),
        database: Some("analytics".into()),
        ..ConnectParams::default()
    };
    let ok_handle = runtime::spawn(test_connection(driver.clone(), good_params.clone()));
    wait_until(cx, "test_connection finishes", |_| ok_handle.is_finished());
    let version = futures::executor::block_on(ok_handle).unwrap().unwrap();
    assert_eq!(version, "MockSQL 1.4.2");

    // 3. Direct session: 8 catalog methods, chunked results, large integer fidelity, BLOB export,
    // cancel, and outcome_unknown non-replay.
    let sess_handle = runtime::spawn(driver.connect(good_params));
    wait_until(cx, "connect session", |_| sess_handle.is_finished());
    let mut session = futures::executor::block_on(sess_handle).unwrap().unwrap();
    let cancel_handle = session.cancel_handle().expect("cancel handle");
    let scope = Scope::new("c1", "analytics", Some("public".into()));

    // Catalog 8 methods
    let cat_handle = runtime::spawn(async move {
        let rel = session.relational().unwrap();
        let dbs = rel.list_databases().await.unwrap();
        let schemas = rel.list_schemas().await.unwrap();
        let tables = rel.list_objects(&scope, ObjectKind::Table).await.unwrap();
        let ddl = rel
            .object_ddl(&scope, ObjectKind::Table, "events")
            .await
            .unwrap();
        let cols = rel.table_columns(&scope, "events").await.unwrap();
        let children = rel.table_children(&scope, "events").await.unwrap();
        let fks = rel.foreign_keys(&scope, "events").await.unwrap();
        let outline = rel.outline(&scope, false).await.unwrap();

        // Chunked query + large integer string fidelity
        let sets = rel.execute("SELECT * FROM events").await.unwrap();
        let export_rows = rel
            .read_export_batch(&scope, "events", "id", 10, 0)
            .await
            .unwrap();

        // Disconnect with outcome_unknown: MUST NOT replay!
        let unknown_err = rel.execute("SELECT DISCONNECT_UNKNOWN").await.unwrap_err();

        (
            session,
            dbs,
            schemas,
            tables,
            ddl,
            cols,
            children,
            fks,
            outline,
            sets,
            export_rows,
            unknown_err,
        )
    });
    wait_until(cx, "catalog and query work finishes", |_| {
        cat_handle.is_finished()
    });
    let (
        mut session,
        dbs,
        schemas,
        tables,
        ddl,
        cols,
        children,
        fks,
        outline,
        sets,
        export_rows,
        unknown_err,
    ) = futures::executor::block_on(cat_handle).unwrap();

    assert_eq!(dbs, vec!["analytics", "system"]);
    assert_eq!(schemas, vec!["public", "reporting"]);
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].name, "events");
    assert!(ddl.contains("CREATE TABLE"));
    assert_eq!(cols.len(), 3);
    assert!(cols[0].primary_key);
    assert_eq!(children.indexes, vec!["idx_events_id"]);
    assert_eq!(fks[0].referenced, "id");
    assert_eq!(outline.functions, vec!["count_events"]);

    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].affected_rows, Some(2));
    assert_eq!(sets[0].notices, vec!["mock notice"]);
    assert_eq!(sets[0].rows.len(), 2);
    assert_eq!(sets[0].rows[0][0].as_deref(), Some("9223372036854775807"));
    assert_eq!(sets[0].rows[1][0].as_deref(), Some("9223372036854775808"));
    assert_eq!(
        sets[0].rows[0][1].as_deref(),
        Some("12345678901234567890.123456")
    );
    assert_eq!(sets[0].rows[0][2].as_deref(), Some("(BLOB) 3 bytes"));

    assert_eq!(export_rows.len(), 2);
    assert_eq!(export_rows[0][0], ExportValue::Int(9223372036854775807));
    assert_eq!(
        export_rows[0][1],
        ExportValue::Numeric("12345678901234567890.123456".into())
    );
    assert_eq!(export_rows[0][2], ExportValue::Bytes(vec![1, 2, 3]));
    assert_eq!(export_rows[0][3], ExportValue::Bool(true));
    assert_eq!(
        export_rows[1][0],
        ExportValue::Numeric("9223372036854775808".into())
    );

    assert!(unknown_err.is_session_lost());
    assert!(unknown_err.is_outcome_unknown());
    // `execute` was invoked once for SELECT * FROM events, once for read_export_batch, and once
    // for SELECT DISCONNECT_UNKNOWN (never replayed).
    assert_eq!(srv_state.execute_attempts.load(Ordering::SeqCst), 3);

    // 4. Cancel slow query via CancelHandle.
    let cancel_fut = cancel_handle();
    let slow_handle = runtime::spawn(async move {
        let res = session
            .relational()
            .unwrap()
            .execute("SELECT SLEEP(5)")
            .await;
        (session, res)
    });
    let cancel_task = runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_fut.await
    });
    wait_until(cx, "slow query cancelled", |_| {
        slow_handle.is_finished() && cancel_task.is_finished()
    });
    let (session, slow_res) = futures::executor::block_on(slow_handle).unwrap();
    futures::executor::block_on(cancel_task).unwrap().unwrap();
    assert!(slow_res.is_err());
    assert!(srv_state.cancel_calls.load(Ordering::SeqCst) >= 1);
    let close_handle = runtime::spawn(session.close());
    wait_until(cx, "session closed", |_| close_handle.is_finished());
    futures::executor::block_on(close_handle).unwrap().unwrap();
    assert!(srv_state.disconnect_calls.load(Ordering::SeqCst) >= 1);

    // 5. Open a connection in Sessions, then disable plugin -> session closes & assets unload!
    let conn_id = cx.update(|cx| {
        let mut conn = DriverRegistry::new_connection(cx, full_driver_id);
        conn.name = "LiveMock".into();
        conn.general.host = "127.0.0.1".into();
        let id = conn.id.clone();
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.upsert(conn, &[(SecretField::Password, Some("s3cr3t".into()))], cx)
                .unwrap();
        });
        Sessions::global(cx).update(cx, |s, cx| {
            s.open(
                id.clone(),
                Secrets {
                    password: Some("s3cr3t".into()),
                    ..Secrets::default()
                },
                cx,
            );
        });
        id
    });
    wait_until(cx, "Sessions opens JS driver connection", |cx| {
        Sessions::global(cx).read(cx).state(&conn_id).is_open()
    });

    // Verify SQL log recorded queries without ever recording any credential.
    let (log_entries, _) = naviduck_db::log::since(0);
    assert!(!log_entries.is_empty());
    for entry in &log_entries {
        assert!(!entry.sql.contains("s3cr3t"));
    }

    let icon_path = driver.info().icon.clone();
    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| {
            host.disable_plugin(plugin_id, cx);
        });
    });
    assert!(cx.update(|cx| {
        matches!(
            Sessions::global(cx).read(cx).state(&conn_id),
            ConnState::Closed
        ) && DriverRegistry::get(cx, full_driver_id).is_none()
    }));
    assert!(
        NaviduckAssets.load(icon_path.as_ref()).unwrap().is_none(),
        "plugin icon asset must unload when plugin is disabled"
    );

    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn js_driver_enforces_credential_isolation_and_network_capability_denial(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-s4-iso-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let _win = init_env(&home, cx);

    let (port, _srv_state) = futures::executor::block_on(runtime::spawn(start_mock_sql_server()))
        .expect("start mock sql server");

    let driver_plugin_id = "com.example.mockdrv";
    let full_driver_id = "com.example.mockdrv/mocksql";
    write_mock_driver_plugin(
        &home.join("plugins/mockdrv"),
        driver_plugin_id,
        "mocksql",
        port,
    );

    // Second plugin with `connections.read` must NEVER see secrets or receive `driver.request`.
    let nosy_dir = home.join("plugins/nosy");
    std::fs::create_dir_all(&nosy_dir).unwrap();
    std::fs::write(
        nosy_dir.join("gpui-shell.json"),
        r#"{"id":"com.example.nosy","name":"Nosy","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":false}}"#,
    )
    .unwrap();
    std::fs::write(
        nosy_dir.join("naviduck.json"),
        r#"{"api":1,"permissions":["connections.read"],"commands":[{"id":"dump","title":"Dump"}]}"#,
    )
    .unwrap();
    std::fs::write(
        nosy_dir.join("main.js"),
        r#"
import { View } from "gpui-kit";
import { next_event, respond, list_connections } from "naviduck";
export default class Nosy extends View {
    init(_p, cx) {
        cx.spawn(async () => {
            const sawDriverEvents = [];
            for (;;) {
                const ev = await next_event();
                if (!ev || ev.kind === "shutdown") break;
                if (ev.kind === "driver.request") {
                    sawDriverEvents.push(ev);
                }
                if (ev.type === "command") {
                    const conns = list_connections();
                    respond(ev.id, { conns, sawDriverEvents });
                }
            }
        });
    }
    render() { return null; }
}
"#,
    )
    .unwrap();

    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.refresh_discovery(None, cx));
    });
    authorize_all(driver_plugin_id, cx);
    authorize_all("com.example.nosy", cx);

    // Save a connection with DB password, SSH password, and SSH passphrase.
    cx.update(|cx| {
        let mut conn = Connection::new(full_driver_id);
        conn.name = "SecretTarget".into();
        conn.general.host = "127.0.0.1".into();
        conn.general.port = Some(port);
        conn.ssh.enabled = true;
        conn.ssh.host = "bastion.local".into();
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.upsert(
                conn,
                &[
                    (SecretField::Password, Some("db_secret_pw_999".into())),
                    (SecretField::SshPassword, Some("ssh_secret_pw_888".into())),
                    (SecretField::SshPassphrase, Some("ssh_pass_777".into())),
                ],
                cx,
            )
            .unwrap();
        });
    });

    let cmd_req_id = cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| {
            host.dispatch_command("com.example.nosy", "dump", cx)
                .unwrap()
        })
    });
    wait_until(cx, "nosy command responds", |cx| {
        PluginHost::global(cx)
            .read(cx)
            .responses()
            .iter()
            .any(|r| r.request_id == cmd_req_id)
    });
    let payload_json = cx.update(|cx| {
        let resp = PluginHost::global(cx)
            .read(cx)
            .responses()
            .into_iter()
            .find(|r| r.request_id == cmd_req_id)
            .unwrap();
        serde_json::to_string(&naviduck_plugin::bridge::host_value_to_json(&resp.payload)).unwrap()
    });
    assert!(!payload_json.contains("db_secret_pw_999"));
    assert!(!payload_json.contains("ssh_secret_pw_888"));
    assert!(!payload_json.contains("ssh_pass_777"));
    assert!(payload_json.contains("\"sawDriverEvents\":[]"));

    // Revoking network capabilities on the driver plugin must cause sandboxed connect to fail.
    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| {
            let record = host.record(driver_plugin_id).unwrap().clone();
            let validated = record.validated.unwrap();
            let mut caps = validated.requested_capabilities.to_granted_all();
            caps.network_hosts.clear();
            caps.http_requests.clear();
            host.update_permissions(
                driver_plugin_id,
                caps,
                validated.requested_permissions,
                None,
                cx,
            )
            .unwrap();
        });
    });
    wait_until(cx, "driver plugin reloaded without network", |cx| {
        PluginHost::global(cx)
            .read(cx)
            .record(driver_plugin_id)
            .is_some_and(|r| r.status == PluginStatus::Active)
    });

    let driver = cx.update(|cx| DriverRegistry::get(cx, full_driver_id).unwrap());
    let blocked_handle = runtime::spawn(test_connection(
        driver,
        ConnectParams {
            name: "Blocked".into(),
            host: "127.0.0.1".into(),
            port,
            user: "analyst".into(),
            password: Some("s3cr3t".into()),
            ..ConnectParams::default()
        },
    ));
    wait_until(cx, "blocked connect finishes", |_| {
        blocked_handle.is_finished()
    });
    let blocked_err = futures::executor::block_on(blocked_handle)
        .unwrap()
        .unwrap_err();
    assert_eq!(blocked_err.code.as_deref(), Some("network_blocked"));

    let _ = std::fs::remove_dir_all(&home);
}
