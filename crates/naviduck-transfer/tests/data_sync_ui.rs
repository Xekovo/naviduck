//! Headless UI integration tests for M8 Data Synchronization (`F-XFER-002`,
//! `80-data-transfer-sync.md` §6, §9.2).

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::actions::{OpenDataSync, OpenQueryDraft};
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
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let draft_slot = Arc::clone(&self.opened_draft);
        div().size_full().track_focus(&self.focus_handle).on_action(
            move |a: &OpenQueryDraft, _, _| {
                *draft_slot.lock().unwrap() = Some(a.sql.to_string());
            },
        )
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
        cx.on_action(|a: &OpenDataSync, cx| {
            naviduck_transfer::open_data_sync_window(a.clone(), cx);
        });
    });
}

fn seed_sqlite_pair(
    cx: &mut TestAppContext,
    dir: &std::path::Path,
    src_sql: &str,
    dst_sql: &str,
) -> (Connection, Connection) {
    let src_path = dir.join("src_ds.db");
    let dst_path = dir.join("dst_ds.db");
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
    c1.name = "src_ds".into();
    c1.general.file = Some(src_path.to_string_lossy().into());

    let mut c2 = Connection::new("sqlite");
    c2.name = "dst_ds".into();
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
    (c1, c2)
}

#[gpui_kit::test]
fn data_sync_four_step_flow_dialogs_assistant_script_edit_and_recompare(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-ds1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let opened_draft = Arc::new(std::sync::Mutex::new(None));
    let host = open_host_window(cx, Arc::clone(&opened_draft));
    cx.update_window(host, |_, window, cx| window.render_frame(cx))
        .unwrap();
    init_app(cx, &tmp, host);

    let (src_conn, dst_conn) = seed_sqlite_pair(
        cx,
        &tmp,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
         CREATE TABLE same_tbl (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO items VALUES (1, 'same'), (2, 'upd_src'), (3, 'ins_src');
         INSERT INTO same_tbl VALUES (1, 'identical');",
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
         CREATE TABLE same_tbl (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO items VALUES (1, 'same'), (2, 'upd_dst'), (4, 'del_dst');
         INSERT INTO same_tbl VALUES (1, 'identical');",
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

    // Same-scope check: Next stays disabled when source == target
    cx.update_window(host, |_, window, cx| {
        window.dispatch_action(
            Box::new(OpenDataSync {
                source: Some(src_scope.clone()),
                target: Some(src_scope.clone()),
            }),
            cx,
        );
    })
    .unwrap();
    wait(cx, "DataSync window opened", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| *w != host))
    });
    let same_win = cx.update(|cx| cx.windows().into_iter().find(|w| *w != host).unwrap());
    wait(cx, "Step 1 metadata loaded", |cx| {
        cx.update_window(same_win, |_, window, cx| {
            window.render_frame(cx);
            window.click("ds-next", cx);
            window.try_find("ds-auto-map").is_none()
        })
        .unwrap_or(false)
    });
    cx.update_window(same_win, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // Real source -> target sync flow
    cx.update_window(host, |_, window, cx| {
        window.dispatch_action(
            Box::new(OpenDataSync {
                source: Some(src_scope.clone()),
                target: Some(dst_scope.clone()),
            }),
            cx,
        );
    })
    .unwrap();
    wait(cx, "DataSync window opened", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| *w != host))
    });
    let ds_win = cx.update(|cx| cx.windows().into_iter().find(|w| *w != host).unwrap());

    // Step 1: verify window bounds & Compare Options dialog (all 3 unchecked disables OK)
    cx.update_window(ds_win, |_, window, cx| {
        window.render_frame(cx);
        let b = window.bounds();
        assert_eq!(f32::from(b.size.width), 816.0);
        assert_eq!(f32::from(b.size.height), 690.0);
        window.click("ds-open-options", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("ds-opt-insert", cx);
        window.click("ds-opt-delete", cx);
        window.click("ds-opt-update", cx);
        window.render_frame(cx);
        // OK stays disabled when all three sync actions are unchecked.
        window.click("ds-opt-ok", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        // Re-enable all 3 and confirm
        window.click("ds-opt-insert", cx);
        window.click("ds-opt-delete", cx);
        window.click("ds-opt-update", cx);
        window.render_frame(cx);
        window.click("ds-opt-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Wait for Step 1 Next to enter Step 2
    wait(cx, "Step 1 Next enters Step 2", |cx| {
        cx.update_window(ds_win, |_, window, cx| {
            window.render_frame(cx);
            window.click("ds-next", cx);
            window.try_find("ds-auto-map").is_some()
        })
        .unwrap_or(false)
    });

    // Wait for Step 2 mappings to load
    wait(cx, "Step 2 mappings loaded", |cx| {
        cx.update_window(ds_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ds-map-row-items").is_some()
        })
        .unwrap_or(false)
    });

    // Open Key Mapping & Field Mapping dialogs on items
    cx.update_window(ds_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("ds-map-key-btn-items", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("ds-key-ok", cx);
        window.render_frame(cx);
        window.click("ds-map-fld-btn-items", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("ds-fld-ok", cx);
        window.render_frame(cx);
        // Click Compare & Preview
        window.click("ds-compare-preview", cx);
    })
    .unwrap();

    // Wait for Step 3 Compare Results
    wait(cx, "Step 3 compare results rendered", |cx| {
        cx.update_window(ds_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ds-show-identical").is_some()
                && window.try_find("ds-cmp-tbl-items").is_some()
        })
        .unwrap_or(false)
    });

    // Verify Show Identical toggle shows same_tbl, Assistant Viewer opens, and Next enters Step 4
    cx.update_window(ds_win, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("ds-cmp-tbl-same_tbl").is_none());
        window.click("ds-show-identical", cx);
        window.render_frame(cx);
        assert!(window.try_find("ds-cmp-tbl-same_tbl").is_some());
        window.click("ds-show-identical", cx);
        window.render_frame(cx);
        assert!(window.try_find("ds-cmp-tbl-same_tbl").is_none());
        window.click("ds-cmp-tbl-items", cx);
        window.render_frame(cx);
        // Double click first diff row -> Assistant Viewer
        window.double_click(("ds-diff-row", 0usize), cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("ds-assistant-close", cx);
        window.render_frame(cx);
        window.click("ds-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Step 4: Deployment Options, Edit Deployment Script, Open in Query Editor, Start
    cx.update_window(ds_win, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("ds-start").is_some());
        window.click("xfer-deploy-options", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("ds-deploy-opt-ok", cx);
        window.render_frame(cx);

        window.click("xfer-deploy-edit", cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("xfer-script-move-down", cx);
        window.render_frame(cx);
        window.click("xfer-script-edit-ok", cx);
        window.render_frame(cx);

        window.click("xfer-deploy-open-query", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        opened_draft
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|s| s.contains("INSERT") || s.contains("UPDATE") || s.contains("DELETE"))
    );

    cx.update_window(ds_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("ds-start", cx);
    })
    .unwrap();

    wait(cx, "DataSync deployment finished", |cx| {
        cx.update_window(ds_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ds-finish").is_some()
        })
        .unwrap_or(false)
    });
    assert!(db_changed.load(std::sync::atomic::Ordering::Relaxed));

    // Save DataSync profile
    cx.update_window(ds_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("xfer-save-profile", cx);
        window.render_frame(cx);
        let inputs = window.find_all_by_role(gpui_kit::Role::TextInput);
        if let Some(id) = inputs.last().and_then(|n| n.path().last().cloned()) {
            window.click(id, cx);
            window.input("ui-ds-prof", cx);
        }
        window.click("xfer-save-prof-as", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        list_profiles(&src_conn.id, ProfileSubdir::DataSync).contains(&"ui-ds-prof".to_string())
    );

    // Recompare from Step 4 -> returns to Step 3 with 0 diffs (items hidden unless show_identical)
    cx.update_window(ds_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("ds-recompare", cx);
    })
    .unwrap();
    wait(cx, "Recompare reaches Step 3 with zero diffs", |cx| {
        cx.update_window(ds_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("ds-show-identical").is_some()
                && window.try_find("ds-cmp-tbl-items").is_none()
        })
        .unwrap_or(false)
    });

    let _ = std::fs::remove_dir_all(&tmp);
}
