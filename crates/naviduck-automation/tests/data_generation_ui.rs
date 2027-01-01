//! Headless UI integration tests for M9 Batch C:
//! Data Generation 3-step wizard (`F-TOOL-006`, `816 × 690`), Options (`590 × 600`),
//! Table Generation Order (`480 × 270`), SQL Preview (`600 × 400`), Profile save/load, and
//! `DatabaseChanged` notifications.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, ElementId, FocusHandle, InteractiveElement as _, IntoElement,
    Render, Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::actions::OpenDataGeneration;
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::{Workspace, WorkspaceEvent};
use naviduck_automation::open_data_generation_window;
use naviduck_db::{ConnectParams, Secrets, connect, runtime::runtime};
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::Scope;
use naviduck_session::sessions::Sessions;
use naviduck_sqlite::SqliteDriver;
use naviduck_transfer_core::profile::{ProfileSubdir, list_profiles};

static NAVIDUCK_HOME_LOCK: Mutex<()> = Mutex::new(());

struct Host {
    focus_handle: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.focus_handle)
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

fn init_app(cx: &mut TestAppContext, root_dir: &std::path::Path) -> gpui_kit::AnyWindowHandle {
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
fn data_generation_wizard_dialogs_profiles_and_sqlite_execution(cx: &mut TestAppContext) {
    let _guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();

    let dir = std::env::temp_dir().join(format!("naviduck-dg-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("datagen_ui.db");
    std::fs::File::create(&db_path).unwrap();

    runtime().block_on(async {
        let drv = Arc::new(SqliteDriver::default());
        let mut s = connect(
            drv,
            ConnectParams {
                file: Some(db_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        s.relational()
            .unwrap()
            .execute(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE users (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     email TEXT NOT NULL,
                     full_name TEXT NOT NULL
                 );
                 CREATE TABLE orders (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     user_id INTEGER NOT NULL REFERENCES users(id),
                     amount NUMERIC(10, 2) NOT NULL
                 );",
            )
            .await
            .unwrap();
        s.close().await.unwrap();
    });

    let _host = init_app(cx, &dir);

    let mut conn = Connection::new("sqlite");
    conn.name = "DG SQLite".into();
    conn.general.file = Some(db_path.to_string_lossy().into());
    let conn_id = conn.id.clone();

    let db_changed_hits = Arc::new(Mutex::new(0usize));
    let hits_clone = db_changed_hits.clone();

    cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            store.upsert(conn, &[], cx).unwrap();
        });
        let ws = Workspace::global(cx);
        cx.subscribe(&ws, move |_, event, _| {
            if matches!(event, WorkspaceEvent::DatabaseChanged(_)) {
                *hits_clone.lock().unwrap() += 1;
            }
        })
        .detach();
        Sessions::global(cx).update(cx, |s, cx| {
            s.open(conn_id.clone(), Secrets::default(), cx);
        });
    });

    wait(cx, "sqlite connection open", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&conn_id).is_open())
    });

    // 1. Open Data Generation wizard (Step 1)
    let before = cx.update(|cx| cx.windows());
    cx.update(|cx| {
        open_data_generation_window(
            OpenDataGeneration {
                scope: Some(Scope::new(conn_id.clone(), "main", None)),
                tables: Vec::new(),
            },
            cx,
        );
    });
    wait(cx, "data generation window opens", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| !before.contains(w)))
    });
    let dg_win = cx
        .update(|cx| cx.windows().into_iter().find(|w| !before.contains(w)))
        .unwrap();

    // Step 1 -> Step 2 (Next)
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dg-next-btn", cx);
    })
    .unwrap();
    cx.run_until_parked();

    wait(cx, "tables and active columns loaded in Step 2", |cx| {
        cx.update_window(dg_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("dg-sql-preview").is_some()
        })
        .unwrap_or(false)
    });

    // Open Options dialog (590x600) and close with OK
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dg-options-btn", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("dg-opt-continue").is_some());
        assert!(window.try_find("dg-opt-empty").is_some());
        assert!(window.try_find("dg-opt-tx").is_some());
        assert!(window.try_find("dg-opt-extended").is_some());
        assert!(window.try_find("dg-opt-multi").is_some());
        window.click("dg-opt-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Open Table Generation Order dialog (480x270) and close with OK
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dg-order-btn", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("dg-order-auto").is_some());
        window.click("dg-order-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Open SQL Preview dialog (600x400) and close with OK
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dg-sql-preview", cx);
    })
    .unwrap();
    wait(cx, "SQL Preview dialog opens", |cx| {
        cx.update_window(dg_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("dg-preview-copy").is_some()
        })
        .unwrap_or(false)
    });
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dg-preview-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Save profile as "dev_seed"
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dg-save-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        window.input("dev_seed", cx);
        window.click("dg-prof-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        list_profiles(&conn_id, ProfileSubdir::DataGeneration),
        vec!["dev_seed".to_string()]
    );

    // Step 2 -> Step 3 (Preview)
    cx.update_window(dg_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dg-next-btn", cx);
    })
    .unwrap();
    cx.run_until_parked();

    wait(cx, "preview rows rendered in Step 3", |cx| {
        cx.update_window(dg_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("dg-regenerate-btn").is_some()
                && window.try_find("dg-start-btn").is_some()
        })
        .unwrap_or(false)
    });

    // Click Regenerate, then Start
    cx.update_window(dg_win, |_, window, cx| {
        window.click("dg-regenerate-btn", cx);
        window.render_frame(cx);
        window.click("dg-start-btn", cx);
    })
    .unwrap();

    wait(cx, "generation finishes and emits DatabaseChanged", |cx| {
        cx.update_window(dg_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("dg-back-to-preview").is_some()
        })
        .unwrap_or(false)
            && *db_changed_hits.lock().unwrap() > 0
    });

    // Verify 1000 rows inserted in both users & orders (default 1000 rows/table)
    let counts = runtime().block_on(async {
        let mut s = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(db_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let u = s
            .relational()
            .unwrap()
            .execute("SELECT COUNT(*) FROM users")
            .await
            .unwrap();
        let o = s
            .relational()
            .unwrap()
            .execute("SELECT COUNT(*) FROM orders")
            .await
            .unwrap();
        s.close().await.unwrap();
        (
            u[0].rows[0][0].clone().unwrap(),
            o[0].rows[0][0].clone().unwrap(),
        )
    });
    assert_eq!(counts, ("1000".to_string(), "1000".to_string()));

    cx.update_window(dg_win, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // 2. Prefilled table opens directly in Step 2 with only that table checked
    let before2 = cx.update(|cx| cx.windows());
    cx.update(|cx| {
        open_data_generation_window(
            OpenDataGeneration {
                scope: Some(Scope::new(conn_id.clone(), "main", None)),
                tables: vec!["orders".into()],
            },
            cx,
        );
    });
    wait(cx, "prefilled datagen window opens", |cx| {
        cx.update(|cx| cx.windows().iter().any(|w| !before2.contains(w)))
    });
    let dg_win2 = cx
        .update(|cx| cx.windows().into_iter().find(|w| !before2.contains(w)))
        .unwrap();
    wait(cx, "prefilled step 2 loads orders columns", |cx| {
        cx.update_window(dg_win2, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find(ElementId::NamedInteger("dg-col-inc".into(), 0))
                .is_some()
        })
        .unwrap_or(false)
    });
    cx.update_window(dg_win2, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    let _ = std::fs::remove_dir_all(&dir);
}
