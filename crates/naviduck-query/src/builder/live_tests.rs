//! Live execution of builder-generated SQL (71-query-builder.md §8).
//! SQLite runs locally without Docker; MySQL/MariaDB/PostgreSQL run when
//! `NAVIDUCK_LIVE=1` against the disposable Compose servers.

use std::path::PathBuf;
use std::sync::Arc;

use naviduck_db::{ConnectParams, Driver, Session, connect, runtime};
use naviduck_sql::Dialect;

use super::*;

struct LiveTarget {
    label: &'static str,
    driver: Arc<dyn Driver>,
    params: ConnectParams,
    dialect: Arc<dyn Dialect>,
}

fn fixture_ddl(d: &dyn Dialect, cat: &str, item: &str) -> (String, String, Vec<String>) {
    let q = |s: &str| d.quote_ident(s);
    let drop1 = format!("DROP TABLE IF EXISTS {}", q(item));
    let drop2 = format!("DROP TABLE IF EXISTS {}", q(cat));
    let create_cat = format!(
        "CREATE TABLE {} (id INTEGER PRIMARY KEY, name VARCHAR(50))",
        q(cat)
    );
    let create_item = format!(
        "CREATE TABLE {} (id INTEGER PRIMARY KEY, a_id INTEGER, amount INTEGER)",
        q(item)
    );
    let seeds = vec![
        format!(
            "INSERT INTO {} (id, name) VALUES (1, 'alpha'), (2, 'beta')",
            q(cat)
        ),
        format!(
            "INSERT INTO {} (id, a_id, amount) VALUES (10, 1, 10), (11, 1, 20), (12, 2, 50)",
            q(item)
        ),
    ];
    (drop1 + ";" + &drop2, create_cat + ";" + &create_item, seeds)
}

fn sample_query(d: &dyn Dialect, cat: &str, item: &str) -> SelectQuery {
    let mut root = Layer {
        distinct: false,
        ..Layer::default()
    };
    root.add_table(TableRef {
        database: None,
        schema: None,
        name: cat.to_string(),
        alias: None,
    });
    root.add_table(TableRef {
        database: None,
        schema: None,
        name: item.to_string(),
        alias: None,
    });
    root.items[0] = root.items[0].clone().with_alias("cat");
    root.items[1] = root.items[1].clone().with_alias("it");
    assert!(root.connect_columns(d, "cat", "id", "it", "a_id"));
    root.where_conditions.push(Condition {
        op: Operator::Ge,
        ..Condition::eq(
            ExprRef::Column {
                table: Some("it".into()),
                name: "amount".into(),
            },
            "10",
        )
    });
    root.select = vec![
        SelectItem {
            expr: ExprRef::Column {
                table: Some("cat".into()),
                name: "name".into(),
            },
            alias: Some("cat_name".into()),
            aggregate: None,
        },
        SelectItem {
            expr: ExprRef::Column {
                table: Some("it".into()),
                name: "amount".into(),
            },
            alias: Some("total".into()),
            aggregate: Some(Aggregate::Sum),
        },
        SelectItem {
            expr: ExprRef::Column {
                table: Some("it".into()),
                name: "id".into(),
            },
            alias: Some("cnt".into()),
            aggregate: Some(Aggregate::Count),
        },
    ];
    root.group_by.push(ExprRef::Column {
        table: Some("cat".into()),
        name: "name".into(),
    });
    let sum_expr = format!(
        "SUM({})",
        ExprRef::Column {
            table: Some("it".into()),
            name: "amount".into()
        }
        .sql(d)
    );
    root.having
        .push(Condition::eq(ExprRef::Expr(sum_expr), "10"));
    root.having[0].op = Operator::Gt;
    root.order_by.push((
        ExprRef::Column {
            table: Some("cat".into()),
            name: "name".into(),
        },
        SortDir::Desc,
    ));
    root.limit = Some(Limit {
        limit: Some(5),
        offset: Some(0),
    });
    SelectQuery { root }
}

async fn execute_one(
    s: &mut dyn Session,
    sql: &str,
) -> naviduck_db::DbResult<Vec<Vec<Option<String>>>> {
    let sets = s.relational().unwrap().execute(sql).await?;
    Ok(sets
        .into_iter()
        .map(|r| r.rows)
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .collect())
}

async fn run_on_target(label: &str, d: &dyn Dialect, s: &mut dyn Session) {
    let cat = format!("qb_pr3_cat_{label}");
    let item = format!("qb_pr3_item_{label}");
    let (drop_sql, create_sql, seeds) = fixture_ddl(d, &cat, &item);
    // Execute one statement at a time for drivers that forbid multi-statement strings.
    for stmt in drop_sql.split(';').map(str::trim).filter(|x| !x.is_empty()) {
        let _ = execute_one(&mut *s, stmt).await;
    }
    for stmt in create_sql.split(';').filter(|x| !x.trim().is_empty()) {
        execute_one(&mut *s, stmt)
            .await
            .unwrap_or_else(|e| panic!("{label} create failed: {e}"));
    }
    for stmt in &seeds {
        execute_one(&mut *s, stmt)
            .await
            .unwrap_or_else(|e| panic!("{label} seed failed: {e}"));
    }

    let q = sample_query(d, &cat, &item);
    assert!(q.is_runnable(d), "{label} problems: {:?}", q.problems(d));
    let sql = q.to_sql(d);
    let rows = execute_one(&mut *s, &sql)
        .await
        .unwrap_or_else(|e| panic!("{label} generated SQL failed: {e}\n{sql}"));
    let expected: Vec<Vec<Option<String>>> = vec![
        vec![Some("beta".into()), Some("50".into()), Some("1".into())],
        vec![Some("alpha".into()), Some("30".into()), Some("2".into())],
    ];
    assert_eq!(rows, expected, "{label} row mismatch for SQL:\n{sql}");

    // Subquery FROM item and only-current-layer preview SQL both execute cleanly.
    let mut inner = SelectQuery {
        root: Layer {
            items: vec![FromItem::Table(TableRef {
                database: None,
                schema: None,
                name: item.clone(),
                alias: None,
            })],
            select: vec![
                SelectItem::column(Some("b"), "a_id"),
                SelectItem::column(Some("b"), "amount"),
            ],
            ..Layer::default()
        },
    };
    inner.root.items[0] = inner.root.items[0].clone().with_alias("b");
    inner.root.select[0] = SelectItem {
        expr: ExprRef::Column {
            table: Some("b".into()),
            name: "a_id".into(),
        },
        alias: Some("a_id".into()),
        aggregate: None,
    };
    inner.root.select[1] = SelectItem {
        expr: ExprRef::Column {
            table: Some("b".into()),
            name: "amount".into(),
        },
        alias: Some("amount".into()),
        aggregate: None,
    };
    let sub_root = Layer {
        items: vec![FromItem::Subquery {
            query: Box::new(inner),
            alias: "sq".into(),
        }],
        select: vec![SelectItem {
            expr: ExprRef::Column {
                table: Some("sq".into()),
                name: "amount".into(),
            },
            alias: None,
            aggregate: Some(Aggregate::Sum),
        }],
        ..Layer::default()
    };
    let sub_q = SelectQuery { root: sub_root };
    assert!(
        sub_q.is_runnable(d),
        "{label} subquery problems: {:?}",
        sub_q.problems(d)
    );
    let sub_rows = execute_one(&mut *s, &sub_q.to_sql(d))
        .await
        .unwrap_or_else(|e| panic!("{label} subquery failed: {e}"));
    assert_eq!(
        sub_rows,
        vec![vec![Some("80".into())]],
        "{label} subquery sum expected 80"
    );

    // Only-current-layer preview on the subquery layer path renders executable inner SQL.
    assert_eq!(
        q.preview_sql(&[], d, true),
        q.to_sql(d),
        "{label} root current-layer preview matches"
    );
    let inner_layer_preview = sub_q.preview_sql(&[0], d, true);
    let inner_rows = execute_one(&mut *s, &inner_layer_preview)
        .await
        .unwrap_or_else(|e| panic!("{label} inner preview failed: {e}\n{inner_layer_preview}"));
    assert_eq!(
        inner_rows.len(),
        3,
        "{label} inner preview should list the 3 seed item rows"
    );

    for stmt in drop_sql.split(';').map(str::trim).filter(|x| !x.is_empty()) {
        let _ = execute_one(&mut *s, stmt).await;
    }
}

#[test]
fn builder_generated_sql_executes_on_sqlite() {
    let path: PathBuf =
        std::env::temp_dir().join(format!("naviduck-qb-live-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    runtime::runtime().block_on(async {
        let mut s = connect(
            Arc::new(naviduck_sqlite::SqliteDriver::default()) as Arc<dyn Driver>,
            ConnectParams {
                file: Some(path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .expect("sqlite connect");
        run_on_target("sqlite", &naviduck_sqlite::SqliteDialect, s.as_mut()).await;
    });
    let _ = std::fs::remove_file(&path);
}

#[test]
fn builder_generated_sql_executes_on_mysql_mariadb_postgres() {
    if std::env::var_os("NAVIDUCK_LIVE").is_none() {
        return;
    }
    runtime::runtime().block_on(async {
        let targets = vec![
            LiveTarget {
                label: "mysql",
                driver: Arc::new(naviduck_mysql::MySqlDriver::mysql()),
                params: ConnectParams {
                    host: "127.0.0.1".into(),
                    port: 13306,
                    user: "root".into(),
                    password: Some("naviduck".into()),
                    database: Some("sakila".into()),
                    ..Default::default()
                },
                dialect: Arc::new(naviduck_mysql::MysqlDialect),
            },
            LiveTarget {
                label: "mariadb",
                driver: Arc::new(naviduck_mysql::MySqlDriver::mariadb()),
                params: ConnectParams {
                    host: "127.0.0.1".into(),
                    port: 13307,
                    user: "root".into(),
                    password: Some("naviduck".into()),
                    database: Some("sakila".into()),
                    ..Default::default()
                },
                dialect: Arc::new(naviduck_mysql::MysqlDialect),
            },
            LiveTarget {
                label: "postgres",
                driver: Arc::new(naviduck_postgres::PostgresDriver::default()),
                params: ConnectParams {
                    host: "127.0.0.1".into(),
                    port: 15432,
                    user: "postgres".into(),
                    password: Some("naviduck".into()),
                    database: Some("pagila".into()),
                    ..Default::default()
                },
                dialect: Arc::new(naviduck_postgres::PostgresDialect),
            },
        ];
        for t in targets {
            let mut s = connect(t.driver, t.params)
                .await
                .unwrap_or_else(|e| panic!("{} connect failed: {e}", t.label));
            run_on_target(t.label, t.dialect.as_ref(), s.as_mut()).await;
        }
    });
}
