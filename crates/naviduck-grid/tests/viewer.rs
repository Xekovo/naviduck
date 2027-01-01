//! Headless UI test of the table viewer on a real SQLite table: paging with an uncommitted edit
//! commits it first, and "auto begin transaction" still loads the first page.

use naviduck_test_support::sql;
use naviduck_test_support::wait;
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, WindowBounds,
    WindowOptions, div, size,
};
use naviduck_app_state::settings::Settings;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::Secrets;
use naviduck_grid::TableViewer;
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::{ObjectKind, ObjectRef, Scope};
use naviduck_session::sessions::Sessions;
use naviduck_ui::tokens;

fn fit(rem: gpui_kit::Pixels, header: &str, values: &[&str]) -> gpui_kit::Pixels {
    naviduck_grid::grid::auto_width(
        header,
        values.iter().copied(),
        tokens::font::SIZE_BODY.to_pixels(rem).as_f32(),
    )
}

struct Host {
    viewer: Entity<TableViewer>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.viewer.clone())
    }
}

fn open_viewer(cx: &mut TestAppContext, object: ObjectRef) -> AnyWindowHandle {
    // raw-px: test window size
    // raw-px: test window size
    let test_size = size(gpui_kit::px(900.), gpui_kit::px(500.));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(gpui_kit::Bounds {
            origin: Default::default(),
            size: test_size,
        })),
        ..Default::default()
    };
    naviduck_test_support::open_window(cx, options, move |window, cx| {
        let viewer = TableViewer::new(object, window, cx);
        cx.new(|_| Host { viewer })
    })
    .0
}

fn has_rows(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(ElementId::NamedInteger("row".into(), 0))
            .is_some()
    })
    .unwrap()
}

#[gpui_kit::test]
fn paging_commits_first_and_auto_transaction_still_loads(cx: &mut TestAppContext) {
    let home = std::env::temp_dir().join(format!("naviduck-viewer-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let file = home.join("viewer.db");
    sql(
        &file,
        "CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT); \
         INSERT INTO t(name) VALUES ('a'), ('b'), ('c')",
    );
    // SAFETY: this test binary has a single test; nothing else reads the environment concurrently
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };

    let id = cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_session::init(cx);
        naviduck_grid::init(cx);
        Settings::update(cx, |s| {
            s.limit_records = true;
            s.records_per_page = 2;
            s.auto_begin_transaction = false;
        });
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "viewer".into();
            c.general.file = Some(file.to_string_lossy().into_owned());
            let id = c.id.clone();
            s.upsert(c, &[], cx).unwrap();
            id
        })
    });
    cx.executor().allow_parking();
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |s, cx| s.open(id.clone(), Secrets::default(), cx))
    });
    wait(cx, "the connection to open", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&id).is_open())
    });
    let table = ObjectRef {
        scope: Scope {
            connection: id.clone(),
            database: "main".into(),
            schema: None,
        },
        kind: ObjectKind::Table,
        name: "t".into(),
    };

    // Edit row 1's name, then go to the next page without leaving the row
    let first = open_viewer(cx, table.clone());
    wait(cx, "the first page", |cx| has_rows(cx, first));
    // Let the row count arrive so the next-page button is enabled
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    cx.update_window(first, |_, window, cx| {
        window.render_frame(cx);
        let rem = window.rem_size();
        // The name column: past the marker column and id
        let x = tokens::grid::ROW_NUMBER_WIDTH.to_pixels(rem)
            + fit(rem, "id", &["1"])
            + fit(rem, "name", &["a"]) / 2.;
        window.click_at(
            ElementId::NamedInteger("row".into(), 0),
            gpui_kit::point(x, rem / 2.),
            cx,
        );
        window.press("enter", cx);
        window.render_frame(cx);
        window.press("secondary-a", cx);
        window.input("z", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update_window(first, |_, window, cx| {
        window.render_frame(cx);
        window.click("page-next", cx);
    })
    .unwrap();
    wait(cx, "the edit to be committed before paging", |_| {
        sql(&file, "SELECT name FROM t WHERE id = 1") == [vec![Some("z".to_string())]]
    });

    // A reopen (profile switch, "Reopen Now") keeps the tab and its pending edit, which then
    // commits on the new session. Page 2 holds row 3; let its load finish before editing.
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    wait(cx, "page 2", |cx| has_rows(cx, first));
    cx.update_window(first, |_, window, cx| {
        window.render_frame(cx);
        let rem = window.rem_size();
        let x = tokens::grid::ROW_NUMBER_WIDTH.to_pixels(rem)
            + fit(rem, "id", &["1"])
            + fit(rem, "name", &["a"]) / 2.;
        window.click_at(
            ElementId::NamedInteger("row".into(), 0),
            gpui_kit::point(x, rem / 2.),
            cx,
        );
        window.press("enter", cx);
        window.render_frame(cx);
        window.press("secondary-a", cx);
        window.input("y", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |s, cx| {
            s.close_for_reopen(&id, cx);
            s.open(id.clone(), Secrets::default(), cx);
        })
    });
    // ✓ stays disabled until the viewer has its new session, so keep clicking it
    wait(cx, "the edit to commit after the reopen", |cx| {
        cx.update_window(first, |_, window, cx| {
            window.render_frame(cx);
            window.click("row-apply", cx);
        })
        .unwrap();
        cx.run_until_parked();
        sql(&file, "SELECT name FROM t WHERE id = 3") == [vec![Some("y".to_string())]]
    });

    // Opening a table with "auto begin transaction" sends BEGIN right after the first SELECT
    cx.update(|cx| Settings::update(cx, |s| s.auto_begin_transaction = true));
    let second = open_viewer(cx, table);
    wait(cx, "the first page with auto begin transaction", |cx| {
        has_rows(cx, second)
    });
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn generate_data_toolbar_button_is_enabled_for_table_and_disabled_for_view(
    cx: &mut TestAppContext,
) {
    let home = std::env::temp_dir().join(format!("naviduck-viewer-dg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let file = home.join("viewer_dg.db");
    sql(
        &file,
        "CREATE TABLE items(id INTEGER PRIMARY KEY, title TEXT);
         CREATE VIEW v_items AS SELECT id, title FROM items;
         INSERT INTO items VALUES (1, 'one');",
    );
    // SAFETY: test-isolated directory.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };

    let id = cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_session::init(cx);
        naviduck_grid::init(cx);
        ConnectionStore::global(cx).update(cx, |s, cx| {
            s.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = "viewer_dg".into();
            c.general.file = Some(file.to_string_lossy().into_owned());
            let id = c.id.clone();
            s.upsert(c, &[], cx).unwrap();
            id
        })
    });
    cx.executor().allow_parking();
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |s, cx| s.open(id.clone(), Secrets::default(), cx))
    });
    wait(cx, "the connection to open", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&id).is_open())
    });

    let dispatched = std::sync::Arc::new(std::sync::Mutex::new(None));
    let dispatched_c = dispatched.clone();

    let table_obj = ObjectRef {
        scope: Scope {
            connection: id.clone(),
            database: "main".into(),
            schema: None,
        },
        kind: ObjectKind::Table,
        name: "items".into(),
    };
    // raw-px: test window size
    let test_size = size(gpui_kit::px(900.), gpui_kit::px(500.));
    let make_options = || WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(gpui_kit::Bounds {
            origin: Default::default(),
            size: test_size,
        })),
        ..Default::default()
    };
    let table_win = naviduck_test_support::open_window(cx, make_options(), move |window, cx| {
        let viewer = TableViewer::new(table_obj, window, cx);
        let fh = cx.focus_handle();
        window.focus(&fh, cx);
        let slot = dispatched_c.clone();
        cx.new(|_| ActionHost { viewer, fh, slot })
    })
    .0;

    wait(cx, "table rows load", |cx| has_rows(cx, table_win));
    wait(cx, "generate-data becomes enabled and dispatches", |cx| {
        cx.update_window(table_win, |_, window, cx| {
            window.render_frame(cx);
            window.click("generate-data", cx);
        })
        .unwrap();
        cx.run_until_parked();
        dispatched.lock().unwrap().is_some()
    });

    let got = dispatched.lock().unwrap().take();
    assert_eq!(
        got,
        Some(naviduck_app_state::actions::OpenDataGeneration {
            scope: Some(Scope::new(id.clone(), "main", None)),
            tables: vec!["items".to_string()],
        })
    );

    // View viewer: button must stay disabled and not dispatch
    let view_obj = ObjectRef {
        scope: Scope {
            connection: id,
            database: "main".into(),
            schema: None,
        },
        kind: ObjectKind::View,
        name: "v_items".into(),
    };
    let dispatched_v = dispatched.clone();
    let view_win = naviduck_test_support::open_window(cx, make_options(), move |window, cx| {
        let viewer = TableViewer::new(view_obj, window, cx);
        let fh = cx.focus_handle();
        window.focus(&fh, cx);
        let slot = dispatched_v.clone();
        cx.new(|_| ActionHost { viewer, fh, slot })
    })
    .0;
    wait(cx, "view rows load", |cx| has_rows(cx, view_win));
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    cx.update_window(view_win, |_, window, cx| {
        window.render_frame(cx);
        window.click("generate-data", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*dispatched.lock().unwrap(), None);

    let _ = std::fs::remove_dir_all(&home);
}

struct ActionHost {
    viewer: Entity<TableViewer>,
    fh: gpui_kit::FocusHandle,
    slot: std::sync::Arc<std::sync::Mutex<Option<naviduck_app_state::actions::OpenDataGeneration>>>,
}

impl Render for ActionHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let slot = self.slot.clone();
        div()
            .size_full()
            .track_focus(&self.fh)
            .on_action(
                move |a: &naviduck_app_state::actions::OpenDataGeneration, _, _| {
                    *slot.lock().unwrap() = Some(a.clone());
                },
            )
            .child(self.viewer.clone())
    }
}
