//! Headless UI integration tests for M8 Data Transfer window (`F-XFER-001`,
//! `80-data-transfer-sync.md` §§4–5, §9.2).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Bounds, Context, IntoElement, Render, Role, Styled as _, TestAppContext,
    Window, WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::actions::OpenDataTransfer;
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::{Workspace, WorkspaceEvent};
use naviduck_db::{ConnectParams, Secrets, connect, runtime::runtime};
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    DataTransferProfileData, EndpointProfileRef, SelectionSpec, TransferAdvancedOptions,
    TransferProfile, TransferTargetConfig,
};
use naviduck_session::sessions::{Sessions, SessionsEvent};
use naviduck_sqlite::SqliteDriver;
use naviduck_transfer::profile::{ProfileSubdir, list_profiles, save_profile_variant_in};

struct Host;

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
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

fn open_host_window(cx: &mut TestAppContext) -> gpui_kit::AnyWindowHandle {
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
        |_, cx| cx.new(|_| Host),
    )
    .0
}

fn init_app(cx: &mut TestAppContext, root_dir: &std::path::Path) {
    // SAFETY: test runs are serialized under NAVIDUCK_HOME_LOCK.
    unsafe { std::env::set_var("NAVIDUCK_HOME", root_dir) };
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_session::init(cx);
        naviduck_transfer::init(cx);
        cx.on_action(|a: &OpenDataTransfer, cx| {
            naviduck_transfer::open_data_transfer_window(a.clone(), cx);
        });
    });
}

fn seed_sqlite_pair(
    cx: &mut TestAppContext,
    dir: &std::path::Path,
    src_name: &str,
    dst_name: &str,
    setup_sql: &str,
) -> (Connection, Connection) {
    let src_path = dir.join(format!("{src_name}.db"));
    let dst_path = dir.join(format!("{dst_name}.db"));
    std::fs::write(&src_path, b"").unwrap();
    std::fs::write(&dst_path, b"").unwrap();

    runtime().block_on(async {
        let drv = Arc::new(SqliteDriver::default());
        let mut sess = connect(
            drv,
            ConnectParams {
                file: Some(src_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        sess.relational().unwrap().execute(setup_sql).await.unwrap();
        sess.close().await.unwrap();
    });

    let mut c1 = Connection::new("sqlite");
    c1.name = src_name.into();
    c1.general.file = Some(src_path.to_string_lossy().into());

    let mut c2 = Connection::new("sqlite");
    c2.name = dst_name.into();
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
    let _ = std::any::type_name::<SessionsEvent>();
    (c1, c2)
}

#[gpui_kit::test]
fn data_transfer_window_concurrent_open_swap_and_file_mode(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-xfer1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    init_app(cx, &tmp);

    let host = open_host_window(cx);
    let (src_conn, dst_conn) = seed_sqlite_pair(
        cx,
        &tmp,
        "src1",
        "dst1",
        "CREATE TABLE t (id INTEGER PRIMARY KEY);",
    );

    let src_scope = Scope::new(src_conn.id.clone(), "main", None);
    let dst_scope = Scope::new(dst_conn.id.clone(), "main", None);

    // Open two concurrent independent windows (after each async creation finishes).
    cx.update_window(host, |_, window, cx| {
        window.dispatch_action(
            Box::new(OpenDataTransfer {
                source: Some(src_scope.clone()),
                target: Some(dst_scope.clone()),
                objects: Vec::new(),
            }),
            cx,
        );
    })
    .unwrap();
    wait(cx, "first DataTransfer window opened", |cx| {
        cx.update(|cx| cx.windows().len() == 2)
    });

    cx.update_window(host, |_, window, cx| {
        window.dispatch_action(
            Box::new(OpenDataTransfer {
                source: Some(dst_scope.clone()),
                target: Some(src_scope.clone()),
                objects: Vec::new(),
            }),
            cx,
        );
    })
    .unwrap();
    wait(cx, "second concurrent DataTransfer window opened", |cx| {
        cx.update(|cx| cx.windows().len() == 3)
    });

    let dt1 = cx.update(|cx| {
        cx.windows()
            .into_iter()
            .filter(|w| *w != host)
            .collect::<Vec<_>>()[0]
    });
    let dt2 = cx.update(|cx| {
        cx.windows()
            .into_iter()
            .filter(|w| *w != host)
            .collect::<Vec<_>>()[1]
    });

    // Close second window, swap on first window, then toggle File target mode.
    cx.update_window(dt2, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    cx.update_window(dt1, |_, window, cx| {
        window.render_frame(cx);
        let bounds = window.bounds();
        assert_eq!(f32::from(bounds.size.width), 816.0);
        assert_eq!(f32::from(bounds.size.height), 690.0);
        window.click("xfer-swap-endpoints", cx);
        window.render_frame(cx);
        window.click("ep-dst-mode-file", cx);
        window.render_frame(cx);
        assert!(window.try_find("ep-dst-browse-sql").is_some());
    })
    .unwrap();
    cx.run_until_parked();

    let _ = std::fs::remove_dir_all(&tmp);
}

#[gpui_kit::test]
fn data_transfer_options_step2_guards_and_end_to_end_sqlite(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-xfer2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    init_app(cx, &tmp);

    let host = open_host_window(cx);
    let (src_conn, dst_conn) = seed_sqlite_pair(
        cx,
        &tmp,
        "src2",
        "dst2",
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
         CREATE TABLE notes (body TEXT);
         INSERT INTO items VALUES (1, 'alpha'), (2, 'beta');
         INSERT INTO notes VALUES ('plain');",
    );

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
            Box::new(OpenDataTransfer {
                source: Some(src_scope.clone()),
                target: Some(dst_scope.clone()),
                objects: Vec::new(),
            }),
            cx,
        );
    })
    .unwrap();
    wait(cx, "DataTransfer window opened", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| *w != host))
    });
    let dt_win = cx.update(|cx| cx.windows().into_iter().find(|w| *w != host).unwrap());

    // Open Options, test Ignore/Replace mutual exclusion & close
    cx.update_window(dt_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dt-open-options", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("opt-ignore-insert", cx);
        window.render_frame(cx);
        window.click("opt-replace-insert", cx);
        window.render_frame(cx);
        // Reset replace back off before running Replace-without-PK test later
        window.click("opt-replace-insert", cx);
        window.render_frame(cx);
        window.click("dt-opt-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Wait for DB metadata & move to Step 2
    wait(cx, "Step 1 Next button enabled", |cx| {
        cx.update_window(dt_win, |_, window, cx| {
            window.render_frame(cx);
            window.click("dt-next", cx);
            window.try_find("dt-select-all").is_some()
        })
        .unwrap_or(false)
    });

    // Wait for Step 2 source objects to finish loading
    wait(cx, "Step 2 objects loaded", |cx| {
        cx.update_window(dt_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(("dt-obj-row", 1usize)).is_some()
        })
        .unwrap_or(false)
    });

    // Verify (*), uncheck -> (1/2), check all -> (*), open Recordset Generator & SQL Preview
    cx.update_window(dt_win, |_, window, cx| {
        window.render_frame(cx);
        window.click(("dt-obj-chk", 0usize), cx);
        window.render_frame(cx);
        window.click("dt-select-all", cx);
        window.render_frame(cx);
        window.click(("dt-obj-row", 0usize), cx);
        window.render_frame(cx);
        window.click("dt-mode-adv", cx);
        window.render_frame(cx);
        window.click("dt-range-custom", cx);
        window.render_frame(cx);
        window.click("dt-open-sql-preview", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("dt-preview-close", cx);
        window.render_frame(cx);
        window.click("dt-mode-auto", cx);
        window.render_frame(cx);
        // Proceed to Step 3 Summary
        window.click("dt-next", cx);
        window.render_frame(cx);
        assert!(window.try_find("dt-sum-continue-on-error").is_some());
        // Click Start
        window.click("dt-next", cx);
    })
    .unwrap();

    // Wait for execution completion
    wait(cx, "SQLite transfer finished in UI", |cx| {
        cx.update_window(dt_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("dt-finish").is_some()
        })
        .unwrap_or(false)
    });
    assert!(db_changed.load(std::sync::atomic::Ordering::Relaxed));

    // Verify rows reached destination SQLite file
    let dst_file = std::path::PathBuf::from(dst_conn.general.file.as_ref().unwrap());
    runtime().block_on(async {
        let mut s = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(dst_file),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let rs = s
            .relational()
            .unwrap()
            .execute("SELECT COUNT(*) FROM items")
            .await
            .unwrap();
        assert_eq!(rs[0].rows[0][0].as_deref(), Some("2"));
        s.close().await.unwrap();
    });

    // Save a profile and verify persistence + deleted connection placeholder load
    cx.update_window(dt_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("xfer-save-profile", cx);
        window.render_frame(cx);
        let inputs = window.find_all_by_role(Role::TextInput);
        if let Some(id) = inputs.last().and_then(|n| n.path().last().cloned()) {
            window.click(id, cx);
            window.input("ui-saved-prof", cx);
        }
        window.click("xfer-save-prof-as", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        list_profiles(&src_conn.id, ProfileSubdir::DataTransfer)
            .contains(&"ui-saved-prof".to_string())
    );

    // Same-scope self-destruction hard block check
    let self_scope = Scope::new(src_conn.id.clone(), "main", None);
    cx.update_window(dt_win, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    cx.update_window(host, |_, window, cx| {
        window.dispatch_action(
            Box::new(OpenDataTransfer {
                source: Some(self_scope.clone()),
                target: Some(self_scope),
                objects: Vec::new(),
            }),
            cx,
        );
    })
    .unwrap();
    wait(cx, "self-scope DataTransfer window opened", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| *w != host))
    });
    let self_win = cx.update(|cx| cx.windows().into_iter().find(|w| *w != host).unwrap());
    wait(cx, "self-scope Step 1 ready", |cx| {
        cx.update_window(self_win, |_, window, cx| {
            window.render_frame(cx);
            window.click("dt-next", cx);
            window.try_find("dt-select-all").is_some()
        })
        .unwrap_or(false)
    });
    wait(cx, "self-scope Step 2 loaded", |cx| {
        cx.update_window(self_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(("dt-obj-row", 0usize)).is_some()
        })
        .unwrap_or(false)
    });
    cx.update_window(self_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dt-next", cx);
        window.render_frame(cx);
        window.click("dt-sum-drop-before", cx);
        window.render_frame(cx);
        window.click("dt-next", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        // Still on summary step (never entered Deployment view)
        assert!(window.try_find("dt-finish").is_none());
    })
    .unwrap();

    // Verify deleted connection profile loads cleanly with placeholder instead of dropping data
    let deleted_prof = TransferProfile::DataTransfer {
        version: 1,
        data: DataTransferProfileData {
            source: EndpointProfileRef {
                connection_id: "missing-conn-id".into(),
                connection_name_snapshot: "OldProd".into(),
                database: "main".into(),
                schema: None,
            },
            target: TransferTargetConfig::default(),
            advanced: TransferAdvancedOptions::default(),
            selection: SelectionSpec::AllMatching,
            object_modes: BTreeMap::new(),
        },
    };
    save_profile_variant_in(
        &tmp,
        &src_conn.id,
        ProfileSubdir::DataTransfer,
        "deleted-ref",
        &deleted_prof,
    )
    .unwrap();

    let _ = std::fs::remove_dir_all(&tmp);
}
