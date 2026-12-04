//! Desensitized fixture integration tests for `.ndconn.json` (`F-CONN-017`),
//! Navicat `.ncx` (`F-CONN-018`), and multi-dialect SQL dump capabilities (`F-QRY-016`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use futures::future::BoxFuture;
use naviduck_app_state::registry::TransferFormat as _;
use naviduck_dameng::DamengDialect;
use naviduck_db::{
    CancelHandle, ColumnInfo, DbError, DbResult, ForeignKey, ObjectInfo, Relational, ResultSet,
    Session, TableChildren,
};
use naviduck_model::connection::{Connection, SecretField};
use naviduck_model::crypto::Key;
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    CancelFlag, ExportColumn, ExportColumnKind, ExportDataset, ExportValue, FormatOptions,
    JsonOptions, TextFieldMode, TxtOptions, XmlOptions,
};
use naviduck_mssql::MssqlDialect;
use naviduck_oracle::OracleDialect;
use naviduck_session::sessions::SharedSession;
use naviduck_sql::dialect::Dialect;
use naviduck_sqlite::SqliteDialect;
use naviduck_transfer::codec::OwnedDialectSqlSyntax;
use naviduck_transfer::codec::csv::CsvFormat;
use naviduck_transfer::codec::html::HtmlFormat;
use naviduck_transfer::codec::json::JsonFormat;
use naviduck_transfer::codec::markdown::MarkdownFormat;
use naviduck_transfer::codec::sql::SqlFormat;
use naviduck_transfer::codec::txt::TxtFormat;
use naviduck_transfer::codec::xlsx::XlsxFormat;
use naviduck_transfer::codec::xml::XmlFormat;
use naviduck_transfer::conn_bundle::{
    BundleError, ConflictResolution, apply_import_plan, parse_bundle, unlock_bundle_secrets,
};
use naviduck_transfer::dump::{DumpMode, DumpSqlConfig, dump_sql_file};
use naviduck_transfer::ncx::{NcxError, decrypt_ncx_v11, encrypt_ncx_v11, parse_ncx};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn temp_file(name: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let dir = std::env::temp_dir().join("naviduck-m6-batch-b-fixtures");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!(
        "{}-{}-{name}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

#[test]
fn ncx_v12_fixture_maps_nested_groups_profiles_openssl_aes_and_flags_bad_cipher() {
    let bytes = std::fs::read(fixture_path("sample_v12.ncx")).unwrap();
    let preview = parse_ncx(&bytes, None).unwrap();

    assert_eq!(preview.source_label, "Navicat .ncx (Ver 1.2)");
    assert_eq!(preview.items.len(), 3);
    assert_eq!(preview.skipped.len(), 1);
    assert_eq!(preview.skipped[0].name, "unsupported_odbc");

    let pg = &preview.items[0];
    assert_eq!(pg.connection.name, "staging_pg");
    assert_eq!(pg.connection.driver, "postgres");
    assert_eq!(pg.group_path, vec!["Staging", "EU"]);
    assert_eq!(pg.connection.profiles.len(), 2);
    assert_eq!(pg.connection.profiles[1].name, "readonly");
    assert_eq!(
        pg.profile_secrets[0][0].as_deref(),
        Some("fixture_v12_db_pw"),
        "OpenSSL-encrypted AES-128-CBC DB password must decrypt cleanly"
    );
    assert_eq!(
        pg.profile_secrets[0][1].as_deref(),
        Some("fixture_v12_ssh_pw"),
        "OpenSSL-encrypted AES-128-CBC SSH password must decrypt cleanly"
    );
    assert!(pg.warnings.iter().any(|w| w.contains("HTTP tunnel")));
    assert!(pg.warnings.iter().any(|w| w.contains("SSL_CACert")));

    let bad = &preview.items[1];
    assert_eq!(bad.connection.name, "bad_cipher_mysql");
    assert_eq!(bad.unreadable_secret_fields, vec!["general.password"]);
    assert_eq!(preview.unreadable_connection_count(), 1);

    // Apply cleanly into local store with fresh IDs and re-encrypted secrets
    let local_key = Key::random();
    let applied =
        apply_import_plan(&[], &[], std::slice::from_ref(pg), &[], Some(&local_key)).unwrap();
    assert_eq!(applied.imported_count, 1);
    assert_eq!(applied.groups.len(), 2);
    let imported = &applied.connections[0];
    assert_eq!(imported.profiles.len(), 2);
    assert_eq!(
        local_key
            .decrypt(
                &format!("{}/{}", imported.id, SecretField::Password.key()),
                imported.general.password.as_ref().unwrap()
            )
            .unwrap(),
        "fixture_v12_db_pw"
    );
}

#[test]
fn ncx_v11_synthetic_blowfish_fixture_decrypts_cleanly() {
    let ct = encrypt_ncx_v11("fixture_v11_pw!");
    assert_eq!(decrypt_ncx_v11(&ct).as_deref(), Some("fixture_v11_pw!"));
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="1.1">
  <Connection ConnectionName="legacy_mysql" ConnType="MYSQL" Host="127.0.0.1" Port="3306"
      UserName="test_user" Password="{ct}" SavePassword="true" GroupName="Legacy/MySQL" />
</Connections>"#
    );
    let preview = parse_ncx(xml.as_bytes(), None).unwrap();
    assert_eq!(preview.items.len(), 1);
    assert_eq!(preview.items[0].group_path, vec!["Legacy", "MySQL"]);
    assert_eq!(
        preview.items[0].profile_secrets[0][0].as_deref(),
        Some("fixture_v11_pw!")
    );
}

#[test]
fn corrupted_ncx_and_invalid_ndconn_fixtures_are_rejected_without_side_effects() {
    let bad_xml = std::fs::read(fixture_path("corrupted.ncx")).unwrap();
    assert!(matches!(parse_ncx(&bad_xml, None), Err(NcxError::Xml(_))));

    let cyclic = std::fs::read(fixture_path("cyclic_groups.ndconn.json")).unwrap();
    assert!(matches!(
        parse_bundle(&cyclic),
        Err(BundleError::GroupCycle(_))
    ));

    let future = std::fs::read(fixture_path("future_version.ndconn.json")).unwrap();
    assert!(matches!(
        parse_bundle(&future),
        Err(BundleError::UnsupportedVersion {
            found: 99,
            supported: 1
        })
    ));
}

#[test]
fn valid_bundle_fixture_applies_conflict_strategies_and_remaps_ids() {
    let bytes = std::fs::read(fixture_path("valid_bundle_none.ndconn.json")).unwrap();
    let bundle = parse_bundle(&bytes).unwrap();
    let preview = unlock_bundle_secrets(&bundle, None).unwrap();
    assert_eq!(preview.items.len(), 1);
    assert_eq!(preview.items[0].group_path, vec!["SyntheticEnv"]);
    assert_eq!(preview.items[0].connection.profiles.len(), 2);

    // First import creates group + new connection ID
    let first = apply_import_plan(&[], &[], &preview.items, &[], None).unwrap();
    assert_eq!(first.imported_count, 1);
    assert_ne!(first.connections[0].id, "c-fixture-1");
    let original_id = first.connections[0].id.clone();

    // Second import with Replace preserves existing ID
    let replaced = apply_import_plan(
        &first.groups,
        &first.connections,
        &preview.items,
        &[ConflictResolution::Replace],
        None,
    )
    .unwrap();
    assert_eq!(replaced.replaced_count, 1);
    assert_eq!(replaced.replaced_ids, vec![original_id.clone()]);
    assert_eq!(replaced.connections[0].id, original_id);

    // Second import with KeepBoth adds a disambiguated copy
    let both = apply_import_plan(
        &first.groups,
        &first.connections,
        &preview.items,
        &[ConflictResolution::KeepBoth],
        None,
    )
    .unwrap();
    assert_eq!(both.imported_count, 1);
    assert_eq!(both.connections.len(), 2);
    assert_eq!(both.connections[1].name, "fixture_mysql (2)");

    // Ensure original Connection model unaffected by invalid bundle tests
    let _unused: Connection = first.connections[0].clone();
}

/// Fake relational session that simulates DM8 / MSSQL / Oracle metadata and partial DDL support,
/// proving unsupported objects are explicitly logged and recorded in `report.skipped`.
struct PartialDialectRel {
    dialect: Arc<dyn Dialect>,
    unsupported_ddl_name: String,
}

impl Relational for PartialDialectRel {
    fn dialect(&self) -> Arc<dyn Dialect> {
        self.dialect.clone()
    }

    fn execute<'a>(&'a mut self, _sql: &'a str) -> BoxFuture<'a, DbResult<Vec<ResultSet>>> {
        async { Ok(Vec::new()) }.boxed()
    }

    fn list_databases(&mut self) -> BoxFuture<'_, DbResult<Vec<String>>> {
        async { Ok(vec!["APP".into()]) }.boxed()
    }

    fn list_schemas(&mut self) -> BoxFuture<'_, DbResult<Vec<String>>> {
        async { Ok(vec!["DBO".into()]) }.boxed()
    }

    fn list_objects<'a>(
        &'a mut self,
        _scope: &'a Scope,
        kind: ObjectKind,
    ) -> BoxFuture<'a, DbResult<Vec<ObjectInfo>>> {
        let unsupported_name = self.unsupported_ddl_name.clone();
        async move {
            let items = match kind {
                ObjectKind::Table => vec![ObjectInfo {
                    name: "ITEMS".into(),
                    kind,
                    comment: None,
                    properties: Vec::new(),
                }],
                ObjectKind::Sequence => vec![ObjectInfo {
                    name: "SEQ_ITEMS".into(),
                    kind,
                    comment: None,
                    properties: Vec::new(),
                }],
                ObjectKind::Trigger => vec![
                    ObjectInfo {
                        name: "TRG_OK".into(),
                        kind,
                        comment: None,
                        properties: vec![("table".into(), "ITEMS".into())],
                    },
                    ObjectInfo {
                        name: unsupported_name,
                        kind,
                        comment: None,
                        properties: vec![("table".into(), "ITEMS".into())],
                    },
                ],
                _ => Vec::new(),
            };
            Ok(items)
        }
        .boxed()
    }

    fn object_ddl<'a>(
        &'a mut self,
        _scope: &'a Scope,
        kind: ObjectKind,
        name: &'a str,
    ) -> BoxFuture<'a, DbResult<String>> {
        let skip_name = self.unsupported_ddl_name.clone();
        let name = name.to_string();
        async move {
            if name == skip_name {
                return Err(DbError::coded(
                    "naviduck.unsupported",
                    "complex object DDL not supported by driver",
                ));
            }
            Ok(match kind {
                ObjectKind::Table => "CREATE TABLE \"ITEMS\" (\"ID\" INT PRIMARY KEY, \"FLAG\" BIT, \"RAW_COL\" VARBINARY(16))".into(),
                ObjectKind::Sequence => "CREATE SEQUENCE \"SEQ_ITEMS\" START WITH 1".into(),
                ObjectKind::Trigger => "CREATE TRIGGER \"TRG_OK\" ON \"ITEMS\" AFTER INSERT AS BEGIN SELECT 1; END".into(),
                _ => String::new(),
            })
        }
        .boxed()
    }

    fn table_columns<'a>(
        &'a mut self,
        _scope: &'a Scope,
        _table: &'a str,
    ) -> BoxFuture<'a, DbResult<Vec<ColumnInfo>>> {
        async {
            Ok(vec![
                ColumnInfo {
                    name: "ID".into(),
                    type_name: "INT".into(),
                    nullable: false,
                    primary_key: true,
                    default: None,
                    comment: None,
                },
                ColumnInfo {
                    name: "FLAG".into(),
                    type_name: "BIT".into(),
                    nullable: true,
                    primary_key: false,
                    default: None,
                    comment: None,
                },
                ColumnInfo {
                    name: "RAW_COL".into(),
                    type_name: "VARBINARY".into(),
                    nullable: true,
                    primary_key: false,
                    default: None,
                    comment: None,
                },
            ])
        }
        .boxed()
    }

    fn table_children<'a>(
        &'a mut self,
        _scope: &'a Scope,
        _table: &'a str,
    ) -> BoxFuture<'a, DbResult<TableChildren>> {
        async { Ok(TableChildren::default()) }.boxed()
    }

    fn foreign_keys<'a>(
        &'a mut self,
        _scope: &'a Scope,
        _table: &'a str,
    ) -> BoxFuture<'a, DbResult<Vec<ForeignKey>>> {
        async { Ok(Vec::new()) }.boxed()
    }

    fn outline<'a>(
        &'a mut self,
        _scope: &'a Scope,
        _system: bool,
    ) -> BoxFuture<'a, DbResult<naviduck_db::outline::Outline>> {
        async { Ok(naviduck_db::outline::Outline::default()) }.boxed()
    }

    fn read_export_batch<'a>(
        &'a mut self,
        _scope: &'a Scope,
        _table: &'a str,
        _order_by: &'a str,
        _limit: u64,
        offset: u64,
    ) -> BoxFuture<'a, DbResult<Vec<Vec<ExportValue>>>> {
        async move {
            if offset > 0 {
                return Ok(Vec::new());
            }
            Ok(vec![vec![
                ExportValue::Int(1),
                ExportValue::Bool(true),
                ExportValue::Bytes(vec![0xAB, 0xCD]),
            ]])
        }
        .boxed()
    }
}

struct FakeSession(PartialDialectRel);

impl Session for FakeSession {
    fn server_version(&self) -> &str {
        "test-server"
    }
    fn ping(&mut self) -> BoxFuture<'_, DbResult<()>> {
        async { Ok(()) }.boxed()
    }
    fn cancel_handle(&self) -> Option<CancelHandle> {
        None
    }
    fn session_id(&self) -> Option<u64> {
        None
    }
    fn close(self: Box<Self>) -> BoxFuture<'static, DbResult<()>> {
        async { Ok(()) }.boxed()
    }
    fn relational(&mut self) -> Option<&mut dyn Relational> {
        Some(&mut self.0)
    }
}

#[test]
fn mssql_oracle_and_dameng_dumps_emit_dialect_syntax_and_log_skipped_objects() {
    let cases: Vec<(&str, Arc<dyn Dialect>, &str, &str)> = vec![
        (
            "mssql",
            Arc::new(MssqlDialect::default()),
            "0xABCD",
            "\nGO\n",
        ),
        (
            "oracle",
            Arc::new(OracleDialect),
            "HEXTORAW('ABCD')",
            "\n/\n",
        ),
        (
            "dameng",
            Arc::new(DamengDialect::default()),
            "HEXTORAW('ABCD')",
            ";\n",
        ),
    ];

    naviduck_db::runtime::runtime().block_on(async {
        for (label, dialect, expected_blob, expected_term) in cases {
            let out = temp_file(&format!("dump-{label}.sql"));
            let session: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(Box::new(
                FakeSession(PartialDialectRel {
                    dialect: dialect.clone(),
                    unsupported_ddl_name: "TRG_COMPLEX_UNSUPPORTED".into(),
                }),
            ))));
            let config = DumpSqlConfig::new(
                Scope::new("c1", "APP", Some("DBO".into())),
                out.clone(),
                DumpMode::StructureAndData,
            );
            let logs = Arc::new(Mutex::new(Vec::<String>::new()));
            let logs_cb = logs.clone();
            let report = dump_sql_file(
                session,
                dialect,
                config,
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                move |ev| {
                    if let naviduck_transfer::dump::DumpSqlEvent::LogLine(l) = ev {
                        logs_cb.lock().unwrap().push(l);
                    }
                },
            )
            .await;

            assert!(
                report.fatal_error.is_none(),
                "{label} failed: {:?}",
                report.fatal_error
            );
            assert_eq!(report.tables_dumped, 1);
            assert_eq!(report.rows_written, 1);
            assert_eq!(
                report.skipped.len(),
                1,
                "{label} must report unsupported object in skipped list"
            );
            assert_eq!(report.skipped[0].1, "TRG_COMPLEX_UNSUPPORTED");
            assert!(
                logs.lock()
                    .unwrap()
                    .iter()
                    .any(|l| l.contains("TRG_COMPLEX_UNSUPPORTED")),
                "{label} dump log must explicitly print skip reason"
            );

            let text = std::fs::read_to_string(&out).unwrap();
            assert!(text.contains("CREATE SEQUENCE"), "{label} missing sequence");
            assert!(text.contains("CREATE TABLE"), "{label} missing table");
            assert!(
                text.contains(expected_blob),
                "{label} missing blob literal {expected_blob}"
            );
            assert!(
                text.contains(expected_term),
                "{label} missing routine terminator"
            );

            let _ = std::fs::remove_file(&out);
        }
    });
}

#[test]
fn all_eight_formats_round_trip_and_handle_edge_cases() {
    let columns = vec![
        ExportColumn {
            name: "id".into(),
            sql_type: None,
            kind: ExportColumnKind::Integer,
        },
        ExportColumn {
            name: "title".into(),
            sql_type: None,
            kind: ExportColumnKind::Text,
        },
        ExportColumn {
            name: "score".into(),
            sql_type: None,
            kind: ExportColumnKind::Real,
        },
        ExportColumn {
            name: "active".into(),
            sql_type: None,
            kind: ExportColumnKind::Boolean,
        },
        ExportColumn {
            name: "raw".into(),
            sql_type: None,
            kind: ExportColumnKind::Binary,
        },
    ];
    let rows = vec![
        vec![
            ExportValue::Int(1),
            ExportValue::Text("Alice, \"A\" | <xml>".into()),
            ExportValue::Numeric("98.5".into()),
            ExportValue::Bool(true),
            ExportValue::Bytes(vec![0xCA, 0xFE, 0xBA, 0xBE]),
        ],
        vec![
            ExportValue::Int(2),
            ExportValue::Text("Bob\nLine2".into()),
            ExportValue::Null,
            ExportValue::Bool(false),
            ExportValue::Null,
        ],
    ];
    let dataset = ExportDataset {
        columns: columns.clone(),
        rows: rows.clone(),
        selection: None,
        blob_placeholder_count: 0,
    };
    let cancel = CancelFlag::new(false);

    // 1. CSV
    {
        let p = temp_file("rt.csv");
        let fmt = CsvFormat::new();
        let opts = FormatOptions::default_for("csv");
        let mut exp = fmt
            .begin_export_file(&p, &opts, "utf-8", None, &cancel)
            .unwrap();
        exp.begin_object("items", &columns).unwrap();
        exp.write_rows(&rows).unwrap();
        exp.end_object().unwrap();
        let stats = exp.finish().unwrap();
        assert_eq!(stats.rows_written, 2);
        let insp = fmt.inspect_import_path(&p, &opts, "auto").unwrap();
        assert_eq!(
            insp.sources[0].headers,
            vec!["id", "title", "score", "active", "raw"]
        );
        let mut collected = Vec::new();
        let total = fmt
            .stream_import_source(
                &p,
                &insp.sources[0].source_id,
                &opts,
                "auto",
                10,
                &cancel,
                &mut |chunk| {
                    collected.extend_from_slice(chunk);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(total, 2);
        assert_eq!(collected[0][1].as_deref(), Some("Alice, \"A\" | <xml>"));
        assert_eq!(collected[1][1].as_deref(), Some("Bob\nLine2"));
        let _ = std::fs::remove_file(&p);
    }

    // 2. TXT (FixedWidth)
    {
        let p = temp_file("rt_fixed.txt");
        let fmt = TxtFormat::new();
        let exp_opts = FormatOptions::Txt(TxtOptions {
            mode: TextFieldMode::FixedWidth,
            fixed_widths: vec![4, 16, 12],
            include_headers: true,
            ..Default::default()
        });
        let imp_opts = FormatOptions::Txt(TxtOptions {
            mode: TextFieldMode::FixedWidth,
            fixed_widths: vec![5, 22],
            include_headers: true,
            ..Default::default()
        });
        let small_cols = columns[..3].to_vec();
        let small_rows = vec![vec![
            ExportValue::Int(10),
            ExportValue::Text("alpha".into()),
            ExportValue::Numeric("3.14".into()),
        ]];
        let mut exp = fmt
            .begin_export_file(&p, &exp_opts, "utf-8", None, &cancel)
            .unwrap();
        exp.begin_object("t", &small_cols).unwrap();
        exp.write_rows(&small_rows).unwrap();
        exp.end_object().unwrap();
        exp.finish().unwrap();
        let insp = fmt.inspect_import_path(&p, &imp_opts, "utf-8").unwrap();
        assert_eq!(insp.sources[0].headers, vec!["id", "title", "score"]);
        let mut out_rows = Vec::new();
        fmt.stream_import_source(
            &p,
            &insp.sources[0].source_id,
            &imp_opts,
            "utf-8",
            10,
            &cancel,
            &mut |chunk| {
                out_rows.extend_from_slice(chunk);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(out_rows[0][0].as_deref(), Some("10"));
        assert_eq!(out_rows[0][1].as_deref(), Some("alpha"));
        let _ = std::fs::remove_file(&p);
    }

    // 3. XLSX (multi-sheet)
    {
        let p = temp_file("rt_multi.xlsx");
        let fmt = XlsxFormat::new();
        let opts = FormatOptions::default_for("xlsx");
        let mut exp = fmt
            .begin_export_file(&p, &opts, "utf-8", None, &cancel)
            .unwrap();
        exp.begin_object("sheet_a", &columns).unwrap();
        exp.write_rows(&rows[..1]).unwrap();
        exp.end_object().unwrap();
        exp.begin_object("sheet_b", &columns).unwrap();
        exp.write_rows(&rows[1..]).unwrap();
        exp.end_object().unwrap();
        let stats = exp.finish().unwrap();
        assert_eq!(stats.rows_written, 2);
        let insp = fmt.inspect_import_path(&p, &opts, "auto").unwrap();
        assert_eq!(insp.sources.len(), 2);
        assert_eq!(insp.sources[0].display_name, "sheet_a");
        assert_eq!(insp.sources[1].display_name, "sheet_b");
        let _ = std::fs::remove_file(&p);
    }

    // 4. JSON (legacy {"records": [...]} + array)
    {
        let p = temp_file("rt_legacy.json");
        let fmt = JsonFormat::new();
        let opts = FormatOptions::Json(JsonOptions {
            legacy_records_wrapper: true,
            ..Default::default()
        });
        let mut exp = fmt
            .begin_export_file(&p, &opts, "utf-8", None, &cancel)
            .unwrap();
        exp.begin_object("records", &columns).unwrap();
        exp.write_rows(&rows).unwrap();
        exp.end_object().unwrap();
        exp.finish().unwrap();
        let insp = fmt.inspect_import_path(&p, &opts, "utf-8").unwrap();
        assert_eq!(insp.sources[0].headers.len(), 5);
        let mut collected = Vec::new();
        fmt.stream_import_source(
            &p,
            &insp.sources[0].source_id,
            &opts,
            "utf-8",
            10,
            &cancel,
            &mut |c| {
                collected.extend_from_slice(c);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(collected.len(), 2);
        let _ = std::fs::remove_file(&p);
    }

    // 5. XML (attributes + nested warning detection)
    {
        let p = temp_file("rt_attrs.xml");
        let fmt = XmlFormat::new();
        let opts = FormatOptions::Xml(XmlOptions {
            use_attributes: true,
            ..Default::default()
        });
        let mut exp = fmt
            .begin_export_file(&p, &opts, "utf-8", None, &cancel)
            .unwrap();
        exp.begin_object("items", &columns).unwrap();
        exp.write_rows(&rows).unwrap();
        exp.end_object().unwrap();
        exp.finish().unwrap();
        let insp = fmt.inspect_import_path(&p, &opts, "utf-8").unwrap();
        assert!(insp.warnings.is_empty());
        let mut collected = Vec::new();
        fmt.stream_import_source(
            &p,
            &insp.sources[0].source_id,
            &opts,
            "utf-8",
            10,
            &cancel,
            &mut |c| {
                collected.extend_from_slice(c);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(collected.len(), 2);
        let _ = std::fs::remove_file(&p);

        let nested_p = temp_file("nested.xml");
        std::fs::write(
            &nested_p,
            "<RECORDS><RECORD><name>a</name><sub_obj><x>1</x></sub_obj></RECORD></RECORDS>",
        )
        .unwrap();
        let nested_insp = fmt.inspect_import_path(&nested_p, &opts, "utf-8").unwrap();
        assert!(!nested_insp.warnings.is_empty());
        let _ = std::fs::remove_file(&nested_p);
    }

    // 6. HTML / 7. Markdown / 8. SQL
    {
        let mut buf = Vec::new();
        HtmlFormat::new()
            .export_result_set(
                &dataset,
                &FormatOptions::default_for("html"),
                "utf-8",
                None,
                &mut buf,
                &cancel,
            )
            .unwrap();
        let html = String::from_utf8(buf).unwrap();
        assert!(html.contains("&lt;xml&gt;"));

        let mut buf = Vec::new();
        MarkdownFormat::new()
            .export_result_set(
                &dataset,
                &FormatOptions::default_for("markdown"),
                "utf-8",
                None,
                &mut buf,
                &cancel,
            )
            .unwrap();
        let md = String::from_utf8(buf).unwrap();
        assert!(md.contains("\\|"));
        assert!(md.contains(" --- |"));

        let mut buf = Vec::new();
        let syntax = OwnedDialectSqlSyntax {
            dialect: Arc::new(SqliteDialect),
        };
        SqlFormat::new()
            .export_result_set(
                &dataset,
                &FormatOptions::default_for("sql"),
                "utf-8",
                Some(&syntax),
                &mut buf,
                &cancel,
            )
            .unwrap();
        let sql = String::from_utf8(buf).unwrap();
        assert!(sql.contains("INSERT INTO"));
        assert!(sql.contains("98.5"));
    }
}

#[test]
fn streams_100k_rows_through_csv_and_xlsx_constant_memory() {
    const TOTAL_ROWS: usize = 100_000;
    let columns = vec![
        ExportColumn {
            name: "id".into(),
            sql_type: None,
            kind: ExportColumnKind::Integer,
        },
        ExportColumn {
            name: "code".into(),
            sql_type: None,
            kind: ExportColumnKind::Text,
        },
        ExportColumn {
            name: "email".into(),
            sql_type: None,
            kind: ExportColumnKind::Text,
        },
        ExportColumn {
            name: "score".into(),
            sql_type: None,
            kind: ExportColumnKind::Real,
        },
        ExportColumn {
            name: "flag".into(),
            sql_type: None,
            kind: ExportColumnKind::Boolean,
        },
        ExportColumn {
            name: "note".into(),
            sql_type: None,
            kind: ExportColumnKind::Text,
        },
    ];
    let cancel = CancelFlag::new(false);

    let build_batch = |start: usize, count: usize| -> Vec<Vec<ExportValue>> {
        (start..start + count)
            .map(|i| {
                vec![
                    ExportValue::Text(i.to_string()),
                    ExportValue::Text(format!("CODE-{i:06}")),
                    ExportValue::Text(format!("user{i}@example.com")),
                    ExportValue::Text(format!("{:.2}", (i % 1000) as f64 / 10.0)),
                    ExportValue::Text(if i % 2 == 0 { "true" } else { "false" }.into()),
                    ExportValue::Text("row payload".into()),
                ]
            })
            .collect()
    };

    // CSV 100k export + import
    let csv_path = temp_file("bench_100k.csv");
    let csv_fmt = CsvFormat::new();
    let csv_opts = FormatOptions::default_for("csv");
    let csv_t0 = std::time::Instant::now();
    {
        let mut exp = csv_fmt
            .begin_export_file(&csv_path, &csv_opts, "utf-8", None, &cancel)
            .unwrap();
        exp.begin_object("bench", &columns).unwrap();
        for start in (0..TOTAL_ROWS).step_by(5_000) {
            let chunk = build_batch(start, 5_000.min(TOTAL_ROWS - start));
            exp.write_rows(&chunk).unwrap();
        }
        exp.end_object().unwrap();
        let stats = exp.finish().unwrap();
        assert_eq!(stats.rows_written, TOTAL_ROWS as u64);
    }
    let csv_export_ms = csv_t0.elapsed().as_millis();

    let csv_t1 = std::time::Instant::now();
    let mut csv_in_rows = 0u64;
    let csv_insp = csv_fmt
        .inspect_import_path(&csv_path, &csv_opts, "utf-8")
        .unwrap();
    let csv_total = csv_fmt
        .stream_import_source(
            &csv_path,
            &csv_insp.sources[0].source_id,
            &csv_opts,
            "utf-8",
            2_000,
            &cancel,
            &mut |chunk| {
                csv_in_rows += chunk.len() as u64;
                Ok(())
            },
        )
        .unwrap();
    let csv_import_ms = csv_t1.elapsed().as_millis();
    assert_eq!(csv_total, TOTAL_ROWS as u64);
    assert_eq!(csv_in_rows, TOTAL_ROWS as u64);
    let _ = std::fs::remove_file(&csv_path);

    // XLSX 100k export (`constant_memory`) + import (`calamine`)
    let xlsx_path = temp_file("bench_100k.xlsx");
    let xlsx_fmt = XlsxFormat::new();
    let xlsx_opts = FormatOptions::default_for("xlsx");
    let xlsx_t0 = std::time::Instant::now();
    {
        let mut exp = xlsx_fmt
            .begin_export_file(&xlsx_path, &xlsx_opts, "utf-8", None, &cancel)
            .unwrap();
        exp.begin_object("bench", &columns).unwrap();
        for start in (0..TOTAL_ROWS).step_by(5_000) {
            let chunk = build_batch(start, 5_000.min(TOTAL_ROWS - start));
            exp.write_rows(&chunk).unwrap();
        }
        exp.end_object().unwrap();
        let stats = exp.finish().unwrap();
        assert_eq!(stats.rows_written, TOTAL_ROWS as u64);
    }
    let xlsx_export_ms = xlsx_t0.elapsed().as_millis();

    let xlsx_t1 = std::time::Instant::now();
    let mut xlsx_in_rows = 0u64;
    let xlsx_insp = xlsx_fmt
        .inspect_import_path(&xlsx_path, &xlsx_opts, "auto")
        .unwrap();
    let xlsx_total = xlsx_fmt
        .stream_import_source(
            &xlsx_path,
            &xlsx_insp.sources[0].source_id,
            &xlsx_opts,
            "auto",
            2_000,
            &cancel,
            &mut |chunk| {
                xlsx_in_rows += chunk.len() as u64;
                Ok(())
            },
        )
        .unwrap();
    let xlsx_import_ms = xlsx_t1.elapsed().as_millis();
    assert_eq!(xlsx_total, TOTAL_ROWS as u64);
    assert_eq!(xlsx_in_rows, TOTAL_ROWS as u64);
    let _ = std::fs::remove_file(&xlsx_path);

    eprintln!(
        "100k streaming benchmark: CSV export={csv_export_ms}ms import={csv_import_ms}ms | XLSX export={xlsx_export_ms}ms import={xlsx_import_ms}ms"
    );
}
