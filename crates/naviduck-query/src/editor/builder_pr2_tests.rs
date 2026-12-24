//! Headless integration tests for the PR2 three-pane query builder with a real
//! SQLite catalog on disk (no network; 71-query-builder.md §8).

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, WindowOptions, div, px,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::Secrets;
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_session::sessions::Sessions;
use naviduck_test_support::{sql, wait};
use naviduck_ui::diagram::DiagramViewEvent;

use super::builder_canvas::{BuilderItemAction, BuilderJoinAction, BuilderRelationMode};
use super::{QueryEditor, QuerySource, Target};
use crate::builder::{BuilderSession, FromItem, JoinKind, SelectQuery};

struct Host {
    editor: Entity<QueryEditor>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div().size_full().child(self.editor.clone())
    }
}

fn open_sqlite_editor(
    cx: &mut TestAppContext,
    tag: &str,
    ddl: &str,
    initial_sql: &str,
) -> (
    std::sync::MutexGuard<'static, ()>,
    std::path::PathBuf,
    gpui_kit::AnyWindowHandle,
    Entity<QueryEditor>,
    String,
) {
    let (guard, home) = crate::editor_tests::isolate_home(tag);
    let file = home.join("catalog.db");
    sql(&file, ddl);
    cx.executor().allow_parking();
    let id = cx.update(|cx| {
        cx.set_reduce_motion(true);
        gpui_kit::init(cx);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_session::init(cx);
        naviduck_grid::init(cx);
        crate::init(cx);
        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            let mut c = Connection::new("sqlite");
            c.name = tag.to_string();
            c.general.file = Some(file.to_string_lossy().into_owned());
            let id = c.id.clone();
            store.upsert(c, &[], cx).unwrap();
            id
        })
    });
    cx.update(|cx| {
        Sessions::global(cx).update(cx, |s, cx| s.open(id.clone(), Secrets::default(), cx));
    });
    wait(cx, "sqlite metadata session open", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&id).is_open())
    });

    let target = Target {
        connection: Some(id.clone()),
        database: Some("main".into()),
        schema: None,
    };
    let sql_text = initial_sql.to_string();
    let (handle, host) =
        naviduck_test_support::open_window(cx, WindowOptions::default(), move |window, cx| {
            let editor = QueryEditor::new(QuerySource::Untitled(1), target, sql_text, window, cx);
            cx.new(|_| Host { editor })
        });
    let editor = cx.update(|cx| host.read(cx).editor.clone());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    (guard, home, handle, editor, id)
}

fn click(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle, id: &'static str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

const FIXTURE_DDL: &str = "CREATE TABLE parent (id INTEGER PRIMARY KEY, name TEXT, code TEXT); \
     CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER, val TEXT, \
     FOREIGN KEY (parent_id) REFERENCES parent(id)); \
     CREATE VIEW v_parent AS SELECT id, name FROM parent;";

#[gpui_kit::test]
fn object_pane_loads_searches_and_adds_tables_with_auto_fk(cx: &mut TestAppContext) {
    let (_guard, _home, handle, editor, _) =
        open_sqlite_editor(cx, "bpr2-objects", FIXTURE_DDL, "");
    click(cx, handle, "query-builder");
    cx.update(|cx| assert!(editor.read(cx).is_builder_active()));

    wait(cx, "catalog objects loaded", |cx| {
        editor.read_with(cx, |e, _| {
            e.builder
                .as_ref()
                .is_some_and(|s| s.catalog_loaded && !s.loading && !s.objects.is_empty())
        })
    });

    cx.update(|cx| {
        let s = editor.read(cx).builder.as_ref().unwrap();
        assert!(s.objects.iter().any(|o| o.name == "parent" && !o.is_view));
        assert!(s.objects.iter().any(|o| o.name == "child"));
        assert!(
            s.objects.iter().any(|o| o.name == "v_parent" && o.is_view),
            "view listed with view flag"
        );
    });

    // Search box text narrows the rendered object list.
    cx.update_window(handle, |_, window, cx| {
        let input = editor
            .read(cx)
            .builder_ui
            .as_ref()
            .unwrap()
            .search_input
            .clone();
        input.update(cx, |inp, cx| inp.set_value("child", window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let s = editor.read(cx).builder.as_ref().unwrap();
        let filter = editor
            .read(cx)
            .builder_ui
            .as_ref()
            .unwrap()
            .search_input
            .read(cx)
            .value()
            .to_string();
        let filtered = crate::builder::filter_object_indices(&s.objects, &filter);
        assert_eq!(filtered.len(), 1);
        assert_eq!(s.objects[filtered[0]].name, "child");
    });
    // Clear search for the rest of the flow.
    cx.update_window(handle, |_, window, cx| {
        let input = editor
            .read(cx)
            .builder_ui
            .as_ref()
            .unwrap()
            .search_input
            .clone();
        input.update(cx, |inp, cx| inp.set_value("", window, cx));
    })
    .unwrap();

    // Add parent, then child -> composite or simple auto FK join from child FK to parent PK.
    cx.update_window(handle, |_, window, cx| {
        assert!(editor.update(cx, |e, cx| e.add_builder_object("parent", None, window, cx)));
        assert!(editor.update(cx, |e, cx| e.add_builder_object("child", None, window, cx)));
    })
    .unwrap();
    wait(
        cx,
        "columns loaded and FK auto-join applied to SQL text",
        |cx| {
            editor.read_with(cx, |e, cx| {
                e.text(cx).to_uppercase().contains("JOIN")
                    && e.text(cx).to_uppercase().contains(" ON ")
            })
        },
    );

    cx.update(|cx| {
        let e = editor.read(cx);
        let s = e.builder.as_ref().unwrap();
        assert_eq!(s.query.root.items.len(), 2);
        let (parent_cols, _) = s.item_columns(0);
        assert!(!parent_cols.is_empty(), "parent card fields loaded");
        assert!(
            parent_cols.iter().any(|c| c.primary_key),
            "PK marker set on id"
        );
        assert_eq!(
            s.query.root.joins.len(),
            1,
            "exactly one auto FK join created"
        );
        assert_eq!(s.query.root.joins[0].kind, JoinKind::Inner);
        let d = e.dialect(cx).unwrap();
        assert!(
            s.query.is_runnable(d.as_ref()),
            "{:?}",
            s.query.problems(d.as_ref())
        );
        let text = e.text(cx);
        assert_eq!(
            SelectQuery::parse(&text, d.as_ref())
                .unwrap()
                .to_sql(d.as_ref()),
            SelectQuery {
                root: s.query.root.clone()
            }
            .to_sql(d.as_ref())
        );
        assert!(editor.read(cx).is_builder_active());
    });

    // Right-side SQL preview and criteria summary render the generated SQL and join line.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn canvas_checkbox_connect_alias_and_join_kind_sync_sql(cx: &mut TestAppContext) {
    let (_guard, _home, handle, editor, _) = open_sqlite_editor(cx, "bpr2-canvas", FIXTURE_DDL, "");
    click(cx, handle, "query-builder");
    wait(cx, "catalog loaded", |cx| {
        editor.read_with(cx, |e, _| {
            e.builder.as_ref().is_some_and(|s| s.catalog_loaded)
        })
    });
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.add_builder_object("parent", None, window, cx);
            e.add_builder_object("child", None, window, cx);
        });
    })
    .unwrap();
    wait(cx, "field rows populated", |cx| {
        editor.read_with(cx, |e, _| {
            let s = e.builder.as_ref().unwrap();
            !s.item_columns(0).0.is_empty() && !s.item_columns(1).0.is_empty()
        })
    });

    // Real canvas click on a field checkbox toggles output and rewrites editor SQL.
    let before_count = cx.update(|cx| {
        let s = editor.read(cx).builder.as_ref().unwrap();
        s.current_layer().select.len()
    });
    cx.update_window(handle, |_, window, cx| {
        let diagram = editor.read(cx).builder_ui.as_ref().unwrap().diagram.clone();
        window.render_frame(cx);
        let r = diagram
            .read(cx)
            .card_row_world_rect(BuilderSession::item_view_id(0), 1)
            .unwrap();
        let screen = diagram.read(cx).viewport.world_rect_to_screen(r);
        window.click_at(
            "diagram-view",
            gpui_kit::point(px(screen.x + 11.0), px(screen.y + screen.height / 2.0)), // raw-px: checkbox hit area offset
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
    let after_selected = cx.update(|cx| {
        let s = editor.read(cx).builder.as_ref().unwrap();
        let key = s.current_layer().items[0].effective_name();
        let field = &s.item_columns(0).0[0].name;
        s.current_layer().is_column_selected(&key, field)
    });
    assert!(after_selected, "clicking checkbox toggles the field output");
    assert_eq!(
        editor.read_with(cx, |e, _| e
            .builder
            .as_ref()
            .unwrap()
            .current_layer()
            .select
            .len()),
        before_count + 1
    );

    // Column-to-column drag connection creates/merges ON join and writes SQL.
    let row_of = |col: &str, item_ix: usize, cx: &mut TestAppContext| {
        editor.read_with(cx, |e, _| {
            let fields = e.builder.as_ref().unwrap().item_columns(item_ix).0;
            fields.iter().position(|f| f.name == col).map(|p| p + 1)
        })
    };
    let p_row = row_of("id", 0, cx).unwrap();
    let c_row = row_of("parent_id", 1, cx).unwrap();
    let connected = cx
        .update_window(handle, |_, window, cx| {
            editor.update(cx, |e, cx| {
                e.connect_builder_rows(
                    BuilderSession::item_view_id(1),
                    c_row,
                    BuilderSession::item_view_id(0),
                    p_row,
                    window,
                    cx,
                )
            })
        })
        .unwrap();
    assert!(connected, "drag between two field rows creates join");
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains(" ON ")));

    // Inline alias edit commits a valid alias and rejects collision.
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.begin_builder_alias_edit(0, window, cx));
        let input = editor
            .read(cx)
            .builder_ui
            .as_ref()
            .unwrap()
            .inline_input
            .clone();
        input.update(cx, |inp, cx| inp.set_value("p1", window, cx));
        editor.update(cx, |e, cx| e.commit_builder_alias(window, cx));
    })
    .unwrap();
    assert_eq!(
        editor.read_with(cx, |e, _| e.builder.as_ref().unwrap().current_layer().items
            [0]
        .effective_name()),
        "p1"
    );
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains("p1")));

    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.begin_builder_alias_edit(0, window, cx));
        let other_key = editor
            .read(cx)
            .builder
            .as_ref()
            .unwrap()
            .current_layer()
            .items[1]
            .effective_name();
        let input = editor
            .read(cx)
            .builder_ui
            .as_ref()
            .unwrap()
            .inline_input
            .clone();
        input.update(cx, |inp, cx| inp.set_value(other_key, window, cx));
        editor.update(cx, |e, cx| e.commit_builder_alias(window, cx));
    })
    .unwrap();
    assert_eq!(
        editor.read_with(cx, |e, _| e.builder.as_ref().unwrap().current_layer().items
            [0]
        .effective_name()),
        "p1",
        "duplicate alias rejected and keeps original alias"
    );
    assert!(editor.read_with(cx, |e, _| {
        e.builder_ui.as_ref().unwrap().status_message.is_some()
    }));
    // Cancel open overlay so following keyboard dispatches are clean.
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.cancel_builder_alias(window, cx));
    })
    .unwrap();

    // Join kind action dispatched via window action handlers (menu path).
    let right_key = editor.read_with(cx, |e, _| {
        let s = e.builder.as_ref().unwrap();
        let joins = &s.current_layer().joins;
        joins.last().unwrap().right.clone()
    });
    cx.update_window(handle, |_, window, cx| {
        let diagram = editor.read(cx).builder_ui.as_ref().unwrap().diagram.clone();
        let fh = diagram.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(BuilderJoinAction {
                right: right_key.into(),
                verb: "kind-left".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        editor.read_with(cx, |e, cx| e.text(cx).contains("LEFT OUTER JOIN")),
        "join kind updated via action: {}",
        editor.read_with(cx, |e, cx| e.text(cx))
    );
}

#[gpui_kit::test]
fn subquery_layer_breadcrumb_and_relation_toggle_and_remove_action(cx: &mut TestAppContext) {
    let initial = r#"SELECT "id" FROM (SELECT "id" FROM "parent") AS "sq""#;
    let (_guard, _home, handle, editor, _) =
        open_sqlite_editor(cx, "bpr2-sub", FIXTURE_DDL, initial);
    click(cx, handle, "query-builder");
    cx.update(|cx| {
        assert!(
            editor.read(cx).is_builder_active(),
            "subquery SELECT should parse into builder"
        );
        let s = editor.read(cx).builder.as_ref().unwrap();
        assert!(matches!(
            s.current_layer().items[0],
            FromItem::Subquery { .. }
        ));
    });

    // Double-click subquery card enters its layer; root breadcrumb button returns.
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.handle_builder_canvas_event(
                &DiagramViewEvent::ItemDoubleClicked(BuilderSession::item_view_id(0)),
                window,
                cx,
            );
        });
    })
    .unwrap();
    assert_eq!(
        editor.read_with(cx, |e, _| e.builder.as_ref().unwrap().layer_path.clone()),
        vec![0]
    );
    click(cx, handle, "builder-crumb-0");
    assert_eq!(
        editor.read_with(cx, |e, _| e.builder.as_ref().unwrap().layer_path.clone()),
        Vec::<usize>::new(),
        "root breadcrumb returns to main query"
    );

    click(cx, handle, "builder-view-tables");
    assert_eq!(
        editor.read_with(cx, |e, _| e.builder_ui.as_ref().unwrap().relation_mode),
        BuilderRelationMode::Tables
    );
    click(cx, handle, "builder-auto-layout");

    // Remove item action cascades via root action listener.
    let sql_before = editor.read_with(cx, |e, cx| e.text(cx));
    assert!(!sql_before.is_empty());
    cx.update_window(handle, |_, window, cx| {
        let diagram = editor.read(cx).builder_ui.as_ref().unwrap().diagram.clone();
        let fh = diagram.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(BuilderItemAction {
                key: editor
                    .read(cx)
                    .builder
                    .as_ref()
                    .unwrap()
                    .current_layer()
                    .items[0]
                    .effective_name()
                    .into(),
                verb: "remove".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let e = editor.read(cx);
        assert!(e.builder.as_ref().unwrap().current_layer().items.is_empty());
        assert_eq!(
            e.text(cx),
            "",
            "removing sole subquery item updates editor SQL"
        );
    });
}
