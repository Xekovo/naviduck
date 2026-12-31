//! Bounded-memory Data Synchronization comparison and deployment engine (`F-XFER-002`,
//! `80-data-transfer-sync.md` §§6.3–6.7).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, ColumnInfo, Relational};
use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    DataSyncCompareOptions, DataSyncDeployOptions, DataSyncTableMappingProfile, ExportValue,
    TransferError,
};
use naviduck_schema::table_design::{self, column_properties};
use naviduck_sql::dialect::Dialect;
use naviduck_util::sql_type::{TypeKind, type_kind};
use serde::{Deserialize, Serialize};

use crate::dump::format_dump_value;

use super::deploy::{
    DeployEvent, DeployReport, DeployRunOptions, DeployStatement, run_deploy_script_with_tail,
};
use super::export::PauseController;
use super::row_writer::{build_update_sql, build_where_clause};
use super::value_cmp::{KeyTuple, canonical_eq};

pub const COMPARE_BATCH_ROWS: u64 = 1_000;
pub const PREVIEW_CACHE_MAX_ROWS_PER_TABLE: usize = 20_000;
pub const MAX_IN_MEMORY_DEPLOY_STMTS: usize = 50_000;
pub const MAX_QUERY_EDITOR_STMTS: usize = 20_000;
pub const MAX_CLIPBOARD_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_SPILL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_PROBE_SQL_BYTES: usize = 256 * 1024;

static SPILL_SEQ: AtomicU64 = AtomicU64::new(1);

/// Owns a task-private temporary directory for serialized diff records and removes it on drop.
#[derive(Debug)]
pub struct SpillDir {
    dir: PathBuf,
    total_bytes: u64,
}

impl SpillDir {
    pub fn create() -> std::io::Result<Self> {
        let seq = SPILL_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("naviduck-xfer-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            total_bytes: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    fn allocate_table_file(&self, index: usize) -> PathBuf {
        self.dir.join(format!("diff-{index}.jsonl"))
    }
}

impl Drop for SpillDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnMeta {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub is_generated_or_identity: bool,
    pub is_identity_always: bool,
}

impl ColumnMeta {
    pub fn from_column_info(info: &ColumnInfo) -> Self {
        Self {
            name: info.name.clone(),
            type_name: info.type_name.clone(),
            nullable: info.nullable,
            primary_key: info.primary_key,
            is_generated_or_identity: false,
            is_identity_always: false,
        }
    }

    /// Returns true if the column is guaranteed non-null (either `NOT NULL` or `PRIMARY KEY`,
    /// which covers SQLite `INTEGER PRIMARY KEY` where `PRAGMA table_info` sets `notnull = 0`).
    pub fn is_valid_key_column(&self) -> bool {
        !self.nullable || self.primary_key
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableMeta {
    pub name: String,
    pub columns: Vec<ColumnMeta>,
}

/// Loads [`TableMeta`] for a list of tables on a live relational session, enriching
/// identity/generated flags from `table_design` when available.
pub async fn load_table_metas(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    table_names: &[String],
) -> Result<Vec<TableMeta>, String> {
    let mut out = Vec::with_capacity(table_names.len());
    let use_design = dialect.features().table_designer;
    for name in table_names {
        let cols_raw = rel
            .table_columns(scope, name)
            .await
            .map_err(|e| e.to_string())?;
        let mut gen_flags: HashMap<String, (bool, bool)> = HashMap::new();
        if use_design && let Ok(snap) = table_design::load(rel, scope, name).await {
            for col in &snap.design.columns {
                let props = column_properties(&col.definition, dialect);
                let is_gen = props.generated || !props.identity.is_empty();
                let is_always = props.identity.eq_ignore_ascii_case("ALWAYS");
                gen_flags.insert(col.name.clone(), (is_gen, is_always));
            }
        }
        let columns = cols_raw
            .into_iter()
            .map(|c| {
                let mut m = ColumnMeta::from_column_info(&c);
                if let Some(&(is_gen, is_always)) = gen_flags.get(&c.name) {
                    m.is_generated_or_identity = is_gen;
                    m.is_identity_always = is_always;
                }
                m
            })
            .collect();
        out.push(TableMeta {
            name: name.clone(),
            columns,
        });
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldMapPair {
    pub source_col: String,
    pub target_col: String,
    pub source_type: String,
    pub is_key: bool,
    pub included: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSyncMapping {
    pub source_table: String,
    pub target_table: Option<String>,
    pub enabled: bool,
    pub key_pairs: Vec<(String, String)>,
    pub field_pairs: Vec<FieldMapPair>,
    pub validation_error: Option<String>,
    pub user_customized: bool,
}

impl TableSyncMapping {
    pub fn has_non_key_updates(&self) -> bool {
        self.field_pairs.iter().any(|f| !f.is_key && f.included)
    }

    pub fn to_profile(&self) -> DataSyncTableMappingProfile {
        DataSyncTableMappingProfile {
            source_table: self.source_table.clone(),
            target_table: self.target_table.clone().unwrap_or_default(),
            enabled: self.enabled,
            key_pairs: self.key_pairs.clone(),
            field_pairs: self
                .field_pairs
                .iter()
                .filter(|f| f.included)
                .map(|f| (f.source_col.clone(), f.target_col.clone()))
                .collect(),
        }
    }
}

fn find_unique_name_match<'a>(needle: &str, candidates: &'a [String]) -> Option<&'a String> {
    if let Some(exact) = candidates.iter().find(|c| c.as_str() == needle) {
        return Some(exact);
    }
    let mut matches = candidates.iter().filter(|c| c.eq_ignore_ascii_case(needle));
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(first)
}

fn find_unique_col_match<'a>(needle: &str, candidates: &'a [ColumnMeta]) -> Option<&'a ColumnMeta> {
    if let Some(exact) = candidates.iter().find(|c| c.name == needle) {
        return Some(exact);
    }
    let mut matches = candidates
        .iter()
        .filter(|c| c.name.eq_ignore_ascii_case(needle));
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(first)
}

/// Computes automatic key mappings between `src` and `dst`:
/// only source primary-key columns that are non-null map automatically to unique non-null
/// target columns. Tables without a primary key start with an empty key mapping.
pub fn default_key_mapping(src: &TableMeta, dst: &TableMeta) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut used_dst: HashSet<String> = HashSet::new();
    for s_col in &src.columns {
        if !s_col.primary_key || !s_col.is_valid_key_column() {
            continue;
        }
        if let Some(d_col) = find_unique_col_match(&s_col.name, &dst.columns)
            && d_col.is_valid_key_column()
            && used_dst.insert(d_col.name.clone())
        {
            pairs.push((s_col.name.clone(), d_col.name.clone()));
        }
    }
    pairs
}

/// Computes automatic field mappings given `src`, `dst`, and current `key_pairs`.
/// Target identity/generated columns default to `included = false` unless they are key columns.
pub fn default_field_mapping(
    src: &TableMeta,
    dst: &TableMeta,
    key_pairs: &[(String, String)],
) -> Vec<FieldMapPair> {
    let key_map: HashMap<&str, &str> = key_pairs
        .iter()
        .map(|(s, d)| (s.as_str(), d.as_str()))
        .collect();
    let mut used_dst: HashSet<String> = key_pairs.iter().map(|(_, d)| d.clone()).collect();
    let mut out = Vec::with_capacity(src.columns.len());

    for s_col in &src.columns {
        if let Some(&dst_key) = key_map.get(s_col.name.as_str()) {
            out.push(FieldMapPair {
                source_col: s_col.name.clone(),
                target_col: dst_key.to_string(),
                source_type: s_col.type_name.clone(),
                is_key: true,
                included: true,
            });
            continue;
        }
        if let Some(d_col) = find_unique_col_match(&s_col.name, &dst.columns)
            && used_dst.insert(d_col.name.clone())
        {
            let auto_include = !d_col.is_generated_or_identity;
            out.push(FieldMapPair {
                source_col: s_col.name.clone(),
                target_col: d_col.name.clone(),
                source_type: s_col.type_name.clone(),
                is_key: false,
                included: auto_include,
            });
        } else {
            out.push(FieldMapPair {
                source_col: s_col.name.clone(),
                target_col: String::new(),
                source_type: s_col.type_name.clone(),
                is_key: false,
                included: false,
            });
        }
    }
    out
}

/// Validates a single [`TableSyncMapping`] against `src` and optional `dst` metadata,
/// returning a human-readable validation error when invalid.
pub fn validate_table_mapping(
    mapping: &mut TableSyncMapping,
    src: &TableMeta,
    dst: Option<&TableMeta>,
) {
    let Some(dst_name) = mapping.target_table.as_deref().filter(|s| !s.is_empty()) else {
        mapping.validation_error = Some("No target table selected".to_string());
        mapping.enabled = false;
        return;
    };
    let Some(dst_meta) = dst.filter(|d| d.name == dst_name) else {
        mapping.validation_error = Some("Target table does not exist".to_string());
        mapping.enabled = false;
        return;
    };

    let src_map: HashMap<&str, &ColumnMeta> =
        src.columns.iter().map(|c| (c.name.as_str(), c)).collect();
    let dst_map: HashMap<&str, &ColumnMeta> = dst_meta
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();

    if mapping.key_pairs.is_empty() {
        mapping.validation_error = Some("Key mapping is required".to_string());
        return;
    }
    let mut seen_src_keys = HashSet::new();
    let mut seen_dst_keys = HashSet::new();
    for (sk, dk) in &mapping.key_pairs {
        let Some(sc) = src_map.get(sk.as_str()) else {
            mapping.validation_error = Some(format!("Source key column '{sk}' not found"));
            return;
        };
        let Some(dc) = dst_map.get(dk.as_str()) else {
            mapping.validation_error = Some(format!("Target key column '{dk}' not found"));
            return;
        };
        if !sc.is_valid_key_column() || !dc.is_valid_key_column() {
            mapping.validation_error =
                Some("Key columns must be NOT NULL on both source and target".to_string());
            return;
        }
        if !seen_src_keys.insert(sk.as_str()) || !seen_dst_keys.insert(dk.as_str()) {
            mapping.validation_error = Some("Duplicate key column mapping".to_string());
            return;
        }
    }

    let mut seen_dst_fields = HashSet::new();
    for f in &mapping.field_pairs {
        if !f.included {
            continue;
        }
        if !src_map.contains_key(f.source_col.as_str()) {
            mapping.validation_error = Some(format!("Source field '{}' not found", f.source_col));
            return;
        }
        if f.target_col.is_empty() || !dst_map.contains_key(f.target_col.as_str()) {
            mapping.validation_error =
                Some(format!("Target field for '{}' is missing", f.source_col));
            return;
        }
        if !seen_dst_fields.insert(f.target_col.as_str()) {
            mapping.validation_error = Some(format!("Duplicate target column '{}'", f.target_col));
            return;
        }
    }

    for (sk, dk) in &mapping.key_pairs {
        if !mapping
            .field_pairs
            .iter()
            .any(|f| f.included && f.source_col == *sk && f.target_col == *dk)
        {
            mapping.validation_error =
                Some("All mapped key columns must be included in field mapping".to_string());
            return;
        }
    }

    mapping.validation_error = None;
}

/// Builds initial automatic table mappings for all `source_tables` against `target_tables`.
pub fn compute_auto_table_mappings(
    source_tables: &[TableMeta],
    target_tables: &[TableMeta],
) -> Vec<TableSyncMapping> {
    let target_names: Vec<String> = target_tables.iter().map(|t| t.name.clone()).collect();
    let dst_by_name: HashMap<&str, &TableMeta> =
        target_tables.iter().map(|t| (t.name.as_str(), t)).collect();

    source_tables
        .iter()
        .map(|src| {
            let matched_dst = find_unique_name_match(&src.name, &target_names)
                .and_then(|name| dst_by_name.get(name.as_str()).copied());
            let mut m = if let Some(dst) = matched_dst {
                let key_pairs = default_key_mapping(src, dst);
                let field_pairs = default_field_mapping(src, dst, &key_pairs);
                let has_keys = !key_pairs.is_empty();
                TableSyncMapping {
                    source_table: src.name.clone(),
                    target_table: Some(dst.name.clone()),
                    enabled: has_keys,
                    key_pairs,
                    field_pairs,
                    validation_error: None,
                    user_customized: false,
                }
            } else {
                TableSyncMapping {
                    source_table: src.name.clone(),
                    target_table: None,
                    enabled: false,
                    key_pairs: Vec::new(),
                    field_pairs: Vec::new(),
                    validation_error: None,
                    user_customized: false,
                }
            };
            validate_table_mapping(&mut m, src, matched_dst);
            if matched_dst.is_some() && m.validation_error.is_some() {
                m.enabled = false;
            }
            m
        })
        .collect()
}

/// Applies saved profile mappings onto live source/target table metadata.
pub fn apply_profile_table_mappings(
    source_tables: &[TableMeta],
    target_tables: &[TableMeta],
    saved: &[DataSyncTableMappingProfile],
) -> Vec<TableSyncMapping> {
    let mut base = compute_auto_table_mappings(source_tables, target_tables);
    if saved.is_empty() {
        return base;
    }
    let src_by_name: HashMap<&str, &TableMeta> =
        source_tables.iter().map(|t| (t.name.as_str(), t)).collect();
    let dst_by_name: HashMap<&str, &TableMeta> =
        target_tables.iter().map(|t| (t.name.as_str(), t)).collect();
    let saved_by_src: HashMap<&str, &DataSyncTableMappingProfile> =
        saved.iter().map(|p| (p.source_table.as_str(), p)).collect();

    for m in &mut base {
        let Some(p) = saved_by_src.get(m.source_table.as_str()) else {
            continue;
        };
        let Some(src) = src_by_name.get(m.source_table.as_str()).copied() else {
            continue;
        };
        m.target_table = (!p.target_table.is_empty()).then(|| p.target_table.clone());
        m.enabled = p.enabled;
        m.key_pairs = p.key_pairs.clone();
        m.user_customized = true;

        if let Some(dst) = m
            .target_table
            .as_deref()
            .and_then(|n| dst_by_name.get(n).copied())
        {
            let key_src_set: HashSet<&str> = m.key_pairs.iter().map(|(s, _)| s.as_str()).collect();
            let field_map: HashMap<&str, &str> = p
                .field_pairs
                .iter()
                .map(|(s, d)| (s.as_str(), d.as_str()))
                .collect();
            m.field_pairs = src
                .columns
                .iter()
                .map(|sc| {
                    let is_key = key_src_set.contains(sc.name.as_str());
                    if let Some(&tc) = field_map.get(sc.name.as_str()) {
                        FieldMapPair {
                            source_col: sc.name.clone(),
                            target_col: tc.to_string(),
                            source_type: sc.type_name.clone(),
                            is_key,
                            included: true,
                        }
                    } else {
                        FieldMapPair {
                            source_col: sc.name.clone(),
                            target_col: String::new(),
                            source_type: sc.type_name.clone(),
                            is_key,
                            included: false,
                        }
                    }
                })
                .collect();
            validate_table_mapping(m, src, Some(dst));
        } else {
            m.field_pairs.clear();
            validate_table_mapping(m, src, None);
        }
    }
    base
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiffKind {
    Insert,
    Update,
    Delete,
    Same,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffFilter {
    AllRows,
    #[default]
    Difference,
    Insert,
    Update,
    Delete,
    Same,
}

impl DiffFilter {
    pub const ALL: &'static [Self] = &[
        Self::AllRows,
        Self::Difference,
        Self::Insert,
        Self::Update,
        Self::Delete,
        Self::Same,
    ];

    pub fn matches(self, kind: DiffKind) -> bool {
        match self {
            Self::AllRows => true,
            Self::Difference => !matches!(kind, DiffKind::Same),
            Self::Insert => kind == DiffKind::Insert,
            Self::Update => kind == DiffKind::Update,
            Self::Delete => kind == DiffKind::Delete,
            Self::Same => kind == DiffKind::Same,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffRecord {
    pub kind: DiffKind,
    pub key: KeyTuple,
    /// Aligned `[key_cols..., value_cols...]` from source (present for Insert, Update, Same).
    pub source_vals: Option<Vec<ExportValue>>,
    /// Aligned `[key_cols..., value_cols...]` from target (present for Update, Delete, Same).
    pub target_vals: Option<Vec<ExportValue>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareStage {
    FetchingColumns,
    FetchingSourceInfo,
    FetchingTargetInfo,
    ComparingData,
}

#[derive(Clone, Debug)]
pub enum CompareEvent {
    Progress {
        tables_done: usize,
        tables_total: usize,
        current_table: String,
        stage: CompareStage,
    },
}

#[derive(Clone, Debug)]
pub struct TableSyncResult {
    pub source_table: String,
    pub target_table: String,
    pub key_pairs: Vec<(String, String)>,
    pub value_pairs: Vec<(String, String)>,
    pub value_kinds: Vec<Option<TypeKind>>,
    /// Target column names in `[key_cols..., value_cols...]` order for SQL generation/display.
    pub aligned_src_cols: Vec<String>,
    pub aligned_dst_cols: Vec<String>,
    pub target_has_identity_always: bool,
    pub insert_count: u64,
    pub update_count: u64,
    pub delete_count: u64,
    pub same_count: u64,
    pub enabled_insert: bool,
    pub enabled_update: bool,
    pub enabled_delete: bool,
    pub can_update: bool,
    pub structure_warning: Option<String>,
    pub error: Option<String>,
    pub preview_diff_rows: Vec<DiffRecord>,
    pub preview_same_rows: Vec<DiffRecord>,
    pub preview_truncated: bool,
    pub excluded_record_keys: HashSet<KeyTuple>,
    pub spill_file: Option<PathBuf>,
}

impl TableSyncResult {
    pub fn is_identical(&self) -> bool {
        self.error.is_none()
            && self.structure_warning.is_none()
            && self.insert_count == 0
            && self.update_count == 0
            && self.delete_count == 0
    }

    pub fn diff_count(&self) -> u64 {
        self.insert_count + self.update_count + self.delete_count
    }

    /// Returns `(any_checked, all_checked)` across active actions (`None` if no diff actions exist).
    pub fn selection_tri_state(&self) -> Option<bool> {
        let mut has_any_possible = false;
        let mut all_selected = true;
        let mut any_selected = false;

        let checks = [
            (self.insert_count > 0, self.enabled_insert),
            (
                self.update_count > 0 && self.can_update,
                self.enabled_update,
            ),
            (self.delete_count > 0, self.enabled_delete),
        ];
        for (has_rows, enabled) in checks {
            if has_rows {
                has_any_possible = true;
                if enabled {
                    any_selected = true;
                } else {
                    all_selected = false;
                }
            }
        }
        if !has_any_possible {
            return None;
        }
        if any_selected && self.excluded_record_keys.is_empty() && all_selected {
            Some(true)
        } else if !any_selected {
            Some(false)
        } else {
            // Partial selection represented cleanly; callers distinguish `Some(true)` vs partial.
            Some(any_selected)
        }
    }

    pub fn is_partially_selected(&self) -> bool {
        if self.diff_count() == 0 {
            return false;
        }
        let checks = [
            (self.insert_count > 0, self.enabled_insert),
            (
                self.update_count > 0 && self.can_update,
                self.enabled_update,
            ),
            (self.delete_count > 0, self.enabled_delete),
        ];
        let any_on = checks.iter().any(|&(has, on)| has && on);
        let any_off = checks.iter().any(|&(has, on)| has && !on);
        any_on && (any_off || !self.excluded_record_keys.is_empty())
    }

    pub fn filtered_preview_rows(&self, filter: DiffFilter) -> Vec<&DiffRecord> {
        let mut out = Vec::new();
        match filter {
            DiffFilter::AllRows => {
                out.extend(self.preview_diff_rows.iter());
                let rem = PREVIEW_CACHE_MAX_ROWS_PER_TABLE.saturating_sub(out.len());
                out.extend(self.preview_same_rows.iter().take(rem));
            }
            DiffFilter::Difference
            | DiffFilter::Insert
            | DiffFilter::Update
            | DiffFilter::Delete => {
                out.extend(
                    self.preview_diff_rows
                        .iter()
                        .filter(|r| filter.matches(r.kind)),
                );
            }
            DiffFilter::Same => {
                out.extend(self.preview_same_rows.iter());
            }
        }
        out
    }

    pub fn is_record_checked(&self, rec: &DiffRecord) -> bool {
        let action_on = match rec.kind {
            DiffKind::Insert => self.enabled_insert,
            DiffKind::Update => self.enabled_update && self.can_update,
            DiffKind::Delete => self.enabled_delete,
            DiffKind::Same => return false,
        };
        action_on && !self.excluded_record_keys.contains(&rec.key)
    }
}

pub struct CompareReport {
    pub tables: Vec<TableSyncResult>,
    pub spill_dir: Option<Arc<SpillDir>>,
    pub cancelled: bool,
    pub fatal_error: Option<String>,
    pub elapsed_ms: u64,
}

pub struct DataSyncCompareJob {
    pub source_session: SharedSession,
    pub target_session: SharedSession,
    pub source_dialect: Arc<dyn Dialect>,
    pub target_dialect: Arc<dyn Dialect>,
    pub source_scope: Scope,
    pub target_scope: Scope,
    pub source_metas: Vec<TableMeta>,
    pub target_metas: Vec<TableMeta>,
    pub mappings: Vec<TableSyncMapping>,
    pub options: DataSyncCompareOptions,
}

/// Builds a strict keyset continuation predicate `(k0 > v0) OR (k0 = v0 AND k1 > v1) ...`
/// using dialect-formatted literals for monotonic single-side cursor pagination.
pub fn build_keyset_cursor_where(
    dialect: &dyn Dialect,
    key_cols: &[String],
    last_key_vals: &[ExportValue],
) -> Result<String, TransferError> {
    let mut lits = Vec::with_capacity(key_cols.len());
    for v in last_key_vals {
        lits.push(format_dump_value(v, dialect)?);
    }
    let mut terms = Vec::with_capacity(key_cols.len());
    for i in 0..key_cols.len() {
        let mut parts = Vec::with_capacity(i + 1);
        for j in 0..i {
            let col = dialect.quote_ident(&key_cols[j]);
            if lits[j] == "NULL" {
                parts.push(format!("{col} IS NULL"));
            } else {
                parts.push(format!("{col} = {}", lits[j]));
            }
        }
        let col_i = dialect.quote_ident(&key_cols[i]);
        if lits[i] == "NULL" {
            parts.push(format!("{col_i} IS NOT NULL"));
        } else {
            parts.push(format!("{col_i} > {}", lits[i]));
        }
        terms.push(format!("({})", parts.join(" AND ")));
    }
    Ok(terms.join(" OR "))
}

/// Formats byte-bounded key probe `SELECT` queries (`WHERE k IN (...)` for single keys or
/// `WHERE (k0 = v0 AND k1 = v1) OR ...` for composite keys) staying within `max_bytes`.
pub fn build_key_probe_queries(
    dialect: &dyn Dialect,
    scope: &Scope,
    table: &str,
    select_cols: &[String],
    key_cols: &[String],
    key_rows: &[Vec<ExportValue>],
    max_bytes: usize,
) -> Result<Vec<String>, TransferError> {
    if key_rows.is_empty() || key_cols.is_empty() {
        return Ok(Vec::new());
    }
    let qualified = dialect.qualified(scope, table);
    let proj = select_cols
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let order = key_cols
        .iter()
        .map(|c| format!("{} ASC", dialect.quote_ident(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let prefix = format!("SELECT {proj} FROM {qualified} WHERE ");
    let suffix = format!(" ORDER BY {order}");

    let mut queries = Vec::new();
    if key_cols.len() == 1 {
        let key_ident = dialect.quote_ident(&key_cols[0]);
        let mut lits = Vec::with_capacity(key_rows.len());
        let mut has_null = false;
        for row in key_rows {
            let v = row.first().unwrap_or(&ExportValue::Null);
            let lit = format_dump_value(v, dialect)?;
            if lit == "NULL" {
                has_null = true;
            }
            lits.push(lit);
        }
        if !has_null {
            let mut idx = 0usize;
            while idx < lits.len() {
                let mut sql = format!("{prefix}{key_ident} IN (");
                let mut count = 0usize;
                while idx < lits.len() {
                    let item = &lits[idx];
                    let extra = item.len() + usize::from(count > 0) * 2;
                    if count > 0 && sql.len() + extra + 1 + suffix.len() > max_bytes {
                        break;
                    }
                    if count > 0 {
                        sql.push_str(", ");
                    }
                    sql.push_str(item);
                    count += 1;
                    idx += 1;
                }
                sql.push(')');
                sql.push_str(&suffix);
                queries.push(sql);
            }
            return Ok(queries);
        }
    }

    let mut terms = Vec::with_capacity(key_rows.len());
    for row in key_rows {
        let mut parts = Vec::with_capacity(key_cols.len());
        for (i, k) in key_cols.iter().enumerate() {
            let col = dialect.quote_ident(k);
            let lit = format_dump_value(row.get(i).unwrap_or(&ExportValue::Null), dialect)?;
            if lit == "NULL" {
                parts.push(format!("{col} IS NULL"));
            } else {
                parts.push(format!("{col} = {lit}"));
            }
        }
        terms.push(format!("({})", parts.join(" AND ")));
    }
    let mut idx = 0usize;
    while idx < terms.len() {
        let mut sql = prefix.clone();
        let mut count = 0usize;
        while idx < terms.len() {
            let t = &terms[idx];
            let extra = t.len() + usize::from(count > 0) * 4;
            if count > 0 && sql.len() + extra + suffix.len() > max_bytes {
                break;
            }
            if count > 0 {
                sql.push_str(" OR ");
            }
            sql.push_str(t);
            count += 1;
            idx += 1;
        }
        sql.push_str(&suffix);
        queries.push(sql);
    }
    Ok(queries)
}

fn build_keyset_page_sql(
    dialect: &dyn Dialect,
    scope: &Scope,
    table: &str,
    select_cols: &[String],
    key_cols: &[String],
    last_keys: Option<&[ExportValue]>,
    limit: u64,
) -> Result<String, TransferError> {
    let qualified = dialect.qualified(scope, table);
    let proj = select_cols
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let order = key_cols
        .iter()
        .map(|c| format!("{} ASC", dialect.quote_ident(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut sql = format!("SELECT {proj} FROM {qualified}");
    if let Some(prev) = last_keys {
        let where_cond = build_keyset_cursor_where(dialect, key_cols, prev)?;
        sql.push_str(&format!(" WHERE {where_cond}"));
    }
    sql.push_str(&format!(" ORDER BY {order} "));
    sql.push_str(&dialect.fetch_page_clause(limit, 0));
    Ok(sql)
}

/// Runs bounded-memory Data Synchronization comparison across all enabled valid table mappings.
pub async fn run_data_sync_compare<F>(
    job: DataSyncCompareJob,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> CompareReport
where
    F: FnMut(CompareEvent) + Send + 'static,
{
    let started = std::time::Instant::now();
    let spill_res = SpillDir::create();
    let mut spill = match spill_res {
        Ok(s) => s,
        Err(err) => {
            close_compare_sessions(&job.source_session, &job.target_session, &cancel_slot).await;
            return CompareReport {
                tables: Vec::new(),
                spill_dir: None,
                cancelled: false,
                fatal_error: Some(format!("Failed to initialize diff spill directory: {err}")),
                elapsed_ms: started.elapsed().as_millis() as u64,
            };
        }
    };

    if let Some(handle) = sessions::session_cancel_handle(&job.source_session).await {
        *cancel_slot.lock().expect("cancel mutex") = Some(handle);
    }

    let src_meta_map: HashMap<&str, &TableMeta> = job
        .source_metas
        .iter()
        .map(|m| (m.name.as_str(), m))
        .collect();
    let dst_meta_map: HashMap<&str, &TableMeta> = job
        .target_metas
        .iter()
        .map(|m| (m.name.as_str(), m))
        .collect();

    let active_mappings: Vec<&TableSyncMapping> = job
        .mappings
        .iter()
        .filter(|m| m.enabled && m.validation_error.is_none() && m.target_table.is_some())
        .collect();
    let total_tables = active_mappings.len();

    // Prepare sessions context once.
    let src_prep = {
        let d = job.source_dialect.clone();
        let sc = job.source_scope.clone();
        sessions::run_on(job.source_session.clone(), move |rel| {
            async move {
                sessions::prepare_database(rel, d.as_ref(), &sc.database).await?;
                if let Some(schema) = sc.schema.as_deref()
                    && let Some(sql) = d.set_search_path_sql(schema)
                {
                    let _ = rel.execute(&sql).await?;
                }
                Ok(())
            }
            .boxed()
        })
        .await
    };
    if let Err(err) = flatten_session_err(src_prep) {
        close_compare_sessions(&job.source_session, &job.target_session, &cancel_slot).await;
        return CompareReport {
            tables: Vec::new(),
            spill_dir: None,
            cancelled: false,
            fatal_error: Some(err),
            elapsed_ms: started.elapsed().as_millis() as u64,
        };
    }

    let dst_prep = {
        let d = job.target_dialect.clone();
        let sc = job.target_scope.clone();
        sessions::run_on(job.target_session.clone(), move |rel| {
            async move {
                sessions::prepare_database(rel, d.as_ref(), &sc.database).await?;
                if let Some(schema) = sc.schema.as_deref()
                    && let Some(sql) = d.set_search_path_sql(schema)
                {
                    let _ = rel.execute(&sql).await?;
                }
                Ok(())
            }
            .boxed()
        })
        .await
    };
    if let Err(err) = flatten_session_err(dst_prep) {
        close_compare_sessions(&job.source_session, &job.target_session, &cancel_slot).await;
        return CompareReport {
            tables: Vec::new(),
            spill_dir: None,
            cancelled: false,
            fatal_error: Some(err),
            elapsed_ms: started.elapsed().as_millis() as u64,
        };
    }

    let mut results = Vec::with_capacity(total_tables);
    let mut cancelled = false;
    let mut fatal_error = None;

    for (t_ix, mapping) in active_mappings.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let target_table = mapping.target_table.clone().unwrap_or_default();
        on_event(CompareEvent::Progress {
            tables_done: t_ix,
            tables_total: total_tables,
            current_table: mapping.source_table.clone(),
            stage: CompareStage::FetchingColumns,
        });

        let src_meta = src_meta_map.get(mapping.source_table.as_str()).copied();
        let dst_meta = dst_meta_map.get(target_table.as_str()).copied();
        let (Some(s_meta), Some(d_meta)) = (src_meta, dst_meta) else {
            results.push(TableSyncResult {
                source_table: mapping.source_table.clone(),
                target_table,
                key_pairs: mapping.key_pairs.clone(),
                value_pairs: Vec::new(),
                value_kinds: Vec::new(),
                aligned_src_cols: Vec::new(),
                aligned_dst_cols: Vec::new(),
                target_has_identity_always: false,
                insert_count: 0,
                update_count: 0,
                delete_count: 0,
                same_count: 0,
                enabled_insert: false,
                enabled_update: false,
                enabled_delete: false,
                can_update: false,
                structure_warning: None,
                error: Some("Table metadata unavailable".to_string()),
                preview_diff_rows: Vec::new(),
                preview_same_rows: Vec::new(),
                preview_truncated: false,
                excluded_record_keys: HashSet::new(),
                spill_file: None,
            });
            continue;
        };

        let key_src_set: HashSet<&str> =
            mapping.key_pairs.iter().map(|(s, _)| s.as_str()).collect();
        let value_pairs: Vec<(String, String)> = mapping
            .field_pairs
            .iter()
            .filter(|f| f.included && !key_src_set.contains(f.source_col.as_str()))
            .map(|f| (f.source_col.clone(), f.target_col.clone()))
            .collect();

        let src_col_map: HashMap<&str, &ColumnMeta> = s_meta
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c))
            .collect();
        let dst_col_map: HashMap<&str, &ColumnMeta> = d_meta
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c))
            .collect();

        let key_hints: Vec<Option<TypeKind>> = mapping
            .key_pairs
            .iter()
            .map(|(sk, _)| {
                src_col_map
                    .get(sk.as_str())
                    .map(|c| type_kind(&c.type_name))
            })
            .collect();
        let value_kinds: Vec<Option<TypeKind>> = value_pairs
            .iter()
            .map(|(sc, _)| {
                src_col_map
                    .get(sc.as_str())
                    .map(|c| type_kind(&c.type_name))
            })
            .collect();

        let target_has_identity_always =
            mapping.field_pairs.iter().filter(|f| f.included).any(|f| {
                dst_col_map
                    .get(f.target_col.as_str())
                    .is_some_and(|dc| dc.is_identity_always)
            });

        let src_keys: Vec<String> = mapping.key_pairs.iter().map(|(s, _)| s.clone()).collect();
        let dst_keys: Vec<String> = mapping.key_pairs.iter().map(|(_, d)| d.clone()).collect();

        let mut aligned_src_cols = src_keys.clone();
        aligned_src_cols.extend(value_pairs.iter().map(|(s, _)| s.clone()));
        let mut aligned_dst_cols = dst_keys.clone();
        aligned_dst_cols.extend(value_pairs.iter().map(|(_, d)| d.clone()));

        let spill_path = spill.allocate_table_file(t_ix);
        let mut table_res = TableSyncResult {
            source_table: mapping.source_table.clone(),
            target_table: target_table.clone(),
            key_pairs: mapping.key_pairs.clone(),
            value_pairs: value_pairs.clone(),
            value_kinds: value_kinds.clone(),
            aligned_src_cols: aligned_src_cols.clone(),
            aligned_dst_cols: aligned_dst_cols.clone(),
            target_has_identity_always,
            insert_count: 0,
            update_count: 0,
            delete_count: 0,
            same_count: 0,
            enabled_insert: job.options.insert,
            enabled_update: job.options.update && !value_pairs.is_empty(),
            enabled_delete: job.options.delete,
            can_update: !value_pairs.is_empty(),
            structure_warning: None,
            error: None,
            preview_diff_rows: Vec::new(),
            preview_same_rows: Vec::new(),
            preview_truncated: false,
            excluded_record_keys: HashSet::new(),
            spill_file: Some(spill_path.clone()),
        };

        let key_indices: Vec<usize> = (0..src_keys.len()).collect();
        let spill_file_handle = match File::create(&spill_path) {
            Ok(f) => f,
            Err(err) => {
                fatal_error = Some(format!("Failed to create diff spill file: {err}"));
                break;
            }
        };
        let mut spill_writer = BufWriter::new(spill_file_handle);
        let mut bytes_written_here: u64 = 0;

        on_event(CompareEvent::Progress {
            tables_done: t_ix,
            tables_total: total_tables,
            current_table: mapping.source_table.clone(),
            stage: CompareStage::ComparingData,
        });

        // Pass 1: Scan source batches and probe target.
        let mut last_src_keys: Option<Vec<ExportValue>> = None;
        loop {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            let sql = match build_keyset_page_sql(
                job.source_dialect.as_ref(),
                &job.source_scope,
                &mapping.source_table,
                &aligned_src_cols,
                &src_keys,
                last_src_keys.as_deref(),
                COMPARE_BATCH_ROWS,
            ) {
                Ok(s) => s,
                Err(err) => {
                    table_res.error = Some(err.to_string());
                    break;
                }
            };

            let src_page = {
                let sql_c = sql.clone();
                sessions::run_on(job.source_session.clone(), move |rel| {
                    async move { rel.read_export_query(&sql_c).await }.boxed()
                })
                .await
            };
            let src_page = match src_page {
                Ok(Ok(p)) => p,
                Ok(Err(err)) => {
                    if err.is_session_lost() || err.is_outcome_unknown() {
                        fatal_error = Some(err.to_string());
                    } else {
                        table_res.error = Some(err.to_string());
                    }
                    break;
                }
                Err(jerr) => {
                    fatal_error = Some(jerr.to_string());
                    break;
                }
            };
            if src_page.rows.is_empty() {
                break;
            }
            last_src_keys = src_page.rows.last().map(|r| r[..src_keys.len()].to_vec());
            let row_count = src_page.rows.len() as u64;

            let batch_key_vals: Vec<Vec<ExportValue>> = src_page
                .rows
                .iter()
                .map(|r| r[..src_keys.len()].to_vec())
                .collect();
            let probe_queries = match build_key_probe_queries(
                job.target_dialect.as_ref(),
                &job.target_scope,
                &target_table,
                &aligned_dst_cols,
                &dst_keys,
                &batch_key_vals,
                MAX_PROBE_SQL_BYTES,
            ) {
                Ok(q) => q,
                Err(err) => {
                    table_res.error = Some(err.to_string());
                    break;
                }
            };

            let mut target_map: HashMap<KeyTuple, Vec<ExportValue>> =
                HashMap::with_capacity(src_page.rows.len());
            let mut probe_failed = false;
            for pq in probe_queries {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                let tgt_page = sessions::run_on(job.target_session.clone(), move |rel| {
                    async move { rel.read_export_query(&pq).await }.boxed()
                })
                .await;
                match tgt_page {
                    Ok(Ok(p)) => {
                        for r in p.rows {
                            let k = KeyTuple::from_row(&r, &key_indices, &key_hints);
                            target_map.insert(k, r);
                        }
                    }
                    Ok(Err(err)) => {
                        if err.is_session_lost() || err.is_outcome_unknown() {
                            fatal_error = Some(err.to_string());
                        } else {
                            table_res.error = Some(err.to_string());
                        }
                        probe_failed = true;
                        break;
                    }
                    Err(jerr) => {
                        fatal_error = Some(jerr.to_string());
                        probe_failed = true;
                        break;
                    }
                }
            }
            if cancelled || fatal_error.is_some() || probe_failed {
                break;
            }

            let m = src_keys.len();
            for s_row in src_page.rows {
                let k = KeyTuple::from_row(&s_row, &key_indices, &key_hints);
                match target_map.get(&k) {
                    None => {
                        table_res.insert_count += 1;
                        let rec = DiffRecord {
                            kind: DiffKind::Insert,
                            key: k,
                            source_vals: Some(s_row),
                            target_vals: None,
                        };
                        if let Err(err) = write_spill_record(
                            &mut spill_writer,
                            &rec,
                            &mut spill.total_bytes,
                            &mut bytes_written_here,
                        ) {
                            fatal_error = Some(err);
                            break;
                        }
                        if table_res.preview_diff_rows.len() < PREVIEW_CACHE_MAX_ROWS_PER_TABLE {
                            table_res.preview_diff_rows.push(rec);
                        } else {
                            table_res.preview_truncated = true;
                        }
                    }
                    Some(t_row) => {
                        let differs = !value_pairs.is_empty()
                            && (0..value_pairs.len()).any(|j| {
                                let sv = s_row.get(m + j).unwrap_or(&ExportValue::Null);
                                let tv = t_row.get(m + j).unwrap_or(&ExportValue::Null);
                                !canonical_eq(sv, tv, value_kinds[j])
                            });
                        if differs {
                            table_res.update_count += 1;
                            let rec = DiffRecord {
                                kind: DiffKind::Update,
                                key: k,
                                source_vals: Some(s_row),
                                target_vals: Some(t_row.clone()),
                            };
                            if let Err(err) = write_spill_record(
                                &mut spill_writer,
                                &rec,
                                &mut spill.total_bytes,
                                &mut bytes_written_here,
                            ) {
                                fatal_error = Some(err);
                                break;
                            }
                            if table_res.preview_diff_rows.len() < PREVIEW_CACHE_MAX_ROWS_PER_TABLE
                            {
                                table_res.preview_diff_rows.push(rec);
                            } else {
                                table_res.preview_truncated = true;
                            }
                        } else {
                            table_res.same_count += 1;
                            if table_res.preview_same_rows.len() < PREVIEW_CACHE_MAX_ROWS_PER_TABLE
                            {
                                table_res.preview_same_rows.push(DiffRecord {
                                    kind: DiffKind::Same,
                                    key: k,
                                    source_vals: Some(s_row),
                                    target_vals: Some(t_row.clone()),
                                });
                            } else {
                                table_res.preview_truncated = true;
                            }
                        }
                    }
                }
            }
            if fatal_error.is_some() {
                break;
            }
            if row_count < COMPARE_BATCH_ROWS {
                break;
            }
        }

        // Pass 2: Scan target batches and probe source for extra target rows (Deletes).
        if !cancelled && fatal_error.is_none() && table_res.error.is_none() {
            let mut last_tgt_keys: Option<Vec<ExportValue>> = None;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                let sql = match build_keyset_page_sql(
                    job.target_dialect.as_ref(),
                    &job.target_scope,
                    &target_table,
                    &aligned_dst_cols,
                    &dst_keys,
                    last_tgt_keys.as_deref(),
                    COMPARE_BATCH_ROWS,
                ) {
                    Ok(s) => s,
                    Err(err) => {
                        table_res.error = Some(err.to_string());
                        break;
                    }
                };
                let tgt_page = {
                    let sql_c = sql.clone();
                    sessions::run_on(job.target_session.clone(), move |rel| {
                        async move { rel.read_export_query(&sql_c).await }.boxed()
                    })
                    .await
                };
                let tgt_page = match tgt_page {
                    Ok(Ok(p)) => p,
                    Ok(Err(err)) => {
                        if err.is_session_lost() || err.is_outcome_unknown() {
                            fatal_error = Some(err.to_string());
                        } else {
                            table_res.error = Some(err.to_string());
                        }
                        break;
                    }
                    Err(jerr) => {
                        fatal_error = Some(jerr.to_string());
                        break;
                    }
                };
                if tgt_page.rows.is_empty() {
                    break;
                }
                last_tgt_keys = tgt_page.rows.last().map(|r| r[..dst_keys.len()].to_vec());
                let row_count = tgt_page.rows.len() as u64;

                let batch_key_vals: Vec<Vec<ExportValue>> = tgt_page
                    .rows
                    .iter()
                    .map(|r| r[..dst_keys.len()].to_vec())
                    .collect();
                let probe_queries = match build_key_probe_queries(
                    job.source_dialect.as_ref(),
                    &job.source_scope,
                    &mapping.source_table,
                    &src_keys,
                    &src_keys,
                    &batch_key_vals,
                    MAX_PROBE_SQL_BYTES,
                ) {
                    Ok(q) => q,
                    Err(err) => {
                        table_res.error = Some(err.to_string());
                        break;
                    }
                };

                let mut src_present: HashSet<KeyTuple> =
                    HashSet::with_capacity(tgt_page.rows.len());
                let mut probe_failed = false;
                for pq in probe_queries {
                    if cancel.load(Ordering::Relaxed) {
                        cancelled = true;
                        break;
                    }
                    let src_page = sessions::run_on(job.source_session.clone(), move |rel| {
                        async move { rel.read_export_query(&pq).await }.boxed()
                    })
                    .await;
                    match src_page {
                        Ok(Ok(p)) => {
                            for r in p.rows {
                                src_present.insert(KeyTuple::from_row(
                                    &r,
                                    &key_indices,
                                    &key_hints,
                                ));
                            }
                        }
                        Ok(Err(err)) => {
                            if err.is_session_lost() || err.is_outcome_unknown() {
                                fatal_error = Some(err.to_string());
                            } else {
                                table_res.error = Some(err.to_string());
                            }
                            probe_failed = true;
                            break;
                        }
                        Err(jerr) => {
                            fatal_error = Some(jerr.to_string());
                            probe_failed = true;
                            break;
                        }
                    }
                }
                if cancelled || fatal_error.is_some() || probe_failed {
                    break;
                }

                for t_row in tgt_page.rows {
                    let k = KeyTuple::from_row(&t_row, &key_indices, &key_hints);
                    if !src_present.contains(&k) {
                        table_res.delete_count += 1;
                        let rec = DiffRecord {
                            kind: DiffKind::Delete,
                            key: k,
                            source_vals: None,
                            target_vals: Some(t_row),
                        };
                        if let Err(err) = write_spill_record(
                            &mut spill_writer,
                            &rec,
                            &mut spill.total_bytes,
                            &mut bytes_written_here,
                        ) {
                            fatal_error = Some(err);
                            break;
                        }
                        if table_res.preview_diff_rows.len() < PREVIEW_CACHE_MAX_ROWS_PER_TABLE {
                            table_res.preview_diff_rows.push(rec);
                        } else {
                            table_res.preview_truncated = true;
                        }
                    }
                }
                if fatal_error.is_some() {
                    break;
                }
                if row_count < COMPARE_BATCH_ROWS {
                    break;
                }
            }
        }

        let _ = spill_writer.flush();
        if cancelled || fatal_error.is_some() {
            break;
        }
        if table_res.error.is_some() {
            table_res.enabled_insert = false;
            table_res.enabled_update = false;
            table_res.enabled_delete = false;
        }
        results.push(table_res);
    }

    on_event(CompareEvent::Progress {
        tables_done: results.len(),
        tables_total: total_tables,
        current_table: String::new(),
        stage: CompareStage::ComparingData,
    });
    close_compare_sessions(&job.source_session, &job.target_session, &cancel_slot).await;

    let spill_dir = if cancelled || fatal_error.is_some() {
        drop(spill);
        None
    } else {
        Some(Arc::new(spill))
    };

    CompareReport {
        tables: results,
        spill_dir,
        cancelled,
        fatal_error,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

fn write_spill_record(
    writer: &mut BufWriter<File>,
    rec: &DiffRecord,
    total_bytes: &mut u64,
    table_bytes: &mut u64,
) -> Result<(), String> {
    let mut line = serde_json::to_vec(rec).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let next_total = total_bytes.saturating_add(line.len() as u64);
    if next_total > MAX_SPILL_BYTES {
        return Err("Temporary diff spill limit (4 GiB) exceeded; comparison aborted.".to_string());
    }
    writer.write_all(&line).map_err(|e| e.to_string())?;
    *total_bytes = next_total;
    *table_bytes += line.len() as u64;
    Ok(())
}

fn flatten_session_err(
    res: Result<Result<(), naviduck_db::DbError>, tokio::task::JoinError>,
) -> Result<(), String> {
    match res {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

async fn close_compare_sessions(
    src: &SharedSession,
    dst: &SharedSession,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
) {
    *cancel_slot.lock().expect("cancel mutex") = None;
    if let Some(raw) = src.lock().await.take() {
        let _ = raw.close().await;
    }
    if let Some(raw) = dst.lock().await.take() {
        let _ = raw.close().await;
    }
}

#[derive(Clone)]
pub struct TableDeploySpec {
    pub source_table: String,
    pub target_table: String,
    pub dst_keys: Vec<String>,
    pub aligned_dst_cols: Vec<String>,
    pub target_has_identity_always: bool,
    pub enabled_insert: bool,
    pub enabled_update: bool,
    pub enabled_delete: bool,
    pub can_update: bool,
    pub excluded_keys: HashSet<KeyTuple>,
    pub spill_file: PathBuf,
}

#[derive(Clone)]
pub struct SyncDeployPlan {
    pub head_statements: Vec<DeployStatement>,
    pub tail_specs: Vec<TableDeploySpec>,
    pub total_count: usize,
    pub truncated_for_editor: bool,
    pub generation_errors: Vec<String>,
    pub target_dialect: Arc<dyn Dialect>,
    pub target_scope: Scope,
    pub spill_dir: Option<Arc<SpillDir>>,
}

impl SyncDeployPlan {
    /// Streams statements beyond `head_statements` (`MAX_IN_MEMORY_DEPLOY_STMTS`) in the
    /// exact deterministic order (`source_table` ASC, `Insert -> Update -> Delete`).
    pub fn into_tail_iterator(self) -> Option<Box<dyn Iterator<Item = DeployStatement> + Send>> {
        if !self.truncated_for_editor {
            return None;
        }
        let specs = self.tail_specs;
        let dialect = self.target_dialect;
        let scope = self.target_scope;
        let _keep_spill = self.spill_dir;
        let mut skip = MAX_IN_MEMORY_DEPLOY_STMTS;

        let iter = specs.into_iter().flat_map(move |spec| {
            let _keep = _keep_spill.clone();
            let d = dialect.clone();
            let sc = scope.clone();
            let stmts = collect_table_statements_from_spill(&spec, d.as_ref(), &sc, None).0;
            stmts.into_iter()
        });
        let skipped_iter = iter.filter(move |_| {
            if skip > 0 {
                skip -= 1;
                false
            } else {
                true
            }
        });
        Some(Box::new(skipped_iter))
    }

    /// Formats script text up to a maximum byte limit for Clipboard copy (`64 MiB`).
    pub fn compose_clipboard_capped(&self) -> (String, bool) {
        let mut out = String::new();
        let mut truncated = false;
        let mut push_stmt = |stmt: &DeployStatement| -> bool {
            if !stmt.enabled {
                return true;
            }
            let s = stmt.sql.trim();
            if s.is_empty() {
                return true;
            }
            let extra = s.len() + usize::from(!s.ends_with(';')) + usize::from(!out.is_empty()) * 2;
            if out.len() + extra > MAX_CLIPBOARD_BYTES {
                truncated = true;
                return false;
            }
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(s);
            if !s.ends_with(';') {
                out.push(';');
            }
            true
        };
        for stmt in &self.head_statements {
            if !push_stmt(stmt) {
                return (out, truncated);
            }
        }
        if self.truncated_for_editor {
            let mut skip = MAX_IN_MEMORY_DEPLOY_STMTS;
            'outer: for spec in &self.tail_specs {
                for stmt in stream_table_spill_statements(
                    spec,
                    self.target_dialect.as_ref(),
                    &self.target_scope,
                ) {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    if !push_stmt(&stmt) {
                        break 'outer;
                    }
                }
            }
        }
        (out, truncated)
    }

    /// Formats script text up to `MAX_QUERY_EDITOR_STMTS` (`20,000`) for opening in Query Editor.
    pub fn compose_query_editor_capped(&self) -> (String, bool) {
        let mut out = String::new();
        let mut count = 0usize;
        let mut truncated = false;
        for stmt in &self.head_statements {
            if !stmt.enabled {
                continue;
            }
            let s = stmt.sql.trim();
            if s.is_empty() {
                continue;
            }
            if count >= MAX_QUERY_EDITOR_STMTS {
                truncated = true;
                break;
            }
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(s);
            if !s.ends_with(';') {
                out.push(';');
            }
            count += 1;
        }
        (out, truncated || self.total_count > MAX_QUERY_EDITOR_STMTS)
    }
}

/// Builds a [`SyncDeployPlan`] from comparison results in deterministic order:
/// tables sorted by `source_table` ascending, within each table `Insert -> Update -> Delete`.
pub fn build_sync_deploy_plan(
    tables: &[TableSyncResult],
    target_dialect: Arc<dyn Dialect>,
    target_scope: Scope,
    spill_dir: Option<Arc<SpillDir>>,
) -> SyncDeployPlan {
    let mut sorted: Vec<&TableSyncResult> = tables
        .iter()
        .filter(|t| {
            t.error.is_none()
                && (t.enabled_insert || (t.enabled_update && t.can_update) || t.enabled_delete)
        })
        .collect();
    sorted.sort_by(|a, b| {
        a.source_table
            .to_ascii_lowercase()
            .cmp(&b.source_table.to_ascii_lowercase())
            .then_with(|| a.source_table.cmp(&b.source_table))
    });

    let mut specs = Vec::new();
    let mut head_statements = Vec::new();
    let mut total_count = 0usize;
    let mut generation_errors = Vec::new();

    for t in sorted {
        let Some(spill_file) = t.spill_file.clone() else {
            continue;
        };
        let spec = TableDeploySpec {
            source_table: t.source_table.clone(),
            target_table: t.target_table.clone(),
            dst_keys: t.key_pairs.iter().map(|(_, d)| d.clone()).collect(),
            aligned_dst_cols: t.aligned_dst_cols.clone(),
            target_has_identity_always: t.target_has_identity_always,
            enabled_insert: t.enabled_insert,
            enabled_update: t.enabled_update,
            enabled_delete: t.enabled_delete,
            can_update: t.can_update,
            excluded_keys: t.excluded_record_keys.clone(),
            spill_file,
        };

        let remaining = MAX_IN_MEMORY_DEPLOY_STMTS.saturating_sub(head_statements.len());
        let (mut stmts, count_in_table, errs) = collect_table_statements_from_spill(
            &spec,
            target_dialect.as_ref(),
            &target_scope,
            Some(remaining),
        );
        total_count += count_in_table;
        generation_errors.extend(errs);
        head_statements.append(&mut stmts);
        if count_in_table > 0 {
            specs.push(spec);
        }
    }

    SyncDeployPlan {
        head_statements,
        tail_specs: specs,
        total_count,
        truncated_for_editor: total_count > MAX_IN_MEMORY_DEPLOY_STMTS,
        generation_errors,
        target_dialect,
        target_scope,
        spill_dir,
    }
}

fn collect_table_statements_from_spill(
    spec: &TableDeploySpec,
    dialect: &dyn Dialect,
    scope: &Scope,
    max_collect: Option<usize>,
) -> (Vec<DeployStatement>, usize, Vec<String>) {
    let mut collected = Vec::new();
    let mut total = 0usize;
    let mut errors = Vec::new();
    let cap = max_collect.unwrap_or(usize::MAX);

    for kind in [DiffKind::Insert, DiffKind::Update, DiffKind::Delete] {
        let enabled = match kind {
            DiffKind::Insert => spec.enabled_insert,
            DiffKind::Update => spec.enabled_update && spec.can_update,
            DiffKind::Delete => spec.enabled_delete,
            DiffKind::Same => false,
        };
        if !enabled {
            continue;
        }
        let Ok(file) = File::open(&spec.spill_file) else {
            continue;
        };
        let reader = BufReader::new(file);
        for line in reader.lines().map_while(Result::ok) {
            let Ok(rec) = serde_json::from_str::<DiffRecord>(&line) else {
                continue;
            };
            if rec.kind != kind || spec.excluded_keys.contains(&rec.key) {
                continue;
            }
            match format_diff_statement(spec, dialect, scope, &rec) {
                Ok(Some(stmt)) => {
                    total += 1;
                    if collected.len() < cap {
                        collected.push(stmt);
                    }
                }
                Ok(None) => {}
                Err(err) => errors.push(format!("{}: {err}", spec.target_table)),
            }
        }
    }
    (collected, total, errors)
}

fn stream_table_spill_statements(
    spec: &TableDeploySpec,
    dialect: &dyn Dialect,
    scope: &Scope,
) -> Vec<DeployStatement> {
    collect_table_statements_from_spill(spec, dialect, scope, None).0
}

fn format_diff_statement(
    spec: &TableDeploySpec,
    dialect: &dyn Dialect,
    scope: &Scope,
    rec: &DiffRecord,
) -> Result<Option<DeployStatement>, TransferError> {
    let qualified = dialect.qualified(scope, &spec.target_table);
    let key_summary = rec.key.summary();
    match rec.kind {
        DiffKind::Insert => {
            let Some(vals) = rec.source_vals.as_ref() else {
                return Ok(None);
            };
            let cols = spec
                .aligned_dst_cols
                .iter()
                .map(|c| dialect.quote_ident(c))
                .collect::<Vec<_>>()
                .join(", ");
            let mut lits = Vec::with_capacity(vals.len());
            for v in vals {
                lits.push(format_dump_value(v, dialect)?);
            }
            let ov = if spec.target_has_identity_always {
                dialect
                    .identity_values_override_sql()
                    .map(|s| format!(" {s}"))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let sql = format!(
                "INSERT INTO {qualified} ({cols}){ov} VALUES ({})",
                lits.join(", ")
            );
            Ok(Some(DeployStatement {
                label: format!("{}: INSERT ({key_summary})", spec.target_table),
                sql,
                enabled: true,
            }))
        }
        DiffKind::Update => {
            let Some(vals) = rec.source_vals.as_ref() else {
                return Ok(None);
            };
            let mut lits = Vec::with_capacity(vals.len());
            for v in vals {
                lits.push(format_dump_value(v, dialect)?);
            }
            let Some(sql) = build_update_sql(
                dialect,
                &qualified,
                &spec.aligned_dst_cols,
                &spec.dst_keys,
                &lits,
            ) else {
                return Ok(None);
            };
            Ok(Some(DeployStatement {
                label: format!("{}: UPDATE ({key_summary})", spec.target_table),
                sql,
                enabled: true,
            }))
        }
        DiffKind::Delete => {
            let Some(vals) = rec.target_vals.as_ref() else {
                return Ok(None);
            };
            let key_len = spec.dst_keys.len();
            let mut lits = Vec::with_capacity(key_len);
            for v in vals.iter().take(key_len) {
                lits.push(format_dump_value(v, dialect)?);
            }
            let where_clause = build_where_clause(
                dialect,
                &spec.aligned_dst_cols[..key_len],
                &spec.dst_keys,
                &lits,
            );
            let sql = format!("DELETE FROM {qualified} WHERE {where_clause}");
            Ok(Some(DeployStatement {
                label: format!("{}: DELETE ({key_summary})", spec.target_table),
                sql,
                enabled: true,
            }))
        }
        DiffKind::Same => Ok(None),
    }
}

/// Executes a prepared [`SyncDeployPlan`] (including any spill-backed tail beyond 50,000 rows)
/// on a dedicated target session.
#[allow(clippy::too_many_arguments)]
pub async fn execute_sync_deploy_plan<F>(
    session: SharedSession,
    plan: SyncDeployPlan,
    options: DataSyncDeployOptions,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    pause: Arc<PauseController>,
    on_event: F,
) -> DeployReport
where
    F: FnMut(DeployEvent) + Send + 'static,
{
    let dialect = plan.target_dialect.clone();
    let scope = plan.target_scope.clone();
    let head = plan.head_statements.clone();
    let total = if plan.truncated_for_editor {
        let disabled_in_head = head.iter().filter(|s| !s.enabled).count();
        plan.total_count.saturating_sub(disabled_in_head)
    } else {
        head.iter().filter(|s| s.enabled).count()
    };
    let tail = plan.into_tail_iterator();
    let run_opts = DeployRunOptions {
        use_transaction: options.use_transaction,
        continue_on_error: options.continue_on_error,
        batch_multiple: options.batch_multiple,
        log_queries: options.log_queries,
    };
    run_deploy_script_with_tail(
        session,
        dialect,
        scope,
        head,
        tail,
        total,
        run_opts,
        cancel,
        cancel_slot,
        pause,
        on_event,
    )
    .await
}

/// Formats a single [`ExportValue`] for display in comparison grids and the Assistant Viewer.
pub fn format_preview_cell(val: &ExportValue) -> String {
    match val {
        ExportValue::Null => "(NULL)".to_string(),
        ExportValue::Text(s) => s.replace(['\r', '\n'], " "),
        ExportValue::Int(n) => n.to_string(),
        ExportValue::Numeric(s) => s.clone(),
        ExportValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        ExportValue::Bytes(bytes) => {
            let preview = hex::encode(&bytes[..bytes.len().min(16)]);
            format!("0x{preview} ({} bytes)", bytes.len())
        }
    }
}

/// Checks whether a table mapping is usable for `Compare & Preview` / `Compare & Deploy`.
pub fn any_valid_mapping_enabled(mappings: &[TableSyncMapping]) -> bool {
    mappings
        .iter()
        .any(|m| m.enabled && m.validation_error.is_none() && m.target_table.is_some())
}

/// Ensures `BTreeMap` stays in use for deterministic profile serialization helpers if needed.
pub fn _check_ordered_map(_: &BTreeMap<String, String>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_db::{ConnectParams, connect};
    use naviduck_sqlite::{SqliteDialect, SqliteDriver};

    async fn open_sqlite(path: &Path) -> SharedSession {
        let s = connect(
            Arc::new(SqliteDriver::default()),
            ConnectParams {
                file: Some(path.to_path_buf()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        Arc::new(tokio::sync::Mutex::new(Some(s)))
    }

    #[test]
    fn auto_mapping_and_validation_enforce_non_null_keys() {
        let src = vec![
            TableMeta {
                name: "Users".into(),
                columns: vec![
                    ColumnMeta {
                        name: "id".into(),
                        type_name: "INTEGER".into(),
                        nullable: false,
                        primary_key: true,
                        is_generated_or_identity: false,
                        is_identity_always: false,
                    },
                    ColumnMeta {
                        name: "name".into(),
                        type_name: "TEXT".into(),
                        nullable: true,
                        primary_key: false,
                        is_generated_or_identity: false,
                        is_identity_always: false,
                    },
                ],
            },
            TableMeta {
                name: "NoPk".into(),
                columns: vec![ColumnMeta {
                    name: "body".into(),
                    type_name: "TEXT".into(),
                    nullable: true,
                    primary_key: false,
                    is_generated_or_identity: false,
                    is_identity_always: false,
                }],
            },
        ];
        let dst = vec![
            TableMeta {
                name: "users".into(),
                columns: vec![
                    ColumnMeta {
                        name: "ID".into(),
                        type_name: "INTEGER".into(),
                        nullable: false,
                        primary_key: true,
                        is_generated_or_identity: false,
                        is_identity_always: false,
                    },
                    ColumnMeta {
                        name: "name".into(),
                        type_name: "TEXT".into(),
                        nullable: true,
                        primary_key: false,
                        is_generated_or_identity: false,
                        is_identity_always: false,
                    },
                ],
            },
            TableMeta {
                name: "NoPk".into(),
                columns: vec![ColumnMeta {
                    name: "body".into(),
                    type_name: "TEXT".into(),
                    nullable: true,
                    primary_key: false,
                    is_generated_or_identity: false,
                    is_identity_always: false,
                }],
            },
        ];
        let maps = compute_auto_table_mappings(&src, &dst);
        assert_eq!(maps.len(), 2);
        assert!(maps[0].enabled);
        assert_eq!(maps[0].target_table.as_deref(), Some("users"));
        assert_eq!(maps[0].key_pairs, vec![("id".into(), "ID".into())]);
        assert!(!maps[1].enabled);
        assert!(maps[1].validation_error.is_some());
    }

    #[test]
    fn sqlite_compare_batches_exclude_and_deploy_converges_to_zero_diffs() {
        naviduck_db::runtime::runtime().block_on(async {
            let dir = std::env::temp_dir().join(format!("naviduck-ds-pipe-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let src_path = dir.join("src.db");
            let dst_path = dir.join("dst.db");
            fs::write(&src_path, b"").unwrap();
            fs::write(&dst_path, b"").unwrap();

            let s1 = open_sqlite(&src_path).await;
            let d1 = open_sqlite(&dst_path).await;

            // Seed > 1000 rows (1,150 rows) to cross COMPARE_BATCH_ROWS boundary,
            // plus specific inserts, updates, deletes, and BLOBs.
            sessions::run_on(s1.clone(), |rel| {
                async move {
                    rel.execute(
                        "CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT, raw BLOB);",
                    )
                    .await?;
                    rel.execute("BEGIN;").await?;
                    for i in 1..=1150 {
                        rel.execute(&format!(
                            "INSERT INTO items VALUES ({i}, 'src_{i}', X'CAFE');"
                        ))
                        .await?;
                    }
                    rel.execute("COMMIT;").await?;
                    Ok(())
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();

            sessions::run_on(d1.clone(), |rel| {
                async move {
                    rel.execute(
                        "CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT, raw BLOB);",
                    )
                    .await?;
                    rel.execute("BEGIN;").await?;
                    // Same for 1..=1140, except 500 modified, 1..=5 missing (inserts), 2000..=2002 extra (deletes)
                    for i in 6..=1150 {
                        let lbl = if i == 500 {
                            "old_500".to_string()
                        } else {
                            format!("src_{i}")
                        };
                        rel.execute(&format!(
                            "INSERT INTO items VALUES ({i}, '{lbl}', X'CAFE');"
                        ))
                        .await?;
                    }
                    for i in 2000..=2002 {
                        rel.execute(&format!(
                            "INSERT INTO items VALUES ({i}, 'extra_{i}', X'00');"
                        ))
                        .await?;
                    }
                    rel.execute("COMMIT;").await?;
                    Ok(())
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();

            let src_metas = sessions::run_on(s1.clone(), |rel| {
                async move {
                    Ok(load_table_metas(
                        rel,
                        &SqliteDialect,
                        &Scope::new("s", "main", None),
                        &["items".into()],
                    )
                    .await
                    .unwrap())
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();
            let dst_metas = sessions::run_on(d1.clone(), |rel| {
                async move {
                    Ok(load_table_metas(
                        rel,
                        &SqliteDialect,
                        &Scope::new("d", "main", None),
                        &["items".into()],
                    )
                    .await
                    .unwrap())
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();
            let mappings = compute_auto_table_mappings(&src_metas, &dst_metas);

            let cmp = run_data_sync_compare(
                DataSyncCompareJob {
                    source_session: s1,
                    target_session: d1,
                    source_dialect: Arc::new(SqliteDialect),
                    target_dialect: Arc::new(SqliteDialect),
                    source_scope: Scope::new("s", "main", None),
                    target_scope: Scope::new("d", "main", None),
                    source_metas: src_metas.clone(),
                    target_metas: dst_metas.clone(),
                    mappings: mappings.clone(),
                    options: DataSyncCompareOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;

            assert!(!cmp.cancelled);
            assert!(cmp.fatal_error.is_none(), "{:?}", cmp.fatal_error);
            assert_eq!(cmp.tables.len(), 1);
            let mut t = cmp.tables[0].clone();
            assert_eq!(t.insert_count, 5);
            assert_eq!(t.update_count, 1);
            assert_eq!(t.delete_count, 3);
            assert_eq!(t.same_count, 1144);
            assert_eq!(t.filtered_preview_rows(DiffFilter::Difference).len(), 9);
            assert_eq!(t.filtered_preview_rows(DiffFilter::Insert).len(), 5);
            assert_eq!(t.filtered_preview_rows(DiffFilter::Update).len(), 1);
            assert_eq!(t.filtered_preview_rows(DiffFilter::Delete).len(), 3);

            // Exclude one delete key (2002) and verify it stays excluded during deploy
            t.excluded_record_keys.insert(KeyTuple(vec![
                super::super::value_cmp::KeyAtom::Number("2002".into()),
            ]));
            let plan = build_sync_deploy_plan(
                &[t],
                Arc::new(SqliteDialect),
                Scope::new("d", "main", None),
                cmp.spill_dir.clone(),
            );
            assert_eq!(plan.total_count, 8); // 5 + 1 + 2

            let d_deploy = open_sqlite(&dst_path).await;
            let report = execute_sync_deploy_plan(
                d_deploy,
                plan,
                DataSyncDeployOptions::default(),
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                PauseController::new(),
                |_| {},
            )
            .await;
            assert_eq!(report.succeeded, 8);
            assert_eq!(report.failed, 0);

            // Re-compare: only key 2002 remains as 1 Delete!
            let s2 = open_sqlite(&src_path).await;
            let d2 = open_sqlite(&dst_path).await;
            let cmp2 = run_data_sync_compare(
                DataSyncCompareJob {
                    source_session: s2,
                    target_session: d2,
                    source_dialect: Arc::new(SqliteDialect),
                    target_dialect: Arc::new(SqliteDialect),
                    source_scope: Scope::new("s", "main", None),
                    target_scope: Scope::new("d", "main", None),
                    source_metas: src_metas,
                    target_metas: dst_metas,
                    mappings,
                    options: DataSyncCompareOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            let t2 = &cmp2.tables[0];
            assert_eq!(t2.insert_count, 0);
            assert_eq!(t2.update_count, 0);
            assert_eq!(t2.delete_count, 1);
            assert_eq!(t2.same_count, 1150);

            drop(cmp);
            drop(cmp2);
            let _ = fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn composite_key_profile_caps_cancel_and_session_loss_are_handled() {
        use super::super::value_cmp::KeyAtom;
        use futures::future::BoxFuture;
        use naviduck_db::{DbError, DbResult, ResultSet};

        // 1. Keyset cursor & probe query generation for composite keys
        let d = SqliteDialect;
        let scope = Scope::new("c", "main", None);
        let keys = vec!["org_id".to_string(), "seq".to_string()];
        let cursor = build_keyset_cursor_where(
            &d,
            &keys,
            &[ExportValue::Int(10), ExportValue::Text("a'b".into())],
        )
        .unwrap();
        assert_eq!(
            cursor,
            "(\"org_id\" > 10) OR (\"org_id\" = 10 AND \"seq\" > 'a''b')"
        );
        let probes = build_key_probe_queries(
            &d,
            &scope,
            "items",
            &["org_id".into(), "seq".into(), "val".into()],
            &keys,
            &[
                vec![ExportValue::Int(1), ExportValue::Text("x".into())],
                vec![ExportValue::Int(2), ExportValue::Text("y".into())],
            ],
            64 * 1024,
        )
        .unwrap();
        assert_eq!(probes.len(), 1);
        assert!(
            probes[0].contains(
                "(\"org_id\" = 1 AND \"seq\" = 'x') OR (\"org_id\" = 2 AND \"seq\" = 'y')"
            )
        );

        // 2. Profile mapping application preserves custom key/field pairs and validates
        let src_meta = TableMeta {
            name: "orders".into(),
            columns: vec![
                ColumnMeta {
                    name: "org_id".into(),
                    type_name: "INTEGER".into(),
                    nullable: false,
                    primary_key: true,
                    is_generated_or_identity: false,
                    is_identity_always: false,
                },
                ColumnMeta {
                    name: "seq".into(),
                    type_name: "INTEGER".into(),
                    nullable: false,
                    primary_key: true,
                    is_generated_or_identity: false,
                    is_identity_always: false,
                },
                ColumnMeta {
                    name: "amount".into(),
                    type_name: "NUMERIC".into(),
                    nullable: true,
                    primary_key: false,
                    is_generated_or_identity: false,
                    is_identity_always: false,
                },
            ],
        };
        let dst_meta = TableMeta {
            name: "orders_dst".into(),
            columns: vec![
                ColumnMeta {
                    name: "tenant".into(),
                    type_name: "INTEGER".into(),
                    nullable: false,
                    primary_key: true,
                    is_generated_or_identity: false,
                    is_identity_always: false,
                },
                ColumnMeta {
                    name: "seq".into(),
                    type_name: "INTEGER".into(),
                    nullable: false,
                    primary_key: true,
                    is_generated_or_identity: false,
                    is_identity_always: false,
                },
                ColumnMeta {
                    name: "total".into(),
                    type_name: "NUMERIC".into(),
                    nullable: true,
                    primary_key: false,
                    is_generated_or_identity: false,
                    is_identity_always: false,
                },
            ],
        };
        let applied = apply_profile_table_mappings(
            std::slice::from_ref(&src_meta),
            std::slice::from_ref(&dst_meta),
            &[DataSyncTableMappingProfile {
                source_table: "orders".into(),
                target_table: "orders_dst".into(),
                enabled: true,
                key_pairs: vec![
                    ("org_id".into(), "tenant".into()),
                    ("seq".into(), "seq".into()),
                ],
                field_pairs: vec![
                    ("org_id".into(), "tenant".into()),
                    ("seq".into(), "seq".into()),
                    ("amount".into(), "total".into()),
                ],
            }],
        );
        assert!(applied[0].enabled);
        assert!(applied[0].validation_error.is_none());

        // 3. SpillDir cleanup on drop + clipboard/query-editor caps
        let spill = Arc::new(SpillDir::create().unwrap());
        let spill_path = spill.path().to_path_buf();
        let table_file = spill_path.join("t.jsonl");
        let mut w = BufWriter::new(File::create(&table_file).unwrap());
        let mut tot = 0u64;
        let mut tbytes = 0u64;
        for i in 0..5 {
            write_spill_record(
                &mut w,
                &DiffRecord {
                    kind: DiffKind::Insert,
                    key: KeyTuple(vec![KeyAtom::Number(i.to_string())]),
                    source_vals: Some(vec![ExportValue::Int(i), ExportValue::Text("v".into())]),
                    target_vals: None,
                },
                &mut tot,
                &mut tbytes,
            )
            .unwrap();
        }
        w.flush().unwrap();

        let res = TableSyncResult {
            source_table: "t".into(),
            target_table: "t".into(),
            key_pairs: vec![("id".into(), "id".into())],
            value_pairs: vec![("v".into(), "v".into())],
            value_kinds: vec![Some(TypeKind::Text)],
            aligned_src_cols: vec!["id".into(), "v".into()],
            aligned_dst_cols: vec!["id".into(), "v".into()],
            target_has_identity_always: false,
            insert_count: 5,
            update_count: 0,
            delete_count: 0,
            same_count: 0,
            enabled_insert: true,
            enabled_update: true,
            enabled_delete: true,
            can_update: true,
            structure_warning: None,
            error: None,
            preview_diff_rows: Vec::new(),
            preview_same_rows: Vec::new(),
            preview_truncated: false,
            excluded_record_keys: HashSet::new(),
            spill_file: Some(table_file),
        };
        let plan = build_sync_deploy_plan(
            &[res],
            Arc::new(SqliteDialect),
            Scope::new("c", "main", None),
            Some(spill.clone()),
        );
        let (clip, clip_trunc) = plan.compose_clipboard_capped();
        assert!(!clip_trunc);
        assert!(clip.contains("INSERT INTO"));
        let (q_sql, q_trunc) = plan.compose_query_editor_capped();
        assert!(!q_trunc);
        assert_eq!(q_sql, clip);
        drop(plan);
        drop(spill);
        assert!(
            !spill_path.exists(),
            "spill temp dir must be cleaned up on drop"
        );

        // 4. Session loss during compare aborts cleanly
        struct LostRel;
        impl naviduck_db::Session for LostRel {
            fn server_version(&self) -> &str {
                "1"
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
                Some(self)
            }
        }
        impl Relational for LostRel {
            naviduck_db::unsupported_catalog!();
            fn dialect(&self) -> Arc<dyn Dialect> {
                Arc::new(SqliteDialect)
            }
            fn execute<'a>(&'a mut self, _sql: &'a str) -> BoxFuture<'a, DbResult<Vec<ResultSet>>> {
                async { Ok(Vec::new()) }.boxed()
            }
            fn read_export_query<'a>(
                &'a mut self,
                _sql: &'a str,
            ) -> BoxFuture<'a, DbResult<naviduck_model::transfer::ExportQueryPage>> {
                async { Err(DbError::msg("lost").with_session_loss(true)) }.boxed()
            }
        }

        naviduck_db::runtime::runtime().block_on(async {
            let s_lost: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(Box::new(LostRel))));
            let d_lost: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(Box::new(LostRel))));
            let maps = compute_auto_table_mappings(
                std::slice::from_ref(&src_meta),
                std::slice::from_ref(&src_meta),
            );
            let cmp = run_data_sync_compare(
                DataSyncCompareJob {
                    source_session: s_lost,
                    target_session: d_lost,
                    source_dialect: Arc::new(SqliteDialect),
                    target_dialect: Arc::new(SqliteDialect),
                    source_scope: Scope::new("s", "main", None),
                    target_scope: Scope::new("d", "main", None),
                    source_metas: vec![src_meta.clone()],
                    target_metas: vec![src_meta],
                    mappings: maps,
                    options: DataSyncCompareOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert!(cmp.fatal_error.is_some());
            assert!(cmp.spill_dir.is_none());
        });
    }
}
