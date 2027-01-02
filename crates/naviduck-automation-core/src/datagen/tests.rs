use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use futures::FutureExt as _;
use naviduck_db::{BoxFuture, DbError, DbResult, ForeignKey, Relational, ResultSet};
use naviduck_model::datagen::{
    ColumnGeneratorConfig, DataGenerationOptions, GeneratorKind, GeneratorLocale, StringCharset,
    UuidVariant,
};
use naviduck_model::object::Scope;
use naviduck_model::transfer::ExportValue;
use naviduck_sql::Dialect;
use naviduck_sqlite::SqliteDialect;
use rand::SeedableRng as _;
use rand_chacha::ChaCha8Rng;

use super::*;

fn text_col(name: &str, type_name: &str, nullable: bool, pk: bool) -> ColumnMeta {
    let (prec, scale) = parse_type_precision_scale(type_name);
    ColumnMeta {
        name: name.into(),
        type_name: type_name.into(),
        nullable,
        primary_key: pk,
        auto_increment: false,
        generated: false,
        identity: false,
        default: None,
        max_length: prec,
        decimal_scale: scale,
        foreign_key: None,
    }
}

#[test]
fn all_43_generators_are_deterministic_with_fixed_seed() {
    let mut pools = FkPoolMap::new();
    pools.insert(
        fk_pool_key("", "users", "id"),
        vec![
            ExportValue::Int(1),
            ExportValue::Int(2),
            ExportValue::Int(3),
        ],
    );

    for &kind in GeneratorKind::ALL {
        let mut cfg = ColumnGeneratorConfig {
            kind,
            ..Default::default()
        };
        if kind == GeneratorKind::ForeignKeyLookup {
            cfg.fk_table = "users".into();
            cfg.fk_column = "id".into();
        }
        if kind == GeneratorKind::EnumSet {
            cfg.custom_items = vec!["draft".into(), "published".into()];
        }
        let col_type = match kind {
            GeneratorKind::AutoIncrement
            | GeneratorKind::RandomInteger
            | GeneratorKind::Age
            | GeneratorKind::Year => "INT",
            GeneratorKind::RandomDecimal | GeneratorKind::CurrencyAmount => "DECIMAL(12,2)",
            GeneratorKind::Boolean => "BOOLEAN",
            GeneratorKind::RandomBytes => "VARBINARY(32)",
            GeneratorKind::JsonDocument => "JSON",
            _ => "VARCHAR(255)",
        };
        let meta = text_col("c", col_type, true, false);

        let mut g1 = CompiledColumnGenerator::compile(meta.clone(), cfg.clone(), 0, false, 10)
            .unwrap_or_else(|e| panic!("failed to compile {kind:?}: {e}"));
        let mut g2 = CompiledColumnGenerator::compile(meta, cfg, 0, false, 10).unwrap();

        let mut r1 = ChaCha8Rng::seed_from_u64(42_4242);
        let mut r2 = ChaCha8Rng::seed_from_u64(42_4242);

        for row in 0..5u64 {
            let v1 = g1.next_value(row, &mut r1, &pools).unwrap();
            let v2 = g2.next_value(row, &mut r2, &pools).unwrap();
            assert_eq!(v1, v2, "non-deterministic output for {kind:?} at row {row}");
        }
    }
}

#[test]
fn varchar_clamping_uuid_luhn_and_json_outputs_are_valid() {
    let short_meta = text_col("code", "VARCHAR(5)", false, false);
    let mut g = CompiledColumnGenerator::compile(
        short_meta,
        ColumnGeneratorConfig {
            kind: GeneratorKind::RandomString,
            min_len: 10,
            max_len: 20,
            charset: StringCharset::Cjk,
            ..Default::default()
        },
        0,
        false,
        5,
    )
    .unwrap();
    let mut rng = ChaCha8Rng::seed_from_u64(7);
    let pools = FkPoolMap::new();
    for i in 0..5 {
        let ExportValue::Text(s) = g.next_value(i, &mut rng, &pools).unwrap() else {
            panic!("expected text");
        };
        assert!(s.chars().count() <= 5, "clamping failed: {s}");
    }

    // Luhn card validation
    for i in 0..20 {
        let card = gen_luhn_card("400012", 16, &mut rng);
        assert_eq!(card.len(), 16, "row {i}");
        assert!(card.starts_with("400012"));
        assert!(is_valid_luhn(&card), "invalid luhn: {card}");
    }

    // UUID v4 & v7
    for variant in [UuidVariant::V4, UuidVariant::V7] {
        let mut ug = CompiledColumnGenerator::compile(
            text_col("uid", "CHAR(36)", false, true),
            ColumnGeneratorConfig {
                kind: GeneratorKind::Uuid,
                uuid_variant: variant,
                uppercase: true,
                uuid_hyphens: true,
                ..Default::default()
            },
            0,
            true,
            5,
        )
        .unwrap();
        let ExportValue::Text(u) = ug.next_value(0, &mut rng, &pools).unwrap() else {
            panic!("expected text");
        };
        assert_eq!(u.len(), 36);
        let parsed = uuid::Uuid::parse_str(&u).unwrap();
        assert_eq!(
            parsed.get_version_num(),
            if variant == UuidVariant::V4 { 4 } else { 7 }
        );
    }

    // JSON document validity
    let mut jg = CompiledColumnGenerator::compile(
        text_col("payload", "JSON", true, false),
        ColumnGeneratorConfig {
            kind: GeneratorKind::JsonDocument,
            json_max_depth: 3,
            max_len: 5,
            ..Default::default()
        },
        0,
        false,
        5,
    )
    .unwrap();
    for i in 0..10 {
        let ExportValue::Text(raw) = jg.next_value(i, &mut rng, &pools).unwrap() else {
            panic!("expected text");
        };
        assert!(
            serde_json::from_str::<serde_json::Value>(&raw).is_ok(),
            "invalid json: {raw}"
        );
    }
}

#[test]
fn regex_generator_validates_bounds_and_rejects_unsupported_syntax() {
    let ast = validate_regex_pattern(r"^(VIP|STD)-[A-Z]{2}\d{3}$").unwrap();
    let mut rng = ChaCha8Rng::seed_from_u64(99);
    for _ in 0..10 {
        let s = generate_from_ast(&ast, &mut rng);
        assert!(s.starts_with("VIP-") || s.starts_with("STD-"));
        assert_eq!(s.len(), 9);
    }

    // Unbounded `+` / `*` clamped to 16
    let bounded = validate_regex_pattern("x+").unwrap();
    for _ in 0..20 {
        let s = generate_from_ast(&bounded, &mut rng);
        assert!((1..=16).contains(&s.len()));
    }

    for bad in [
        "", "(?=abc)", r"\1", "[z-a]", "(abc", "[]", "*abc", "a{5,2}",
    ] {
        assert!(
            validate_regex_pattern(bad).is_err(),
            "expected regex `{bad}` to be rejected"
        );
    }
}

#[test]
fn default_inclusion_null_percent_and_uniqueness_constraints() {
    let mut auto_col = text_col("id", "INT", false, true);
    auto_col.auto_increment = true;
    assert!(!auto_col.default_included());
    assert!(!auto_col.allows_null_percent());

    let mut gen_col = text_col("full_name", "VARCHAR(100)", true, false);
    gen_col.generated = true;
    assert!(!gen_col.default_included());

    let mut id_col = text_col("seq_id", "BIGINT", false, true);
    id_col.identity = true;
    assert!(!id_col.default_included());

    let normal_nullable = text_col("bio", "TEXT", true, false);
    assert!(normal_nullable.default_included());
    assert!(normal_nullable.allows_null_percent());

    let not_null_col = text_col("email", "VARCHAR(100)", false, false);
    assert!(!not_null_col.allows_null_percent());
    let compiled_nn = CompiledColumnGenerator::compile(
        not_null_col,
        ColumnGeneratorConfig {
            kind: GeneratorKind::Email,
            ..Default::default()
        },
        80, // should be forced to 0 for NOT NULL
        false,
        10,
    )
    .unwrap();
    assert_eq!(compiled_nn.null_percent, 0);

    // Unique domain exhaustion fails upfront before inserting
    let err = CompiledColumnGenerator::compile(
        text_col("flag", "INT", false, false),
        ColumnGeneratorConfig {
            kind: GeneratorKind::RandomInteger,
            min_int: 1,
            max_int: 3,
            ..Default::default()
        },
        0,
        true,
        5,
    );
    assert!(err.is_err());

    let err_const = CompiledColumnGenerator::compile(
        text_col("k", "VARCHAR(10)", false, false),
        ColumnGeneratorConfig {
            kind: GeneratorKind::Constant,
            constant_value: "fixed".into(),
            ..Default::default()
        },
        0,
        true,
        2,
    );
    assert!(err_const.is_err());
}

#[test]
fn auto_match_and_topo_sort_handle_fk_cycles_and_heuristics() {
    let mut fk_col = text_col("user_id", "INT", false, false);
    fk_col.foreign_key = Some(ForeignKey {
        column: "user_id".into(),
        schema: String::new(),
        table: "users".into(),
        referenced: "id".into(),
    });
    assert_eq!(
        auto_match_generator(&fk_col).kind,
        GeneratorKind::ForeignKeyLookup
    );

    assert_eq!(
        auto_match_generator(&text_col("id", "INT", false, true)).kind,
        GeneratorKind::AutoIncrement
    );
    assert_eq!(
        auto_match_generator(&text_col("email", "VARCHAR(120)", false, false)).kind,
        GeneratorKind::Email
    );
    assert_eq!(
        auto_match_generator(&text_col("mobile_phone", "VARCHAR(30)", true, false)).kind,
        GeneratorKind::Phone
    );
    assert_eq!(
        auto_match_generator(&text_col("status", "ENUM('new','paid')", false, false)).kind,
        GeneratorKind::EnumSet
    );
    assert_eq!(
        auto_match_generator(&text_col("unit_price", "DECIMAL(10,2)", false, false)).kind,
        GeneratorKind::CurrencyAmount
    );
    assert_eq!(
        auto_match_generator(&text_col("created_at", "DATETIME", false, false)).kind,
        GeneratorKind::DateTime
    );

    // Cycle detection in compute_generation_order
    let specs = vec![
        TableGenerationSpec::from_metadata("b".into(), vec![fk_col_to("b", "a")]),
        TableGenerationSpec::from_metadata("a".into(), vec![fk_col_to("a", "b")]),
        TableGenerationSpec::from_metadata("root".into(), vec![text_col("id", "INT", false, true)]),
    ];
    let (ordered, cyclic) = compute_generation_order(&specs);
    assert_eq!(ordered[0], "root");
    assert_eq!(cyclic, vec!["a".to_string(), "b".to_string()]);
}

fn fk_col_to(self_tbl: &str, parent: &str) -> ColumnMeta {
    let mut c = text_col(&format!("{self_tbl}_ref"), "INT", false, false);
    c.foreign_key = Some(ForeignKey {
        column: c.name.clone(),
        schema: String::new(),
        table: parent.into(),
        referenced: "id".into(),
    });
    c
}

#[test]
fn zh_cn_locale_generates_chinese_names_and_phones() {
    let mut g = CompiledColumnGenerator::compile(
        text_col("cname", "VARCHAR(50)", false, false),
        ColumnGeneratorConfig {
            kind: GeneratorKind::FullName,
            locale: GeneratorLocale::ZhCn,
            ..Default::default()
        },
        0,
        false,
        5,
    )
    .unwrap();
    let mut rng = ChaCha8Rng::seed_from_u64(1);
    let ExportValue::Text(name) = g.next_value(0, &mut rng, &FkPoolMap::new()).unwrap() else {
        panic!("expected text");
    };
    assert!(name.chars().all(|c| !c.is_ascii()));
}

#[test]
fn outcome_unknown_aborts_immediately_without_replaying() {
    struct OutcomeUnknownSession {
        dialect: Arc<dyn Dialect>,
        exec_calls: Arc<AtomicUsize>,
    }

    impl naviduck_db::Session for OutcomeUnknownSession {
        fn server_version(&self) -> &str {
            "0.0.0"
        }
        fn ping(&mut self) -> BoxFuture<'_, DbResult<()>> {
            Box::pin(async { Ok(()) })
        }
        fn cancel_handle(&self) -> Option<naviduck_db::CancelHandle> {
            None
        }
        fn session_id(&self) -> Option<u64> {
            None
        }
        fn close(self: Box<Self>) -> BoxFuture<'static, DbResult<()>> {
            Box::pin(async { Ok(()) })
        }
        fn relational(&mut self) -> Option<&mut dyn Relational> {
            Some(self)
        }
    }

    impl Relational for OutcomeUnknownSession {
        fn dialect(&self) -> Arc<dyn Dialect> {
            self.dialect.clone()
        }
        fn execute<'a>(&'a mut self, sql: &'a str) -> BoxFuture<'a, DbResult<Vec<ResultSet>>> {
            let calls = self.exec_calls.clone();
            Box::pin(async move {
                let n = calls.fetch_add(1, Ordering::Relaxed);
                if sql.starts_with("INSERT") || n >= 1 {
                    return Err(DbError::msg("connection reset mid-insert").with_session_loss(true));
                }
                Ok(Vec::new())
            })
        }
        naviduck_db::unsupported_catalog!();
    }

    let exec_calls = Arc::new(AtomicUsize::new(0));
    let session: naviduck_db::session_exec::SharedSession = Arc::new(tokio::sync::Mutex::new(
        Some(Box::new(OutcomeUnknownSession {
            dialect: Arc::new(SqliteDialect),
            exec_calls: exec_calls.clone(),
        })),
    ));
    let mut spec = TableGenerationSpec::from_metadata(
        "items".into(),
        vec![text_col("title", "VARCHAR(50)", false, false)],
    );
    spec.number_of_rows = 5;

    let report = naviduck_db::runtime::runtime().block_on(
        run_data_generation(
            session,
            Arc::new(SqliteDialect),
            DataGenerationConfig {
                scope: Scope::new("test", "main", None),
                tables: vec![spec],
                table_order: vec!["items".into()],
                options: DataGenerationOptions {
                    use_transaction: false,
                    continue_on_error: true,
                    ..Default::default()
                },
                fallback_seed: 1,
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(std::sync::Mutex::new(None)),
            |_| {},
        )
        .boxed(),
    );

    assert!(report.outcome_unknown);
    assert!(report.fatal_error.is_some());
    assert_eq!(exec_calls.load(Ordering::Relaxed), 1);
}
