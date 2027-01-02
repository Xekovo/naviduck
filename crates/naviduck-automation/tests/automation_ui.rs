//! Headless UI tests for Batch Job List, Batch Job Designer, Parameters/SMTP Email,
//! and Schedule Setup (`F-AUTO-004`, `F-AUTO-005`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::component::dock::{DockArea, panel_handle};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, Keystroke, TestAppContext, Window,
    WindowBounds, WindowOptions, px, size,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_automation::{
    BatchJobEditorPanel, BatchJobListPanel, set_launchd_controller_override,
    set_smtp_sender_override,
};
use naviduck_automation_core::schedule::MockLaunchdController;
use naviduck_automation_core::smtp::MockSmtpSender;
use naviduck_db::{ConnectParams, connect, runtime::runtime};
use naviduck_model::automation::{JobRunStatus, list_jobs_in, load_latest_run_record_in};
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::{ObjectKind, ObjectRef, Scope};
use naviduck_model::queries;
use naviduck_model::transfer::{
    ExportObjectKind, ExportSourceObject, ExportWizardProfileData, FormatOptions,
};
use naviduck_sqlite::SqliteDriver;
use naviduck_test_support::{open_window, wait_with};
use naviduck_transfer_core::profile::save_export_profile_in;
use naviduck_ui::tabs;

static NAVIDUCK_HOME_LOCK: Mutex<()> = Mutex::new(());

fn wait(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    wait_with(
        cx,
        what,
        Duration::from_secs(10),
        Duration::from_millis(20),
        false,
        done,
    );
}

fn open_dock_panel<P: gpui_kit::component::dock::Panel>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<P> + 'static,
) -> AnyWindowHandle {
    open_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                // raw-px: fixed headless viewport for UI tests.
                size(px(1200.), px(780.)),
            ))),
            ..Default::default()
        },
        move |window, cx| {
            let dock = cx.new(|cx| DockArea::new("test-dock", None, window, cx));
            let panel = build(window, cx);
            dock.update(cx, |d, cx| {
                d.add_panel_view(
                    panel_handle(panel),
                    gpui_kit::component::dock::DockPlacement::Center,
                    None,
                    window,
                    cx,
                );
            });
            cx.new(|cx| Root::new(dock, window, cx))
        },
    )
    .0
}

#[gpui_kit::test]
fn batch_job_designer_list_run_email_and_schedule_lifecycle(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!(
        "naviduck-auto-batch-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    // SAFETY: isolated under NAVIDUCK_HOME_LOCK for this test process.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &tmp) };

    let db_path = tmp.join("batch_ui.db");
    runtime().block_on(async {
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
        s.relational()
            .unwrap()
            .execute("CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT);")
            .await
            .unwrap();
        s.close().await.unwrap();
    });

    let mock_smtp = Arc::new(MockSmtpSender::default());
    let mock_launchd = Arc::new(MockLaunchdController::default());

    let mut conn = Connection::new("sqlite");
    conn.name = "UI Batch SQLite".into();
    conn.general.file = Some(db_path.to_string_lossy().into_owned());
    let conn_id = conn.id.clone();

    let smtp_clone = Arc::clone(&mock_smtp);
    let launchd_clone = Arc::clone(&mock_launchd);
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        gpui_kit::init(cx);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        tabs::init(cx);
        naviduck_session::init(cx);
        naviduck_automation::init(cx);
        set_smtp_sender_override(smtp_clone, cx);
        set_launchd_controller_override(launchd_clone, cx);
        rust_i18n::set_locale("en");
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.set_key(Key::random());
            s.upsert(conn, &[], cx).unwrap();
        });
    });

    // Seed one saved SQL query and one export profile.
    let q_ref = ObjectRef {
        scope: Scope::new(&conn_id, "main", None),
        kind: ObjectKind::Query,
        name: "seed_item".into(),
    };
    std::fs::create_dir_all(
        queries::path_in(&tmp, &q_ref.scope, &q_ref.name)
            .parent()
            .unwrap(),
    )
    .unwrap();
    std::fs::write(
        queries::path_in(&tmp, &q_ref.scope, &q_ref.name),
        "INSERT INTO items(id, label) VALUES (1, 'from-ui');",
    )
    .unwrap();

    let export_dir = tmp.join("exports");
    let out_csv = export_dir.join("items_out.csv");
    save_export_profile_in(
        &tmp,
        &conn_id,
        "export_items",
        ExportWizardProfileData {
            database: "main".into(),
            schema: None,
            format_id: "csv".into(),
            output_dir: export_dir.to_string_lossy().into_owned(),
            same_file: false,
            same_file_name: String::new(),
            encoding: "UTF-8".into(),
            add_timestamp: false,
            timestamp_format: "YYYYMMDD".into(),
            continue_on_error: false,
            options: FormatOptions::default_for("csv"),
            objects: vec![ExportSourceObject {
                name: "items".into(),
                kind: ExportObjectKind::Table,
                output_filename: "items_out.csv".into(),
                selected: true,
                all_fields: true,
                selected_columns: Vec::new(),
            }],
        },
    )
    .unwrap();

    // 1. Open BatchJobEditorPanel, add both available jobs, attach export to email,
    //    configure SMTP email parameters, and Save.
    let editor_win = open_dock_panel(cx, BatchJobEditorPanel::new_untitled);
    cx.update_window(editor_win, |_, window, cx| {
        window.render_frame(cx);
        window.click(("batch-avail-row", 0usize), cx);
        window.click("batch-task-add", cx);
        window.render_frame(cx);
        window.click(("batch-avail-row", 1usize), cx);
        window.click("batch-task-add", cx);
        window.render_frame(cx);
        window.click(("batch-sel-attach", 1usize), cx);
        window.render_frame(cx);
        window.click("batch-editor-params", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(editor_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("auto-param-continue", cx);
        window.click("auto-param-email-enable", cx);
        window.render_frame(cx);
        window
            .within("auto-param-smtp-host")
            .click("input-state", cx);
        window.input("smtp.example.test", cx);
        window.within("auto-param-from").click("input-state", cx);
        window.input("noreply@example.test", cx);
        window.within("auto-param-to").click("input-state", cx);
        window.input("ops@example.test", cx);
        window.click("auto-param-ok", cx);
        window.render_frame(cx);
        window.click("batch-editor-save", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let jobs = list_jobs_in(&tmp);
    assert_eq!(jobs.len(), 1);
    let job_id = jobs[0].job.id.clone();
    assert_eq!(jobs[0].job.tasks.len(), 2);
    assert!(jobs[0].job.continue_on_error);
    assert!(jobs[0].job.email.enabled);

    // 2. Open BatchJobListPanel, run the job, and verify execution + email attachment.
    let list_win = open_dock_panel(cx, BatchJobListPanel::shared);
    cx.update_window(list_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("batch-list-run", cx);
    })
    .unwrap();

    wait(cx, "batch run record written", |_| {
        load_latest_run_record_in(&tmp, &job_id).is_some()
    });
    let rec = load_latest_run_record_in(&tmp, &job_id).unwrap();
    assert_eq!(rec.summary.status, JobRunStatus::Success);
    assert_eq!(rec.summary.tasks_succeeded, 2);
    assert!(out_csv.is_file());
    let sent = mock_smtp.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.attachments.len(), 1);

    // 3. Configure Schedule Setup with invalid cron rejection then valid save + launchd install.
    cx.update_window(list_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("batch-list-schedule", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let right = Keystroke::parse("right").unwrap();
    let bs = Keystroke::parse("backspace").unwrap();
    cx.update_window(list_win, |_, window, cx| {
        window.render_frame(cx);
        window.within("sched-hour").click("input-state", cx);
        for _ in 0..4 {
            window.dispatch_keystroke(right.clone(), cx);
        }
        for _ in 0..4 {
            window.dispatch_keystroke(bs.clone(), cx);
        }
        window.input("99", cx);
        window.render_frame(cx);
        window.click("sched-ok-btn", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Verify invalid hour keeps schedule uninstalled, then replace with valid "2".
    assert!(mock_launchd.installed.lock().unwrap().is_empty());
    cx.update_window(list_win, |_, window, cx| {
        window.render_frame(cx);
        window.within("sched-hour").click("input-state", cx);
        for _ in 0..4 {
            window.dispatch_keystroke(right.clone(), cx);
        }
        for _ in 0..4 {
            window.dispatch_keystroke(bs.clone(), cx);
        }
        window.input("2", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(list_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("sched-ok-btn", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(mock_launchd.installed.lock().unwrap().len(), 1);

    // 4. Delete the job and confirm launchd agent is uninstalled.
    cx.update_window(list_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("batch-list-delete", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(list_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("batch-delete-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert!(list_jobs_in(&tmp).is_empty());
    assert_eq!(mock_launchd.uninstalled.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&tmp);
}
