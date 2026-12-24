use naviduck_mysql::MysqlDialect;
use naviduck_oracle::OracleDialect;
use naviduck_postgres::PostgresDialect;
use naviduck_sql::Dialect;
use naviduck_sqlite::SqliteDialect;

use super::*;

fn mysql() -> MysqlDialect {
    MysqlDialect
}

fn pg() -> PostgresDialect {
    PostgresDialect
}

fn sqlite() -> SqliteDialect {
    SqliteDialect
}

fn rich_query() -> SelectQuery {
    let items = vec![
        FromItem::Table(
            TableRef {
                database: None,
                schema: None,
                name: "orders".into(),
                alias: None,
            }
            .with_alias("o"),
        ),
        FromItem::Table(
            TableRef {
                database: None,
                schema: None,
                name: "order_item".into(),
                alias: None,
            }
            .with_alias("i"),
        ),
    ];
    let joins = vec![Join {
        left: "o".into(),
        right: "i".into(),
        kind: JoinKind::Inner,
        condition: Some(JoinCondition::On(vec![Condition {
            not: false,
            left: ExprRef::Column {
                table: Some("i".into()),
                name: "order_id".into(),
            },
            op: Operator::Eq,
            value: ConditionValue::Text("o.id".into()),
            connector: Connector::And,
            open: 0,
            close: 0,
        }])),
    }];
    SelectQuery {
        root: Layer {
            distinct: false,
            items,
            joins,
            select: vec![
                SelectItem::column(Some("o"), "customer_id"),
                SelectItem {
                    expr: ExprRef::Column {
                        table: Some("i".into()),
                        name: "qty".into(),
                    },
                    alias: Some("total_qty".into()),
                    aggregate: Some(Aggregate::Sum),
                },
            ],
            where_conditions: vec![
                Condition {
                    open: 1,
                    ..Condition::eq(
                        ExprRef::Column {
                            table: Some("o".into()),
                            name: "status".into(),
                        },
                        "'paid'",
                    )
                },
                Condition {
                    op: Operator::Gt,
                    value: ConditionValue::Text("10".into()),
                    connector: Connector::Or,
                    ..Condition::eq(
                        ExprRef::Column {
                            table: Some("i".into()),
                            name: "qty".into(),
                        },
                        "0",
                    )
                },
                Condition {
                    op: Operator::In,
                    value: ConditionValue::List(vec!["1".into(), "2".into(), "'3'".into()]),
                    connector: Connector::And,
                    close: 1,
                    ..Condition::eq(
                        ExprRef::Column {
                            table: Some("o".into()),
                            name: "region".into(),
                        },
                        "x",
                    )
                },
            ],
            group_by: vec![ExprRef::Column {
                table: Some("o".into()),
                name: "customer_id".into(),
            }],
            having: vec![Condition {
                op: Operator::Gt,
                value: ConditionValue::Text("100".into()),
                ..Condition::eq(ExprRef::Expr("SUM(qty)".into()), "x")
            }],
            order_by: vec![(
                ExprRef::Column {
                    table: None,
                    name: "total_qty".into(),
                },
                SortDir::Desc,
            )],
            limit: Some(Limit {
                limit: Some(20),
                offset: Some(40),
            }),
        },
    }
}

fn assert_round_trip(q: &SelectQuery, d: &dyn Dialect) {
    assert!(
        q.is_runnable(d),
        "expected runnable, problems: {:?}",
        q.problems(d)
    );
    let sql = q.to_sql(d);
    let parsed =
        SelectQuery::parse(&sql, d).unwrap_or_else(|e| panic!("parse failed for {sql}:\n{e}"));
    assert_eq!(
        parsed.to_sql(d),
        sql,
        "second generation differs for:\n{sql}"
    );
    assert_eq!(
        parsed.root, q.root,
        "model differs after round trip:\n{sql}"
    );
}

#[test]
fn round_trip_across_dialects() {
    for d in [
        &mysql() as &dyn Dialect,
        &pg() as &dyn Dialect,
        &sqlite() as &dyn Dialect,
    ] {
        assert_round_trip(&rich_query(), d);

        let pg_schema_table = SelectQuery {
            root: Layer {
                items: vec![FromItem::Table(TableRef {
                    database: None,
                    schema: Some("public".into()),
                    name: "User".into(),
                    alias: Some("u".into()),
                })],
                select: vec![
                    SelectItem::all_columns(Some("u")),
                    SelectItem {
                        expr: ExprRef::Expr("COUNT(*)".into()),
                        alias: Some("n".into()),
                        aggregate: None,
                    },
                    SelectItem {
                        expr: ExprRef::AllColumns(None),
                        alias: None,
                        aggregate: Some(Aggregate::Count),
                    },
                ],
                limit: Some(Limit {
                    limit: Some(10),
                    offset: None,
                }),
                ..Layer::default()
            },
        };
        let sql = pg_schema_table.to_sql(d);
        let parsed = SelectQuery::parse(&sql, d).unwrap();
        assert_eq!(parsed.to_sql(d), sql);
    }
}

#[test]
fn all_join_kinds_and_using_round_trip() {
    let layer = Layer {
        items: vec![
            FromItem::table("a").with_alias("a"),
            FromItem::table("b"),
            FromItem::table("c"),
            FromItem::table("d"),
            FromItem::table("e"),
            FromItem::table("f"),
        ],
        select: vec![SelectItem::all_columns(None)],
        joins: vec![
            Join {
                left: "a".into(),
                right: "b".into(),
                kind: JoinKind::Left,
                condition: Some(JoinCondition::Using(vec!["id".into()])),
            },
            Join {
                left: "b".into(),
                right: "c".into(),
                kind: JoinKind::Right,
                condition: Some(JoinCondition::On(vec![Condition::eq(
                    ExprRef::Column {
                        table: Some("c".into()),
                        name: "a_id".into(),
                    },
                    "a.id",
                )])),
            },
            Join {
                left: "c".into(),
                right: "d".into(),
                kind: JoinKind::Full,
                condition: Some(JoinCondition::Using(vec!["id".into(), "tenant_id".into()])),
            },
            Join {
                left: "d".into(),
                right: "e".into(),
                kind: JoinKind::Cross,
                condition: None,
            },
            Join {
                left: "e".into(),
                right: "f".into(),
                kind: JoinKind::Custom("NATURAL JOIN".into()),
                condition: None,
            },
        ],
        ..Layer::default()
    };
    let q = SelectQuery { root: layer };
    for d in [&mysql() as &dyn Dialect, &pg() as &dyn Dialect] {
        let sql = q.to_sql(d);
        assert!(sql.contains("LEFT OUTER JOIN"), "{sql}");
        assert!(sql.contains("USING"), "{sql}");
        let parsed = SelectQuery::parse(&sql, d).unwrap();
        assert_eq!(parsed.root.joins, q.root.joins, "{sql}");
        assert_eq!(parsed.to_sql(d), sql);
    }
}

#[test]
fn subquery_and_preview_layers() {
    let inner = SelectQuery {
        root: Layer {
            items: vec![FromItem::table("orders")],
            select: vec![SelectItem::column(None, "user_id")],
            ..Layer::default()
        },
    };
    let q = SelectQuery {
        root: Layer {
            items: vec![FromItem::Subquery {
                query: Box::new(inner),
                alias: "t".into(),
            }],
            select: vec![SelectItem::column(Some("t"), "user_id")],
            ..Layer::default()
        },
    };
    let d = mysql();
    assert_round_trip(&q, &d);
    let only_current = q.preview_sql(&[0], &d, true);
    assert!(q.preview_sql(&[0], &d, false).contains("orders"));
    assert!(!only_current.contains("`t`"), "{only_current}");
    assert!(only_current.contains("`user_id`"), "{only_current}");
}

#[test]
fn dialect_quoting_and_pagination() {
    let q = SelectQuery {
        root: Layer {
            items: vec![FromItem::Table(TableRef {
                database: Some("db".into()),
                schema: Some("sch".into()),
                name: "t".into(),
                alias: None,
            })],
            select: vec![SelectItem::column(None, "select")],
            limit: Some(Limit {
                limit: Some(5),
                offset: Some(2),
            }),
            ..Layer::default()
        },
    };
    let my_sql = q.to_sql(&mysql());
    assert!(my_sql.contains("`select`"), "{my_sql}");
    assert!(
        q.root.raw_sql(&mysql()).contains("LIMIT 5 OFFSET 2"),
        "{my_sql}"
    );

    let ora = OracleDialect;
    assert!(!ora.supports_limit_offset());
    assert!(q.problems(&ora).contains(&BuilderProblem::LimitUnsupported));
    assert!(SelectQuery::parse("SELECT a FROM t LIMIT 5", &ora).is_err());

    let pg_table = TableRef {
        database: None,
        schema: Some("public".into()),
        name: "Order".into(),
        alias: None,
    };
    assert_eq!(pg_table.sql(&pg()), "\"public\".\"Order\"");
    assert_eq!(pg_table.sql(&mysql()), "`public`.`Order`");
}

#[test]
fn rejects_unsupported_or_multi_statement_sql() {
    let d = mysql();
    let bad = [
        "INSERT INTO t VALUES (1)",
        "UPDATE t SET a = 1",
        "DELETE FROM t",
        "WITH x AS (SELECT 1) SELECT * FROM x",
        "SELECT 1; SELECT 2",
        "SELECT 1;;",
        "SELECT a FROM t UNION SELECT a FROM u",
        "SELECT a FROM t FOR UPDATE",
        "SELECT a FROM t ORDER BY a NULLS FIRST",
        "SELECT DISTINCT ON (a) a FROM t",
        "SELECT 'unclosed",
        "SELECT a FROM t WHERE (a = 1",
        "SELECT a FROM t LIMIT -1",
        "SELECT a FROM t OFFSET 5",
        "SELECT a FROM t LIMIT 5, 10",
        "SELECT a FROM t WHERE a NOT LIKE",
        "SELECT a FROM t WHERE a = 1 b = 2",
    ];
    for sql in bad {
        assert!(
            SelectQuery::parse(sql, &d).is_err(),
            "expected reject: {sql}"
        );
    }
    // Semicolons inside string literals are not statement separators.
    assert!(SelectQuery::parse("SELECT a FROM t WHERE a = 'x;y'", &d).is_ok());
    assert!(SelectQuery::parse("SELECT a FROM t;", &d).is_ok());
}

#[test]
fn parses_hand_written_aliases_and_operators() {
    let d = pg();
    let sql = r#"select u.id as uid, count(*) cnt
from public.users u
left join orders o on o.user_id = u.id
where not (u.name ilike 'a%' or o.total between 10 and 20)
  and o.deleted_at is not null
  and u.tag in ('a', 'b')
group by u.id
having count(*) >= 2
order by cnt desc
limit 10 offset 5"#;
    let q = SelectQuery::parse(sql, &d).unwrap();
    assert!(q.is_runnable(&d), "{:?}", q.problems(&d));
    assert_eq!(q.root.items.len(), 2);
    assert_eq!(q.root.select[0].alias.as_deref(), Some("uid"));
    assert_eq!(q.root.select[1].aggregate, Some(Aggregate::Count));
    let again = SelectQuery::parse(&q.to_sql(&d), &d).unwrap();
    assert_eq!(again.root, q.root);
}

#[test]
fn validation_catches_duplicates_bad_join_and_incomplete_conditions() {
    let d = mysql();
    let mut layer = Layer {
        items: vec![
            FromItem::table("t1").with_alias("x"),
            FromItem::table("t2").with_alias("X"),
        ],
        select: vec![SelectItem::column(None, "a")],
        ..Layer::default()
    };
    let q = SelectQuery {
        root: layer.clone(),
    };
    assert!(!q.is_runnable(&d));
    assert!(
        q.problems(&d)
            .iter()
            .any(|p| matches!(p, BuilderProblem::DuplicateAlias(_)))
    );

    layer.items[1] = FromItem::table("t2").with_alias("y");
    layer.joins = vec![Join {
        left: "x".into(),
        right: "y".into(),
        kind: JoinKind::Inner,
        condition: None,
    }];
    let mut q = SelectQuery { root: layer };
    assert!(
        !q.is_runnable(&d),
        "non-cross join without ON must be incomplete"
    );

    q.root.joins.push(Join {
        left: "x".into(),
        right: "y".into(),
        kind: JoinKind::Custom("LEFT JOIN DROP TABLE x".into()),
        condition: None,
    });
    assert!(!valid_custom_join("LEFT JOIN DROP TABLE x"));
    assert!(q.problems(&d).contains(&BuilderProblem::InvalidJoinKind));

    q.root.joins[0].kind = JoinKind::Inner;
    q.root.joins[0].condition = Some(JoinCondition::On(vec![Condition::eq(
        ExprRef::Column {
            table: None,
            name: "a".into(),
        },
        "",
    )]));
    assert!(
        q.problems(&d)
            .contains(&BuilderProblem::IncompleteCondition)
    );
    let preview = q.to_sql(&d);
    assert!(
        !preview.contains("WHERE"),
        "incomplete condition omitted: {preview}"
    );
    assert!(
        !preview.contains(" ON "),
        "incomplete ON omitted: {preview}"
    );
    assert!(!q.is_runnable(&d));

    // Injection attempts in values are treated as incomplete.
    let mut c = Condition::eq(ExprRef::Expr("a".into()), "1; DROP TABLE t");
    assert!(c.op == Operator::Eq);
    c.value = ConditionValue::Text("1 /* comment */".into());
    q.root.where_conditions = vec![c];
    assert!(!q.is_runnable(&d));
}

#[test]
fn remove_item_cascades_and_keeps_parentheses_balanced() {
    let mut layer = rich_query().root;
    layer.where_conditions[0].open = 2;
    layer.where_conditions[2].close = 2;
    layer.group_by.push(ExprRef::Column {
        table: Some("i".into()),
        name: "qty".into(),
    });
    layer.order_by.push((
        ExprRef::Column {
            table: Some("i".into()),
            name: "qty".into(),
        },
        SortDir::Asc,
    ));
    assert!(layer.remove_item(1));
    assert_eq!(layer.items.len(), 1);
    assert!(layer.joins.is_empty());
    assert!(layer.select.iter().all(|s| !s.expr.refs_table("i")));
    assert!(layer.group_by.iter().all(|e| !e.refs_table("i")));
    assert!(layer.order_by.iter().all(|(e, _)| !e.refs_table("i")));
    assert!(
        !layer
            .where_conditions
            .iter()
            .any(|c| c.references_table("i"))
    );
    assert!(conditions_parens_balanced(&layer.where_conditions));
    assert!(!layer.remove_item(10));
}

#[test]
fn function_source_and_custom_operators_round_trip() {
    let d = pg();
    let q = SelectQuery {
        root: Layer {
            items: vec![FromItem::Expr {
                sql: "generate_series(1, 3)".into(),
                alias: Some("g".into()),
            }],
            select: vec![SelectItem::column(Some("g"), "generate_series")],
            where_conditions: vec![
                Condition {
                    op: Operator::Custom("REGEXP".into()),
                    value: ConditionValue::Text("'^a'".into()),
                    ..Condition::eq(
                        ExprRef::Column {
                            table: Some("g".into()),
                            name: "v".into(),
                        },
                        "",
                    )
                },
                Condition {
                    op: Operator::Custom("!~".into()),
                    value: ConditionValue::Text("'x'".into()),
                    connector: Connector::And,
                    ..Condition::eq(
                        ExprRef::Column {
                            table: Some("g".into()),
                            name: "v".into(),
                        },
                        "",
                    )
                },
            ],
            ..Layer::default()
        },
    };
    assert!(q.is_runnable(&d), "{:?}", q.problems(&d));
    let sql = q.to_sql(&d);
    let parsed = SelectQuery::parse(&sql, &d).unwrap();
    assert_eq!(parsed.root.items, q.root.items, "{sql}");
    assert_eq!(
        parsed.root.where_conditions, q.root.where_conditions,
        "{sql}"
    );
    assert_eq!(parsed.to_sql(&d), sql);

    // Bare alias after a function source and custom keyword phrases from hand-written SQL.
    let hand = r#"SELECT g.v FROM pg_catalog.generate_series(1, 3) g WHERE g.v NOT ILIKE 'x%' AND g.v IS DISTINCT FROM 'y' AND a ~* 'p'"#;
    let parsed = SelectQuery::parse(hand, &d).unwrap();
    assert!(parsed.is_runnable(&d), "{:?}", parsed.problems(&d));
    assert_eq!(
        parsed.to_sql(&d),
        SelectQuery::parse(&parsed.to_sql(&d), &d)
            .unwrap()
            .to_sql(&d)
    );
}

#[test]
fn custom_operator_whitelist_rejects_injection() {
    let d = mysql();
    for bad in [
        "= 1 OR a=1",
        "SELECT",
        "LIKE; DROP TABLE x",
        "x UNION ALL SELECT 1",
        "a.b",
    ] {
        assert!(!Operator::valid_custom(bad), "must reject {bad}");
        let q = SelectQuery {
            root: Layer {
                items: vec![FromItem::table("t")],
                select: vec![SelectItem::all_columns(None)],
                where_conditions: vec![Condition {
                    op: Operator::Custom(bad.into()),
                    ..Condition::eq(ExprRef::Expr("a".into()), "1")
                }],
                ..Layer::default()
            },
        };
        assert!(!q.is_runnable(&d));
        assert!(
            !q.to_sql(&d).contains("WHERE"),
            "bad operator omitted: {}",
            q.to_sql(&d)
        );
    }
    for good in [
        "~",
        "!~*",
        "||",
        "REGEXP",
        "NOT SIMILAR TO",
        "IS NOT DISTINCT FROM",
    ] {
        assert!(Operator::valid_custom(good), "must accept {good}");
    }
}

#[test]
fn incomplete_rows_never_leak_unbalanced_parens_and_empty_names_invalid() {
    let d = mysql();
    let mut conds = vec![
        Condition {
            open: 1,
            ..Condition::eq(ExprRef::Expr("a".into()), "1")
        },
        Condition {
            open: 2,
            close: 0,
            ..Condition::eq(ExprRef::Expr("skip_me".into()), "")
        },
        Condition {
            close: 1,
            ..Condition::eq(ExprRef::Expr("b".into()), "2")
        },
    ];
    let q = SelectQuery {
        root: Layer {
            items: vec![FromItem::table("t")],
            select: vec![SelectItem::all_columns(None)],
            where_conditions: conds.clone(),
            ..Layer::default()
        },
    };
    assert!(!q.is_runnable(&d));
    let sql = q.to_sql(&d);
    let mut depth = 0i32;
    for ch in sql.chars() {
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
        }
        assert!(depth >= 0, "stray close in {sql}");
    }
    assert_eq!(depth, 0, "balanced parens in {sql}");
    assert!(!sql.contains("skip_me"));

    conds.clear();
    let empty_table = SelectQuery {
        root: Layer {
            items: vec![FromItem::Table(TableRef {
                database: None,
                schema: None,
                name: "  ".into(),
                alias: Some("t".into()),
            })],
            select: vec![SelectItem::all_columns(None)],
            ..Layer::default()
        },
    };
    assert!(!empty_table.is_runnable(&d));
    let empty_qualifier = SelectQuery {
        root: Layer {
            items: vec![FromItem::table("t")],
            select: vec![SelectItem {
                expr: ExprRef::Column {
                    table: Some(String::new()),
                    name: "c".into(),
                },
                alias: None,
                aggregate: None,
            }],
            ..Layer::default()
        },
    };
    assert!(!empty_qualifier.is_runnable(&d));
}

#[test]
fn remove_item_is_case_insensitive_and_cleans_join_on_refs() {
    let mut layer = Layer {
        items: vec![
            FromItem::Table(TableRef {
                database: None,
                schema: None,
                name: "orders".into(),
                alias: Some("O".into()),
            }),
            FromItem::table("customers").with_alias("C"),
            FromItem::table("items").with_alias("I"),
        ],
        joins: vec![
            Join {
                left: "O".into(),
                right: "C".into(),
                kind: JoinKind::Inner,
                condition: Some(JoinCondition::On(vec![Condition::eq(
                    ExprRef::Column {
                        table: Some("O".into()),
                        name: "cid".into(),
                    },
                    "C.id",
                )])),
            },
            Join {
                left: "C".into(),
                right: "I".into(),
                kind: JoinKind::Inner,
                condition: Some(JoinCondition::On(vec![
                    Condition::eq(ExprRef::Expr("I.cid".into()), "C.id"),
                    Condition {
                        op: Operator::Custom("REGEXP".into()),
                        value: ConditionValue::Text("'x'".into()),
                        connector: Connector::And,
                        ..Condition::eq(
                            ExprRef::Column {
                                table: Some("O".into()),
                                name: "tag".into(),
                            },
                            "",
                        )
                    },
                ])),
            },
        ],
        select: vec![SelectItem::column(Some("o"), "id")],
        ..Layer::default()
    };
    assert!(layer.remove_item(0));
    assert_eq!(layer.items.len(), 2);
    assert_eq!(layer.joins.len(), 1);
    assert_eq!(layer.select.len(), 0);
    let Some(JoinCondition::On(conds)) = &layer.joins[0].condition else {
        panic!("expected ON join");
    };
    assert_eq!(
        conds.len(),
        1,
        "ON condition referencing removed O removed: {conds:?}"
    );
}

#[test]
fn add_table_auto_alias_and_fk_join_multi_column() {
    let d = mysql();
    let mut layer = Layer::default();
    let (idx0, eff0) = layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "orders".into(),
        alias: None,
    });
    assert_eq!((idx0, eff0.as_str()), (0, "orders"));
    // Self-join adds t1 -> auto alias orders_2 so effective names stay unique.
    let (idx1, eff1) = layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "orders".into(),
        alias: None,
    });
    assert_eq!((idx1, eff1.as_str()), (1, "orders_2"));
    assert_eq!(layer.unique_alias("ORDERS"), "ORDERS_3");

    // Multi-column FK join between items[0] and items[1] produces composite ON with AND.
    assert!(layer.add_fk_join(
        &d,
        &eff1,
        &eff0,
        &[("a".into(), "b".into()), ("c".into(), "d".into())]
    ));
    assert!(
        !layer.add_fk_join(&d, &eff1, &eff0, &[]),
        "empty FK pair list rejected"
    );
    assert_eq!(layer.joins.len(), 1);
    assert_eq!(layer.joins[0].left, "orders");
    assert_eq!(layer.joins[0].right, "orders_2");
    assert_eq!(layer.joins[0].kind, JoinKind::Inner);
    assert!(
        SelectQuery {
            root: layer.clone()
        }
        .is_runnable(&d)
    );
    let sql = SelectQuery {
        root: layer.clone(),
    }
    .to_sql(&d);
    assert!(sql.contains("INNER JOIN"), "{sql}");
    assert!(sql.contains("orders_2") && sql.contains(" AND "), "{sql}");
}

#[test]
fn set_item_alias_validates_uniqueness_and_cascades_refs() {
    let d = mysql();
    let mut layer = Layer::default();
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "orders".into(),
        alias: None,
    });
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "customers".into(),
        alias: Some("c".into()),
    });
    layer.toggle_column_selected("orders", "id", true);
    layer.toggle_table_star("orders", true);
    layer.toggle_column_selected("c", "name", true);
    layer.toggle_column_selected("c", "name", false);
    layer.toggle_table_star("orders", false);
    layer.toggle_column_selected("orders", "id", true);
    layer.where_conditions.push(Condition::eq(
        ExprRef::Column {
            table: Some("orders".into()),
            name: "total".into(),
        },
        "10",
    ));
    assert!(layer.connect_columns(&d, "orders", "id", "c", "id"));

    assert!(
        !layer.set_item_alias(0, "C"),
        "case-insensitive collision rejected"
    );
    assert_eq!(
        layer.items[0].effective_name(),
        "orders",
        "rejected alias leaves model unchanged"
    );
    assert!(layer.set_item_alias(0, "o"));
    assert_eq!(layer.items[0].effective_name(), "o");
    assert!(
        layer.joins[0].left == "o" || layer.joins[0].right == "o",
        "join side renamed: {:?}",
        layer.joins[0]
    );
    assert!(
        layer.select.iter().any(|s| s.expr.refs_table("o")),
        "select refs renamed"
    );
    assert!(
        !layer.select.iter().any(|s| s.expr.refs_table("orders")),
        "old select refs gone"
    );
    assert!(layer.where_conditions[0].references_table("o"));

    // Empty alias on a table resets to its table name and cascades back.
    assert!(layer.set_item_alias(0, "  "));
    assert_eq!(layer.items[0].effective_name(), "orders");
    assert!(layer.where_conditions[0].references_table("orders"));

    let q = SelectQuery { root: layer };
    let sql = q.to_sql(&d);
    assert!(q.is_runnable(&d), "{sql}");
    assert_eq!(SelectQuery::parse(&sql, &d).unwrap().to_sql(&d), sql);
}

#[test]
fn connect_columns_orders_join_and_merges_extra_conditions() {
    let d = pg();
    let mut layer = Layer::default();
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "a".into(),
        alias: None,
    });
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "b".into(),
        alias: None,
    });
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "c".into(),
        alias: None,
    });
    // Drag from later item b to earlier item a: emitted join must sit on b (right) with left = a.
    assert!(layer.connect_columns(&d, "b", "a_id", "a", "id"));
    assert_eq!(layer.joins.len(), 1);
    assert_eq!(layer.joins[0].right, "b");
    assert_eq!(layer.joins[0].left, "a");
    // Another connection between a and b merges into the existing join's ON list, not a duplicate right.
    assert!(layer.connect_columns(&d, "a", "tenant", "b", "tenant"));
    assert_eq!(layer.joins.len(), 1);
    let Some(JoinCondition::On(conds)) = &layer.joins[0].condition else {
        panic!("ON conditions expected");
    };
    assert_eq!(conds.len(), 2);

    // Connecting c to already-joined b uses b's slot or c's own new join slot without invalidating problems.
    assert!(layer.connect_columns(&d, "c", "b_id", "b", "id"));
    assert!(
        !layer.connect_columns(&d, "c", "id", "C", "id"),
        "self connection rejected"
    );

    let q = SelectQuery { root: layer };
    assert!(q.is_runnable(&d), "problems: {:?}", q.problems(&d));
    let sql = q.to_sql(&d);
    assert_eq!(SelectQuery::parse(&sql, &d).unwrap().to_sql(&d), sql);

    // remove_join drops the connection line and leaves comma join runnable.
    let mut after = q.root.clone();
    assert!(after.remove_join(0));
    assert!(SelectQuery { root: after }.is_runnable(&d));
}

#[test]
fn condition_operator_switch_converts_value_shape() {
    let d = mysql();
    let mut c = Condition::eq(ExprRef::Expr("a".into()), "'x'");
    c.set_operator(Operator::In);
    assert_eq!(c.value, ConditionValue::List(vec!["'x'".into()]));
    c.set_operator(Operator::Between);
    assert_eq!(c.value, ConditionValue::Range("'x'".into(), String::new()));
    c.set_operator(Operator::IsNull);
    assert_eq!(c.value, ConditionValue::None);
    assert!(c.complete_sql(&d).unwrap().ends_with("IS NULL"));
    c.set_operator(Operator::Eq);
    assert!(
        c.complete_sql(&d).is_none(),
        "empty value after switch is incomplete"
    );
    assert_eq!(c.value, ConditionValue::Text(String::new()));
}

#[test]
fn list_move_bounds_and_expr_ref_classification() {
    let mut v = vec![1, 2, 3];
    assert!(!move_in_list(&mut v, 0, -1));
    assert!(!move_in_list(&mut v, 5, 1));
    assert!(move_in_list(&mut v, 0, 2));
    assert_eq!(v, vec![2, 3, 1]);
    assert_eq!(
        parse_simple_expr_ref("t.id"),
        ExprRef::Column {
            table: Some("t".into()),
            name: "id".into()
        }
    );
    assert_eq!(
        parse_simple_expr_ref("\"t\".\"id\""),
        ExprRef::Column {
            table: Some("t".into()),
            name: "id".into()
        }
    );
    assert_eq!(
        parse_simple_expr_ref("id"),
        ExprRef::Column {
            table: None,
            name: "id".into()
        }
    );
    assert_eq!(
        parse_simple_expr_ref("COUNT(*)"),
        ExprRef::Expr("COUNT(*)".into())
    );
    assert_eq!(
        parse_simple_expr_ref("t.*"),
        ExprRef::AllColumns(Some("t".into()))
    );
}

#[test]
fn replace_table_cascades_name_and_prunes_missing_selected_fields() {
    let d = mysql();
    let mut layer = Layer::default();
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "old_t".into(),
        alias: None,
    });
    layer.toggle_column_selected("old_t", "keep", true);
    layer.toggle_column_selected("old_t", "drop_me", true);
    layer.where_conditions.push(Condition::eq(
        ExprRef::Column {
            table: Some("old_t".into()),
            name: "keep".into(),
        },
        "1",
    ));
    let dropped = layer.replace_table(
        0,
        TableRef {
            database: None,
            schema: None,
            name: "new_t".into(),
            alias: None,
        },
        &["keep".into(), "extra".into()],
    );
    assert_eq!(dropped, 1, "one missing selected field dropped");
    assert_eq!(layer.items[0].effective_name(), "new_t");
    assert!(layer.select.iter().all(|s| !s.expr.refs_table("old_t")));
    assert!(
        layer.where_conditions[0].left.refs_table("new_t"),
        "condition table qualifier renamed"
    );
    assert!(SelectQuery { root: layer }.is_runnable(&d));
}

#[test]
fn toggle_join_on_using_and_query_param_values() {
    let d = mysql();
    let mut layer = Layer::default();
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "a".into(),
        alias: None,
    });
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "b".into(),
        alias: None,
    });
    assert!(layer.connect_columns(&d, "a", "id", "b", "id"));
    assert!(layer.toggle_join_on_using(&d, "b"));
    let q1 = SelectQuery {
        root: layer.clone(),
    }
    .to_sql(&d);
    assert!(q1.contains("USING"), "{q1}");
    assert!(layer.toggle_join_on_using(&d, "b"));
    assert!(SelectQuery { root: layer }.to_sql(&d).contains(" ON "));

    // Query parameter placeholders pass through as raw SQL and round-trip.
    for p in ["?", "$1", ":name"] {
        let q = SelectQuery {
            root: Layer {
                items: vec![FromItem::table("t")],
                select: vec![SelectItem::column(None, "id")],
                where_conditions: vec![Condition::eq(
                    ExprRef::Column {
                        table: None,
                        name: "id".into(),
                    },
                    p,
                )],
                ..Layer::default()
            },
        };
        assert!(q.is_runnable(&d), "param {p} runnable");
        let sql = q.to_sql(&d);
        assert!(sql.contains(p), "{sql}");
        assert_eq!(SelectQuery::parse(&sql, &d).unwrap().to_sql(&d), sql);
    }
}

#[test]
fn convert_table_to_subquery_keeps_outer_refs_runnable() {
    let d = mysql();
    let mut layer = Layer::default();
    layer.add_table(TableRef {
        database: None,
        schema: None,
        name: "orders".into(),
        alias: None,
    });
    layer.toggle_column_selected("orders", "id", true);
    assert!(layer.convert_to_subquery(0));
    assert!(!layer.convert_to_subquery(0), "subquery not re-wrapped");
    let q = SelectQuery { root: layer };
    assert!(q.is_runnable(&d), "{:?}", q.problems(&d));
    let sql = q.to_sql(&d);
    assert_eq!(
        SelectQuery::parse(&sql, &d).unwrap().to_sql(&d),
        sql,
        "{sql}"
    );
}
