//! Offline SQL extraction from `.ndbak` v1 archives (`F-QRY-017`, `90-backup-automation.md` §3.5).
//! Requires zero database connection.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use naviduck_model::object::{ObjectKind, Scope};
use naviduck_sql::dialect::Dialect;
use naviduck_transfer_core::encoding::{EncodedWriter, TextEncoding};
use naviduck_transfer_core::io::AtomicFileWriter;

use crate::error::AutomationError;
use crate::ndbak::{BackupPhase, NdbakArchiveReader};

#[derive(Clone, Debug)]
pub struct ExtractSqlConfig {
    pub archive_path: PathBuf,
    pub output_path: PathBuf,
    pub password: Option<String>,
    pub encoding: TextEncoding,
    /// When `None`, extracts every object in the backup; otherwise extracts only `(kind, name)`
    /// matching entries (together with associated indexes/triggers on selected tables if listed).
    pub selected_objects: Option<HashSet<(ObjectKind, String)>>,
    /// Optional dialect for prologue/epilogue comments and FK deferral statements.
    pub dialect: Option<Arc<dyn Dialect>>,
}

#[derive(Clone, Debug)]
pub enum ExtractSqlEvent {
    Progress {
        sections_done: usize,
        objects_total: usize,
        current_object: String,
    },
    LogLine(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtractSqlReport {
    pub objects_extracted: usize,
    pub statements_written: usize,
    pub bytes_written: u64,
    pub cancelled: bool,
    pub fatal_error: Option<String>,
}

/// Extracts SQL statements from an existing `.ndbak` backup file offline (no DB session).
pub fn extract_sql_file<F>(
    config: &ExtractSqlConfig,
    cancel: &AtomicBool,
    mut on_event: F,
) -> Result<ExtractSqlReport, AutomationError>
where
    F: FnMut(ExtractSqlEvent),
{
    if cancel.load(Ordering::Acquire) {
        return Err(AutomationError::Cancelled);
    }

    let reader = NdbakArchiveReader::open(&config.archive_path, config.password.as_deref())?;
    let header = reader.header().clone();
    let manifest = reader.read_manifest()?;

    let included: HashSet<(ObjectKind, String)> = match &config.selected_objects {
        Some(sel) => sel.clone(),
        None => manifest
            .iter()
            .map(|entry| (entry.kind, entry.name.clone()))
            .collect(),
    };

    let mut atomic_writer = AtomicFileWriter::create(&config.output_path)?;
    let write_bom = matches!(config.encoding, TextEncoding::Utf8Bom);
    let mut enc = ExtractSink::new(config.encoding, &mut atomic_writer, write_bom);

    enc.write_str("-- Naviduck Extracted SQL\n")?;
    enc.write_str(&format!("-- Source Database: {}\n", header.database))?;
    if let Some(schema) = header.schema.as_deref().filter(|s| !s.is_empty()) {
        enc.write_str(&format!("-- Source Schema: {schema}\n"))?;
    }
    enc.write_str(&format!("-- Driver: {}\n", header.driver))?;
    enc.write_str(&format!("-- Backup Started: {}\n", header.started_at))?;
    if !header.comment.is_empty() {
        enc.write_str(&format!(
            "-- Comment: {}\n",
            header.comment.replace('\n', " ")
        ))?;
    }
    enc.write_str("\n")?;

    let scope = Scope::new(
        &header.connection_id,
        &header.database,
        header.schema.clone(),
    );
    let _ = scope;

    if let Some(dialect) = &config.dialect {
        for stmt in dialect.dump_prologue_sql(true) {
            enc.write_str(&stmt)?;
            enc.write_str(";\n")?;
        }
        enc.write_str("\n")?;
    }

    let objects_total = included.len();
    let mut seen_objects = HashSet::new();
    let mut sections_done = 0usize;
    let mut statements_written = 0usize;

    reader.for_each_section(|section| {
        if cancel.load(Ordering::Acquire) {
            return Err(AutomationError::Cancelled);
        }
        if !included.contains(&(section.kind, section.name.clone())) {
            return Ok(());
        }
        if section.sql_statements.is_empty() {
            return Ok(());
        }
        let phase_tag = match section.phase {
            BackupPhase::Ddl => "DDL",
            BackupPhase::Data => "Data",
            BackupPhase::AfterData => "Constraints",
        };
        enc.write_str(&format!(
            "-- {} `{}` ({phase_tag})\n",
            section.kind.key(),
            section.name
        ))?;
        for stmt in &section.sql_statements {
            if cancel.load(Ordering::Acquire) {
                return Err(AutomationError::Cancelled);
            }
            enc.write_str(stmt)?;
            if !stmt.ends_with('\n') {
                enc.write_str("\n")?;
            }
            statements_written += 1;
        }
        enc.write_str("\n")?;
        seen_objects.insert((section.kind, section.name.clone()));
        sections_done += 1;
        on_event(ExtractSqlEvent::Progress {
            sections_done,
            objects_total,
            current_object: section.name,
        });
        Ok(())
    })?;

    if cancel.load(Ordering::Acquire) {
        return Err(AutomationError::Cancelled);
    }

    if let Some(dialect) = &config.dialect {
        let epilogue = dialect.dump_epilogue_sql(true);
        if !epilogue.is_empty() {
            for stmt in epilogue {
                enc.write_str(&stmt)?;
                enc.write_str(";\n")?;
            }
        }
    }

    let bytes_written = enc.bytes_written;
    atomic_writer.commit()?;

    on_event(ExtractSqlEvent::LogLine(format!(
        "Extracted {} objects ({statements_written} statements, {bytes_written} bytes).",
        seen_objects.len()
    )));

    Ok(ExtractSqlReport {
        objects_extracted: seen_objects.len(),
        statements_written,
        bytes_written,
        cancelled: false,
        fatal_error: None,
    })
}

struct ExtractSink<'a> {
    encoding: TextEncoding,
    writer: &'a mut AtomicFileWriter,
    bytes_written: u64,
    bom_written: bool,
}

impl<'a> ExtractSink<'a> {
    fn new(encoding: TextEncoding, writer: &'a mut AtomicFileWriter, write_bom: bool) -> Self {
        Self {
            encoding,
            writer,
            bytes_written: 0,
            bom_written: !write_bom,
        }
    }

    fn write_str(&mut self, text: &str) -> Result<(), AutomationError> {
        let write_bom = !self.bom_written;
        let mut enc = EncodedWriter::new(self.encoding, self.writer, write_bom);
        enc.write_str(text)?;
        self.bytes_written += enc.finish()?;
        self.bom_written = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ndbak::{BackupObjectEntry, BackupSqlSection, NdbakArchiveWriter};
    use naviduck_model::backups::{NdbakCompression, NdbakEncryptedField, NdbakHeader, NdbakStats};

    #[test]
    fn offline_extract_filters_subset_and_supports_encryption() {
        let dir = std::env::temp_dir().join(format!("naviduck-extract-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let ndbak = dir.join("sample.ndbak");
        let sql_out = dir.join("subset.sql");

        let header = NdbakHeader {
            version: 1,
            backup_id: "b-ext".into(),
            connection_id: "c1".into(),
            connection_name: "local".into(),
            driver: "sqlite".into(),
            database: "main".into(),
            schema: None,
            server_version: "3.45".into(),
            started_at: "2026-12-31T00:00:00Z".into(),
            finished_at: String::new(),
            comment: "subset test".into(),
            compression: NdbakCompression::Gzip,
            encrypted: NdbakEncryptedField::None,
            stats: NdbakStats::default(),
        };

        let mut writer =
            NdbakArchiveWriter::new(&ndbak, header, NdbakCompression::Gzip, Some("pw".into()))
                .unwrap();
        for tbl in ["users", "orders"] {
            writer.push_object_entry(BackupObjectEntry {
                kind: ObjectKind::Table,
                name: tbl.into(),
                row_count: 1,
                has_ddl: true,
                has_data: true,
                statements_count: 2,
            });
            writer
                .push_section(&BackupSqlSection {
                    kind: ObjectKind::Table,
                    name: tbl.into(),
                    phase: BackupPhase::Ddl,
                    sql_statements: vec![format!("CREATE TABLE {tbl} (id INTEGER PRIMARY KEY);")],
                })
                .unwrap();
            writer
                .push_section(&BackupSqlSection {
                    kind: ObjectKind::Table,
                    name: tbl.into(),
                    phase: BackupPhase::Data,
                    sql_statements: vec![format!("INSERT INTO {tbl} (id) VALUES (1);")],
                })
                .unwrap();
        }
        writer
            .finish("2026-12-31T00:00:02Z".into(), "subset test".into())
            .unwrap();

        let mut selected = HashSet::new();
        selected.insert((ObjectKind::Table, "orders".into()));
        let cfg = ExtractSqlConfig {
            archive_path: ndbak.clone(),
            output_path: sql_out.clone(),
            password: Some("pw".into()),
            encoding: TextEncoding::Utf8,
            selected_objects: Some(selected),
            dialect: None,
        };
        let report = extract_sql_file(&cfg, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(report.objects_extracted, 1);
        assert_eq!(report.statements_written, 2);

        let text = std::fs::read_to_string(&sql_out).unwrap();
        assert!(text.contains("CREATE TABLE orders"));
        assert!(text.contains("INSERT INTO orders"));
        assert!(!text.contains("CREATE TABLE users"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
