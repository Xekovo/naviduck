//! Headless GPUI UI and live tests for Objects tab ER Diagram View (`F-OBJ-003`).

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{Root, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, size};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::{Selection, Workspace};
use naviduck_db::{ConnectParams, Secrets, connect, runtime};
use naviduck_model::connection::Connection;
use naviduck_model::crypto::Key;
use naviduck_model::object::Scope;
use naviduck_navigator::catalog::Catalog;
use naviduck_navigator::{ErDisabledReason, ObjectsPanel, er_scope_status};
use naviduck_session::sessions::Sessions;
use naviduck_sqlite::SqliteDriver;
use naviduck_ui::diagram::{DiagramItem, DiagramViewEvent};
use naviduck_util::diagram::{PaperOrientation, PaperSize, PaperSpec, Point};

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

fn setup_sqlite_db(path: &std::path::Path, sql: &str) {
    runtime::runtime().block_on(async {
        let mut session = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(path.into()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        session.relational().unwrap().execute(sql).await.unwrap();
        session.close().await.unwrap();
    });
}

#[gpui_kit::test]
fn er_view_switcher_guards_and_renders_sqlite_schema_with_position_persistence_hover_and_png(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = std::env::temp_dir().join(format!("naviduck-er-diag-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: one test owns NAVIDUCK_HOME for this process lifetime.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };

    let db_path = home.join("shop.db");
    setup_sqlite_db(
        &db_path,
        "CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT NOT NULL);\
         CREATE TABLE orders(id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users(id));\
         CREATE VIEW order_view AS SELECT id, user_id FROM orders;",
    );

    let (sqlite_id, redis_id, mysql_id) = cx.update(|cx| {
        cx.set_reduce_motion(true);
        gpui_kit::init(cx);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        naviduck_ui::tabs::init(cx);
        naviduck_session::init(cx);
        naviduck_navigator::init(cx);
        rust_i18n::set_locale("en");

        ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(Key::random());
            let mut sqlite = Connection::new("sqlite");
            sqlite.name = "ShopSQLite".into();
            sqlite.general.file = Some(db_path.to_string_lossy().into_owned());
            let sqlite_id = sqlite.id.clone();
            store.upsert(sqlite, &[], cx).unwrap();

            let mut redis = Connection::new("redis");
            redis.name = "RedisCache".into();
            let redis_id = redis.id.clone();
            store.upsert(redis, &[], cx).unwrap();

            let mut mysql = Connection::new("mysql");
            mysql.name = "ClosedMySQL".into();
            let mysql_id = mysql.id.clone();
            store.upsert(mysql, &[], cx).unwrap();
            (sqlite_id, redis_id, mysql_id)
        })
    });

    // Guard states before opening SQLite.
    cx.update(|cx| {
        assert_eq!(er_scope_status(cx), Err(ErDisabledReason::NoConnection));
        Workspace::global(cx).update(cx, |w, cx| {
            w.select(Selection::Connection(redis_id.clone()), cx);
        });
        assert_eq!(er_scope_status(cx), Err(ErDisabledReason::NonRelational));
        Workspace::global(cx).update(cx, |w, cx| {
            w.select(Selection::Database(mysql_id.clone(), "db".into()), cx);
        });
        assert_eq!(er_scope_status(cx), Err(ErDisabledReason::NotConnected));
    });

    cx.update(|cx| {
        Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(sqlite_id.clone(), Secrets::default(), cx);
        });
    });
    wait(cx, "sqlite session open", |cx| {
        cx.update(|cx| Sessions::global(cx).read(cx).state(&sqlite_id).is_open())
    });

    // Connection node without database scope -> NoScope.
    cx.update(|cx| {
        Workspace::global(cx).update(cx, |w, cx| {
            w.select(Selection::Connection(sqlite_id.clone()), cx);
        });
        assert_eq!(er_scope_status(cx), Err(ErDisabledReason::NoScope));
        Workspace::global(cx).update(cx, |w, cx| {
            w.select(Selection::Database(sqlite_id.clone(), "main".into()), cx);
        });
        assert_eq!(
            er_scope_status(cx),
            Ok(Scope::new(sqlite_id.clone(), "main", None))
        );
    });

    let mut panel_out: Option<Entity<ObjectsPanel>> = None;
    let handle = *cx.add_window(|window, cx| {
        let panel = ObjectsPanel::shared(window, cx);
        panel_out = Some(panel.clone());
        Root::new(panel, window, cx)
    });
    let panel = panel_out.unwrap();

    let _ = cx.update_window(handle, |_, window, cx| {
        // raw-px: resize headless window for canvas bounds
        window.resize(size(gpui_kit::px(1000.0), gpui_kit::px(700.0)));
        window.render_frame(cx);
        assert!(window.try_find("view-er").is_some());
        window.click("view-er", cx);
        window.render_frame(cx);
    });

    // Wait for ER diagram cards (users + orders) and 1 FK connector to load (excluding order_view).
    wait(cx, "ER cards and FK loaded", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let Some(er) = panel.read(cx).er_view().cloned() else {
                return false;
            };
            let er_read = er.read(cx);
            let canvas = er_read.canvas().read(cx);
            canvas.items.len() == 2 && canvas.connectors.len() == 1
        })
        .unwrap()
    });

    // Check types visible initially, toggle off & back on, check hover row highlight, and export PNG.
    let (er_entity, canvas_entity, users_id, conn_id) = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let er = panel.read(cx).er_view().unwrap().clone();
            let (canvas, users_id, conn_id) = {
                let er_r = er.read(cx);
                let c_r = er_r.canvas().read(cx);
                let users_id = c_r
                    .items
                    .iter()
                    .find_map(|i| match i {
                        DiagramItem::Card(card) if card.title == "users" => Some(card.id),
                        _ => None,
                    })
                    .unwrap();
                assert!(matches!(
                    &c_r.items[0],
                    DiagramItem::Card(c) if c.rows.iter().all(|r| r.detail.is_some())
                ));
                let conn_id = c_r.connectors[0].id;
                (er_r.canvas().clone(), users_id, conn_id)
            };

            // Toggle types off
            window.click("er-toggle-types", cx);
            window.render_frame(cx);
            {
                let c_r = canvas.read(cx);
                assert!(matches!(
                    &c_r.items[0],
                    DiagramItem::Card(c) if c.rows.iter().all(|r| r.detail.is_none())
                ));
            }
            window.click("er-toggle-types", cx);
            window.render_frame(cx);

            // Hover connector -> both FK endpoints highlight.
            canvas.update(cx, |_, cx| {
                cx.emit(DiagramViewEvent::HoverChanged(Some(conn_id)));
            });
            (er, canvas, users_id, conn_id)
        })
        .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        {
            let c_r = canvas_entity.read(cx);
            let users_card = c_r
                .items
                .iter()
                .find_map(|i| match i {
                    DiagramItem::Card(c) if c.title == "users" => Some(c),
                    _ => None,
                })
                .unwrap();
            let orders_card = c_r
                .items
                .iter()
                .find_map(|i| match i {
                    DiagramItem::Card(c) if c.title == "orders" => Some(c),
                    _ => None,
                })
                .unwrap();
            assert!(
                users_card
                    .rows
                    .iter()
                    .any(|r| r.text == "id" && r.highlighted)
            );
            assert!(
                orders_card
                    .rows
                    .iter()
                    .any(|r| r.text == "user_id" && r.highlighted)
            );
        }

        // Export PNG in Letter Landscape.
        er_entity.update(cx, |v, cx| {
            v.set_paper(
                PaperSpec {
                    size: PaperSize::Letter,
                    orientation: PaperOrientation::Landscape,
                    ..PaperSpec::default()
                },
                cx,
            );
        });
        let png = er_entity.read(cx).export_png_bytes(window, cx).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    })
    .unwrap();

    // Move `users` card manually, add a 3rd table in SQLite, refresh scope -> `users` keeps manual
    // position while new table `invoices` is placed incrementally!
    let custom_pos = Point::new(540.0, 420.0);
    cx.update_window(handle, |_, window, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.item_mut(users_id).unwrap().set_origin(custom_pos);
            cx.emit(DiagramViewEvent::ItemsMoved(vec![(users_id, custom_pos)]));
        });
        window.render_frame(cx);
    })
    .unwrap();

    runtime::runtime().block_on(async {
        let mut session = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(db_path.clone()),
                create_new: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        session
            .relational()
            .unwrap()
            .execute("CREATE TABLE invoices(id INTEGER PRIMARY KEY, order_id INTEGER REFERENCES orders(id));")
            .await
            .unwrap();
        session.close().await.unwrap();
    });

    cx.update(|cx| {
        let scope = Scope::new(sqlite_id.clone(), "main", None);
        Catalog::global(cx).update(cx, |cat, cx| cat.refresh_scope(&scope, cx));
    });

    wait(cx, "3rd table added incrementally", |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let er_r = er_entity.read(cx);
            er_r.canvas().read(cx).items.len() == 3 && er_r.edges().len() == 2
        })
        .unwrap()
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let c_r = canvas_entity.read(cx);
        let users_rect = c_r
            .items
            .iter()
            .find_map(|i| match i {
                DiagramItem::Card(c) if c.title == "users" => Some(c.rect),
                _ => None,
            })
            .unwrap();
        assert_eq!(users_rect.origin(), custom_pos);

        // Drag-connecting FK on SQLite opens explanatory alert without mutating DB.
        let orders_id = c_r
            .items
            .iter()
            .find_map(|i| match i {
                DiagramItem::Card(c) if c.title == "orders" => Some(c.id),
                _ => None,
            })
            .unwrap();
        let invoices_id = c_r
            .items
            .iter()
            .find_map(|i| match i {
                DiagramItem::Card(c) if c.title == "invoices" => Some(c.id),
                _ => None,
            })
            .unwrap();
        let _ = conn_id;
        canvas_entity.update(cx, |_, cx| {
            cx.emit(DiagramViewEvent::RowDragConnected {
                from_item: orders_id,
                from_row: 0,
                to_item: invoices_id,
                to_row: 0,
            });
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.has_active_dialog(cx),
            "SQLite FK drag should show disabled explanation dialog"
        );
        window.close_all_dialogs(cx);
    })
    .unwrap();

    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn live_er_view_reads_and_edits_fks_on_mysql_mariadb_and_postgres() {
    if std::env::var_os("NAVIDUCK_LIVE").is_none() {
        return;
    }
    runtime::runtime().block_on(async {
        let suffix = std::process::id();
        let child = format!("er_child_{suffix}");
        let parent = format!("er_parent_{suffix}");

        let targets: Vec<(&str, Arc<dyn naviduck_db::Driver>, ConnectParams, Scope)> = vec![
            (
                "mysql",
                Arc::new(naviduck_mysql::MySqlDriver::mysql()),
                ConnectParams {
                    host: "127.0.0.1".into(),
                    port: 13306,
                    user: "root".into(),
                    password: Some("naviduck".into()),
                    database: Some("sakila".into()),
                    ..Default::default()
                },
                Scope::new("live-mysql", "sakila", None),
            ),
            (
                "mariadb",
                Arc::new(naviduck_mysql::MySqlDriver::mariadb()),
                ConnectParams {
                    host: "127.0.0.1".into(),
                    port: 13307,
                    user: "root".into(),
                    password: Some("naviduck".into()),
                    database: Some("sakila".into()),
                    ..Default::default()
                },
                Scope::new("live-mariadb", "sakila", None),
            ),
            (
                "postgres",
                Arc::new(naviduck_postgres::PostgresDriver::default()),
                ConnectParams {
                    host: "127.0.0.1".into(),
                    port: 15432,
                    user: "postgres".into(),
                    password: Some("naviduck".into()),
                    database: Some("pagila".into()),
                    ..Default::default()
                },
                Scope::new("live-pg", "pagila", Some("public".into())),
            ),
        ];

        for (label, driver, params, scope) in targets {
            let mut session = connect(driver, params).await.unwrap();
            let rel = session.relational().unwrap();
            let d = rel.dialect();
            let q_parent = d.qualified(&scope, &parent);
            let q_child = d.qualified(&scope, &child);
            rel.execute(&format!("DROP TABLE IF EXISTS {q_child}"))
                .await
                .unwrap();
            rel.execute(&format!("DROP TABLE IF EXISTS {q_parent}"))
                .await
                .unwrap();
            rel.execute(&format!("CREATE TABLE {q_parent} (id INT PRIMARY KEY)"))
                .await
                .unwrap();
            rel.execute(&format!(
                "CREATE TABLE {q_child} (id INT PRIMARY KEY, parent_id INT)"
            ))
            .await
            .unwrap();

            // Plan & apply new FK
            let snap = naviduck_schema::table_design::load(rel, &scope, &child)
                .await
                .unwrap();
            let (after_add, _) = naviduck_navigator::er_view::build_add_fk_plan(
                d.as_ref(),
                &scope,
                &snap,
                &child,
                "parent_id",
                &parent,
                "id",
            )
            .unwrap();
            naviduck_schema::table_design::apply(rel, &scope, Some(&snap), &after_add)
                .await
                .unwrap();

            let fks = rel.foreign_keys(&scope, &child).await.unwrap();
            assert_eq!(fks.len(), 1, "{label}: created FK visible in catalog");
            assert_eq!(fks[0].column, "parent_id");
            assert_eq!(fks[0].table, parent);
            assert_eq!(fks[0].referenced, "id");

            // Plan & apply delete FK
            let snap_with_fk = naviduck_schema::table_design::load(rel, &scope, &child)
                .await
                .unwrap();
            let edge = naviduck_navigator::er_view::FkEdgeMeta {
                connector_id: 1,
                from_table: child.clone(),
                from_column: "parent_id".into(),
                to_table: parent.clone(),
                to_column: "id".into(),
                constraint_name: None,
            };
            let (after_drop, _) = naviduck_navigator::er_view::build_drop_fk_plan(
                d.as_ref(),
                &scope,
                &snap_with_fk,
                &edge,
            )
            .unwrap();
            naviduck_schema::table_design::apply(rel, &scope, Some(&snap_with_fk), &after_drop)
                .await
                .unwrap();

            let fks_after = rel.foreign_keys(&scope, &child).await.unwrap();
            assert!(
                fks_after.is_empty(),
                "{label}: FK deleted cleanly from live table"
            );

            rel.execute(&format!("DROP TABLE IF EXISTS {q_child}"))
                .await
                .unwrap();
            rel.execute(&format!("DROP TABLE IF EXISTS {q_parent}"))
                .await
                .unwrap();
            session.close().await.unwrap();
        }
    });
}
