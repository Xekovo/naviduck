//! Live database Data Dictionary metadata loader and HTML generation pipeline
//! (`F-TOOL-004`, 81-data-dictionary.md §3).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, Relational};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    DataDictionaryWizardProfileData, DictionaryObjectSelection, DictionaryScopeSelection,
};
use naviduck_schema::dictionary::{
    DataDictionaryConfig, DictionaryBlock, DictionaryLabels, DictionaryRenderModel,
    DictionarySection, render_html, resolve_output_path, stable_fnv1a64, table_section_from_design,
    write_html_atomic,
};
use naviduck_schema::table_design;
use naviduck_sql::definition::{DefinitionKind, routine_definition_kind};
use naviduck_sql::dialect::Dialect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DictionaryObjectKind {
    Table,
    View,
    MaterializedView,
    Function,
    Procedure,
}

impl DictionaryObjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::View => "view",
            Self::MaterializedView => "materialized_view",
            Self::Function => "function",
            Self::Procedure => "procedure",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key {
            "view" => Self::View,
            "materialized_view" => Self::MaterializedView,
            "function" => Self::Function,
            "procedure" => Self::Procedure,
            _ => Self::Table,
        }
    }

    pub fn to_object_kind(self) -> ObjectKind {
        match self {
            Self::Table => ObjectKind::Table,
            Self::View => ObjectKind::View,
            Self::MaterializedView => ObjectKind::MaterializedView,
            Self::Function | Self::Procedure => ObjectKind::Function,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryScopeItem {
    pub connection_id: String,
    pub connection_name: String,
    pub database: String,
    pub schema: Option<String>,
}

impl DictionaryScopeItem {
    pub fn to_profile(&self) -> DictionaryScopeSelection {
        DictionaryScopeSelection {
            connection_id: self.connection_id.clone(),
            database: self.database.clone(),
            schema: self.schema.clone(),
        }
    }

    pub fn from_profile(sel: &DictionaryScopeSelection, conn_name: String) -> Self {
        Self {
            connection_id: sel.connection_id.clone(),
            connection_name: conn_name,
            database: sel.database.clone(),
            schema: sel.schema.clone(),
        }
    }

    /// Returns true if `self` covers `other` (exact match, server covering db/schema, or db covering schema).
    pub fn covers(&self, other: &Self) -> bool {
        if self.connection_id != other.connection_id {
            return false;
        }
        if self.database.is_empty() {
            return true;
        }
        if self.database != other.database {
            return false;
        }
        match (&self.schema, &other.schema) {
            (None, _) => true,
            (Some(a), Some(b)) => a == b,
            (Some(_), None) => false,
        }
    }

    pub fn covers_object(&self, obj: &DictionaryObjectItem) -> bool {
        if self.connection_id != obj.connection_id {
            return false;
        }
        if self.database.is_empty() {
            return true;
        }
        if self.database != obj.database {
            return false;
        }
        match (&self.schema, &obj.schema) {
            (None, _) => true,
            (Some(a), Some(b)) => a == b,
            (Some(_), None) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeAddOutcome {
    Added,
    Duplicate,
    CoveredByParent,
    MergedChildren(usize),
}

/// Inserts `item` into `list` while enforcing deduplication and parent/child scope subsumption:
/// - Exact duplicate -> no-op (`Duplicate`)
/// - Already covered by an existing broader scope -> no-op (`CoveredByParent`)
/// - New item is broader than existing items -> removes subsumed children and appends (`MergedChildren`)
pub fn add_scope_selection(
    list: &mut Vec<DictionaryScopeItem>,
    item: DictionaryScopeItem,
) -> ScopeAddOutcome {
    if list.iter().any(|existing| existing == &item) {
        return ScopeAddOutcome::Duplicate;
    }
    if list.iter().any(|existing| existing.covers(&item)) {
        return ScopeAddOutcome::CoveredByParent;
    }
    let before = list.len();
    list.retain(|existing| !item.covers(existing));
    let removed = before - list.len();
    list.push(item);
    if removed > 0 {
        ScopeAddOutcome::MergedChildren(removed)
    } else {
        ScopeAddOutcome::Added
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryObjectItem {
    pub connection_id: String,
    pub connection_name: String,
    pub database: String,
    pub schema: Option<String>,
    pub kind: DictionaryObjectKind,
    pub name: String,
    pub comment: String,
    pub sample_columns: Vec<String>,
    pub missing: bool,
    pub conn_missing: bool,
}

impl DictionaryObjectItem {
    pub fn identity_key(&self) -> String {
        format!(
            "{}\0{}\0{}\0{}\0{}",
            self.connection_id,
            self.database,
            self.schema.as_deref().unwrap_or(""),
            self.kind.as_str(),
            self.name
        )
    }

    pub fn scope(&self) -> Scope {
        Scope::new(
            self.connection_id.clone(),
            self.database.clone(),
            self.schema.clone(),
        )
    }

    pub fn scope_display(&self) -> String {
        match &self.schema {
            Some(sc) if !sc.is_empty() && !self.database.is_empty() => {
                format!("{}.{sc}", self.database)
            }
            Some(sc) if !sc.is_empty() => sc.clone(),
            _ => self.database.clone(),
        }
    }

    pub fn to_profile(&self) -> DictionaryObjectSelection {
        DictionaryObjectSelection {
            connection_id: self.connection_id.clone(),
            database: self.database.clone(),
            schema: self.schema.clone(),
            kind: self.kind.as_str().to_string(),
            name: self.name.clone(),
        }
    }

    pub fn from_profile(
        sel: &DictionaryObjectSelection,
        conn_name: String,
        conn_missing: bool,
    ) -> Self {
        Self {
            connection_id: sel.connection_id.clone(),
            connection_name: conn_name,
            database: sel.database.clone(),
            schema: sel.schema.clone(),
            kind: DictionaryObjectKind::from_key(&sel.kind),
            name: sel.name.clone(),
            comment: String::new(),
            sample_columns: Vec::new(),
            missing: false,
            conn_missing,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDir {
    Up,
    Down,
    Top,
    Bottom,
}

/// Reorders elements at `selected_indices` inside `list` and returns their updated indices.
pub fn reorder_selected_objects<T: Clone>(
    list: &mut Vec<T>,
    selected_indices: &[usize],
    dir: MoveDir,
) -> Vec<usize> {
    if list.is_empty() || selected_indices.is_empty() {
        return Vec::new();
    }
    let mut sel: Vec<usize> = selected_indices
        .iter()
        .copied()
        .filter(|&i| i < list.len())
        .collect();
    sel.sort_unstable();
    sel.dedup();
    if sel.is_empty() {
        return Vec::new();
    }

    match dir {
        MoveDir::Up => {
            let mut set: HashSet<usize> = sel.into_iter().collect();
            for i in 1..list.len() {
                if set.contains(&i) && !set.contains(&(i - 1)) {
                    list.swap(i, i - 1);
                    set.remove(&i);
                    set.insert(i - 1);
                }
            }
            let mut out: Vec<usize> = set.into_iter().collect();
            out.sort_unstable();
            out
        }
        MoveDir::Down => {
            let mut set: HashSet<usize> = sel.into_iter().collect();
            for i in (0..list.len().saturating_sub(1)).rev() {
                if set.contains(&i) && !set.contains(&(i + 1)) {
                    list.swap(i, i + 1);
                    set.remove(&i);
                    set.insert(i + 1);
                }
            }
            let mut out: Vec<usize> = set.into_iter().collect();
            out.sort_unstable();
            out
        }
        MoveDir::Top => {
            let set: HashSet<usize> = sel.iter().copied().collect();
            let mut moved = Vec::with_capacity(sel.len());
            let mut rest = Vec::with_capacity(list.len() - sel.len());
            for (idx, item) in list.drain(..).enumerate() {
                if set.contains(&idx) {
                    moved.push(item);
                } else {
                    rest.push(item);
                }
            }
            let moved_len = moved.len();
            list.extend(moved);
            list.extend(rest);
            (0..moved_len).collect()
        }
        MoveDir::Bottom => {
            let set: HashSet<usize> = sel.iter().copied().collect();
            let mut moved = Vec::with_capacity(sel.len());
            let mut rest = Vec::with_capacity(list.len() - sel.len());
            for (idx, item) in list.drain(..).enumerate() {
                if set.contains(&idx) {
                    moved.push(item);
                } else {
                    rest.push(item);
                }
            }
            let start = rest.len();
            let moved_len = moved.len();
            list.extend(rest);
            list.extend(moved);
            (start..start + moved_len).collect()
        }
    }
}

/// Filters `selected` after Step 1 scopes change, keeping items still covered by `scopes`
/// (along with any missing flags) and returning the number of dropped out-of-scope items.
pub fn reconcile_objects_with_scopes(
    selected: &mut Vec<DictionaryObjectItem>,
    scopes: &[DictionaryScopeItem],
) -> usize {
    let before = selected.len();
    selected.retain(|obj| scopes.iter().any(|s| s.covers_object(obj)));
    before - selected.len()
}

/// Loads candidate tables, views, materialized views (when supported), and routines for one scope.
pub async fn load_scope_candidates(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    conn_id: &str,
    conn_name: &str,
    scope: &Scope,
) -> naviduck_db::DbResult<Vec<DictionaryObjectItem>> {
    let supported = dialect.object_kinds();
    let mut out = Vec::new();

    for kind in [
        ObjectKind::Table,
        ObjectKind::View,
        ObjectKind::MaterializedView,
        ObjectKind::Function,
    ] {
        if !supported.contains(&kind) {
            continue;
        }
        let entries = rel.list_objects(scope, kind).await?;
        for obj in entries {
            if dialect.is_system_object(&obj.name) {
                continue;
            }
            let dict_kind = match kind {
                ObjectKind::Table => DictionaryObjectKind::Table,
                ObjectKind::View => DictionaryObjectKind::View,
                ObjectKind::MaterializedView => DictionaryObjectKind::MaterializedView,
                ObjectKind::Function => DictionaryObjectKind::Function,
                _ => continue,
            };
            out.push(DictionaryObjectItem {
                connection_id: conn_id.to_string(),
                connection_name: conn_name.to_string(),
                database: scope.database.clone(),
                schema: scope.schema.clone(),
                kind: dict_kind,
                name: obj.name,
                comment: obj.comment.unwrap_or_default(),
                sample_columns: Vec::new(),
                missing: false,
                conn_missing: false,
            });
        }
    }

    Ok(out)
}

/// Counts objects that will actually appear in the generated dictionary given `BodyConfig` filters.
pub fn count_renderable_objects(
    objects: &[DictionaryObjectItem],
    cfg: &DataDictionaryConfig,
) -> usize {
    objects
        .iter()
        .filter(|o| !o.missing && !o.conn_missing)
        .filter(|o| match o.kind {
            DictionaryObjectKind::Table => true,
            DictionaryObjectKind::View | DictionaryObjectKind::MaterializedView => {
                cfg.body.show_views
            }
            DictionaryObjectKind::Function | DictionaryObjectKind::Procedure => {
                cfg.body.show_routines
            }
        })
        .count()
}

/// Validates a loaded wizard profile against known connection IDs (`exists(conn_id)`).
pub fn profile_to_wizard_items(
    data: &DataDictionaryWizardProfileData,
    resolve_conn_name: impl Fn(&str) -> Option<String>,
) -> (Vec<DictionaryScopeItem>, Vec<DictionaryObjectItem>, usize) {
    let mut missing_conns = 0usize;
    let scopes = data
        .scopes
        .iter()
        .map(|s| {
            let name = resolve_conn_name(&s.connection_id).unwrap_or_else(|| {
                missing_conns += 1;
                s.connection_id.clone()
            });
            DictionaryScopeItem::from_profile(s, name)
        })
        .collect();
    let objects = data
        .objects
        .iter()
        .map(|o| match resolve_conn_name(&o.connection_id) {
            Some(name) => DictionaryObjectItem::from_profile(o, name, false),
            None => {
                missing_conns += 1;
                DictionaryObjectItem::from_profile(o, o.connection_id.clone(), true)
            }
        })
        .collect();
    (scopes, objects, missing_conns)
}

#[derive(Clone, Debug)]
pub enum DictionaryProgressEvent {
    ObjectLoaded {
        done: usize,
        total: usize,
        current_label: String,
    },
    RenderStarted,
    WritingStarted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryLiveReport {
    pub output_path: PathBuf,
    pub section_count: usize,
    pub warnings: Vec<String>,
    pub bytes_written: usize,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub fatal_error: Option<String>,
    /// True when failure happened prior to generation (e.g., empty path or invalid parameters).
    pub preflight_failed: bool,
}

pub struct LiveConnectionHandle {
    pub session: SharedSession,
    pub dialect: Arc<dyn Dialect>,
    pub connection_name: String,
}

pub struct LiveDictionaryJob {
    pub objects: Vec<DictionaryObjectItem>,
    pub connections: HashMap<String, LiveConnectionHandle>,
    pub config: DataDictionaryConfig,
    pub labels: DictionaryLabels,
    pub dictionary_title: String,
    pub default_introduction: String,
    pub output_path: PathBuf,
    pub append_timestamp: bool,
    pub overwrite_existing: bool,
    pub continue_on_error: bool,
    pub generated_at: String,
}

pub struct DictionaryErrorCopy {
    pub err_no_path: String,
    pub err_no_objects: String,
    pub err_dir_missing: String,
    pub err_file_exists: String,
    pub err_canceled: String,
    pub warn_missing_conn: String,
    pub warn_missing_obj: String,
    pub warn_hidden_views: String,
    pub warn_hidden_routines: String,
    pub warn_table_fallback: String,
}

/// Generates a live database HTML data dictionary while preserving the exact object order
/// from Step 2, supporting cooperative cancellation and atomic disk writes.
pub async fn run_live_dictionary<F>(
    job: LiveDictionaryJob,
    copy: DictionaryErrorCopy,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> DictionaryLiveReport
where
    F: FnMut(DictionaryProgressEvent) + Send + 'static,
{
    let started = std::time::Instant::now();
    let mut report = DictionaryLiveReport {
        output_path: job.output_path.clone(),
        section_count: 0,
        warnings: Vec::new(),
        bytes_written: 0,
        elapsed_ms: 0,
        cancelled: false,
        fatal_error: None,
        preflight_failed: false,
    };

    if cancel.load(Ordering::Relaxed) {
        report.cancelled = true;
        report.fatal_error = Some(copy.err_canceled);
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    }

    let raw_str = job.output_path.to_string_lossy();
    if raw_str.trim().is_empty() {
        report.preflight_failed = true;
        report.fatal_error = Some(copy.err_no_path);
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    }

    let resolved_path = resolve_output_path(&job.output_path, job.append_timestamp);
    report.output_path = resolved_path.clone();

    let Some(parent) = resolved_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        report.preflight_failed = true;
        report.fatal_error = Some(copy.err_dir_missing);
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    };
    if !parent.exists() {
        report.preflight_failed = true;
        report.fatal_error = Some(copy.err_dir_missing);
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    }
    if resolved_path.exists() && !job.overwrite_existing {
        report.preflight_failed = true;
        report.fatal_error = Some(copy.err_file_exists);
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    }

    if count_renderable_objects(&job.objects, &job.config) == 0 {
        report.preflight_failed = true;
        report.fatal_error = Some(copy.err_no_objects);
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    }

    let mut hidden_views = 0usize;
    let mut hidden_routines = 0usize;
    let mut sections: Vec<DictionarySection> = Vec::with_capacity(job.objects.len());
    let mut warnings: Vec<String> = Vec::new();
    let total = job.objects.len();

    for (idx, obj) in job.objects.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            report.warnings = warnings;
            report.fatal_error = Some(copy.err_canceled);
            report.elapsed_ms = started.elapsed().as_millis() as u64;
            close_all_sessions(&job.connections, &cancel_slot).await;
            return report;
        }

        on_event(DictionaryProgressEvent::ObjectLoaded {
            done: idx,
            total,
            current_label: obj.name.clone(),
        });

        if obj.conn_missing {
            let msg = format!("{}: {}", obj.name, copy.warn_missing_conn);
            if !job.continue_on_error {
                report.fatal_error = Some(msg);
                report.warnings = warnings;
                report.elapsed_ms = started.elapsed().as_millis() as u64;
                close_all_sessions(&job.connections, &cancel_slot).await;
                return report;
            }
            warnings.push(msg);
            continue;
        }
        if obj.missing {
            let msg = format!("{}: {}", obj.name, copy.warn_missing_obj);
            if !job.continue_on_error {
                report.fatal_error = Some(msg);
                report.warnings = warnings;
                report.elapsed_ms = started.elapsed().as_millis() as u64;
                close_all_sessions(&job.connections, &cancel_slot).await;
                return report;
            }
            warnings.push(msg);
            continue;
        }

        match obj.kind {
            DictionaryObjectKind::View | DictionaryObjectKind::MaterializedView
                if !job.config.body.show_views =>
            {
                hidden_views += 1;
                continue;
            }
            DictionaryObjectKind::Function | DictionaryObjectKind::Procedure
                if !job.config.body.show_routines =>
            {
                hidden_routines += 1;
                continue;
            }
            _ => {}
        }

        let Some(conn_handle) = job.connections.get(&obj.connection_id) else {
            let msg = format!("{}: {}", obj.name, copy.warn_missing_conn);
            if !job.continue_on_error {
                report.fatal_error = Some(msg);
                report.warnings = warnings;
                report.elapsed_ms = started.elapsed().as_millis() as u64;
                close_all_sessions(&job.connections, &cancel_slot).await;
                return report;
            }
            warnings.push(msg);
            continue;
        };

        if let Some(handle) = sessions::session_cancel_handle(&conn_handle.session).await {
            *cancel_slot.lock().expect("cancel mutex") = Some(handle);
        }

        let dialect = Arc::clone(&conn_handle.dialect);
        let scope = obj.scope();
        let obj_clone = obj.clone();
        let cfg_clone = job.config.clone();
        let labels_clone = job.labels.clone();
        let continue_on_err = job.continue_on_error;
        let fallback_note = copy.warn_table_fallback.clone();

        let sec_res = sessions::run_on(conn_handle.session.clone(), move |rel| {
            async move {
                Ok(build_object_section(
                    rel,
                    dialect.as_ref(),
                    &scope,
                    &obj_clone,
                    &cfg_clone,
                    &labels_clone,
                    continue_on_err,
                    &fallback_note,
                )
                .await)
            }
            .boxed()
        })
        .await;

        *cancel_slot.lock().expect("cancel mutex") = None;

        match sec_res {
            Ok(Ok(Ok((sec, obj_warnings)))) => {
                warnings.extend(obj_warnings);
                sections.push(sec);
            }
            Ok(Ok(Err(err_msg))) => {
                if cancel.load(Ordering::Relaxed) {
                    report.cancelled = true;
                    report.warnings = warnings;
                    report.fatal_error = Some(copy.err_canceled);
                    report.elapsed_ms = started.elapsed().as_millis() as u64;
                    close_all_sessions(&job.connections, &cancel_slot).await;
                    return report;
                }
                if !job.continue_on_error {
                    report.fatal_error = Some(err_msg);
                    report.warnings = warnings;
                    report.elapsed_ms = started.elapsed().as_millis() as u64;
                    close_all_sessions(&job.connections, &cancel_slot).await;
                    return report;
                }
                warnings.push(err_msg);
            }
            Ok(Err(db_err)) => {
                let msg = db_err.to_string();
                if !job.continue_on_error {
                    report.fatal_error = Some(msg);
                    report.warnings = warnings;
                    report.elapsed_ms = started.elapsed().as_millis() as u64;
                    close_all_sessions(&job.connections, &cancel_slot).await;
                    return report;
                }
                warnings.push(msg);
            }
            Err(join_err) => {
                let msg = join_err.to_string();
                if !job.continue_on_error {
                    report.fatal_error = Some(msg);
                    report.warnings = warnings;
                    report.elapsed_ms = started.elapsed().as_millis() as u64;
                    close_all_sessions(&job.connections, &cancel_slot).await;
                    return report;
                }
                warnings.push(msg);
            }
        }
    }

    if hidden_views > 0 {
        warnings.push(format!("{} ({hidden_views})", copy.warn_hidden_views));
    }
    if hidden_routines > 0 {
        warnings.push(format!("{} ({hidden_routines})", copy.warn_hidden_routines));
    }

    if cancel.load(Ordering::Relaxed) {
        report.cancelled = true;
        report.warnings = warnings;
        report.fatal_error = Some(copy.err_canceled);
        report.elapsed_ms = started.elapsed().as_millis() as u64;
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    }

    on_event(DictionaryProgressEvent::ObjectLoaded {
        done: total,
        total,
        current_label: String::new(),
    });
    on_event(DictionaryProgressEvent::RenderStarted);

    let scope_labels: Vec<String> = job
        .objects
        .iter()
        .map(DictionaryObjectItem::scope_display)
        .filter(|s| !s.is_empty())
        .fold(Vec::new(), |mut acc, s| {
            if !acc.contains(&s) {
                acc.push(s);
            }
            acc
        });
    let cover_meta = if scope_labels.is_empty() {
        None
    } else {
        Some(scope_labels.join(" · "))
    };

    let render_model = DictionaryRenderModel {
        dictionary_title: job.dictionary_title,
        cover_meta_line: cover_meta,
        default_introduction: job.default_introduction,
        sections,
        warnings: warnings.clone(),
    };

    let (html, section_count, render_warnings) = match render_html(
        &render_model,
        &job.config,
        &job.labels,
        job.continue_on_error,
        &job.generated_at,
    ) {
        Ok(res) => res,
        Err(err) => {
            report.fatal_error = Some(err);
            report.warnings = warnings;
            report.elapsed_ms = started.elapsed().as_millis() as u64;
            close_all_sessions(&job.connections, &cancel_slot).await;
            return report;
        }
    };

    if cancel.load(Ordering::Relaxed) {
        report.cancelled = true;
        report.warnings = render_warnings;
        report.fatal_error = Some(copy.err_canceled);
        report.elapsed_ms = started.elapsed().as_millis() as u64;
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    }

    on_event(DictionaryProgressEvent::WritingStarted);

    if let Err(io_err) = write_html_atomic(&resolved_path, &html) {
        report.fatal_error = Some(io_err);
        report.warnings = render_warnings;
        report.elapsed_ms = started.elapsed().as_millis() as u64;
        close_all_sessions(&job.connections, &cancel_slot).await;
        return report;
    }

    report.section_count = section_count;
    report.warnings = render_warnings;
    report.bytes_written = html.len();
    report.elapsed_ms = started.elapsed().as_millis() as u64;
    close_all_sessions(&job.connections, &cancel_slot).await;
    report
}

#[allow(clippy::too_many_arguments)]
async fn build_object_section(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    obj: &DictionaryObjectItem,
    cfg: &DataDictionaryConfig,
    labels: &DictionaryLabels,
    continue_on_error: bool,
    fallback_note: &str,
) -> Result<(DictionarySection, Vec<String>), String> {
    let mut warnings = Vec::new();
    let scope_disp = obj.scope_display();
    let breadcrumb_prefix = if scope_disp.is_empty() {
        Some(obj.connection_name.clone())
    } else {
        Some(format!("{} / {scope_disp}", obj.connection_name))
    };
    let toc_label = if cfg.body.show_database_schema && !scope_disp.is_empty() {
        format!("{} ({scope_disp})", obj.name)
    } else {
        obj.name.clone()
    };
    let anchor_id = format!("obj-{:016x}", stable_fnv1a64(obj.identity_key().as_bytes()));

    match obj.kind {
        DictionaryObjectKind::Table => {
            if dialect.features().table_designer {
                match table_design::load(rel, scope, &obj.name).await {
                    Ok(snap) => {
                        let sec = table_section_from_design(
                            anchor_id,
                            None,
                            breadcrumb_prefix,
                            &obj.name,
                            toc_label,
                            labels.kind_table.clone(),
                            vec![labels.kind_table.clone()],
                            &snap.design,
                            cfg,
                            Some(dialect),
                            labels,
                            continue_on_error,
                            &mut warnings,
                        )?;
                        return Ok((sec, warnings));
                    }
                    Err(err) => {
                        warnings.push(format!("{}: {fallback_note} ({err})", obj.name));
                    }
                }
            } else {
                warnings.push(format!("{}: {fallback_note}", obj.name));
            }

            // Fallback to `table_columns` when `table_designer == false` (e.g., Oracle) or load failed.
            let cols = rel
                .table_columns(scope, &obj.name)
                .await
                .map_err(|e| format!("{}: {e}", obj.name))?;
            let mut blocks = Vec::new();
            if cfg.body.show_columns {
                let headers = vec![
                    labels.col_field_name.clone(),
                    labels.col_field_type.clone(),
                    "PK".to_string(),
                    labels.col_not_null.clone(),
                    labels.col_default.clone(),
                    labels.col_comment.clone(),
                ];
                let rows = cols
                    .into_iter()
                    .map(|c| {
                        vec![
                            c.name,
                            c.type_name,
                            if c.primary_key { "✓" } else { "" }.to_string(),
                            if !c.nullable { "✓" } else { "" }.to_string(),
                            c.default.unwrap_or_default(),
                            c.comment.unwrap_or_default(),
                        ]
                    })
                    .collect();
                blocks.push(DictionaryBlock::Table {
                    heading: labels.fields.clone(),
                    headers,
                    rows,
                    mono_cols: vec![true, true, false, false, true, false],
                });
            }
            let comment = (cfg.body.show_table_comments && !obj.comment.trim().is_empty())
                .then(|| obj.comment.trim().to_string());
            Ok((
                DictionarySection {
                    anchor_id,
                    group_heading: None,
                    breadcrumb_prefix,
                    title: obj.name.clone(),
                    toc_label,
                    toc_kind: labels.kind_table.clone(),
                    badges: vec![labels.kind_table.clone()],
                    comment,
                    blocks,
                },
                warnings,
            ))
        }
        DictionaryObjectKind::View | DictionaryObjectKind::MaterializedView => {
            let kind_label = if obj.kind == DictionaryObjectKind::MaterializedView {
                labels.kind_materialized_view.clone()
            } else {
                labels.kind_view.clone()
            };
            let mut blocks = Vec::new();
            if cfg.body.show_columns {
                match rel.table_columns(scope, &obj.name).await {
                    Ok(cols) if !cols.is_empty() => {
                        let headers = vec![
                            labels.col_field_name.clone(),
                            labels.col_field_type.clone(),
                            labels.col_not_null.clone(),
                            labels.col_comment.clone(),
                        ];
                        let rows = cols
                            .into_iter()
                            .map(|c| {
                                vec![
                                    c.name,
                                    c.type_name,
                                    if !c.nullable { "✓" } else { "" }.to_string(),
                                    c.comment.unwrap_or_default(),
                                ]
                            })
                            .collect();
                        blocks.push(DictionaryBlock::Table {
                            heading: labels.fields.clone(),
                            headers,
                            rows,
                            mono_cols: vec![true, true, false, false],
                        });
                    }
                    Ok(_) => {}
                    Err(err) => {
                        let msg = format!("{}: {err}", obj.name);
                        if !continue_on_error {
                            return Err(msg);
                        }
                        warnings.push(msg);
                    }
                }
            }
            match rel
                .object_ddl(scope, obj.kind.to_object_kind(), &obj.name)
                .await
            {
                Ok(ddl) if !ddl.trim().is_empty() => {
                    blocks.push(DictionaryBlock::CodeBlock {
                        heading: Some(labels.definition_heading.clone()),
                        text: ddl,
                    });
                }
                Ok(_) => {}
                Err(err) => {
                    let msg = format!("{}: {err}", obj.name);
                    if !continue_on_error {
                        return Err(msg);
                    }
                    warnings.push(msg);
                }
            }
            Ok((
                DictionarySection {
                    anchor_id,
                    group_heading: None,
                    breadcrumb_prefix,
                    title: obj.name.clone(),
                    toc_label,
                    toc_kind: kind_label.clone(),
                    badges: vec![kind_label],
                    comment: None,
                    blocks,
                },
                warnings,
            ))
        }
        DictionaryObjectKind::Function | DictionaryObjectKind::Procedure => {
            let mut kind_label = if obj.kind == DictionaryObjectKind::Procedure {
                labels.kind_procedure.clone()
            } else {
                labels.kind_function.clone()
            };
            let mut blocks = Vec::new();
            match rel.object_ddl(scope, ObjectKind::Function, &obj.name).await {
                Ok(ddl) if !ddl.trim().is_empty() => {
                    kind_label = match routine_definition_kind(&ddl, dialect.lex()) {
                        DefinitionKind::Procedure => labels.kind_procedure.clone(),
                        _ => labels.kind_function.clone(),
                    };
                    blocks.push(DictionaryBlock::CodeBlock {
                        heading: Some(labels.definition_heading.clone()),
                        text: ddl,
                    });
                }
                Ok(_) => {
                    let msg = format!("{}: empty routine DDL", obj.name);
                    if !continue_on_error {
                        return Err(msg);
                    }
                    warnings.push(msg);
                }
                Err(err) => {
                    let msg = format!("{}: {err}", obj.name);
                    if !continue_on_error {
                        return Err(msg);
                    }
                    warnings.push(msg);
                }
            }
            Ok((
                DictionarySection {
                    anchor_id,
                    group_heading: None,
                    breadcrumb_prefix,
                    title: obj.name.clone(),
                    toc_label,
                    toc_kind: kind_label.clone(),
                    badges: vec![kind_label],
                    comment: None,
                    blocks,
                },
                warnings,
            ))
        }
    }
}

async fn close_all_sessions(
    connections: &HashMap<String, LiveConnectionHandle>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
) {
    *cancel_slot.lock().expect("cancel mutex") = None;
    for handle in connections.values() {
        let raw = handle.session.lock().await.take();
        if let Some(s) = raw {
            let _ = s.close().await;
        }
    }
}

/// Validates that `path` is a writable HTML destination before starting generation.
pub fn preflight_output_error(
    raw_path: &str,
    append_timestamp: bool,
    overwrite_existing: bool,
) -> Option<PathBuf> {
    if raw_path.trim().is_empty() {
        return None;
    }
    let resolved = resolve_output_path(Path::new(raw_path), append_timestamp);
    if resolved.exists() && !overwrite_existing {
        return Some(resolved);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(conn: &str, db: &str, schema: Option<&str>) -> DictionaryScopeItem {
        DictionaryScopeItem {
            connection_id: conn.into(),
            connection_name: conn.into(),
            database: db.into(),
            schema: schema.map(str::to_string),
        }
    }

    fn obj(
        conn: &str,
        db: &str,
        schema: Option<&str>,
        kind: DictionaryObjectKind,
        name: &str,
    ) -> DictionaryObjectItem {
        DictionaryObjectItem {
            connection_id: conn.into(),
            connection_name: conn.into(),
            database: db.into(),
            schema: schema.map(str::to_string),
            kind,
            name: name.into(),
            comment: String::new(),
            sample_columns: Vec::new(),
            missing: false,
            conn_missing: false,
        }
    }

    #[test]
    fn scope_add_deduplicates_subsumes_children_and_ignores_covered() {
        let mut list = Vec::new();
        assert_eq!(
            add_scope_selection(&mut list, scope("c1", "app", Some("public"))),
            ScopeAddOutcome::Added
        );
        // Exact duplicate
        assert_eq!(
            add_scope_selection(&mut list, scope("c1", "app", Some("public"))),
            ScopeAddOutcome::Duplicate
        );
        // Add second schema under same db
        assert_eq!(
            add_scope_selection(&mut list, scope("c1", "app", Some("billing"))),
            ScopeAddOutcome::Added
        );
        assert_eq!(list.len(), 2);

        // Adding whole db subsumes both schemas
        assert_eq!(
            add_scope_selection(&mut list, scope("c1", "app", None)),
            ScopeAddOutcome::MergedChildren(2)
        );
        assert_eq!(list, vec![scope("c1", "app", None)]);

        // Adding schema covered by whole db is ignored
        assert_eq!(
            add_scope_selection(&mut list, scope("c1", "app", Some("public"))),
            ScopeAddOutcome::CoveredByParent
        );
        assert_eq!(list.len(), 1);

        // Adding whole server subsumes whole db
        assert_eq!(
            add_scope_selection(&mut list, scope("c1", "", None)),
            ScopeAddOutcome::MergedChildren(1)
        );
        assert_eq!(list, vec![scope("c1", "", None)]);
    }

    #[test]
    fn reorder_selected_objects_handles_boundaries_and_multi_selection() {
        let mut items = vec!["a", "b", "c", "d", "e"];
        // Move [1, 3] ("b", "d") up -> ["b", "a", "d", "c", "e"] at [0, 2]
        let next = reorder_selected_objects(&mut items, &[1, 3], MoveDir::Up);
        assert_eq!(items, ["b", "a", "d", "c", "e"]);
        assert_eq!(next, [0, 2]);

        // Moving [0, 2] up again moves only "d" because "b" is at boundary 0
        let next2 = reorder_selected_objects(&mut items, &next, MoveDir::Up);
        assert_eq!(items, ["b", "d", "a", "c", "e"]);
        assert_eq!(next2, [0, 1]);

        // At top boundary [0, 1], Up does nothing
        let next3 = reorder_selected_objects(&mut items, &next2, MoveDir::Up);
        assert_eq!(items, ["b", "d", "a", "c", "e"]);
        assert_eq!(next3, [0, 1]);

        // Move [0, 3] ("b", "c") to bottom -> ["d", "a", "e", "b", "c"] at [3, 4]
        let bot = reorder_selected_objects(&mut items, &[0, 3], MoveDir::Bottom);
        assert_eq!(items, ["d", "a", "e", "b", "c"]);
        assert_eq!(bot, [3, 4]);

        // Move [3, 4] to top -> ["b", "c", "d", "a", "e"] at [0, 1]
        let top = reorder_selected_objects(&mut items, &bot, MoveDir::Top);
        assert_eq!(items, ["b", "c", "d", "a", "e"]);
        assert_eq!(top, [0, 1]);

        // Move [1, 4] down -> "c" moves to 2, "e" stays at 4
        let down = reorder_selected_objects(&mut items, &[1, 4], MoveDir::Down);
        assert_eq!(items, ["b", "d", "c", "a", "e"]);
        assert_eq!(down, [2, 4]);
    }

    #[test]
    fn reconcile_keeps_in_scope_and_drops_out_of_scope() {
        let mut selected = vec![
            obj("c1", "db1", Some("s1"), DictionaryObjectKind::Table, "t1"),
            obj("c1", "db1", Some("s2"), DictionaryObjectKind::Table, "t2"),
            obj("c2", "db2", None, DictionaryObjectKind::View, "v1"),
        ];
        selected[0].missing = true;
        let scopes = vec![scope("c1", "db1", Some("s1")), scope("c2", "db2", None)];
        let dropped = reconcile_objects_with_scopes(&mut selected, &scopes);
        assert_eq!(dropped, 1);
        assert_eq!(selected.len(), 2);
        assert!(selected[0].missing);
        assert_eq!(selected[1].name, "v1");
    }

    #[test]
    fn render_model_preserves_exact_step2_order_and_margin_cm_roundtrip() {
        let labels = DictionaryLabels {
            kind_table: "Table".into(),
            tab_toc: "Table of Contents".into(),
            fields: "Fields".into(),
            ..Default::default()
        };
        let cfg = DataDictionaryConfig::default();
        // Verify mm <-> cm conversion accuracy
        let cm = 1.6_f32;
        let mm = (cm * 10.0 * 100.0).round() / 100.0;
        assert!((mm - cfg.paper.margin_top_mm).abs() < 1e-4);

        let model = DictionaryRenderModel {
            dictionary_title: "Live".into(),
            cover_meta_line: None,
            default_introduction: String::new(),
            sections: vec![
                DictionarySection {
                    anchor_id: "obj-z".into(),
                    group_heading: None,
                    breadcrumb_prefix: None,
                    title: "zebra".into(),
                    toc_label: "zebra".into(),
                    toc_kind: "Table".into(),
                    badges: vec![],
                    comment: None,
                    blocks: vec![],
                },
                DictionarySection {
                    anchor_id: "obj-a".into(),
                    group_heading: None,
                    breadcrumb_prefix: None,
                    title: "alpha".into(),
                    toc_label: "alpha".into(),
                    toc_kind: "Table".into(),
                    badges: vec![],
                    comment: None,
                    blocks: vec![],
                },
            ],
            warnings: vec![],
        };
        let (html, count, _) = render_html(&model, &cfg, &labels, true, "2026-12-31").unwrap();
        assert_eq!(count, 2);
        let pos_z = html.find("id=\"obj-z\"").unwrap();
        let pos_a = html.find("id=\"obj-a\"").unwrap();
        assert!(
            pos_z < pos_a,
            "renderer must preserve explicit Step 2 order"
        );
    }
}
