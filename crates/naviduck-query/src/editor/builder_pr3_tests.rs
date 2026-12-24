//! Headless PR3 tests: editable criteria tabs, SQL preview pane controls, catalog
//! refresh/missing-table omission and SQL restore (71-query-builder.md §4, §5, §8).

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, WindowOptions, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::{Workspace, WorkspaceEvent};
use naviduck_db::Secrets;
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_session::sessions::Sessions;
use naviduck_test_support::{sql, wait};

use super::builder_criteria::{BuilderCriteriaMenuAction, BuilderTab};
use super::{QueryEditor, QuerySource, Target};
use crate::builder::ConditionValue;

struct Host {
    editor: Entity<QueryEditor>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div().size_full().child(self.editor.clone())
    }
}

const DDL: &str = "CREATE TABLE parent (id INTEGER PRIMARY KEY, name TEXT); \
     CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER, amount INTEGER, \
     FOREIGN KEY (parent_id) REFERENCES parent(id));";

#[allow(clippy::type_complexity)]
fn setup(
    cx: &mut TestAppContext,
    tag: &str,
    ddl: &str,
    sql_text: &str,
) -> (
    std::sync::MutexGuard<'static, ()>,
    std::path::PathBuf,
    gpui_kit::AnyWindowHandle,
    Entity<QueryEditor>,
    String,
) {
    let (guard, home) = crate::editor_tests::isolate_home(tag);
    let file = home.join("fixture.db");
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
    wait(cx, "sqlite session open", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&id).is_open())
    });
    let target = Target {
        connection: Some(id.clone()),
        database: Some("main".into()),
        schema: None,
    };
    let sql_owned = sql_text.to_string();
    let (handle, host) =
        naviduck_test_support::open_window(cx, WindowOptions::default(), move |window, cx| {
            let e = QueryEditor::new(QuerySource::Untitled(1), target, sql_owned, window, cx);
            cx.new(|_| Host { editor: e })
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

fn set_slot_input(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    editor: &Entity<QueryEditor>,
    slot: &'static str,
    value: &str,
) {
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| {
            // Create the input on demand via criteria_input then overwrite and run change handler.
            let inp = e.criteria_input(slot, "", "", window, cx);
            inp.update(cx, |inp, cx| inp.set_value(value.to_string(), window, cx));
            e.handle_criteria_input_change(slot, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn where_and_select_tabs_edit_sql_with_run_guard_and_operators(cx: &mut TestAppContext) {
    let (_g, _h, handle, editor, _) = setup(cx, "bpr3-where", DDL, "");
    click(cx, handle, "query-builder");
    wait(cx, "catalog loaded", |cx| {
        editor.read_with(cx, |e, _| e.builder_catalog_loaded())
    });
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.add_builder_object("parent", None, window, cx);
        });
    })
    .unwrap();
    wait(cx, "parent fields loaded", |cx| {
        editor.read_with(cx, |e, _| {
            !e.builder.as_ref().unwrap().item_columns(0).0.is_empty()
        })
    });
    // Toggle field 1 checkbox on card so select has one column.
    cx.update_window(handle, |_, window, cx| {
        let v = crate::builder::BuilderSession::item_view_id(0);
        editor.update(cx, |e, cx| e.toggle_builder_row(v, 1, window, cx));
    })
    .unwrap();

    click(cx, handle, "builder-tab-select");
    assert_eq!(
        editor.read_with(cx, |e, _| e.builder_ui.as_ref().unwrap().active_tab),
        BuilderTab::Select
    );
    click(cx, handle, "builder-select-distinct");
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains("DISTINCT")));

    // Aggregate menu action via window dispatch.
    cx.update_window(handle, |_, window, cx| {
        let fh = editor.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(BuilderCriteriaMenuAction {
                kind: "select-agg".into(),
                index: "0".into(),
                value: "count".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        editor.read_with(cx, |e, cx| e.text(cx).contains("COUNT(")),
        "{}",
        editor.read_with(cx, |e, cx| e.text(cx))
    );

    // Remove select row via its button.
    click(cx, handle, "builder-sel-del-0");
    assert_eq!(
        editor.read_with(cx, |e, _| e
            .builder
            .as_ref()
            .unwrap()
            .current_layer()
            .select
            .len()),
        0
    );

    // WHERE tab: adding an empty-value condition disables Run and is omitted from SQL.
    click(cx, handle, "builder-tab-where");
    click(cx, handle, "builder-where-add");
    assert!(editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)));
    assert!(!editor.read_with(cx, |e, cx| e.text(cx).to_uppercase().contains(" WHERE ")));

    set_slot_input(cx, handle, &editor, "cond_val:where:0", "'abc'");
    assert!(!editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)));
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains("'abc'")));

    // Operator menu switch -> IN (empty list incomplete), then typed list items.
    cx.update_window(handle, |_, window, cx| {
        let fh = editor.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(BuilderCriteriaMenuAction {
                kind: "cond-op".into(),
                index: "where:0".into(),
                value: "in".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| matches!(
        e.builder.as_ref().unwrap().current_layer().where_conditions[0].value,
        ConditionValue::List(_)
    )));
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains("IN")));
    set_slot_input(cx, handle, &editor, "cond_in:where:0", "1, 2");
    assert!(editor.read_with(cx, |e, cx| {
        e.text(cx)
            .split_whitespace()
            .collect::<String>()
            .contains("IN(1,2)")
    }));

    // BETWEEN values.
    cx.update_window(handle, |_, window, cx| {
        let fh = editor.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(BuilderCriteriaMenuAction {
                kind: "cond-op".into(),
                index: "where:0".into(),
                value: "between".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    set_slot_input(cx, handle, &editor, "cond_b1:where:0", "5");
    set_slot_input(cx, handle, &editor, "cond_b2:where:0", "20");
    assert!(editor.read_with(cx, |e, cx| {
        e.text(cx)
            .split_whitespace()
            .collect::<String>()
            .contains("BETWEEN5AND20")
    }));

    // NOT toggle button and query parameter passthrough.
    click(cx, handle, "builder-where-not-0");
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains("NOT")));
    cx.update_window(handle, |_, window, cx| {
        let fh = editor.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(BuilderCriteriaMenuAction {
                kind: "cond-op".into(),
                index: "where:0".into(),
                value: "eq".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    set_slot_input(cx, handle, &editor, "cond_val:where:0", ":min_val");
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains(":min_val")));

    // Custom operator row: custom operator text goes through whitelist and writes to SQL.
    click(cx, handle, "builder-where-add-custom");
    assert!(editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)));
    set_slot_input(cx, handle, &editor, "cond_cop:where:1", "REGEXP");
    set_slot_input(cx, handle, &editor, "cond_val:where:1", "'^a'");
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains("REGEXP")));
    assert!(!editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)));

    // Parens imbalance disables Run via model UnbalancedParens; unparen recovers.
    click(cx, handle, "builder-where-open-0");
    assert!(
        editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)),
        "unbalanced parens flag problem"
    );
    click(cx, handle, "builder-where-unparen");
    assert!(
        !editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)),
        "unparen resets brackets and re-enables Run"
    );
}

#[gpui_kit::test]
fn group_order_and_limit_tabs_edit_and_validate_inputs(cx: &mut TestAppContext) {
    let (_g, _h, handle, editor, _) = setup(cx, "bpr3-limits", DDL, "");
    click(cx, handle, "query-builder");
    wait(cx, "catalog loaded", |cx| {
        editor.read_with(cx, |e, _| e.builder_catalog_loaded())
    });
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.add_builder_object("parent", None, window, cx);
        });
    })
    .unwrap();
    wait(cx, "fields loaded", |cx| {
        editor.read_with(cx, |e, _| {
            !e.builder.as_ref().unwrap().item_columns(0).0.is_empty()
        })
    });

    click(cx, handle, "builder-tab-group");
    cx.update_window(handle, |_, window, cx| {
        let fh = editor.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(BuilderCriteriaMenuAction {
                kind: "expr-add".into(),
                index: "group".into(),
                value: "parent.name".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains("GROUP BY")));

    click(cx, handle, "builder-tab-order");
    cx.update_window(handle, |_, window, cx| {
        let fh = editor.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(BuilderCriteriaMenuAction {
                kind: "expr-add".into(),
                index: "order".into(),
                value: "parent.name".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    click(cx, handle, "builder-ord-dir-0");
    assert!(editor.read_with(cx, |e, cx| e.text(cx).contains("DESC")));
    click(cx, handle, "builder-ord-del-0");
    assert_eq!(
        editor.read_with(cx, |e, _| e
            .builder
            .as_ref()
            .unwrap()
            .current_layer()
            .order_by
            .len()),
        0
    );

    click(cx, handle, "builder-tab-limit");
    assert_eq!(
        editor.read_with(cx, |e, _| e.builder_ui.as_ref().unwrap().active_tab),
        BuilderTab::Limit
    );
    // Inputs are created by render; drive them after render.
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();

    set_slot_input(cx, handle, &editor, "limit_val", "25");
    assert_eq!(
        editor.read_with(cx, |e, _| e
            .builder
            .as_ref()
            .unwrap()
            .current_layer()
            .limit
            .unwrap()
            .limit),
        Some(25)
    );
    set_slot_input(cx, handle, &editor, "limit_offset", "5");
    assert!(editor.read_with(cx, |e, cx| {
        e.text(cx)
            .split_whitespace()
            .collect::<String>()
            .contains("LIMIT25OFFSET5")
    }));

    // Invalid limit text marks red error, never enters SQL, and does not leave stale limit.
    set_slot_input(cx, handle, &editor, "limit_val", "-2");
    assert!(editor.read_with(cx, |e, _| e.builder_ui.as_ref().unwrap().limit_invalid));
    assert!(!editor.read_with(cx, |e, cx| e.text(cx).contains("LIMIT")));
    assert!(!editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)));

    set_slot_input(cx, handle, &editor, "limit_val", "30");
    assert!(!editor.read_with(cx, |e, _| e.builder_ui.as_ref().unwrap().limit_invalid));
    assert!(editor.read_with(cx, |e, cx| {
        e.text(cx)
            .split_whitespace()
            .collect::<String>()
            .contains("LIMIT30OFFSET5")
    }));

    set_slot_input(cx, handle, &editor, "limit_val", "");
    set_slot_input(cx, handle, &editor, "limit_offset", "");
    assert!(!editor.read_with(cx, |e, cx| e.text(cx).contains("LIMIT")));
}

#[gpui_kit::test]
fn sql_preview_current_layer_and_no_preview_do_not_touch_editor_sql(cx: &mut TestAppContext) {
    let initial = r#"SELECT "id" FROM (SELECT "id" FROM "parent") AS "sq""#;
    let (_g, _h, handle, editor, _) = setup(cx, "bpr3-preview", DDL, initial);
    click(cx, handle, "query-builder");
    assert!(editor.read_with(cx, |e, _| e.is_builder_active()));
    let full_editor_sql = editor.read_with(cx, |e, cx| e.text(cx));
    let (no_preview, full_preview) = editor.read_with(cx, |e, cx| e.builder_preview_text(cx));
    assert!(!no_preview);
    let expected_full = editor.read_with(cx, |e, cx| {
        e.builder
            .as_ref()
            .unwrap()
            .sql_query()
            .to_sql(e.dialect(cx).unwrap().as_ref())
    });
    assert_eq!(full_preview, expected_full);

    // Enter the subquery layer so the subquery-only switch row renders, then click it.
    cx.update_window(handle, |_, _, cx| {
        editor.update(cx, |e, cx| {
            if let Some(s) = e.builder.as_mut() {
                s.enter_subquery(0);
            }
            e.sync_builder_canvas(cx);
            cx.notify();
        });
    })
    .unwrap();
    click(cx, handle, "builder-only-current-layer");
    assert!(editor.read_with(cx, |e, _| e.builder_ui.as_ref().unwrap().only_current_layer));
    let (_, layer_preview) = editor.read_with(cx, |e, cx| e.builder_preview_text(cx));
    assert_ne!(
        layer_preview, full_editor_sql,
        "preview switches to current subquery layer SQL"
    );
    assert_eq!(
        editor.read_with(cx, |e, cx| e.text(cx)),
        full_editor_sql,
        "preview-only switch must not overwrite editor SQL"
    );

    // Open fresh empty builder -> preview shows exact No preview available.
    click(cx, handle, "query-builder"); // close builder
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.set_text("", window, cx));
    })
    .unwrap();
    click(cx, handle, "query-builder"); // open on blank
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let (empty_preview, text) = editor.read_with(cx, |e, cx| e.builder_preview_text(cx));
    assert!(empty_preview);
    assert_eq!(text, "No preview available.");
}

#[gpui_kit::test]
fn catalog_refresh_marks_missing_omits_sql_and_reopen_restores_from_sql(cx: &mut TestAppContext) {
    let ddl = format!("{DDL} CREATE TABLE obsolete (id INTEGER PRIMARY KEY, val TEXT);");
    let (_g, _home, handle, editor, conn_id) = setup(cx, "bpr3-refresh", &ddl, "");
    let file = _home.join("fixture.db");
    click(cx, handle, "query-builder");
    wait(cx, "catalog loaded", |cx| {
        editor.read_with(cx, |e, _| e.builder_catalog_loaded())
    });
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.add_builder_object("parent", None, window, cx);
            e.add_builder_object("obsolete", None, window, cx);
        });
    })
    .unwrap();
    wait(cx, "both tables in SQL", |cx| {
        editor.read_with(cx, |e, cx| e.text(cx).contains("obsolete"))
    });

    // Drop the obsolete table on disk and click the refresh button.
    sql(&file, "DROP TABLE obsolete");
    click(cx, handle, "builder-objects-refresh");
    wait(cx, "catalog reloaded and SQL omits dropped table", |cx| {
        editor.read_with(cx, |e, cx| {
            let s = e.builder.as_ref().unwrap();
            !s.loading
                && s.catalog_loaded
                && !s.objects.iter().any(|o| o.name == "obsolete")
                && !e.text(cx).contains("obsolete")
        })
    });
    cx.update(|cx| {
        let e = editor.read(cx);
        let s = e.builder.as_ref().unwrap();
        assert_eq!(
            s.query.root.items.len(),
            2,
            "missing card still shown for user to see/remove"
        );
        let (_, missing) = s.item_columns(1);
        assert!(missing, "dropped table flagged missing on card");
        assert_eq!(s.sql_query().root.items.len(), 1);
        let d = e.dialect(cx).unwrap();
        assert!(s.sql_is_runnable(d.as_ref()));
        assert!(!e.builder_run_blocked(cx));
    });

    // DatabaseChanged event triggers catalog reload automatically.
    sql(&file, "CREATE TABLE fresh_added (id INTEGER PRIMARY KEY)");
    cx.update(|cx| {
        Workspace::global(cx).update(cx, |_, cx| {
            cx.emit(WorkspaceEvent::DatabaseChanged(conn_id.clone()));
        });
    });
    wait(
        cx,
        "DatabaseChanged triggers reload with fresh table",
        |cx| {
            editor.read_with(cx, |e, _| {
                e.builder.as_ref().is_some_and(|s| {
                    s.objects.iter().any(|o| o.name == "fresh_added") && !s.loading
                })
            })
        },
    );

    // Reopen from pure SQL text in a fresh QueryEditor restores the structured model.
    let saved_sql = editor.read_with(cx, |e, cx| e.text(cx));
    let saved_model_sql = editor.read_with(cx, |e, cx| {
        let d = e.dialect(cx).unwrap();
        e.builder.as_ref().unwrap().sql_query().to_sql(d.as_ref())
    });
    let target2 = Target {
        connection: editor.read_with(cx, |e, _| e.target.connection.clone()),
        database: Some("main".into()),
        schema: None,
    };
    let saved_sql_move = saved_sql.clone();
    let (_h2, host2) =
        naviduck_test_support::open_window(cx, WindowOptions::default(), move |window, cx| {
            let e = QueryEditor::new(
                QuerySource::Untitled(2),
                target2,
                saved_sql_move,
                window,
                cx,
            );
            cx.new(|_| Host { editor: e })
        });
    let editor2 = cx.update(|cx| host2.read(cx).editor.clone());
    cx.update_window(_h2, |_, window, cx| {
        editor2.update(cx, |e, cx| e.toggle_builder(window, cx));
    })
    .unwrap();
    cx.update(|cx| {
        let e = editor2.read(cx);
        assert!(e.is_builder_active());
        let d = e.dialect(cx).unwrap();
        assert_eq!(
            e.builder_query().unwrap().to_sql(d.as_ref()),
            saved_model_sql
        );
    });
}

#[gpui_kit::test]
fn custom_join_kind_inline_input_and_whitelist_guard(cx: &mut TestAppContext) {
    use super::builder_canvas::BuilderJoinAction;
    let (_g, _h, handle, editor, _) = setup(cx, "bpr3-cjkind", DDL, "");
    click(cx, handle, "query-builder");
    wait(cx, "catalog loaded", |cx| {
        editor.read_with(cx, |e, _| e.builder_catalog_loaded())
    });
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.add_builder_object("parent", None, window, cx);
            e.add_builder_object("child", None, window, cx);
        });
    })
    .unwrap();
    wait(cx, "auto FK join created", |cx| {
        editor.read_with(cx, |e, _| {
            e.builder.as_ref().unwrap().current_layer().joins.len() == 1
        })
    });
    let right_key = editor.read_with(cx, |e, _| {
        e.builder.as_ref().unwrap().current_layer().joins[0]
            .right
            .clone()
    });

    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.handle_builder_join_action(
                &BuilderJoinAction {
                    right: right_key.clone().into(),
                    verb: "kind-custom".into(),
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    assert!(editor.read_with(cx, |e, cx| {
        e.text(cx)
            .split_whitespace()
            .collect::<String>()
            .contains("NATURALJOIN")
    }));
    assert!(!editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)));

    set_slot_input(cx, handle, &editor, "from_jkind:0", "NATURAL LEFT JOIN");
    assert!(editor.read_with(cx, |e, cx| {
        e.text(cx)
            .split_whitespace()
            .collect::<String>()
            .contains("NATURALLEFTJOIN")
    }));
    set_slot_input(
        cx,
        handle,
        &editor,
        "from_jkind:0",
        "INNER JOIN; DROP TABLE x",
    );
    assert!(editor.read_with(cx, |e, cx| e.builder_run_blocked(cx)));
}
