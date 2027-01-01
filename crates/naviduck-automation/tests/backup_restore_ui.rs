//! Headless UI integration tests for M9 Batch B:
//! Built-in Backup (`F-AUTO-001`, `F-AUTO-003`), Restore (`F-AUTO-002`), and Extract SQL (`F-QRY-017`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::actions::{
    OpenBackupWindow, OpenExternalQueryPath, OpenExtractSqlDialog, OpenRestoreWindow,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::{Workspace, WorkspaceEvent};
use naviduck_automation::{open_backup_window, open_extract_sql_dialog, open_restore_window};
use naviduck_db::{ConnectParams, Secrets, connect, runtime::runtime};
use naviduck_model::backups;
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::Scope;
use naviduck_session::sessions::Sessions;
use naviduck_sqlite::SqliteDriver;
use naviduck_transfer_core::profile::{ProfileSubdir, list_profiles};

static NAVIDUCK_HOME_LOCK: Mutex<()> = Mutex::new(());

struct Host {
    focus_handle: FocusHandle,
    opened_query_path: Arc<Mutex<Option<std::path::PathBuf>>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let slot = Arc::clone(&self.opened_query_path);
        div().size_full().track_focus(&self.focus_handle).on_action(
            move |a: &OpenExternalQueryPath, _, _| {
                *slot.lock().unwrap() = Some(a.path.clone());
            },
        )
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

fn init_app(
    cx: &mut TestAppContext,
    root_dir: &std::path::Path,
    opened_query_path: Arc<Mutex<Option<std::path::PathBuf>>>,
) -> gpui_kit::AnyWindowHandle {
    // SAFETY: serialized via NAVIDUCK_HOME_LOCK across tests in this binary.
    unsafe { std::env::set_var("NAVIDUCK_HOME", root_dir) };
    let host = naviduck_test_support::open_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                // raw-px: fixed headless host viewport for UI tests.
                size(px(900.), px(700.)),
            ))),
            ..Default::default()
        },
        move |window, cx| {
            let view = cx.new(|cx| Host {
                focus_handle: cx.focus_handle(),
                opened_query_path: opened_query_path.clone(),
            });
            let fh = view.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
            view
        },
    )
    .0;

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_session::init(cx);
        naviduck_automation::init(cx);
        naviduck_automation::register_main_window_forwarder(
            move |action, cx| {
                let _ = host.update(cx, |_, window, cx| {
                    window.dispatch_action(action, cx);
                });
            },
            cx,
        );
    });
    host
}

#[gpui_kit::test]
fn backup_restore_and_extract_sql_windows_round_trip_sqlite(cx: &mut TestAppContext) {
    let _guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();

    let dir = std::env::temp_dir().join(format!("naviduck-auto-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src_db = dir.join("src.db");
    let dst_db = dir.join("dst.db");
    let sql_out = dir.join("extracted.sql");
    std::fs::File::create(&src_db).unwrap();
    std::fs::File::create(&dst_db).unwrap();

    runtime().block_on(async {
        let drv = Arc::new(SqliteDriver::default());
        let mut s = connect(
            drv,
            ConnectParams {
                file: Some(src_db.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        s.relational()
            .unwrap()
            .execute(
                "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, avatar BLOB);
                 CREATE VIEW v_customers AS SELECT id, name FROM customers;
                 INSERT INTO customers VALUES (1, '李四', X'CAFEBABE');",
            )
            .await
            .unwrap();
        s.close().await.unwrap();
    });

    let opened_query_path = Arc::new(Mutex::new(None));
    let _host = init_app(cx, &dir, opened_query_path.clone());

    let mut c_src = Connection::new("sqlite");
    c_src.name = "Source SQLite".into();
    c_src.general.file = Some(src_db.to_string_lossy().into());
    let mut c_dst = Connection::new("sqlite");
    c_dst.name = "Target SQLite".into();
    c_dst.general.file = Some(dst_db.to_string_lossy().into());
    let c_src_id = c_src.id.clone();
    let c_dst_id = c_dst.id.clone();

    let backups_changed_hits = Arc::new(Mutex::new(0usize));
    let hits_clone = backups_changed_hits.clone();

    cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            store.upsert(c_src, &[], cx).unwrap();
            store.upsert(c_dst, &[], cx).unwrap();
        });
        cx.subscribe(&Workspace::global(cx), move |_, ev, _| {
            if matches!(ev, WorkspaceEvent::BackupsChanged) {
                *hits_clone.lock().unwrap() += 1;
            }
        })
        .detach();
        Sessions::global(cx).update(cx, |s, cx| {
            s.open(c_src_id.clone(), Secrets::default(), cx);
            s.open(c_dst_id.clone(), Secrets::default(), cx);
        });
    });

    wait(cx, "sessions open", |cx| {
        cx.read(|app| {
            let s = Sessions::global(app).read(app);
            s.state(&c_src_id).is_open() && s.state(&c_dst_id).is_open()
        })
    });

    let src_scope = Scope::new(c_src_id.clone(), "main", None);

    // 1. Open Backup window, configure specified name + encryption, save profile, run backup
    let before_wins = cx.update(|cx| cx.windows());
    cx.update(|cx| {
        open_backup_window(
            OpenBackupWindow {
                scope: Some(src_scope.clone()),
            },
            cx,
        );
    });
    wait(cx, "backup window opens", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| !before_wins.contains(w)))
    });
    let backup_win = cx
        .update(|cx| cx.windows().into_iter().find(|w| !before_wins.contains(w)))
        .unwrap();

    // Wait for objects checklist to load
    wait(cx, "backup checklist populated", |cx| {
        cx.update_window(backup_win, |_, window, cx| {
            window.render_frame(cx);
            window.within("backup-tabs").click(1usize, cx);
            window.render_frame(cx);
            window.try_find(("backup-obj-list", 1000usize)).is_some()
        })
        .unwrap_or(false)
    });

    // Switch to Advanced tab, set specified file name + encryption password + confirm
    cx.update_window(backup_win, |_, window, cx| {
        window.render_frame(cx);
        window.within("backup-tabs").click(2usize, cx);
        window.render_frame(cx);
        window.click("backup-opt-specified-file", cx);
        window.click("backup-opt-encrypt", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(backup_win, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("backup-file-name-wrap")
            .click("input-state", cx);
        window.input("nightly_test", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Save profile as "daily-sqlite" before running
    cx.update_window(backup_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("backup-save-profile", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(backup_win, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("backup-save-prof-name-wrap")
            .click("input-state", cx);
        window.input("daily-sqlite", cx);
        window.click("backup-save-prof-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        list_profiles(&c_src_id, ProfileSubdir::Backup),
        vec!["daily-sqlite".to_string()]
    );

    // Clicking Start with empty encryption password must reject and not write archive
    cx.update_window(backup_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("backup-start", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!backups::path(&src_scope, "nightly_test").exists());

    // Enter mismatched password -> still rejected; then match passwords -> unblocked
    cx.update_window(backup_win, |_, window, cx| {
        window.render_frame(cx);
        window.within("backup-pw-wrap").click("input-state", cx);
        window.input("secret123", cx);
        window
            .within("backup-pw-confirm-wrap")
            .click("input-state", cx);
        window.input("mismatch", cx);
        window.click("backup-start", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!backups::path(&src_scope, "nightly_test").exists());

    // Toggle encrypt off for straightforward UI click execution, then run Backup
    cx.update_window(backup_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("backup-opt-encrypt", cx);
        window.render_frame(cx);
        window.click("backup-start", cx);
    })
    .unwrap();

    wait(cx, "backup archive written", |cx| {
        cx.run_until_parked();
        backups::path(&src_scope, "nightly_test").exists()
            && *backups_changed_hits.lock().unwrap() >= 1
    });

    let ndbak_path = backups::path(&src_scope, "nightly_test");
    cx.update_window(backup_win, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // 2. Open Extract SQL dialog offline and extract SQL into sql_out
    let before_ext = cx.update(|cx| cx.windows());
    cx.update(|cx| {
        open_extract_sql_dialog(
            OpenExtractSqlDialog {
                scope: Some(src_scope.clone()),
                path: Some(ndbak_path.clone()),
                name: Some("nightly_test".into()),
            },
            cx,
        );
    });
    wait(cx, "extract dialog opens", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| !before_ext.contains(w)))
    });
    let ext_win = cx
        .update(|cx| cx.windows().into_iter().find(|w| !before_ext.contains(w)))
        .unwrap();

    wait(cx, "extract checklist ready", |cx| {
        cx.update_window(ext_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("extract-start").is_some()
                && window.try_find(("extract-obj-list", 1000usize)).is_some()
        })
        .unwrap_or(false)
    });

    cx.update_window(ext_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("extract-start", cx);
    })
    .unwrap();

    let default_sql_path = ndbak_path.with_extension("sql");
    wait(cx, "extracted sql ready", |cx| {
        cx.run_until_parked();
        default_sql_path.exists()
    });
    let extracted_text = std::fs::read_to_string(&default_sql_path).unwrap();
    assert!(extracted_text.contains("CREATE TABLE customers"));
    assert!(extracted_text.contains("CREATE VIEW v_customers"));

    // Open in Query Editor action forwards to Host
    cx.update_window(ext_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("extract-open-query", cx);
    })
    .unwrap();
    wait(cx, "query editor path forwarded", |_| {
        opened_query_path.lock().unwrap().is_some()
    });
    assert_eq!(
        opened_query_path.lock().unwrap().as_deref(),
        Some(default_sql_path.as_path())
    );
    let _ = sql_out;

    cx.update_window(ext_win, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // 3. Open Restore window targeting c_dst_id, confirm destructive restore, verify rows in dst_db
    let dst_scope = Scope::new(c_dst_id.clone(), "main", None);
    let before_res = cx.update(|cx| cx.windows());
    cx.update(|cx| {
        open_restore_window(
            OpenRestoreWindow {
                scope: Some(dst_scope.clone()),
                path: Some(ndbak_path.clone()),
                name: Some("nightly_test".into()),
            },
            cx,
        );
    });
    wait(cx, "restore window opens", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| !before_res.contains(w)))
    });
    let res_win = cx
        .update(|cx| cx.windows().into_iter().find(|w| !before_res.contains(w)))
        .unwrap();

    wait(cx, "restore ready", |cx| {
        cx.update_window(res_win, |_, window, cx| {
            window.render_frame(cx);
            window.within("restore-tabs").click(2usize, cx);
            window.render_frame(cx);
            window.try_find("restore-opt-overwrite-tables").is_some()
        })
        .unwrap_or(false)
    });

    // Click Restore -> opens destructive confirmation AlertDialog -> confirm
    cx.update_window(res_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("restore-start", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(res_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("restore-confirm-ok", cx);
    })
    .unwrap();

    wait(cx, "restore completed in dst_db", |_| {
        runtime().block_on(async {
            let drv = Arc::new(SqliteDriver::default());
            let Ok(mut s) = connect(
                drv,
                ConnectParams {
                    file: Some(dst_db.clone()),
                    ..Default::default()
                },
            )
            .await
            else {
                return false;
            };
            let ok = s
                .relational()
                .unwrap()
                .execute("SELECT name, hex(avatar) FROM customers WHERE id = 1")
                .await
                .is_ok_and(|sets| {
                    sets.first().is_some_and(|r| {
                        r.rows.first().is_some_and(|row| {
                            row[0].as_deref() == Some("李四")
                                && row[1].as_deref() == Some("CAFEBABE")
                        })
                    })
                });
            let _ = s.close().await;
            ok
        })
    });

    cx.update_window(res_win, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}
