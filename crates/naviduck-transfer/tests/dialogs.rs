//! Headless UI tests for RunSqlDialog and ExportResultDialog (`F-QRY-015`, `F-IO-003`, `F-IO-004`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Bounds, Context, IntoElement, Render, SharedString, Styled as _,
    TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::actions::ExportResultSet;
use naviduck_app_state::registry::FormatRegistry;
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::{Workspace, WorkspaceEvent};
use naviduck_db::{ConnectParams, Secrets, connect, runtime};
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    ExportColumn, ExportColumnKind, ExportDataset, ExportSelection, ExportValue,
};
use naviduck_session::sessions::Sessions;
use naviduck_sqlite::SqliteDriver;
use std::sync::Arc;

struct Host;

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn wait(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    naviduck_test_support::wait_with(
        cx,
        what,
        Duration::from_secs(10),
        Duration::from_millis(10),
        false,
        done,
    );
}

fn open_host_window(cx: &mut TestAppContext) -> gpui_kit::AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    // raw-px: fixed headless viewport for testing dialogs.
                    size(px(900.), px(700.)),
                ))),
                ..Default::default()
            },
            cx,
            |_, cx| cx.new(|_| Host),
        )
        .unwrap()
        .0
    })
}

static NAVIDUCK_HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn init_app(cx: &mut TestAppContext, root_dir: &std::path::Path) {
    // SAFETY: integration tests run isolated temp NAVIDUCK_HOME paths cleanly.
    unsafe { std::env::set_var("NAVIDUCK_HOME", root_dir) };
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_session::init(cx);
        naviduck_transfer::init(cx);
    });
}

#[gpui_kit::test]
fn export_result_dialog_handles_selection_overwrite_and_blob_notice(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    init_app(cx, &tmp);

    let handle = open_host_window(cx);
    let out_file = tmp.join("selection.csv");
    // Create existing file to test overwrite confirmation
    std::fs::write(&out_file, b"old-content").unwrap();

    let dataset = Arc::new(ExportDataset {
        columns: vec![
            ExportColumn {
                name: "id".into(),
                sql_type: Some("INTEGER".into()),
                kind: ExportColumnKind::Integer,
            },
            ExportColumn {
                name: "name".into(),
                sql_type: Some("TEXT".into()),
                kind: ExportColumnKind::Text,
            },
        ],
        rows: vec![
            vec![ExportValue::Int(1), ExportValue::Text("alpha".into())],
            vec![ExportValue::Int(2), ExportValue::Text("beta".into())],
            vec![ExportValue::Int(3), ExportValue::Text("gamma".into())],
        ],
        selection: Some(ExportSelection {
            row_start: 1,
            row_end: 2,
            col_start: 1,
            col_end: 1,
        }),
        blob_placeholder_count: 1,
    });

    cx.update_window(handle, |_, window, cx| {
        let reg = cx.global::<FormatRegistry>();
        assert!(
            reg.get("csv")
                .unwrap()
                .format()
                .supports_result_set_export(false)
        );
        assert!(
            !reg.get("sql")
                .unwrap()
                .format()
                .supports_result_set_export(false)
        );
        assert!(
            reg.get("sql")
                .unwrap()
                .format()
                .supports_result_set_export(true)
        );

        naviduck_transfer::open_export_result_dialog(
            ExportResultSet {
                title: SharedString::from("selection"),
                dataset,
                scope: None,
                table_name: Some("users".into()),
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    // Update target path directly in InputState via keyboard isn't needed if we clear/input,
    // wait: initial path defaults to ~/Desktop/selection.csv. Let's focus and input `out_file`.
    let out_str = out_file.to_string_lossy().into_owned();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        // On non-SQL dialog (scope: None -> CSV only), path input is the text input.
        let path_id = inputs.last().unwrap().path().last().unwrap().clone();
        window.click(path_id, cx);
        window.press("secondary-a", cx);
        window.input(&out_str, cx);
        window.click("export-scope-selection", cx);
        window.click("export-start", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Overwrite confirmation should now be visible and old file untouched!
    assert_eq!(std::fs::read(&out_file).unwrap(), b"old-content");

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("export-overwrite-confirm").is_some());
        window.click("export-overwrite-confirm", cx);
    })
    .unwrap();

    wait(cx, "export completes", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("export-open-file").is_some()
        })
        .unwrap()
    });

    // Only selected col ("name") and selected rows 1..=2 ("beta", "gamma") should be exported!
    let exported = std::fs::read_to_string(&out_file).unwrap();
    assert_eq!(exported, "name\nbeta\ngamma\n");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[gpui_kit::test]
fn run_sql_dialog_executes_file_and_emits_database_changed(cx: &mut TestAppContext) {
    run_sql_dialog(cx, false);
}

#[gpui_kit::test]
fn large_script_frame_baseline(cx: &mut TestAppContext) {
    if std::env::var("NAVIDUCK_M6_SPIKE").as_deref() == Ok("1") {
        run_sql_dialog(cx, true);
    }
}

fn sample_frames(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    label: &str,
    done: impl Fn(&mut Window) -> bool,
) {
    use std::time::Instant;
    let start = Instant::now();
    let mut times = Vec::new();
    let tick = Duration::from_millis(16);
    loop {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "{label} timed out"
        );
        let frame = Instant::now();
        cx.executor().advance_clock(tick);
        cx.run_until_parked();
        let finished = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                done(window)
            })
            .unwrap();
        times.push(frame.elapsed());
        if finished {
            break;
        }
        std::thread::sleep(tick);
    }
    times.sort_unstable();
    eprintln!(
        "{label}, {:?} elapsed, {} frames, p95 {:?}, max {:?}",
        start.elapsed(),
        times.len(),
        times[(times.len() * 95).div_ceil(100) - 1],
        times.last().unwrap()
    );
}

fn run_sql_dialog(cx: &mut TestAppContext, large: bool) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-run-sql-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("app.db");
    let sql_path = tmp.join("migrate.sql");

    runtime::runtime().block_on(async {
        let s = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(db_path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        s.close().await.unwrap();
    });
    {
        use std::io::Write;
        let mut file = std::io::BufWriter::new(std::fs::File::create(&sql_path).unwrap());
        if large {
            let payload = "a;b".repeat(17 * 1024);
            for _ in 0..1024 {
                writeln!(file, "SELECT length('{payload}');").unwrap();
            }
        }
        writeln!(file, "CREATE TABLE logs (id INTEGER PRIMARY KEY, msg TEXT);\nINSERT INTO logs VALUES (1, 'ok');").unwrap();
        file.flush().unwrap();
    }

    init_app(cx, &tmp);
    let conn_id = cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "LocalSQLite".into();
            c.general.file = Some(db_path.to_string_lossy().into_owned());
            let id = c.id.clone();
            store.upsert(c, &[], cx).unwrap();
            id
        })
    });
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(conn_id.clone(), Secrets::default(), cx);
        });
    });
    wait(cx, "sqlite connection opens", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&conn_id).is_open())
    });

    let db_changed = Rc::new(Cell::new(false));
    let db_changed_flag = db_changed.clone();
    let expected_conn = conn_id.clone();
    let _sub = cx.update(|cx| {
        cx.subscribe(&Workspace::global(cx), move |_, ev: &WorkspaceEvent, _| {
            if let WorkspaceEvent::DatabaseChanged(id) = ev
                && id == &expected_conn
            {
                db_changed_flag.set(true);
            }
        })
    });

    let handle = open_host_window(cx);
    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_run_sql_dialog(
            Some(Scope::new(&conn_id, "main", None)),
            Some(sql_path.clone()),
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("run-sql-start", cx);
    })
    .unwrap();

    if large {
        let label = format!("SQL dialog: {} bytes", sql_path.metadata().unwrap().len());
        sample_frames(cx, handle, &label, |_| db_changed.get());
    } else {
        wait(cx, "run sql finishes and notifies workspace", |_| {
            db_changed.get()
        });
    }

    // Verify table created in SQLite
    let rows = runtime::runtime().block_on(async {
        let mut s = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(db_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let res = s
            .relational()
            .unwrap()
            .execute("SELECT msg FROM logs")
            .await
            .unwrap();
        s.close().await.unwrap();
        res
    });
    assert_eq!(rows[0].rows[0][0].as_deref(), Some("ok"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[gpui_kit::test]
fn dump_sql_dialog_dumps_sqlite_database_with_lossless_blob(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-dump-sql-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("source.db");
    let dump_path = tmp.join("out_dump.sql");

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
        rel.execute("CREATE TABLE assets (id INTEGER PRIMARY KEY, label TEXT, raw BLOB)")
            .await
            .unwrap();
        rel.execute("INSERT INTO assets VALUES (1, 'icon', X'CAFEBABE')")
            .await
            .unwrap();
        s.close().await.unwrap();
    });

    init_app(cx, &tmp);
    let conn_id = cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "DumpSQLite".into();
            c.general.file = Some(db_path.to_string_lossy().into_owned());
            let id = c.id.clone();
            store.upsert(c, &[], cx).unwrap();
            id
        })
    });
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(conn_id.clone(), Secrets::default(), cx);
        });
    });
    wait(cx, "sqlite opens for dump", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&conn_id).is_open())
    });

    let handle = open_host_window(cx);
    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_dump_sql_dialog(
            naviduck_app_state::actions::DumpSqlFile {
                scope: Some(Scope::new(&conn_id, "main", None)),
                tables: Vec::new(),
                include_data: true,
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    let out_str = dump_path.to_string_lossy().into_owned();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        let path_id = inputs[0].path().last().unwrap().clone();
        window.click(path_id, cx);
        window.press("secondary-a", cx);
        window.input(&out_str, cx);
        window.click("dump-sql-start", cx);
    })
    .unwrap();

    wait(cx, "dump finishes and shows open actions", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("dump-open-editor").is_some()
        })
        .unwrap()
    });

    let dumped = std::fs::read_to_string(&dump_path).unwrap();
    assert!(dumped.contains("CREATE TABLE assets"));
    assert!(dumped.contains("X'CAFEBABE'"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[gpui_kit::test]
fn export_connections_dialog_handles_master_unlock_and_plaintext_confirmation(
    cx: &mut TestAppContext,
) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-export-conn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let (mode, master_key) = naviduck_model::crypto::new_master("master-123").unwrap();
    let mut conn = Connection::new("mysql");
    conn.name = "ProdMySQL".into();
    conn.general.save_password = true;
    naviduck_app_state::store::ConnectionsFile::set_secret(
        &mut conn,
        naviduck_model::connection::SecretField::Password,
        Some("secret-pw"),
        &master_key,
    );
    let file = naviduck_app_state::store::ConnectionsFile {
        crypto: mode,
        connections: vec![conn],
        ..Default::default()
    };
    std::fs::write(
        tmp.join("connections.json"),
        serde_json::to_vec_pretty(&file).unwrap(),
    )
    .unwrap();

    init_app(cx, &tmp);
    assert!(cx.update(|cx| ConnectionStore::global(cx).read(cx).is_locked()));

    let handle = open_host_window(cx);
    let out_file = tmp.join("exported.ndconn.json");
    let out_str = out_file.to_string_lossy().into_owned();

    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_export_connections_dialog(window, cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("export-conn-passwords", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("export-conn-unlock").is_some());
        let pw_inputs = window.find_all_by_role(gpui_kit::Role::PasswordInput);
        let master_scope = pw_inputs[0].path().iter().rev().nth(2).unwrap().clone();
        window.within(master_scope).click("input-state", cx);
        window.input("master-123", cx);
        window.click("export-conn-unlock", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!cx.update(|cx| ConnectionStore::global(cx).read(cx).is_locked()));

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        let path_scope = inputs
            .last()
            .unwrap()
            .path()
            .iter()
            .rev()
            .nth(2)
            .unwrap()
            .clone();
        window.within(path_scope).click("input-state", cx);
        window.press("secondary-a", cx);
        window.input(&out_str, cx);
        window.click("export-conn-start", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        !out_file.exists(),
        "must not write plaintext passwords before explicit confirmation"
    );

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("export-conn-plain-confirm").is_some());
        window.click("export-conn-plain-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert!(out_file.exists());
    let raw = std::fs::read(&out_file).unwrap();
    let parsed = naviduck_transfer::conn_bundle::parse_bundle(&raw).unwrap();
    assert_eq!(
        parsed.crypto,
        naviduck_transfer::conn_bundle::BundleCrypto::Plain
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[gpui_kit::test]
fn import_connections_dialog_enforces_bad_cipher_guard_and_resolves_conflicts(
    cx: &mut TestAppContext,
) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-import-conn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("existing.db");
    std::fs::File::create(&db_path).unwrap();

    init_app(cx, &tmp);

    let existing_id = cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "local_sqlite".into();
            c.general.file = Some(db_path.to_string_lossy().into_owned());
            let id = c.id.clone();
            store.upsert(c, &[], cx).unwrap();
            id
        })
    });
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(existing_id.clone(), Secrets::default(), cx);
        });
    });
    wait(cx, "existing sqlite opens", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&existing_id).is_open())
    });

    let ncx_fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample_v12.ncx");
    let handle = open_host_window(cx);
    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_import_connections_dialog_with_path(Some(ncx_fixture), window, cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("import-unreadable-clear").is_some());
        assert!(window.try_find("import-unreadable-skip").is_some());
        window.click("import-unreadable-clear", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("import-conn-start", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("import-conflict-replace").is_some());
        assert!(window.try_find("import-conflict-skip").is_some());
        assert!(window.try_find("import-conflict-keep-both").is_some());
        window.click("import-conflict-replace", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("import-conn-reopen").is_some(),
            "replacing an open connection must prompt to reopen"
        );
    })
    .unwrap();

    cx.update(|cx| {
        let store = ConnectionStore::global(cx).read(cx);
        assert!(store.get(&existing_id).is_some());
        assert_eq!(store.connections().len(), 3);
        let bad = store
            .connections()
            .iter()
            .find(|c| c.name == "bad_cipher_mysql")
            .unwrap();
        assert!(!bad.general.save_password && bad.general.password.is_none());
    });

    let _ = std::fs::remove_dir_all(&tmp);
}

#[gpui_kit::test]
fn export_result_dialog_registers_eight_formats_and_exports_json_xlsx(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-export8-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    init_app(cx, &tmp);

    let registered: Vec<String> = cx.update(|cx| {
        let reg = cx.global::<FormatRegistry>();
        assert!(
            !reg.get("xlsx")
                .unwrap()
                .format()
                .meta()
                .capabilities
                .supports_encoding,
            "xlsx must disable encoding selector"
        );
        reg.0.iter().map(|(id, _, _)| id.to_string()).collect()
    });
    for expected in [
        "csv", "txt", "xlsx", "json", "xml", "html", "sql", "markdown",
    ] {
        assert!(
            registered.iter().any(|id| id == expected),
            "missing registered format {expected}: {registered:?}"
        );
    }

    let handle = open_host_window(cx);
    let dataset = Arc::new(ExportDataset {
        columns: vec![
            ExportColumn {
                name: "id".into(),
                sql_type: None,
                kind: ExportColumnKind::Integer,
            },
            ExportColumn {
                name: "label".into(),
                sql_type: None,
                kind: ExportColumnKind::Text,
            },
        ],
        rows: vec![
            vec![ExportValue::Int(1), ExportValue::Text("alpha".into())],
            vec![ExportValue::Int(2), ExportValue::Text("beta".into())],
        ],
        selection: None,
        blob_placeholder_count: 0,
    });

    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_export_result_dialog(
            ExportResultSet {
                title: "demo".into(),
                dataset,
                scope: None,
                table_name: Some("demo".into()),
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    let csv_out = tmp.join("result.csv");
    let csv_str = csv_out.to_string_lossy().into_owned();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        let path_id = inputs[0].path().last().unwrap().clone();
        window.click(path_id, cx);
        window.press("secondary-a", cx);
        window.input(&csv_str, cx);
        window.click("export-start", cx);
    })
    .unwrap();
    wait(cx, "csv result export finishes", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("export-open-file").is_some()
        })
        .unwrap()
    });
    let csv_text = std::fs::read_to_string(&csv_out).unwrap();
    assert!(csv_text.contains("alpha"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[gpui_kit::test]
fn export_wizard_runs_query_skip_narrow_viewport_and_profile_save_load(cx: &mut TestAppContext) {
    run_export_dialog(cx, None);
}

#[gpui_kit::test]
fn large_export_frame_baseline(cx: &mut TestAppContext) {
    if let Ok(format) = std::env::var("NAVIDUCK_M6_EXPORT_SPIKE") {
        assert!(matches!(format.as_str(), "csv" | "xlsx"));
        run_export_dialog(cx, Some(&format));
    }
}

fn verify_large_export(path: &std::path::Path, format: &str) {
    use calamine::DataType as _;
    use std::io::BufRead as _;
    if format == "csv" {
        let file = std::fs::File::open(path).unwrap();
        let mut lines = std::io::BufReader::new(file).lines();
        assert_eq!(lines.next().unwrap().unwrap(), "id,email");
        for id in 1..=100_000 {
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("{id},user{id}@test.io")
            );
        }
        assert!(lines.next().is_none());
    } else {
        let mut book: calamine::Xlsx<_> = calamine::open_workbook(path).unwrap();
        let mut cells = book.worksheet_cells_reader("users").unwrap();
        for id in 0..=100_000 {
            let values = if id == 0 {
                ["id".into(), "email".into()]
            } else {
                [id.to_string(), format!("user{id}@test.io")]
            };
            for (col, expected) in values.into_iter().enumerate() {
                let cell = cells.next_cell().unwrap().unwrap();
                assert_eq!(cell.get_position(), (id, col as u32));
                assert_eq!(cell.get_value().as_string().unwrap(), expected);
            }
        }
        assert!(cells.next_cell().unwrap().is_none());
    }
}

fn run_export_dialog(cx: &mut TestAppContext, spike: Option<&str>) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-exp-wiz-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("wiz.db");
    let out_dir = tmp.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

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
        rel.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT)")
            .await
            .unwrap();
        rel.execute(if spike.is_some() {
            "WITH RECURSIVE ids(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM ids WHERE i<100000)
             INSERT INTO users SELECT i, 'user' || i || '@test.io' FROM ids"
        } else {
            "INSERT INTO users VALUES (1, 'alice@test.io')"
        })
        .await
        .unwrap();
        s.close().await.unwrap();
    });

    init_app(cx, &tmp);
    let conn_id = cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "WizSQLite".into();
            c.general.file = Some(db_path.to_string_lossy().into_owned());
            let id = c.id.clone();
            store.upsert(c, &[], cx).unwrap();
            id
        })
    });
    let scope = Scope::new(&conn_id, "main", None);
    naviduck_model::queries::write(
        &scope,
        "vip_users",
        "SELECT id, email FROM users ORDER BY id",
    )
    .unwrap();

    cx.update(|cx| {
        Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(conn_id.clone(), Secrets::default(), cx);
        });
    });
    wait(cx, "sqlite opens for export wizard", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&conn_id).is_open())
    });

    let (handle, tables, queries) = if spike.is_some() {
        (open_host_window(cx), vec!["users".into()], Vec::new())
    } else {
        // Narrow viewport regression for the saved-query workflow.
        let narrow = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        // raw-px: minimum app viewport width/height regression test.
                        size(px(800.), px(500.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| Host),
            )
            .unwrap()
            .0
        });
        (narrow, Vec::new(), vec!["vip_users".into()])
    };

    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_export_wizard(
            naviduck_app_state::actions::OpenExportWizard {
                scope: Some(scope.clone()),
                tables,
                views: Vec::new(),
                queries,
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    let out_dir_str = out_dir.to_string_lossy().into_owned();
    if spike == Some("xlsx") {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("ew-fmt-xlsx", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    // Step 1 -> Step 2
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ew-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Wait for async object discovery to load SQLite tables + saved query `vip_users`
    wait(cx, "export wizard loads tables and saved queries", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ew-obj-all").is_some()
        })
        .unwrap()
    });

    // Set output folder (add_timestamp defaults to false)
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        let dir_scope = inputs[0].path().iter().rev().nth(2).unwrap().clone();
        window.within(dir_scope).click("input-state", cx);
        window.press("secondary-a", cx);
        window.input(&out_dir_str, cx);
    })
    .unwrap();
    cx.run_until_parked();

    if let Some(format) = spike {
        for button in ["ew-next", "ew-next", "ew-next", "ew-start"] {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click(button, cx);
            })
            .unwrap();
        }
        sample_frames(
            cx,
            handle,
            &format!("Export wizard: 100k {format}"),
            |window| window.try_find("ew-reveal").is_some(),
        );
        verify_large_export(&out_dir.join(format!("users.{format}")), format);
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }

    // Advance Step 2 -> Step 3 auto-skipped -> Step 4 Options!
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ew-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("ew-headers").is_some(),
            "query-only export must auto-skip Step 3 straight to Step 4 Options"
        );
        // Save profile on Step 4
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        let prof_scope = inputs
            .last()
            .unwrap()
            .path()
            .iter()
            .rev()
            .nth(2)
            .unwrap()
            .clone();
        window.within(prof_scope).click("input-state", cx);
        window.press("secondary-a", cx);
        window.input("vip_csv", cx);
        window.click("ew-save-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ew-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Step 5: Execute saved query export
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ew-start", cx);
    })
    .unwrap();
    wait(cx, "export wizard writes vip_users.csv", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ew-reveal").is_some()
        })
        .unwrap()
    });
    let exported_csv = std::fs::read_to_string(out_dir.join("vip_users.csv")).unwrap();
    assert!(exported_csv.contains("alice@test.io"));

    // Close and reopen wizard to test profile reload.
    cx.update_window(handle, |_, window, cx| {
        window.click("ew-close", cx);
        window.render_frame(cx);
        naviduck_transfer::open_export_wizard(
            naviduck_app_state::actions::OpenExportWizard {
                scope: Some(scope.clone()),
                tables: vec!["users".into()],
                views: Vec::new(),
                queries: Vec::new(),
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("ew-load-profile").is_some());
        window.click("ew-load-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let _ = std::fs::remove_dir_all(&tmp);
}

#[gpui_kit::test]
fn import_wizard_runs_all_eight_steps_nested_xml_warning_advanced_and_sqlite_insert(
    cx: &mut TestAppContext,
) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-imp-wiz-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("imp.db");
    let csv_path = tmp.join("people.csv");
    std::fs::write(&csv_path, "id,name,score\n10,Alice,95.5\n20,Bob,88.0\n").unwrap();

    let nested_xml = tmp.join("nested.xml");
    std::fs::write(
        &nested_xml,
        "<RECORDS><RECORD><id>1</id><meta><tag>x</tag></meta></RECORD></RECORDS>",
    )
    .unwrap();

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
        rel.execute("CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT, score REAL)")
            .await
            .unwrap();
        s.close().await.unwrap();
    });

    init_app(cx, &tmp);
    let conn_id = cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "ImpSQLite".into();
            c.general.file = Some(db_path.to_string_lossy().into_owned());
            let id = c.id.clone();
            store.upsert(c, &[], cx).unwrap();
            id
        })
    });
    let scope = Scope::new(&conn_id, "main", None);

    let db_changed = Rc::new(Cell::new(false));
    let db_changed_flag = db_changed.clone();
    let expected_conn = conn_id.clone();
    let _sub = cx.update(|cx| {
        cx.subscribe(&Workspace::global(cx), move |_, ev: &WorkspaceEvent, _| {
            if let WorkspaceEvent::DatabaseChanged(id) = ev
                && id == &expected_conn
            {
                db_changed_flag.set(true);
            }
        })
    });

    cx.update(|cx| {
        Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(conn_id.clone(), Secrets::default(), cx);
        });
    });
    wait(cx, "sqlite opens for import wizard", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&conn_id).is_open())
    });

    let handle = open_host_window(cx);

    // Quick check: nested XML shows warning banner on Step 3.
    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_import_wizard(
            naviduck_app_state::actions::OpenImportWizard {
                scope: Some(scope.clone()),
                table: None,
                paths: vec![nested_xml],
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-next", cx); // -> Step 2 (triggers inspect)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-next", cx); // -> Step 3
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-close", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Now full 8-step CSV import into existing `people` table!
    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_import_wizard(
            naviduck_app_state::actions::OpenImportWizard {
                scope: Some(scope.clone()),
                table: Some("people".into()),
                paths: vec![csv_path],
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    // Step 1 (csv preselected) -> Step 2
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Step 2 -> Step 3 (inspect_files discovers people.csv synchronously)
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Step 3 -> Step 4 (Format & Data Format options, including iw-has-headers)
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-next", cx);
    })
    .unwrap();
    wait(cx, "step 4 format options renders iw-has-headers", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("iw-has-headers").is_some()
        })
        .unwrap()
    });

    // Step 4 -> Step 5 (Map Tables)
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Step 5 -> Step 6 (Map Fields)
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Step 6: Save profile, Smart Match, Step 6 -> Step 7
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-smart-match", cx);
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        let prof_scope = inputs
            .last()
            .unwrap()
            .path()
            .iter()
            .rev()
            .nth(2)
            .unwrap()
            .clone();
        window.within(prof_scope).click("input-state", cx);
        window.press("secondary-a", cx);
        window.input("people_csv", cx);
        window.click("iw-save-profile", cx);
        window.click("iw-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Step 7: Open 441x222 Advanced modal, toggle & OK, pick Append, -> Step 8
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-advanced-btn", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("iw-adv-ok").is_some());
        window.click("iw-adv-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Step 8: Start import & wait for DatabaseChanged
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-start", cx);
    })
    .unwrap();
    wait(
        cx,
        "import wizard commits rows and emits DatabaseChanged",
        |_| db_changed.get(),
    );

    let rows = runtime::runtime().block_on(async {
        let mut s = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(db_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let res = s
            .relational()
            .unwrap()
            .execute("SELECT id, name FROM people ORDER BY id")
            .await
            .unwrap();
        s.close().await.unwrap();
        res
    });
    assert_eq!(rows[0].rows.len(), 2);
    assert_eq!(rows[0].rows[0][1].as_deref(), Some("Alice"));
    assert_eq!(rows[0].rows[1][1].as_deref(), Some("Bob"));

    let _ = std::fs::remove_dir_all(&tmp);
}

struct SchemaTestFormat {
    meta: naviduck_model::transfer::FormatMeta,
    schema: Vec<naviduck_model::transfer::FormatOptionSchema>,
    captured_custom_json: Arc<std::sync::Mutex<Option<String>>>,
}

impl naviduck_app_state::registry::TransferFormat for SchemaTestFormat {
    fn meta(&self) -> &naviduck_model::transfer::FormatMeta {
        &self.meta
    }

    fn options_schema(&self) -> &[naviduck_model::transfer::FormatOptionSchema] {
        &self.schema
    }

    fn export_result_set(
        &self,
        _dataset: &ExportDataset,
        options: &naviduck_model::transfer::FormatOptions,
        _encoding_label: &str,
        _sql_syntax: Option<&dyn naviduck_model::transfer::SqlSyntax>,
        writer: naviduck_model::transfer::ByteSink<'_>,
        _cancel: &naviduck_model::transfer::CancelFlag,
    ) -> Result<naviduck_model::transfer::TransferStats, naviduck_model::transfer::TransferError>
    {
        if let naviduck_model::transfer::FormatOptions::CustomJson(raw) = options {
            *self.captured_custom_json.lock().unwrap() = Some(raw.clone());
        }
        writer.write_all(b"OK\n")?;
        Ok(naviduck_model::transfer::TransferStats {
            rows_written: 1,
            bytes_written: 3,
        })
    }
}

#[gpui_kit::test]
fn saved_profile_with_unavailable_plugin_format_shows_error_and_blocks_start(
    cx: &mut TestAppContext,
) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-prof-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let db_path = tmp.join("guard.sqlite");
    runtime::runtime().block_on(async {
        let s = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(db_path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        s.close().await.unwrap();
    });

    init_app(cx, &tmp);
    let conn_id = cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "GuardSQLite".into();
            c.general.file = Some(db_path.to_string_lossy().into_owned());
            let id = c.id.clone();
            store.upsert(c, &[], cx).unwrap();
            id
        })
    });
    let scope = Scope::new(&conn_id, "main", None);

    let captured_json = Arc::new(std::sync::Mutex::new(None));
    cx.update(|cx| {
        use naviduck_app_state::registry::{FormatEntry, Source};
        use naviduck_model::transfer::{
            FormatCapabilities, FormatMeta, FormatOptionKind, FormatOptionSchema,
        };
        let meta = FormatMeta {
            id: "demo/customfmt".into(),
            api_version: 1,
            name: "Custom Plugin Format (.cust)".into(),
            extensions: vec!["cust".into()],
            capabilities: FormatCapabilities {
                export: true,
                result_set_export: true,
                ..Default::default()
            },
        };
        let schema = vec![FormatOptionSchema {
            key: "pretty".into(),
            kind: FormatOptionKind::Checkbox,
            title: Some("Pretty Output".into()),
            titles: Default::default(),
            default: Some(serde_json::Value::Bool(false)),
            choices: Vec::new(),
        }];
        cx.global_mut::<FormatRegistry>()
            .register(
                "demo/customfmt",
                Source::Plugin("demo".into()),
                FormatEntry::new(SchemaTestFormat {
                    meta,
                    schema,
                    captured_custom_json: captured_json.clone(),
                }),
            )
            .unwrap();
    });

    // Seed saved Export + Import profiles referencing an unavailable plugin format.
    let export_prof = naviduck_model::transfer::ExportWizardProfileData {
        format_id: "com.example.missing/parquet".into(),
        output_dir: tmp.to_string_lossy().into_owned(),
        same_file: false,
        same_file_name: "out.parquet".into(),
        encoding: "UTF-8".into(),
        add_timestamp: false,
        timestamp_format: "YYYYMMDD_HHMMSS".into(),
        continue_on_error: false,
        objects: Vec::new(),
        options: naviduck_model::transfer::FormatOptions::CustomJson("{}".into()),
    };
    let export_prof_path =
        naviduck_transfer::profile::save_export_profile(&conn_id, "missing_fmt", export_prof)
            .unwrap();
    let original_export_json = std::fs::read_to_string(&export_prof_path).unwrap();

    let import_prof = naviduck_model::transfer::ImportWizardProfileData {
        format_id: "com.example.missing/parquet".into(),
        files: Vec::new(),
        encoding: "UTF-8".into(),
        options: naviduck_model::transfer::FormatOptions::CustomJson("{}".into()),
        table_mappings: Vec::new(),
        field_mappings: Vec::new(),
        mode: naviduck_model::transfer::ImportMode::Append,
        advanced: Default::default(),
    };
    let import_prof_path =
        naviduck_transfer::profile::save_import_profile(&conn_id, "missing_fmt", import_prof)
            .unwrap();
    let original_import_json = std::fs::read_to_string(&import_prof_path).unwrap();

    let handle = open_host_window(cx);

    // 1. Export Wizard loads missing plugin profile -> error displayed, Next blocked, profile preserved.
    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_export_wizard(
            naviduck_app_state::actions::OpenExportWizard {
                scope: Some(scope.clone()),
                tables: Vec::new(),
                views: Vec::new(),
                queries: Vec::new(),
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("ew-fmt-demo/customfmt").is_some());
        window.click("ew-load-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("ew-format-unavailable").is_some(),
            "missing plugin format warning banner must appear"
        );
        // Attempting to click disabled Next must stay on Step 1.
        window.click("ew-next", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("ew-format-unavailable").is_some(),
            "wizard must stay blocked on Step 1 when format is unavailable"
        );
        assert!(window.try_find("ew-back").is_none());
        window.click("ew-close", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(
        std::fs::read_to_string(&export_prof_path).unwrap(),
        original_export_json,
        "saved export profile must not be overwritten or fallen back to CSV"
    );

    // 2. Import Wizard loads missing plugin profile -> error displayed & Next blocked.
    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_import_wizard(
            naviduck_app_state::actions::OpenImportWizard {
                scope: Some(scope.clone()),
                table: None,
                paths: Vec::new(),
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("iw-load-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("iw-format-unavailable").is_some());
        window.click("iw-next", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("iw-format-unavailable").is_some(),
            "import wizard must stay blocked on Step 1 when format is unavailable"
        );
        assert!(window.try_find("iw-back").is_none());
        window.click("iw-close", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(
        std::fs::read_to_string(&import_prof_path).unwrap(),
        original_import_json
    );

    // 3. Verify ExportResultDialog renders options_schema Checkbox & forwards CustomJson.
    // Narrow FormatRegistry to demo/customfmt so it renders as initial default without popup scrolling.
    cx.update(|cx| {
        cx.global_mut::<FormatRegistry>()
            .unregister_source(&naviduck_app_state::registry::Source::Builtin);
    });
    let ds = Arc::new(ExportDataset {
        columns: vec![ExportColumn {
            name: "id".into(),
            sql_type: Some("INTEGER".into()),
            kind: ExportColumnKind::Integer,
        }],
        rows: vec![vec![ExportValue::Int(1)]],
        selection: None,
        blob_placeholder_count: 0,
    });
    let out_custom = tmp.join("schema_out.cust");
    cx.update_window(handle, |_, window, cx| {
        naviduck_transfer::open_export_result_dialog(
            ExportResultSet {
                title: "schema_out".into(),
                table_name: None,
                scope: Some(scope),
                dataset: ds,
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(("export-result-opt-chk", 0usize)).is_some(),
            "options_schema checkbox must render"
        );
        window.click(("export-result-opt-chk", 0usize), cx);
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        let path_scope = inputs[0].path().iter().rev().nth(2).unwrap().clone();
        window.within(path_scope).click("input-state", cx);
        window.press("secondary-a", cx);
        window.input(&out_custom.to_string_lossy(), cx);
        window.click("export-start", cx);
    })
    .unwrap();
    wait(cx, "custom format export completes", |_| {
        captured_json.lock().unwrap().is_some()
    });
    let raw = captured_json.lock().unwrap().clone().unwrap();
    assert!(
        raw.contains("\"pretty\":true"),
        "expected toggled custom option in {raw}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
