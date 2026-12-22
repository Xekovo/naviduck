//! Integration tests for M5 Slice 2 domain APIs (`connections.read`, `query.execute`),
//! SQL audit log tagging (`plugin:<id>`), disconnect `outcome_unknown` (never replayed),
//! cancellation on plugin disable/unload, and `FormatRegistry` streaming export/import bridge.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use gpui_kit::{
    App, AppContext as _, Bounds, Context, IntoElement, Render, TestAppContext, Window,
    WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::registry::{FormatRegistry, Source};
use naviduck_app_state::settings::Settings;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::driver::{
    CancelHandle, DbError, DbResult, Driver, DriverInfo, Relational, ResultSet, Session,
};
use naviduck_db::{BoxFuture, ConnectParams, Secrets};
use naviduck_model::connection::{Connection, SecretField};
use naviduck_model::crypto::Key;
use naviduck_model::transfer::{
    CancelFlag, ExportColumn, ExportColumnKind, ExportDataset, ExportValue, FormatOptions,
};
use naviduck_plugin::{PluginHost, PluginStatus};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::Sessions;

struct BlankWindow;
impl Render for BlankWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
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
    let bounds = cx.update(|cx| {
        Bounds::centered(
            None,
            // raw-px: headless test window bounds
            size(px(400.), px(300.)),
            cx,
        )
    });
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let (win, _) = naviduck_test_support::open_window(cx, opts, |_, cx| cx.new(|_| BlankWindow));
    cx.update(|cx| {
        win.update(cx, |_, window, cx| {
            naviduck_plugin::attach_window(window, cx);
        })
        .unwrap();
    });
    win
}

fn write_plugin(dir: &Path, shell_json: &str, navi_json: &str, js: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("gpui-shell.json"), shell_json).unwrap();
    std::fs::write(dir.join("naviduck.json"), navi_json).unwrap();
    std::fs::write(dir.join("main.js"), js).unwrap();
}

fn wait_until(cx: &mut TestAppContext, label: &str, pred: impl Fn(&mut App) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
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

fn authorize_all(home: &Path, plugin_id: &str, cx: &mut TestAppContext) {
    let _ = home;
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

#[gpui_kit::test]
fn connections_read_enforces_permission_and_redacts_secrets(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-s2-conns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let _win = init_env(&home, cx);

    cx.update(|cx| {
        let store = ConnectionStore::global(cx);
        store.update(cx, |s, cx| {
            let mut pg = Connection::new("postgres");
            pg.name = "Prod PG".into();
            pg.general.host = "db.internal".into();
            pg.general.port = Some(5433);
            pg.general.user = "alice".into();
            pg.general.database = Some("app".into());
            pg.ssh.enabled = true;
            pg.ssh.host = "bastion.internal".into();
            pg.advanced.params = "sslmode=require password=super_secret_param".into();
            s.upsert(
                pg,
                &[
                    (SecretField::Password, Some("top_secret_db_pw".into())),
                    (SecretField::SshPassword, Some("top_secret_ssh_pw".into())),
                    (SecretField::SshPassphrase, Some("top_secret_key_pw".into())),
                ],
                cx,
            )
            .unwrap();

            let mut lite = Connection::new("sqlite");
            lite.name = "Local File".into();
            lite.general.file = Some("/Users/private/secret.sqlite".into());
            s.upsert(lite, &[], cx).unwrap();
        });
    });

    // 1. Plugin WITHOUT connections.read must be rejected at HostModule boundary.
    write_plugin(
        &home.join("plugins/no-perm"),
        r#"{"id":"no-perm","name":"NoPerm","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":false}}"#,
        r#"{"api":1,"permissions":[],"commands":[{"id":"probe","title":"Probe"}]}"#,
        r#"
import { View } from "gpui-kit";
import { next_event, respond, list_connections } from "naviduck";
export default class NoPerm extends View {
    init(_p, cx) {
        cx.spawn(async () => {
            while (true) {
                const ev = await next_event();
                if (!ev) break;
                try {
                    const items = list_connections();
                    respond(ev.id, { ok: true, items });
                } catch (e) {
                    respond(ev.id, { ok: false, error: String(e) });
                }
            }
        });
    }
    render() { return null; }
}
"#,
    );

    // 2. Plugin WITH connections.read gets sanitized ConnectionInfo with zero secrets/file paths.
    write_plugin(
        &home.join("plugins/with-perm"),
        r#"{"id":"with-perm","name":"WithPerm","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":false}}"#,
        r#"{"api":1,"permissions":["connections.read"],"commands":[{"id":"dump","title":"Dump"}]}"#,
        r#"
import { View } from "gpui-kit";
import { next_event, respond, list_connections } from "naviduck";
export default class WithPerm extends View {
    init(_p, cx) {
        cx.spawn(async () => {
            while (true) {
                const ev = await next_event();
                if (!ev) break;
                const items = list_connections();
                respond(ev.id, { ok: true, items });
            }
        });
    }
    render() { return null; }
}
"#,
    );

    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.refresh_discovery(None, cx));
    });
    authorize_all(&home, "no-perm", cx);
    authorize_all(&home, "with-perm", cx);

    cx.update(|cx| {
        naviduck_plugin::dispatch_command("no-perm", "probe", cx).unwrap();
        naviduck_plugin::dispatch_command("with-perm", "dump", cx).unwrap();
    });

    wait_until(cx, "both list_connections replies recorded", |cx| {
        PluginHost::global(cx).read(cx).responses().len() >= 2
    });

    cx.update(|cx| {
        let host = PluginHost::global(cx).read(cx);
        let responses = host.responses();
        let denied = responses
            .iter()
            .find(|r| r.plugin_id == "no-perm")
            .expect("denied response");
        let denied_json = serde_json::to_string(&naviduck_plugin::bridge::host_value_to_json(
            &denied.payload,
        ))
        .unwrap();
        assert!(
            denied_json.contains("permission_denied"),
            "expected permission_denied, got {denied_json}"
        );

        let allowed = responses
            .iter()
            .find(|r| r.plugin_id == "with-perm")
            .expect("allowed response");
        let val = naviduck_plugin::bridge::host_value_to_json(&allowed.payload);
        let serialized = serde_json::to_string(&val).unwrap();
        assert!(
            !serialized.contains("top_secret"),
            "leaked secret: {serialized}"
        );
        assert!(
            !serialized.contains("super_secret"),
            "leaked params: {serialized}"
        );
        assert!(
            !serialized.contains("/Users/private"),
            "leaked sqlite path: {serialized}"
        );
        assert!(
            !serialized.contains("password"),
            "password key present: {serialized}"
        );

        let items = val["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["name"], "Prod PG");
        assert_eq!(items[0]["family"], "relational");
        assert_eq!(items[0]["host"], "db.internal");
        assert_eq!(items[0]["port"], 5433);
        assert_eq!(items[1]["name"], "Local File");
        assert!(items[1]["host"].is_null());
        assert!(items[1]["port"].is_null());
        naviduck_plugin::shutdown_all(cx);
    });

    let _ = std::fs::remove_dir_all(&home);
}

struct MockControl {
    exec_attempts: AtomicUsize,
    disconnect_once: AtomicBool,
    sleep_ms: u64,
    cancelled: AtomicBool,
}

struct MockDriver {
    dialect: Arc<dyn naviduck_sql::dialect::Dialect>,
    ctrl: Arc<MockControl>,
    info: DriverInfo,
}

impl MockDriver {
    fn new(
        id: &str,
        dialect: Arc<dyn naviduck_sql::dialect::Dialect>,
        ctrl: Arc<MockControl>,
    ) -> Self {
        let info = DriverInfo::relational(id, "MockRel", dialect.clone());
        Self {
            dialect,
            ctrl,
            info,
        }
    }
}

impl Driver for MockDriver {
    fn info(&self) -> &DriverInfo {
        &self.info
    }

    fn connect(&self, _params: ConnectParams) -> BoxFuture<'static, DbResult<Box<dyn Session>>> {
        let dialect = self.dialect.clone();
        let ctrl = self.ctrl.clone();
        Box::pin(async move { Ok(Box::new(MockSession { dialect, ctrl }) as Box<dyn Session>) })
    }
}

struct MockSession {
    dialect: Arc<dyn naviduck_sql::dialect::Dialect>,
    ctrl: Arc<MockControl>,
}

impl Session for MockSession {
    fn server_version(&self) -> &str {
        "mock-1.0"
    }
    fn ping(&mut self) -> BoxFuture<'_, DbResult<()>> {
        Box::pin(async { Ok(()) })
    }
    fn cancel_handle(&self) -> Option<CancelHandle> {
        let ctrl = self.ctrl.clone();
        Some(Arc::new(move || {
            ctrl.cancelled.store(true, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }))
    }
    fn session_id(&self) -> Option<u64> {
        Some(77)
    }
    fn close(self: Box<Self>) -> BoxFuture<'static, DbResult<()>> {
        Box::pin(async { Ok(()) })
    }
    fn relational(&mut self) -> Option<&mut dyn Relational> {
        Some(self)
    }
}

impl Relational for MockSession {
    fn dialect(&self) -> Arc<dyn naviduck_sql::dialect::Dialect> {
        self.dialect.clone()
    }
    fn execute<'a>(&'a mut self, _sql: &'a str) -> BoxFuture<'a, DbResult<Vec<ResultSet>>> {
        let ctrl = self.ctrl.clone();
        Box::pin(async move {
            ctrl.exec_attempts.fetch_add(1, Ordering::SeqCst);
            if ctrl.sleep_ms > 0 {
                tokio::time::sleep(Duration::from_millis(ctrl.sleep_ms)).await;
            }
            if ctrl.disconnect_once.swap(false, Ordering::SeqCst) {
                return Err(DbError::msg("physical socket dropped").with_session_loss(true));
            }
            Ok(vec![ResultSet::default()])
        })
    }
    fn list_databases(&mut self) -> BoxFuture<'_, DbResult<Vec<String>>> {
        Box::pin(async { Ok(vec!["main".into()]) })
    }
    fn list_schemas(&mut self) -> BoxFuture<'_, DbResult<Vec<String>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn list_objects<'a>(
        &'a mut self,
        _scope: &'a naviduck_model::object::Scope,
        _kind: naviduck_model::object::ObjectKind,
    ) -> BoxFuture<'a, DbResult<Vec<naviduck_db::ObjectInfo>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn object_ddl<'a>(
        &'a mut self,
        _scope: &'a naviduck_model::object::Scope,
        _kind: naviduck_model::object::ObjectKind,
        _name: &'a str,
    ) -> BoxFuture<'a, DbResult<String>> {
        Box::pin(async { Ok(String::new()) })
    }
    fn table_columns<'a>(
        &'a mut self,
        _scope: &'a naviduck_model::object::Scope,
        _table: &'a str,
    ) -> BoxFuture<'a, DbResult<Vec<naviduck_db::ColumnInfo>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn table_children<'a>(
        &'a mut self,
        _scope: &'a naviduck_model::object::Scope,
        _table: &'a str,
    ) -> BoxFuture<'a, DbResult<naviduck_db::TableChildren>> {
        Box::pin(async { Ok(Default::default()) })
    }
    fn foreign_keys<'a>(
        &'a mut self,
        _scope: &'a naviduck_model::object::Scope,
        _table: &'a str,
    ) -> BoxFuture<'a, DbResult<Vec<naviduck_db::ForeignKey>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn outline<'a>(
        &'a mut self,
        _scope: &'a naviduck_model::object::Scope,
        _system: bool,
    ) -> BoxFuture<'a, DbResult<naviduck_db::outline::Outline>> {
        Box::pin(async { Ok(Default::default()) })
    }
}

#[gpui_kit::test]
fn query_execute_sqlite_logs_plugin_source_and_enforces_open_outcome_and_cancel(
    cx: &mut TestAppContext,
) {
    let home = std::env::temp_dir().join(format!("naviduck-s2-exec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::create_dir_all(&home);
    let _win = init_env(&home, cx);

    let sqlite_path = home.join("exec_test.sqlite");
    let drop_ctrl = Arc::new(MockControl {
        exec_attempts: AtomicUsize::new(0),
        disconnect_once: AtomicBool::new(true),
        sleep_ms: 0,
        cancelled: AtomicBool::new(false),
    });
    let slow_ctrl = Arc::new(MockControl {
        exec_attempts: AtomicUsize::new(0),
        disconnect_once: AtomicBool::new(false),
        sleep_ms: 3000,
        cancelled: AtomicBool::new(false),
    });

    let (sqlite_id, kv_id, drop_id, slow_id) = cx.update(|cx| {
        let sqlite_dialect = DriverRegistry::dialect(cx, "sqlite").unwrap();
        let reg = cx.global_mut::<DriverRegistry>();
        reg.0
            .register(
                "mock-drop",
                Source::Builtin,
                Arc::new(MockDriver::new(
                    "mock-drop",
                    sqlite_dialect.clone(),
                    drop_ctrl.clone(),
                )),
            )
            .unwrap();
        reg.0
            .register(
                "mock-slow",
                Source::Builtin,
                Arc::new(MockDriver::new(
                    "mock-slow",
                    sqlite_dialect,
                    slow_ctrl.clone(),
                )),
            )
            .unwrap();

        let mut c_lite = Connection::new("sqlite");
        c_lite.name = "ExecLite".into();
        c_lite.general.file = Some(sqlite_path.to_string_lossy().into());
        c_lite.general.create_new = true;

        let mut c_kv = Connection::new("redis");
        c_kv.name = "ExecKV".into();

        let mut c_drop = Connection::new("mock-drop");
        c_drop.name = "MockDrop".into();

        let mut c_slow = Connection::new("mock-slow");
        c_slow.name = "MockSlow".into();

        let ids = (
            c_lite.id.clone(),
            c_kv.id.clone(),
            c_drop.id.clone(),
            c_slow.id.clone(),
        );
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.upsert(c_lite, &[], cx).unwrap();
            s.upsert(c_kv, &[], cx).unwrap();
            s.upsert(c_drop, &[], cx).unwrap();
            s.upsert(c_slow, &[], cx).unwrap();
        });
        ids
    });

    write_plugin(
        &home.join("plugins/exec-plug"),
        r#"{"id":"exec-plug","name":"ExecPlug","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":false}}"#,
        r#"{"api":1,"permissions":["query.execute"],"commands":[
            {"id":"run-closed","title":"RunClosed"},
            {"id":"run-kv","title":"RunKV"},
            {"id":"run-lite","title":"RunLite"},
            {"id":"run-drop","title":"RunDrop"},
            {"id":"run-slow","title":"RunSlow"}
        ]}"#,
        &format!(
            r#"
import {{ View }} from "gpui-kit";
import {{ next_event, respond, execute }} from "naviduck";
export default class ExecPlug extends View {{
    init(_p, cx) {{
        cx.spawn(async () => {{
            while (true) {{
                const ev = await next_event();
                if (!ev) break;
                if (ev.type !== "command") continue;
                if (ev.command === "run-closed") {{
                    respond(ev.id, await execute("{sqlite_id}", null, "SELECT 1"));
                }} else if (ev.command === "run-kv") {{
                    respond(ev.id, await execute("{kv_id}", null, "SELECT 1"));
                }} else if (ev.command === "run-lite") {{
                    const r = await execute("{sqlite_id}", null, "CREATE TABLE t(a INT); INSERT INTO t VALUES (42); SELECT a FROM t;");
                    respond(ev.id, r);
                }} else if (ev.command === "run-drop") {{
                    respond(ev.id, await execute("{drop_id}", null, "INSERT INTO u VALUES (1)"));
                }} else if (ev.command === "run-slow") {{
                    respond(ev.id, await execute("{slow_id}", null, "SELECT SLEEP", {{ timeout_ms: 5000 }}));
                }}
            }}
        }});
    }}
    render() {{ return null; }}
}}
"#
        ),
    );

    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.refresh_discovery(None, cx));
    });
    authorize_all(&home, "exec-plug", cx);

    let (_, seq_before) = naviduck_sql_log::since(0);

    // 1. Closed SQLite connection + non-relational Redis connection must fail before connecting/running.
    cx.update(|cx| {
        naviduck_plugin::dispatch_command("exec-plug", "run-closed", cx).unwrap();
        naviduck_plugin::dispatch_command("exec-plug", "run-kv", cx).unwrap();
    });
    wait_until(cx, "closed and kv execute errors returned", |cx| {
        PluginHost::global(cx).read(cx).responses().len() >= 2
    });
    cx.update(|cx| {
        let host = PluginHost::global(cx).read(cx);
        let r = host.responses();
        let j0 = naviduck_plugin::bridge::host_value_to_json(&r[0].payload);
        assert_eq!(j0["code"], "connection_not_open");
        let j1 = naviduck_plugin::bridge::host_value_to_json(&r[1].payload);
        assert_eq!(j1["code"], "unsupported_family");
    });

    // 2. Open SQLite + MockDrop + MockSlow.
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |s, cx| {
            s.open(sqlite_id.clone(), Secrets::default(), cx);
            s.open(drop_id.clone(), Secrets::default(), cx);
            s.open(slow_id.clone(), Secrets::default(), cx);
        });
    });
    wait_until(cx, "sessions opened", |cx| {
        let s = Sessions::global(cx).read(cx);
        s.state(&sqlite_id).is_open() && s.state(&drop_id).is_open() && s.state(&slow_id).is_open()
    });

    // 3. Execute real SQL on SQLite + disconnect outcome_unknown on MockDrop.
    cx.update(|cx| {
        naviduck_plugin::dispatch_command("exec-plug", "run-lite", cx).unwrap();
        naviduck_plugin::dispatch_command("exec-plug", "run-drop", cx).unwrap();
    });
    wait_until(cx, "sqlite & mock-drop responses", |cx| {
        PluginHost::global(cx).read(cx).responses().len() >= 4
    });

    cx.update(|cx| {
        let host = PluginHost::global(cx).read(cx);
        let r = host.responses();
        let lite_json = naviduck_plugin::bridge::host_value_to_json(&r[2].payload);
        assert_eq!(lite_json["ok"], true, "sqlite result: {lite_json}");
        let sets = lite_json["result_sets"].as_array().unwrap();
        assert_eq!(sets.last().unwrap()["rows"][0][0], "42");

        let drop_json = naviduck_plugin::bridge::host_value_to_json(&r[3].payload);
        assert_eq!(drop_json["ok"], false);
        assert_eq!(drop_json["code"], "outcome_unknown");
        assert_eq!(drop_json["session_lost"], true);
        assert_eq!(drop_json["outcome_unknown"], true);
        // CRITICAL: outcome_unknown SQL MUST NEVER be replayed.
        assert_eq!(drop_ctrl.exec_attempts.load(Ordering::SeqCst), 1);

        let (logs, _) = naviduck_sql_log::since(seq_before);
        let plugin_logs: Vec<_> = logs
            .iter()
            .filter(|e| e.source.as_deref() == Some("plugin:exec-plug"))
            .collect();
        assert!(
            plugin_logs.len() >= 2,
            "expected SQL log entries tagged plugin:exec-plug, got {plugin_logs:?}"
        );
        assert!(
            plugin_logs
                .iter()
                .any(|e| e.connection == "MockDrop" && e.error.is_some()),
            "expected failed MockDrop audit log entry"
        );
    });

    // 4. Disable plugin mid-query triggers cancel_handle cleanly.
    cx.update(|cx| {
        naviduck_plugin::dispatch_command("exec-plug", "run-slow", cx).unwrap();
    });
    wait_until(cx, "slow execute entered driver", |_| {
        slow_ctrl.exec_attempts.load(Ordering::SeqCst) >= 1
    });
    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.disable_plugin("exec-plug", cx));
    });
    wait_until(cx, "cancel_handle called on plugin disable", |_| {
        slow_ctrl.cancelled.load(Ordering::SeqCst)
    });

    cx.update(naviduck_plugin::shutdown_all);
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn format_plugin_streaming_export_import_and_cancel_flag(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-s2-fmt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let _win = init_env(&home, cx);

    write_plugin(
        &home.join("plugins/ndjson-fmt"),
        r#"{"id":"ndjson-fmt","name":"NDJSON Format","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":false}}"#,
        r#"{
            "api": 1,
            "permissions": [],
            "formats": [{
                "id": "ndjson",
                "name": "NDJSON Stream (.ndjson)",
                "titles": { "en": "NDJSON Stream (.ndjson)", "zh-CN": "NDJSON 流 (.ndjson)" },
                "extensions": ["ndjson"],
                "import": true,
                "export": true,
                "result_set_export": true,
                "options_schema": [
                    { "key": "uppercase_keys", "kind": "checkbox", "title": "Uppercase Keys", "default": false }
                ]
            }]
        }"#,
        r#"
import { View } from "gpui-kit";
import { next_event, respond, respond_chunk } from "naviduck";

export default class NdjsonFormat extends View {
    init(_p, cx) {
        this.exports = new Map();
        this.imports = new Map();
        cx.spawn(async () => {
            while (true) {
                const ev = await next_event();
                if (!ev) break;
                if (ev.type === "cancel") {
                    this.exports.delete(ev.request_id);
                    continue;
                }
                if (ev.type !== "format") continue;
                if (ev.kind === "export.begin") {
                    this.exports.set(ev.id, { cols: ev.columns, opts: ev.options || {}, rows: 0 });
                } else if (ev.kind === "export.chunk") {
                    const st = this.exports.get(ev.id);
                    if (!st) continue;
                    let out = "";
                    for (const row of ev.rows) {
                        const obj = {};
                        st.cols.forEach((c, ix) => {
                            const key = st.opts.uppercase_keys ? c.name.toUpperCase() : c.name;
                            obj[key] = row[ix];
                        });
                        out += JSON.stringify(obj) + "\n";
                        st.rows += 1;
                    }
                    await respond_chunk(ev.id, { text: out });
                } else if (ev.kind === "export.finish") {
                    const st = this.exports.get(ev.id);
                    const rows = st ? st.rows : 0;
                    this.exports.delete(ev.id);
                    await respond_chunk(ev.id, { done: true, rows_total: rows });
                } else if (ev.kind === "import.inspect") {
                    const lines = (ev.sample_text || "").split(/\r?\n/).filter(Boolean);
                    const first = lines[0] ? JSON.parse(lines[0]) : {};
                    const headers = Object.keys(first);
                    const sample_rows = lines.slice(0, 5).map(l => {
                        const rec = JSON.parse(l);
                        return headers.map(h => rec[h] ?? null);
                    });
                    respond(ev.id, {
                        sources: [{ source_id: "default", display_name: ev.file_name, headers, sample_rows, row_count_hint: lines.length }]
                    });
                } else if (ev.kind === "import.stream.begin") {
                    this.imports.set(ev.id, { buf: "" });
                } else if (ev.kind === "import.stream.chunk") {
                    const st = this.imports.get(ev.id);
                    if (st) st.buf += (ev.text || "");
                } else if (ev.kind === "import.stream.end") {
                    const st = this.imports.get(ev.id);
                    const lines = (st ? st.buf : "").split(/\r?\n/).filter(Boolean);
                    const rows = lines.map(l => {
                        const rec = JSON.parse(l);
                        return Object.keys(rec).map(k => rec[k] == null ? null : String(rec[k]));
                    });
                    this.imports.delete(ev.id);
                    await respond_chunk(ev.id, { rows, done: true, rows_total: rows.length });
                }
            }
        });
    }
    render() { return null; }
}
"#,
    );

    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.refresh_discovery(None, cx));
    });
    authorize_all(&home, "ndjson-fmt", cx);

    let format = cx.update(|cx| {
        cx.global::<FormatRegistry>()
            .get("ndjson-fmt/ndjson")
            .expect("plugin format registered")
            .format()
            .clone()
    });
    assert_eq!(format.options_schema().len(), 1);
    assert_eq!(format.meta().api_version, 1);

    let dataset = ExportDataset {
        columns: vec![
            ExportColumn {
                name: "id".into(),
                sql_type: Some("INT".into()),
                kind: ExportColumnKind::Integer,
            },
            ExportColumn {
                name: "name".into(),
                sql_type: Some("TEXT".into()),
                kind: ExportColumnKind::Text,
            },
        ],
        rows: vec![
            vec![ExportValue::Int(1), ExportValue::Text("Ada".into())],
            vec![ExportValue::Int(2), ExportValue::Text("Linus".into())],
        ],
        selection: None,
        blob_placeholder_count: 0,
    };

    // 1. Export result set on a background thread while pumping GPUI event loop!
    let fmt_res = format.clone();
    let ds_clone = dataset.clone();
    let out_file = home.join("result.ndjson");
    let out_clone = out_file.clone();
    let worker = std::thread::spawn(move || {
        let mut sink = Vec::new();
        let cancel = CancelFlag::new(false);
        let stats = fmt_res
            .export_result_set(
                &ds_clone,
                &FormatOptions::CustomJson(r#"{"uppercase_keys":true}"#.into()),
                "UTF-8",
                None,
                &mut sink,
                &cancel,
            )
            .unwrap();
        // Also test begin_export_file streaming writer:
        let mut exporter = fmt_res
            .begin_export_file(
                &out_clone,
                &FormatOptions::CustomJson("{}".into()),
                "UTF-8",
                None,
                &cancel,
            )
            .unwrap();
        exporter.begin_object("users", &ds_clone.columns).unwrap();
        exporter.write_rows(&ds_clone.rows).unwrap();
        let file_stats = exporter.finish().unwrap();
        // And inspect + stream import:
        let inspection = fmt_res
            .inspect_import_path(&out_clone, &FormatOptions::CustomJson("{}".into()), "UTF-8")
            .unwrap();
        let mut imported_rows = Vec::new();
        let imported_count = fmt_res
            .stream_import_source(
                &out_clone,
                "default",
                &FormatOptions::CustomJson("{}".into()),
                "UTF-8",
                100,
                &cancel,
                &mut |batch| {
                    imported_rows.extend_from_slice(batch);
                    Ok(())
                },
            )
            .unwrap();
        (
            sink,
            stats,
            file_stats,
            inspection,
            imported_rows,
            imported_count,
        )
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !worker.is_finished() {
        cx.run_until_parked();
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for streaming format worker"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let (sink, stats, file_stats, inspection, imported_rows, imported_count) =
        worker.join().unwrap();

    let result_text = String::from_utf8(sink).unwrap();
    assert_eq!(
        result_text,
        "{\"ID\":1,\"NAME\":\"Ada\"}\n{\"ID\":2,\"NAME\":\"Linus\"}\n"
    );
    assert_eq!(stats.rows_written, 2);
    assert_eq!(file_stats.rows_written, 2);
    assert_eq!(inspection.sources[0].headers, vec!["id", "name"]);
    assert_eq!(imported_count, 2);
    assert_eq!(imported_rows[0], vec![Some("1".into()), Some("Ada".into())]);
    assert_eq!(
        imported_rows[1],
        vec![Some("2".into()), Some("Linus".into())]
    );

    // 2. Verify CancelFlag cancels streaming export cleanly with TransferError::Cancelled.
    let cancel_worker = {
        let fmt_res = format.clone();
        let ds_clone = dataset.clone();
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let cancel = CancelFlag::new(true);
            fmt_res.export_result_set(
                &ds_clone,
                &FormatOptions::CustomJson("{}".into()),
                "UTF-8",
                None,
                &mut sink,
                &cancel,
            )
        })
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !cancel_worker.is_finished() {
        cx.run_until_parked();
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for cancelled streaming format worker"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(matches!(
        cancel_worker.join().unwrap(),
        Err(naviduck_model::transfer::TransferError::Cancelled)
    ));

    // 3. Disabling plugin immediately removes its format from FormatRegistry.
    cx.update(|cx| {
        PluginHost::global(cx).update(cx, |host, cx| host.disable_plugin("ndjson-fmt", cx));
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(
            cx.global::<FormatRegistry>()
                .get("ndjson-fmt/ndjson")
                .is_none()
        );
        naviduck_plugin::shutdown_all(cx);
    });

    let _ = std::fs::remove_dir_all(&home);
}
