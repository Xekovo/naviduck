use std::io::{BufWriter, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use naviduck_app_state::registry::TransferFormat;
use naviduck_model::transfer::{
    ExportSourceObject, FieldMapping, FormatOptions, ImportAdvancedOptions, ImportMode,
    TableMapping,
};
use naviduck_transfer::codec::csv::CsvFormat;
use naviduck_transfer::pipeline::export::{
    ExportWizardConfig, ExportWizardEvent, PauseController, run_export_wizard,
};
use naviduck_transfer::pipeline::import::{
    ImportTableJob, ImportWizardConfig, ImportWizardEvent, ImportWizardReport, run_import_wizard,
};
use naviduck_transfer::registry::{FormatImportBridge, StreamExporterBridge};

use super::Database;

const ROWS: u64 = 100_000;

async fn import(
    db: &Database,
    mode: ImportMode,
    is_new: bool,
    continue_on_error: bool,
    stop: bool,
) -> ImportWizardReport {
    let fields = [("id", "INTEGER"), ("label", "TEXT")]
        .into_iter()
        .enumerate()
        .map(|(i, (name, ty))| FieldMapping {
            source_name: name.into(),
            source_index: i,
            target_name: name.into(),
            target_type: ty.into(),
            primary_key: i == 0,
            included: true,
            ..Default::default()
        })
        .collect();
    let job = ImportTableJob {
        mapping: TableMapping {
            target_table: "items".into(),
            is_new,
            selected: true,
            ..Default::default()
        },
        fields,
        source: Box::new(FormatImportBridge {
            format: Arc::new(CsvFormat::new()),
            path: db.dir.join("input.csv"),
            source_id: String::new(),
            options: FormatOptions::Csv(Default::default()),
            encoding_label: "UTF-8".into(),
        }),
    };
    let flag = Arc::new(AtomicBool::new(false));
    run_import_wizard(
        db.session().await,
        db.dialect.clone(),
        ImportWizardConfig {
            scope: db.scope.clone(),
            jobs: vec![job],
            mode,
            advanced: ImportAdvancedOptions {
                continue_on_error,
                ..Default::default()
            },
            data_format: Default::default(),
        },
        flag.clone(),
        Default::default(),
        move |event| {
            if stop
                && let ImportWizardEvent::Progress { stats, .. } = event
                && stats.processed > 0
            {
                flag.store(true, Ordering::Release);
            }
        },
    )
    .await
}

async fn check_rows(db: &Database, expected: &[(i32, &str)]) {
    let rows = db.query("SELECT id,label FROM items ORDER BY id").await;
    assert_eq!(
        rows,
        expected
            .iter()
            .map(|(id, label)| vec![Some(id.to_string()), Some(label.to_string())])
            .collect::<Vec<_>>()
    );
}

pub(super) async fn round_trip(db: &Database) {
    use ImportMode::*;
    let input = db.dir.join("input.csv");
    for (mode, data, expected) in [
        (Append, "1,a\n2,b", vec![(1, "a"), (2, "b")]),
        (Update, "1,c\n3,d", vec![(1, "c"), (2, "b")]),
        (
            AppendOrUpdate,
            "2,e\n3,f",
            vec![(1, "c"), (2, "e"), (3, "f")],
        ),
        (
            AppendWithoutUpdate,
            "3,g\n4,h",
            vec![(1, "c"), (2, "e"), (3, "f"), (4, "h")],
        ),
        (Delete, "1,a\n3,g", vec![(2, "e"), (4, "h")]),
        (Copy, "5,old", vec![(5, "old")]),
    ] {
        std::fs::write(&input, format!("id,label\n{data}\n")).unwrap();
        let report = import(db, mode, mode == Append, false, false).await;
        assert_eq!(report.stats.tables_done, 1, "{mode:?}: {report:?}");
        assert_eq!(report.stats.errors, 0, "{mode:?}: {report:?}");
        check_rows(db, &expected).await;
    }
    std::fs::write(&input, "id,label\n6,a\n6,b\n7,c\n").unwrap();
    let failed = import(db, Copy, false, false, false).await;
    assert!(failed.fatal_error.is_some(), "{failed:?}");
    check_rows(db, &[(5, "old")]).await;
    let continued = import(db, Append, false, true, false).await;
    assert_eq!(continued.stats.errors, 1, "{continued:?}");
    check_rows(db, &[(5, "old"), (6, "a"), (7, "c")]).await;

    {
        let mut file = BufWriter::new(std::fs::File::create(&input).unwrap());
        writeln!(file, "id,label").unwrap();
        for id in 1..=ROWS {
            writeln!(file, "{id},\"雪,{id} \"\"quoted\"\"\"").unwrap();
        }
        file.flush().unwrap();
    }
    let stopped = import(db, Copy, false, true, true).await;
    assert!(
        stopped.cancelled && (1..ROWS).contains(&stopped.stats.processed),
        "{stopped:?}"
    );
    check_rows(db, &[(5, "old"), (6, "a"), (7, "c")]).await;
    assert_eq!(stopped.stats.added, 0);
    let report = import(db, Copy, false, false, false).await;
    assert_eq!(report.stats.added, ROWS, "{report:?}");
    assert_eq!(report.stats.tables_done, 1, "{report:?}");
    let output = db.dir.join("output.csv");
    std::fs::write(&output, "old").unwrap();
    for stop_at in [Some(2048), Some(ROWS), None] {
        let flag = Arc::new(AtomicBool::new(false));
        let cancel = flag.clone();
        let report = run_export_wizard(
            db.session().await,
            db.dialect.clone(),
            ExportWizardConfig {
                scope: db.scope.clone(),
                objects: vec![ExportSourceObject {
                    name: "items".into(),
                    output_filename: "output.csv".into(),
                    selected: true,
                    all_fields: true,
                    ..Default::default()
                }],
                output_dir: db.dir.clone(),
                same_file: false,
                same_file_path: Default::default(),
                continue_on_error: false,
                batch_rows: 2048,
            },
            Arc::new(move |path| {
                Ok(Box::new(StreamExporterBridge {
                    inner: CsvFormat::new().begin_export_file(
                        path,
                        &FormatOptions::Csv(Default::default()),
                        "UTF-8",
                        None,
                        &cancel,
                    )?,
                }))
            }),
            flag.clone(),
            Default::default(),
            PauseController::new(),
            move |event| {
                if let ExportWizardEvent::Progress { rows_written, .. } = event
                    && Some(rows_written) == stop_at
                {
                    flag.store(true, Ordering::Release);
                }
            },
        )
        .await;
        assert!(report.fatal_error.is_none(), "{report:?}");
        assert_eq!(report.cancelled, stop_at.is_some(), "{report:?}");
        if let Some(limit) = stop_at {
            assert_eq!(report.rows_written, limit);
            assert_eq!(std::fs::read(&output).unwrap(), b"old");
        } else {
            assert_eq!(report.rows_written, ROWS);
            assert!(
                std::fs::read(&input).unwrap() == std::fs::read(&output).unwrap(),
                "CSV round trip changed data"
            );
        }
    }
}
