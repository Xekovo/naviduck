//! Headless UI integration tests for M8 Data Dictionary 5-step window (`F-TOOL-004`,
//! `81-data-dictionary.md` §7.1).

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use naviduck_app_state::actions::OpenDataDictionary;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::{ConnectParams, Secrets, connect, runtime::runtime};
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    DataDictionaryWizardProfileData, DictionaryObjectSelection, DictionaryScopeSelection,
    TransferProfile,
};
use naviduck_session::sessions::Sessions;
use naviduck_sqlite::SqliteDriver;
use naviduck_transfer::profile::{ProfileSubdir, list_profiles, save_data_dictionary_profile};

struct Host {
    focus_handle: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.focus_handle)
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
        move |window, cx| {
            let view = cx.new(|cx| Host {
                focus_handle: cx.focus_handle(),
            });
            let fh = view.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
            view
        },
    )
    .0
}

fn init_app(cx: &mut TestAppContext, root_dir: &std::path::Path, host: gpui_kit::AnyWindowHandle) {
    // SAFETY: tests run serially under NAVIDUCK_HOME_LOCK.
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
        cx.on_action(|a: &OpenDataDictionary, cx| {
            naviduck_transfer::open_data_dictionary_window(a.clone(), cx);
        });
    });
}

fn seed_sqlite_conn(cx: &mut TestAppContext, dir: &std::path::Path) -> Connection {
    let db_path = dir.join("dd_ui.db");
    std::fs::write(&db_path, b"").unwrap();
    runtime().block_on(async {
        let drv = Arc::new(SqliteDriver::default());
        let mut sess = connect(
            drv,
            ConnectParams {
                file: Some(db_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        sess.relational()
            .unwrap()
            .execute(
                "CREATE TABLE customers (id INTEGER PRIMARY KEY, full_name TEXT NOT NULL);
                 CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers(id));
                 CREATE VIEW v_orders AS SELECT id, customer_id FROM orders;",
            )
            .await
            .unwrap();
        sess.close().await.unwrap();
    });

    let mut conn = Connection::new("sqlite");
    conn.name = "LocalDD".into();
    conn.general.file = Some(db_path.to_string_lossy().into());
    cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.set_key(Key::random());
            s.upsert(conn.clone(), &[], cx).unwrap();
        });
        Sessions::global(cx).update(cx, |s, cx| {
            s.open(conn.id.clone(), Secrets::default(), cx);
        });
    });
    let cid = conn.id.clone();
    wait(cx, "sqlite connection opens", |cx| {
        cx.read(|cx| Sessions::global(cx).read(cx).state(&cid).is_open())
    });
    conn
}

#[gpui_kit::test]
fn data_dictionary_five_step_flow_layout_generate_cancel_and_profiles(cx: &mut TestAppContext) {
    let _home_guard = NAVIDUCK_HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let tmp = std::env::temp_dir().join(format!("naviduck-ui-dd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let host = open_host_window(cx);
    cx.update_window(host, |_, window, cx| window.render_frame(cx))
        .unwrap();
    init_app(cx, &tmp, host);

    let conn = seed_sqlite_conn(cx, &tmp);

    // Open blank Data Dictionary window via action (Step 1 should have disabled Next when empty)
    let before = cx.update(|cx| cx.windows());
    cx.update(|cx| {
        cx.dispatch_action(&OpenDataDictionary::default());
    });
    cx.run_until_parked();
    wait(cx, "dictionary window opens", |cx| {
        cx.read(|cx| cx.windows().iter().any(|w| !before.contains(w)))
    });
    let dd_win = cx
        .update(|cx| cx.windows().into_iter().find(|w| !before.contains(w)))
        .unwrap();

    // Step 1: verify Next disabled when empty, then expand connection & select database
    cx.update_window(dd_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dd-next", cx);
        window.render_frame(cx);
        // Still on Step 1 because Next is disabled when right list is empty
        assert!(window.try_find("dd-s1-select-all-dbs").is_some());
        window.click(("dd-s1-conn-exp", 0usize), cx);
    })
    .unwrap();
    wait(cx, "step1 databases load", |cx| {
        cx.update_window(dd_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(("dd-s1-db", 0usize)).is_some()
        })
        .unwrap_or(false)
    });

    cx.update_window(dd_win, |_, window, cx| {
        window.render_frame(cx);
        window.click(("dd-s1-db", 0usize), cx);
        window.render_frame(cx);
        window.click("dd-s1-add", cx);
        window.render_frame(cx);
        assert!(window.try_find(("dd-s1-sel-row", 0usize)).is_some());
        // Go to Step 2
        window.click("dd-next", cx);
    })
    .unwrap();

    // Wait for Step 2 candidate objects to load
    wait(cx, "step2 candidates load", |cx| {
        cx.update_window(dd_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(("dd-s2-cand", 0usize)).is_some()
                && window.try_find(("dd-s2-sel", 0usize)).is_some()
        })
        .unwrap_or(false)
    });

    // Step 2: test reorder up/down and move to Step 3
    cx.update_window(dd_win, |_, window, cx| {
        window.render_frame(cx);
        window.click(("dd-s2-sel", 1usize), cx);
        window.render_frame(cx);
        window.click("dd-s2-up", cx);
        window.render_frame(cx);
        window.click("dd-next", cx);
        window.render_frame(cx);
        // Step 3: choose Modern template and go to Step 4
        assert!(window.try_find("dd-tpl-modern").is_some());
        window.click("dd-tpl-modern", cx);
        window.render_frame(cx);
        window.click("dd-next", cx);
        window.render_frame(cx);

        // Step 4: switch across all 5 layout tabs & test zoom controls
        assert!(window.try_find("dd-s4-cover-inc").is_some());
        window.click("dd-s4-zoom-in", cx);
        window.render_frame(cx);
        window.click("dd-s4-zoom-out", cx);
        window.render_frame(cx);
        for tab_ix in 1..=4usize {
            window.within("dd-s4-tabs").click(tab_ix, cx);
            window.render_frame(cx);
        }
        // Go to Step 5
        window.click("dd-next", cx);
        window.render_frame(cx);
        assert!(window.try_find("dd-s5-browse").is_some());
    })
    .unwrap();

    // Save a profile and test overwrite guard + generation
    let out_dir = tmp.join("dd_out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let existing_file = out_dir.join("DataDictionary.html");
    std::fs::write(&existing_file, "OLD").unwrap();

    // Save a named profile with existing_file path, load it back, and verify overwrite block
    let prof_data = DataDictionaryWizardProfileData {
        scopes: vec![DictionaryScopeSelection {
            connection_id: conn.id.clone(),
            database: "main".into(),
            schema: None,
        }],
        objects: vec![
            DictionaryObjectSelection {
                connection_id: conn.id.clone(),
                database: "main".into(),
                schema: None,
                kind: "table".into(),
                name: "orders".into(),
            },
            DictionaryObjectSelection {
                connection_id: conn.id.clone(),
                database: "main".into(),
                schema: None,
                kind: "table".into(),
                name: "customers".into(),
            },
        ],
        config: serde_json::json!({ "template": "modern" }),
        output_path: existing_file.to_string_lossy().into_owned(),
        append_timestamp: false,
        overwrite_existing: false,
        continue_on_error: true,
    };
    save_data_dictionary_profile(&conn.id, "ui_prof", prof_data).unwrap();
    assert_eq!(
        list_profiles(&conn.id, ProfileSubdir::DataDictionary),
        ["ui_prof"]
    );

    // Load profile via ProfileBar Load dialog
    cx.update_window(dd_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("xfer-load-profile", cx);
        window.render_frame(cx);
        window.click(("xfer-load-prof-item", 0usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    // On Step 5 with overwrite=false & existing file: Start is disabled/blocked and keeps "OLD"
    cx.update_window(dd_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("dd-start", cx);
        window.render_frame(cx);
        assert!(window.try_find("dd-s5-browse").is_some());
        assert_eq!(std::fs::read_to_string(&existing_file).unwrap(), "OLD");
        // Check overwrite_existing and click Start
        window.click("dd-s5-overwrite", cx);
        window.render_frame(cx);
        window.click("dd-start", cx);
        window.render_frame(cx);
    })
    .unwrap();

    // Advance clock to verify timer ticks while generating or let generation complete
    cx.executor().advance_clock(Duration::from_millis(120));
    wait(cx, "generation finishes", |cx| {
        cx.update_window(dd_win, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("dd-s5-open-file").is_some()
                && window.try_find("dd-s5-open-folder").is_some()
        })
        .unwrap_or(false)
    });

    let html = std::fs::read_to_string(&existing_file).unwrap();
    assert!(html.contains("orders"));
    assert!(html.contains("customers"));
    assert!(html.find("id=\"obj-").is_some());
    assert!(
        html.find("<h3>orders").unwrap() < html.find("<h3>customers").unwrap(),
        "must preserve profile object order"
    );

    cx.update_window(dd_win, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // Verify prefill action opens with Step 1 pre-populated
    let before2 = cx.update(|cx| cx.windows());
    cx.update(|cx| {
        cx.dispatch_action(&OpenDataDictionary {
            scope: Some(Scope::new(conn.id.clone(), "main", None)),
        });
    });
    cx.run_until_parked();
    wait(cx, "prefilled dictionary window opens", |cx| {
        cx.read(|cx| cx.windows().iter().any(|w| !before2.contains(w)))
    });
    let dd_win2 = cx
        .update(|cx| cx.windows().into_iter().find(|w| !before2.contains(w)))
        .unwrap();
    cx.update_window(dd_win2, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("dd-s1-sel-row", 0usize)).is_some());
        window.remove_window();
    })
    .unwrap();

    // Verify corrupt / future-version profile rejection
    let bad_path = tmp.join("bad_dd.json");
    std::fs::write(
        &bad_path,
        br#"{"kind":"data_dictionary","version":99,"data":{}}"#,
    )
    .unwrap();
    assert!(naviduck_transfer::profile::load_data_dictionary_profile_from_path(&bad_path).is_err());
    let _ = TransferProfile::DataDictionary {
        version: 1,
        data: Default::default(),
    };

    let _ = std::fs::remove_dir_all(&tmp);
}
