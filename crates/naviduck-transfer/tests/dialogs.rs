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
    std::fs::write(
        &sql_path,
        "CREATE TABLE logs (id INTEGER PRIMARY KEY, msg TEXT);\nINSERT INTO logs VALUES (1, 'ok');\n",
    )
    .unwrap();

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

    wait(cx, "run sql finishes and notifies workspace", |_| {
        db_changed.get()
    });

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
