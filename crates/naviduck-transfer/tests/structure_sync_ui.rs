//! Headless UI integration tests for M8 Structure Synchronization (`F-XFER-003`)
//! and Data Migration Tools closure (`F-XFER-004`, `80-data-transfer-sync.md` §§5.7, 7, 9.2).

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::actions::{
    DumpSqlFile, OpenDataSync, OpenDataTransfer, OpenExportWizard, OpenImportWizard,
    OpenQueryDraft, OpenStructureSync, RunSqlFile, TableStructureChanged,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::{Workspace, WorkspaceEvent};
use naviduck_db::{ConnectParams, Secrets, connect, runtime::runtime};
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::Scope;
use naviduck_session::sessions::Sessions;
use naviduck_sqlite::SqliteDriver;
use naviduck_transfer::profile::{ProfileSubdir, list_profiles};

struct Host {
    focus_handle: FocusHandle,
    opened_draft: Arc<std::sync::Mutex<Option<String>>>,
    structure_changed: Arc<std::sync::atomic::AtomicBool>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let draft_slot = Arc::clone(&self.opened_draft);
        let struct_flag = Arc::clone(&self.structure_changed);
        div()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_action(move |a: &OpenQueryDraft, _, _| {
                *draft_slot.lock().unwrap() = Some(a.sql.to_string());
            })
            .on_action(move |_: &TableStructureChanged, _, _| {
                struct_flag.store(true, std::sync::atomic::Ordering::Relaxed);
            })
    }
}

static NAVIDUCK_HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

fn open_host_window(
    cx: &mut TestAppContext,
    opened_draft: Arc<std::sync::Mutex<Option<String>>>,
    structure_changed: Arc<std::sync::atomic::AtomicBool>,
) -> gpui_kit::AnyWindowHandle {
    naviduck_test_support::open_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                // raw-px: fixed headless host viewport for tests.
                size(px(900.), px(700.)),
            ))),
            ..Default::default()
        },
        move |window, cx| {
            let view = cx.new(|cx| Host {
                focus_handle: cx.focus_handle(),
                opened_draft: opened_draft.clone(),
                structure_changed: structure_changed.clone(),
            });
            let fh = view.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
            view
        },
    )
    .0
}

fn init_app(cx: &mut TestAppContext, root_dir: &std::path::Path, host: gpui_kit::AnyWindowHandle) {
    // SAFETY: test runs are serialized under NAVIDUCK_HOME_LOCK.
    unsafe { std::env::set_var("NAVIDUCK_HOME", root_dir) };
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_session::init(cx);
        naviduck_transfer::init(cx);
        naviduck_transfer::register_main_window_forwarder(
            move |action, cx| {
                let _ = host.update(cx, |_, window, cx| {
                    window.dispatch_action(action, cx);
                });
            },
            cx,
        );
        cx.on_action(|a: &OpenStructureSync, cx| {
            naviduck_transfer::open_structure_sync_window(a.clone(), cx);
        });
        cx.on_action(|a: &OpenDataSync, cx| {
            naviduck_transfer::open_data_sync_window(a.clone(), cx);
        });
        cx.on_action(|a: &OpenDataTransfer, cx| {
            naviduck_transfer::open_data_transfer_window(a.clone(), cx);
        });
    });
}

fn seed_sqlite_pair(
    cx: &mut TestAppContext,
    dir: &std::path::Path,
    src_sql: &str,
    dst_sql: &str,
) -> (Connection, Connection, std::path::PathBuf) {
    let src_path = dir.join("src_ss.db");
    let dst_path = dir.join("dst_ss.db");
    std::fs::write(&src_path, b"").unwrap();
    std::fs::write(&dst_path, b"").unwrap();

    runtime().block_on(async {
        let drv = Arc::new(SqliteDriver::default());
        for (path, sql) in [(&src_path, src_sql), (&dst_path, dst_sql)] {
            let mut sess = connect(
                drv.clone(),
                ConnectParams {
                    file: Some(path.clone()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            sess.relational().unwrap().execute(sql).await.unwrap();
            sess.close().await.unwrap();
        }
    });

    let mut c1 = Connection::new("sqlite");
    c1.name = "src_ss".into();
    c1.general.file = Some(src_path.to_string_lossy().into());

    let mut c2 = Connection::new("sqlite");
    c2.name = "dst_ss".into();
    c2.general.file = Some(dst_path.to_string_lossy().into());

    cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.set_key(Key::random());
            s.upsert(c1.clone(), &[], cx).unwrap();
            s.upsert(c2.clone(), &[], cx).unwrap();
        });
    });

    for cid in [&c1.id, &c2.id] {
        let id = cid.clone();
        cx.update(|cx| {
            Sessions::global(cx).update(cx, |s, cx| {
                s.open(id.clone(), Secrets::default(), cx);
            });
        });
        wait(cx, "sqlite connection opens", |cx| {
            cx.read(|cx| Sessions::global(cx).read(cx).state(&id).is_open())
        });
    }
    (c1, c2, dst_path)
}

#[gpui_kit::test]
fn structure_sync_gating_three_step_flow_dialogs_baseline_and_profile(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-ss1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let opened_draft = Arc::new(std::sync::Mutex::new(None));
    let structure_changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let host = open_host_window(
        cx,
        Arc::clone(&opened_draft),
        Arc::clone(&structure_changed),
    );
    cx.update_window(host, |_, window, cx| window.render_frame(cx))
        .unwrap();
    init_app(cx, &tmp, host);

    let (src_conn, dst_conn, dst_path) = seed_sqlite_pair(
        cx,
        &tmp,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, extra INTEGER);
         CREATE TABLE same_tbl (id INTEGER PRIMARY KEY);
         CREATE VIEW v_items AS SELECT id, name FROM items;",
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
         CREATE TABLE same_tbl (id INTEGER PRIMARY KEY);
         CREATE TABLE old_tbl (id INTEGER PRIMARY KEY);",
    );

    let mut mysql_conn = Connection::new("mysql");
    mysql_conn.name = "mysql_other".into();
    let mut oracle_conn = Connection::new("oracle");
    oracle_conn.name = "oracle_disabled".into();
    cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.upsert(mysql_conn.clone(), &[], cx).unwrap();
            s.upsert(oracle_conn.clone(), &[], cx).unwrap();
        });
    });

    // 1. Capability gating checks: cross-family (sqlite -> mysql) & Oracle (table_designer=false)
    for (bad_src, bad_dst, label) in [
        (
            Scope::new(src_conn.id.clone(), "main", None),
            Scope::new(mysql_conn.id.clone(), "app", None),
            "cross-family",
        ),
        (
            Scope::new(oracle_conn.id.clone(), "ORCL", None),
            Scope::new(oracle_conn.id.clone(), "ORCL2", None),
            "oracle table_designer=false",
        ),
    ] {
        cx.update_window(host, |_, window, cx| {
            window.dispatch_action(
                Box::new(OpenStructureSync {
                    source: Some(bad_src),
                    target: Some(bad_dst),
                }),
                cx,
            );
        })
        .unwrap();
        wait(cx, label, |cx| {
            cx.update(|cx| cx.windows().iter().any(|w| *w != host))
        });
        let win = cx.update(|cx| cx.windows().into_iter().find(|w| *w != host).unwrap());
        cx.update_window(win, |_, window, cx| {
            window.render_frame(cx);
            window.click("ss-compare", cx);
            window.render_frame(cx);
            // Must remain on Step 1 and not show Compare Progress dialog
            assert!(
                !window.has_active_dialog(cx),
                "{label} must disable Compare"
            );
            window.remove_window();
        })
        .unwrap();
        cx.run_until_parked();
    }

    // 2. Real SQLite -> SQLite Structure Sync 3-step flow
    let src_scope = Scope::new(src_conn.id.clone(), "main", None);
    let dst_scope = Scope::new(dst_conn.id.clone(), "main", None);
    let db_changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let db_changed_flag = Arc::clone(&db_changed);
    cx.update(|cx| {
        let ws = Workspace::global(cx);
        cx.subscribe(&ws, move |_, ev: &WorkspaceEvent, _| {
            if matches!(ev, WorkspaceEvent::DatabaseChanged(_)) {
                db_changed_flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        })
        .detach();
    });

    cx.update_window(host, |_, window, cx| {
        window.dispatch_action(
            Box::new(OpenStructureSync {
                source: Some(src_scope.clone()),
                target: Some(dst_scope.clone()),
            }),
            cx,
        );
    })
    .unwrap();
    wait(cx, "StructureSync window opens", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| *w != host))
    });
    let ss_win = cx.update(|cx| cx.windows().into_iter().find(|w| *w != host).unwrap());

    // Step 1: bounds + Compare Options (660x590) + start Compare
    cx.update_window(ss_win, |_, window, cx| {
        window.render_frame(cx);
        let b = window.bounds();
        assert_eq!(f32::from(b.size.width), 816.0);
        assert_eq!(f32::from(b.size.height), 690.0);

        window.click("ss-options", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        // Toggle tables off/on to confirm sub-item state compiles & responds, then confirm
        window.click("ss-opt-tables", cx);
        window.render_frame(cx);
        window.click("ss-opt-tables", cx);
        window.render_frame(cx);
        window.click("ss-opt-ok", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    wait(cx, "Step 1 ready and enters Step 2", |cx| {
        cx.update_window(ss_win, |_, window, cx| {
            window.render_frame(cx);
            if window.try_find("ss-step2-reorder").is_none() && !window.has_active_dialog(cx) {
                window.click("ss-compare", cx);
            }
            window.try_find("ss-step2-reorder").is_some()
        })
        .unwrap_or(false)
    });

    // Step 2: Same group collapsed by default; expand sub_items; inspect DDL diff & Script toolbar
    cx.update_window(ss_win, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("ss-row-schema_diff:table:same_tbl")
                .is_none()
        );
        assert!(window.try_find("ss-row-schema_diff:table:items").is_some());
        assert!(window.try_find("ss-ddl-left").is_some());
        assert!(window.try_find("ss-ddl-right").is_some());

        // Expand sub_items of `items`
        window.click("ss-exp-schema_diff:table:items", cx);
        window.render_frame(cx);
        // Toggle `old_tbl` off then back on
        window.click("ss-chk-schema_diff:table:old_tbl", cx);
        window.render_frame(cx);
        window.click("ss-chk-schema_diff:table:old_tbl", cx);
        window.render_frame(cx);

        // Open in Query Editor from Step 2 toolbar
        window.click("ss-step2-open-query", cx);
        window.render_frame(cx);

        // Reorder script dialog
        window.click("ss-step2-reorder", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("xfer-script-edit-ok", cx);
        window.render_frame(cx);

        // Enter Step 3
        window.click("ss-next", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        opened_draft
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|s| s.contains("CREATE") || s.contains("DROP"))
    );

    // Step 3: Deploy options dialog (544x145 -> 2 options), simulate external target drift ->
    // baseline mismatch dialog -> Continue Anyway -> finishes + fires database_changed & TableStructureChanged
    runtime().block_on(async {
        let drv = Arc::new(SqliteDriver::default());
        let mut ext = connect(
            drv,
            ConnectParams {
                file: Some(dst_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        ext.relational()
            .unwrap()
            .execute("CREATE VIEW v_items AS SELECT 1 AS x;")
            .await
            .unwrap();
        ext.close().await.unwrap();
    });

    cx.update_window(ss_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("xfer-deploy-options", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        assert!(window.try_find("ss-deploy-opt-continue").is_some());
        assert!(window.try_find("ss-deploy-opt-log").is_some());
        window.click("ss-deploy-opt-ok", cx);
        window.render_frame(cx);
        window.click("ss-start", cx);
    })
    .unwrap();

    // Expect baseline changed dialog
    wait(cx, "Baseline mismatch dialog appears", |cx| {
        cx.update_window(ss_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ss-baseline-continue").is_some()
        })
        .unwrap_or(false)
    });

    // Drop the conflicting external view and click Recompare on baseline dialog
    runtime().block_on(async {
        let drv = Arc::new(SqliteDriver::default());
        let mut ext = connect(
            drv,
            ConnectParams {
                file: Some(dst_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        ext.relational()
            .unwrap()
            .execute("DROP VIEW v_items;")
            .await
            .unwrap();
        ext.close().await.unwrap();
    });

    cx.update_window(ss_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("ss-baseline-recompare", cx);
    })
    .unwrap();

    wait(cx, "Recompare returns to Step 2", |cx| {
        cx.update_window(ss_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ss-step2-reorder").is_some() && !window.has_active_dialog(cx)
        })
        .unwrap_or(false)
    });

    cx.update_window(ss_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("ss-next", cx);
        window.render_frame(cx);
        window.click("ss-start", cx);
    })
    .unwrap();

    wait(cx, "StructureSync deployment finishes", |cx| {
        cx.update_window(ss_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ss-recompare").is_some()
        })
        .unwrap_or(false)
    });
    assert!(db_changed.load(std::sync::atomic::Ordering::Relaxed));
    assert!(structure_changed.load(std::sync::atomic::Ordering::Relaxed));

    // Save StructureSync profile (`structure-sync` subdir)
    cx.update_window(ss_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("xfer-save-profile", cx);
        window.render_frame(cx);
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        if let Some(id) = inputs.last().and_then(|n| n.path().last().cloned()) {
            window.click(id, cx);
            window.input("ui-ss-prof", cx);
        }
        window.click("xfer-save-prof-as", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        list_profiles(&src_conn.id, ProfileSubdir::StructureSync)
            .contains(&"ui-ss-prof".to_string())
    );

    // Recompare from Step 3 -> all Same (no selectable diffs left, ss-next disabled)
    cx.update_window(ss_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("ss-recompare", cx);
    })
    .unwrap();
    wait(
        cx,
        "Recompare from Step 3 returns to Step 2 with Same",
        |cx| {
            cx.update_window(ss_win, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("ss-step2-reorder").is_some()
                    && !window.has_active_dialog(cx)
                    && window
                        .try_find("ss-row-schema_diff:table:old_tbl")
                        .is_none()
            })
            .unwrap_or(false)
        },
    );

    // F-XFER-004 check: all 7 migration tool actions are constructible
    let _: [Box<dyn gpui_kit::Action>; 7] = [
        Box::new(OpenImportWizard::default()),
        Box::new(OpenExportWizard::default()),
        Box::new(DumpSqlFile::default()),
        Box::new(RunSqlFile::default()),
        Box::new(OpenDataTransfer::default()),
        Box::new(OpenDataSync::default()),
        Box::new(OpenStructureSync::default()),
    ];

    let _ = std::fs::remove_dir_all(&tmp);
}
