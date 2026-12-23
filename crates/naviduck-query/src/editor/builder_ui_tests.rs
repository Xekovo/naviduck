//! Headless tests for the query builder toggle, parse-failure dialog, SQL undo sync and
//! target-switch confirmation (71-query-builder.md §8).

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, WindowOptions, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_ui::tabs::{self, MenuSurface, TableMenu};

use super::{PanelId, QueryEditor, QuerySource, Target};
use crate::builder::{Condition, ExprRef, FromItem, Layer, SelectItem, SelectQuery, TableRef};

struct Host {
    editor: Entity<QueryEditor>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div().size_full().child(self.editor.clone())
    }
}

fn init(
    cx: &mut TestAppContext,
    tag: &str,
) -> (
    std::sync::MutexGuard<'static, ()>,
    std::path::PathBuf,
    Vec<String>,
) {
    let (guard, home) = crate::editor_tests::isolate_home(tag);
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        gpui_kit::init(cx);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_session::init(cx);
        naviduck_grid::init(cx);
        crate::init(cx);
    });
    let ids = cx.update(|cx| {
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            ["conn-a", "conn-b"]
                .into_iter()
                .map(|name| {
                    let mut c = Connection::new("sqlite");
                    c.name = name.to_string();
                    let id = c.id.clone();
                    store.upsert(c, &[], cx).unwrap();
                    id
                })
                .collect()
        })
    });
    (guard, home, ids)
}

fn redo_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "secondary-shift-z"
    } else {
        "ctrl-y"
    }
}

fn open(
    cx: &mut TestAppContext,
    conn: &str,
    db: &str,
    sql: &str,
) -> (gpui_kit::AnyWindowHandle, Entity<Host>, Entity<QueryEditor>) {
    let target = Target {
        connection: Some(conn.to_string()),
        database: Some(db.to_string()),
        schema: None,
    };
    let sql = sql.to_string();
    let (handle, host) =
        naviduck_test_support::open_window(cx, WindowOptions::default(), move |window, cx| {
            let editor = QueryEditor::new(QuerySource::Untitled(1), target, sql, window, cx);
            cx.new(|_| Host { editor })
        });
    let editor = cx.update(|cx| host.read(cx).editor.clone());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    (handle, host, editor)
}

fn activate_menu_panel(cx: &mut TestAppContext, editor: &Entity<QueryEditor>) {
    let panel = PanelId::from(editor.entity_id());
    cx.update(|cx| {
        tabs::set_surface(panel, true, MenuSurface::Query, TableMenu::default(), cx);
    });
}

fn click(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle, id: &'static str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn press_key(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle, key: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn toolbar_toggle_loads_select_without_dirtying_and_closes_keeps_sql(cx: &mut TestAppContext) {
    let (_guard, _home, ids) = init(cx, "builder-ui");
    let sql = r#"SELECT "id" FROM "orders""#;
    let (handle, _, editor) = open(cx, &ids[0], "main", sql);
    activate_menu_panel(cx, &editor);

    click(cx, handle, "query-builder");
    cx.update(|cx| {
        let e = editor.read(cx);
        assert!(e.is_builder_active());
        assert!(
            !e.is_dirty(),
            "opening a parseable SELECT must not dirty the buffer"
        );
        assert_eq!(e.text(cx), sql);
        assert_eq!(e.builder_query().unwrap().root.items.len(), 1);
        assert!(
            tabs::active_menu(cx).query_builder,
            "Query menu item checked"
        );
    });

    // Dispatch the action the same way the menu item or ⌥⌘B does.
    cx.update_window(handle, |_, window, cx| {
        window.focus(&editor.read(cx).focus_handle(cx), cx);
        window.render_frame(cx);
        window.dispatch_action(Box::new(crate::ToggleBuilder), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let e = editor.read(cx);
        assert!(!e.is_builder_active());
        assert_eq!(e.text(cx), sql, "closing the builder keeps generated SQL");
        assert!(
            !tabs::active_menu(cx).query_builder,
            "Query menu check cleared"
        );
    });
}

#[gpui_kit::test]
fn invalid_sql_replace_empty_and_undo_restores_original(cx: &mut TestAppContext) {
    let (_guard, _home, ids) = init(cx, "builder-ui");
    let original = "UPDATE t SET a = 1";
    let (handle, _, editor) = open(cx, &ids[0], "main", original);

    click(cx, handle, "query-builder");
    cx.update(|cx| {
        assert!(
            !editor.read(cx).is_builder_active(),
            "parse failure must not open silently"
        );
    });
    click(cx, handle, "builder-parse-cancel");
    cx.update(|cx| {
        let e = editor.read(cx);
        assert!(!e.is_builder_active());
        assert_eq!(e.text(cx), original, "cancel keeps the SQL untouched");
    });

    click(cx, handle, "query-builder");
    click(cx, handle, "builder-parse-confirm");
    cx.update(|cx| {
        let e = editor.read(cx);
        assert!(e.is_builder_active());
        assert_eq!(e.text(cx), "", "replace clears the editor text");
        assert_eq!(e.builder_query(), Some(&SelectQuery::default()));
    });

    // Focus stays on the builder surface, not the hidden editor: typing must not blind-edit SQL.
    press_key(cx, handle, "x");
    assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "");

    press_key(cx, handle, "secondary-z");
    cx.update(|cx| {
        let e = editor.read(cx);
        assert_eq!(
            e.text(cx),
            original,
            "replace with empty must be one undo step"
        );
        assert!(e.is_builder_active());
    });
}

#[gpui_kit::test]
fn set_builder_query_syncs_sql_in_one_undo_step_and_run_guard(cx: &mut TestAppContext) {
    let (_guard, _home, ids) = init(cx, "builder-ui");
    let (handle, _, editor) = open(cx, &ids[0], "main", r#"SELECT "id" FROM "orders""#);
    click(cx, handle, "query-builder");

    let q = SelectQuery {
        root: Layer {
            items: vec![FromItem::Table(TableRef {
                database: None,
                schema: None,
                name: "customers".into(),
                alias: Some("c".into()),
            })],
            select: vec![SelectItem::column(Some("c"), "name")],
            where_conditions: vec![Condition {
                value: crate::builder::ConditionValue::Text(String::new()),
                ..Condition::eq(ExprRef::Expr("1".into()), "1")
            }],
            ..Layer::default()
        },
    };
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.set_builder_query(q.clone(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let e = editor.read(cx);
        let text = e.text(cx);
        assert!(text.contains("\"customers\""), "{text}");
        assert!(
            e.builder_run_blocked(cx),
            "empty condition value blocks Run"
        );
    });
    // Dispatching Run while the model is incomplete must not start a run.
    cx.update_window(handle, |_, window, cx| {
        window.focus(&editor.read(cx).focus_handle(cx), cx);
        window.render_frame(cx);
        window.dispatch_action(Box::new(crate::Run), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!editor.read_with(cx, |e, _| e.running));

    press_key(cx, handle, "secondary-z");
    cx.update(|cx| {
        let e = editor.read(cx);
        assert_eq!(e.text(cx), r#"SELECT "id" FROM "orders""#);
        assert_eq!(
            e.builder_query().unwrap().root.items[0].effective_name(),
            "orders",
            "undo re-syncs the builder model from the SQL text"
        );
        assert!(!e.builder_run_blocked(cx));
    });

    press_key(cx, handle, redo_key());
    cx.update(|cx| {
        let e = editor.read(cx);
        assert!(
            e.text(cx).contains("\"customers\""),
            "redo restores builder SQL: {}",
            e.text(cx)
        );
        assert_eq!(
            e.builder_query().unwrap().root.items[0].effective_name(),
            "c",
            "redo re-syncs the builder model from the SQL text"
        );
    });
}

#[gpui_kit::test]
fn target_switch_with_objects_confirms_and_clears(cx: &mut TestAppContext) {
    let (_guard, _home, ids) = init(cx, "builder-ui");
    let (handle, _, editor) = open(cx, &ids[0], "main", r#"SELECT "id" FROM "orders""#);
    click(cx, handle, "query-builder");

    // Switching database while the builder has FROM items asks first.
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.pick_database("other".into(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    click(cx, handle, "builder-target-cancel");
    cx.update(|cx| {
        let e = editor.read(cx);
        assert_eq!(e.target.database.as_deref(), Some("main"));
        assert_eq!(e.builder_query().unwrap().root.items.len(), 1);
        assert!(e.text(cx).contains("orders"));
    });

    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.pick_database("other".into(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    click(cx, handle, "builder-target-confirm");
    cx.update(|cx| {
        let e = editor.read(cx);
        assert_eq!(e.target.database.as_deref(), Some("other"));
        assert!(e.is_builder_active());
        assert!(e.builder_query().unwrap().root.items.is_empty());
        assert_eq!(e.text(cx), "");
    });

    // With no FROM items left, changing target no longer asks.
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.pick_schema("s2".into(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        editor
            .read_with(cx, |e, _| e.target.schema.clone())
            .as_deref(),
        Some("s2")
    );
}
