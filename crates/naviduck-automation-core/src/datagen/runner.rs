//! Schema inspection, topological ordering, preview generation, SQL preview, and guarded batch
//! execution for Data Generation (`F-TOOL-006`, `91-data-generation.md`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use rand::SeedableRng as _;
use rand_chacha::ChaCha8Rng;

use naviduck_db::metadata::referenced_values_sql;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, ForeignKey, Relational};
use naviduck_model::datagen::{
    ColumnGeneratorConfig, DataGenerationColumnProfile, DataGenerationOptions,
    DataGenerationTableProfile, GeneratorKind,
};
use naviduck_model::object::Scope;
use naviduck_model::transfer::ExportValue;
use naviduck_schema::table_design::{self, column_properties};
use naviduck_sql::dialect::Dialect;
use naviduck_transfer_core::codec::sql::is_plain_sql_number;
use naviduck_transfer_core::dump::{dump_table_target, format_dump_value, topo_sort_tables};
use naviduck_transfer_core::pipeline::row_writer::{
    SqlOutcome, build_insert_batches, exec_with_guard,
};
use naviduck_util::sql_type::{self, TypeKind};

use super::generators::{
    ColumnMeta, CompiledColumnGenerator, FkPoolMap, auto_match_generator, fk_pool_key,
    parse_type_precision_scale,
};

const MAX_FK_POOL_ROWS: u64 = 10_000;
const MAX_INSERT_STATEMENT_BYTES: usize = 256 * 1024;
const PREVIEW_SAMPLE_ROWS: u64 = 50;
const SQL_PREVIEW_SAMPLE_ROWS: u64 = 20;

#[derive(Clone, Debug)]
pub struct ColumnGenerationSpec {
    pub meta: ColumnMeta,
    pub included: bool,
    pub null_percent: u8,
    pub unique: bool,
    pub config: ColumnGeneratorConfig,
}

#[derive(Clone, Debug)]
pub struct TableGenerationSpec {
    pub table_name: String,
    pub selected: bool,
    pub number_of_rows: u64,
    pub seed: Option<u64>,
    pub columns: Vec<ColumnGenerationSpec>,
}

impl TableGenerationSpec {
    pub fn from_metadata(table_name: String, cols: Vec<ColumnMeta>) -> Self {
        let columns = cols
            .into_iter()
            .map(|meta| {
                let included = meta.default_included();
                let config = auto_match_generator(&meta);
                ColumnGenerationSpec {
                    meta,
                    included,
                    null_percent: 0,
                    unique: false,
                    config,
                }
            })
            .collect();
        Self {
            table_name,
            selected: true,
            number_of_rows: 1_000,
            seed: None,
            columns,
        }
    }

    pub fn to_profile(&self) -> DataGenerationTableProfile {
        DataGenerationTableProfile {
            table_name: self.table_name.clone(),
            selected: self.selected,
            number_of_rows: self.number_of_rows,
            seed: self.seed,
            columns: self
                .columns
                .iter()
                .map(|c| DataGenerationColumnProfile {
                    column_name: c.meta.name.clone(),
                    included: c.included,
                    null_percent: c.null_percent,
                    unique: c.unique,
                    generator: c.config.clone(),
                })
                .collect(),
        }
    }

    pub fn apply_profile(&mut self, prof: &DataGenerationTableProfile) {
        self.selected = prof.selected;
        self.number_of_rows = prof.number_of_rows.clamp(1, 10_000_000);
        self.seed = prof.seed;
        for col in &mut self.columns {
            if let Some(pcol) = prof.columns.iter().find(|c| c.column_name == col.meta.name) {
                col.included = pcol.included;
                col.null_percent = if col.meta.allows_null_percent() {
                    pcol.null_percent.min(100)
                } else {
                    0
                };
                col.unique = pcol.unique;
                col.config = pcol.generator.clone();
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct DataGenerationConfig {
    pub scope: Scope,
    pub tables: Vec<TableGenerationSpec>,
    pub table_order: Vec<String>,
    pub options: DataGenerationOptions,
    pub fallback_seed: u64,
}

#[derive(Clone, Debug)]
pub enum DataGenerationEvent {
    Progress {
        objects_done: usize,
        objects_total: usize,
        processed_rows: u64,
        transferred_rows: u64,
        errors: u64,
        current_table: String,
    },
    LogLine(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataGenerationReport {
    pub objects_done: usize,
    pub objects_total: usize,
    pub processed_rows: u64,
    pub transferred_rows: u64,
    pub error_count: u64,
    pub cancelled: bool,
    pub outcome_unknown: bool,
    pub session_lost: bool,
    pub fatal_error: Option<String>,
}

/// Loads enriched column metadata (including `auto_increment`, `generated`, `identity`, and
/// foreign keys) for `table` on a relational connection.
pub async fn load_table_columns_meta(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    table: &str,
) -> Result<Vec<ColumnMeta>, String> {
    let cols = rel
        .table_columns(scope, table)
        .await
        .map_err(|e| format!("failed to read columns for {table}: {e}"))?;
    let fks = rel.foreign_keys(scope, table).await.unwrap_or_default();

    // Best-effort table design parse to detect AUTO_INCREMENT / IDENTITY / GENERATED ALWAYS.
    let mut design_props = HashMap::new();
    if let Ok(snap) = table_design::load(rel, scope, table).await {
        for dc in &snap.design.columns {
            design_props.insert(
                dc.name.to_ascii_lowercase(),
                (
                    dc.definition.clone(),
                    column_properties(&dc.definition, dialect),
                ),
            );
        }
    }

    let mut out = Vec::with_capacity(cols.len());
    for col in cols {
        let key_lower = col.name.to_ascii_lowercase();
        let fk = fks.iter().find(|k| k.column == col.name).cloned();
        let (prec, scale) = parse_type_precision_scale(&col.type_name);
        let max_length = match sql_type::type_kind(&col.type_name) {
            TypeKind::Text | TypeKind::Binary => prec,
            _ => None,
        };
        let decimal_scale = match sql_type::type_kind(&col.type_name) {
            TypeKind::Number if !sql_type::is_integer_sql_type(&col.type_name) => scale,
            _ => None,
        };

        let mut auto_increment = false;
        let mut generated = false;
        let mut identity = false;

        if let Some((def, props)) = design_props.get(&key_lower) {
            auto_increment = props.auto_increment;
            generated = props.generated;
            identity = !props.identity.is_empty() || def.to_ascii_uppercase().contains(" IDENTITY");
        }
        // Fallback detection from column metadata (e.g. PostgreSQL SERIAL / Oracle IDENTITY).
        let type_lower = col.type_name.to_ascii_lowercase();
        if matches!(type_lower.as_str(), "serial" | "smallserial" | "bigserial") {
            auto_increment = true;
        }
        if let Some(def) = &col.default {
            let def_l = def.to_ascii_lowercase();
            if def_l.contains("nextval(") {
                auto_increment = true;
            }
            if def_l.contains("generated always") {
                generated = true;
            }
        }

        out.push(ColumnMeta {
            name: col.name,
            type_name: col.type_name,
            nullable: col.nullable,
            primary_key: col.primary_key,
            auto_increment,
            generated,
            identity,
            default: col.default,
            max_length,
            decimal_scale,
            foreign_key: fk,
        });
    }
    Ok(out)
}

/// Computes parent-before-child generation order using `naviduck_transfer_core::dump::topo_sort_tables`.
/// Returns `(ordered_table_names, cyclic_table_names)`.
pub fn compute_generation_order(tables: &[TableGenerationSpec]) -> (Vec<String>, Vec<String>) {
    let names: Vec<String> = tables.iter().map(|t| t.table_name.clone()).collect();
    let mut deps: HashMap<String, Vec<String>> = HashMap::new();
    for spec in tables {
        let mut parents = Vec::new();
        for col in &spec.columns {
            if !col.included {
                continue;
            }
            if col.config.kind == GeneratorKind::ForeignKeyLookup && !col.config.fk_table.is_empty()
            {
                parents.push(col.config.fk_table.clone());
            } else if let Some(fk) = &col.meta.foreign_key {
                parents.push(fk.table.clone());
            }
        }
        deps.insert(spec.table_name.clone(), parents);
    }
    topo_sort_tables(&names, &deps)
}

/// Generates up to `50` in-memory preview rows for a single table (never writes to database).
pub fn preview_table_rows(
    spec: &TableGenerationSpec,
    seed: u64,
    fk_pools: &FkPoolMap,
) -> Result<(Vec<String>, Vec<Vec<ExportValue>>), String> {
    let count = spec.number_of_rows.min(PREVIEW_SAMPLE_ROWS);
    generate_rows_in_memory(spec, count, seed, fk_pools)
}

/// Generates up to `20` preview `INSERT` statements for `DataGenerationSQLPreviewDialog` (`600×400`).
pub fn preview_table_sql(
    spec: &TableGenerationSpec,
    dialect: &dyn Dialect,
    scope: &Scope,
    extended_insert: bool,
    seed: u64,
    fk_pools: &FkPoolMap,
) -> Result<String, String> {
    let count = spec.number_of_rows.min(SQL_PREVIEW_SAMPLE_ROWS);
    let (col_names, rows) = generate_rows_in_memory(spec, count, seed, fk_pools)?;
    if col_names.is_empty() || rows.is_empty() {
        return Ok(String::new());
    }
    let override_identity = spec
        .columns
        .iter()
        .any(|c| c.included && c.meta.identity)
        .then(|| dialect.identity_values_override_sql())
        .flatten();

    let mut tuples = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut tuple = Vec::with_capacity(row.len());
        for cell in row {
            let lit = format_dump_value(cell, dialect).map_err(|e| e.to_string())?;
            tuple.push(lit);
        }
        tuples.push(tuple);
    }

    let target = dump_table_target(scope, &spec.table_name, dialect);
    let quoted_cols = col_names
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let batches = build_insert_batches(
        &target,
        Some(&quoted_cols),
        override_identity,
        &tuples,
        extended_insert && dialect.features().supports_extended_insert,
        MAX_INSERT_STATEMENT_BYTES,
    );
    Ok(batches
        .into_iter()
        .map(|(sql, _)| format!("{sql};"))
        .collect::<Vec<_>>()
        .join("\n"))
}

fn generate_rows_in_memory(
    spec: &TableGenerationSpec,
    row_count: u64,
    seed: u64,
    fk_pools: &FkPoolMap,
) -> Result<(Vec<String>, Vec<Vec<ExportValue>>), String> {
    let active_cols: Vec<&ColumnGenerationSpec> =
        spec.columns.iter().filter(|c| c.included).collect();
    if active_cols.is_empty() {
        return Err(format!(
            "table '{}' has no included columns to generate",
            spec.table_name
        ));
    }
    let mut compiled = Vec::with_capacity(active_cols.len());
    for col in &active_cols {
        compiled.push(CompiledColumnGenerator::compile(
            col.meta.clone(),
            col.config.clone(),
            col.null_percent,
            col.unique,
            row_count,
        )?);
    }
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let mut rows = Vec::with_capacity(row_count as usize);
    for row_idx in 0..row_count {
        let mut row = Vec::with_capacity(compiled.len());
        for col_gen in &mut compiled {
            row.push(col_gen.next_value(row_idx, &mut rng, fk_pools)?);
        }
        rows.push(row);
    }
    let col_names = active_cols.iter().map(|c| c.meta.name.clone()).collect();
    Ok((col_names, rows))
}

/// Runs streaming, bounded-memory Data Generation on a dedicated [`SharedSession`].
pub async fn run_data_generation<F>(
    session: SharedSession,
    dialect: Arc<dyn Dialect>,
    config: DataGenerationConfig,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> DataGenerationReport
where
    F: FnMut(DataGenerationEvent) + Send + 'static,
{
    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
    }

    let cancel_c = cancel.clone();
    let exec_res = sessions::run_on(session.clone(), move |rel| {
        async move {
            let r = execute_generation_on_relational(
                rel,
                dialect.as_ref(),
                &config,
                &cancel_c,
                &mut on_event,
            )
            .await;
            Ok(r)
        }
        .boxed()
    })
    .await;

    *cancel_slot.lock().unwrap_or_else(|p| p.into_inner()) = None;
    if let Some(raw) = session.lock().await.take() {
        let _ = raw.close().await;
    }

    match exec_res {
        Ok(Ok(report)) => report,
        Ok(Err(err)) => DataGenerationReport {
            fatal_error: Some(err.to_string()),
            session_lost: err.is_session_lost(),
            outcome_unknown: err.is_outcome_unknown(),
            ..Default::default()
        },
        Err(join_err) => DataGenerationReport {
            fatal_error: Some(format!("data generation task failed: {join_err}")),
            ..Default::default()
        },
    }
}

async fn execute_generation_on_relational<F>(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    config: &DataGenerationConfig,
    cancel: &AtomicBool,
    on_event: &mut F,
) -> DataGenerationReport
where
    F: FnMut(DataGenerationEvent) + Send,
{
    let ordered_specs = resolve_ordered_selected_tables(&config.tables, &config.table_order);
    let mut report = DataGenerationReport {
        objects_total: ordered_specs.len(),
        ..Default::default()
    };
    if ordered_specs.is_empty() {
        return report;
    }

    if let Err(err) = sessions::prepare_database(rel, dialect, &config.scope.database).await {
        report.fatal_error = Some(err.to_string());
        report.outcome_unknown = err.is_outcome_unknown();
        report.session_lost = err.is_session_lost();
        return report;
    }
    if let Some(schema) = config.scope.schema.as_deref()
        && let Some(sql) = dialect.set_search_path_sql(schema)
        && let Err(err) = rel.execute(&sql).await
    {
        report.fatal_error = Some(err.to_string());
        report.outcome_unknown = err.is_outcome_unknown();
        report.session_lost = err.is_session_lost();
        return report;
    }

    // Pre-compile all column generators so validation errors fail fast before mutating tables.
    let mut compiled_tables: Vec<(&TableGenerationSpec, Vec<CompiledColumnGenerator>)> =
        Vec::with_capacity(ordered_specs.len());
    for spec in &ordered_specs {
        let active: Vec<&ColumnGenerationSpec> =
            spec.columns.iter().filter(|c| c.included).collect();
        if active.is_empty() {
            let msg = format!(
                "table '{}' has no included columns to generate",
                spec.table_name
            );
            report.fatal_error = Some(msg.clone());
            on_event(DataGenerationEvent::LogLine(format!("ERROR: {msg}")));
            return report;
        }
        let mut gens = Vec::with_capacity(active.len());
        for col in active {
            match CompiledColumnGenerator::compile(
                col.meta.clone(),
                col.config.clone(),
                col.null_percent,
                col.unique,
                spec.number_of_rows,
            ) {
                Ok(g) => gens.push(g),
                Err(msg) => {
                    report.fatal_error = Some(msg.clone());
                    on_event(DataGenerationEvent::LogLine(format!("ERROR: {msg}")));
                    return report;
                }
            }
        }
        compiled_tables.push((spec, gens));
    }

    let mut tx_open = false;
    if config.options.use_transaction {
        if let Err(err) = rel.execute(dialect.begin_transaction()).await {
            report.outcome_unknown = err.is_outcome_unknown();
            report.session_lost = err.is_session_lost();
            report.fatal_error = Some(err.to_string());
            return report;
        }
        tx_open = true;
    }

    let use_savepoints =
        tx_open && config.options.continue_on_error && dialect.features().errors_abort_transaction;
    let mut sp_seq = 0u64;

    // Empty child tables before parents when `empty_tables` is enabled.
    if config.options.empty_tables {
        for (spec, _) in compiled_tables.iter().rev() {
            if cancel.load(Ordering::Relaxed) {
                report.cancelled = true;
                break;
            }
            let empty_sql = dialect.empty_table_sql(&config.scope, &spec.table_name);
            on_event(DataGenerationEvent::LogLine(format!(
                "Emptying table {}…",
                spec.table_name
            )));
            match exec_with_guard(rel, dialect, &empty_sql, use_savepoints, &mut sp_seq).await {
                SqlOutcome::Ok(_) => {}
                SqlOutcome::RowError(msg) => {
                    report.error_count += 1;
                    on_event(DataGenerationEvent::LogLine(format!(
                        "ERROR emptying {}: {msg}",
                        spec.table_name
                    )));
                    if !config.options.continue_on_error {
                        report.fatal_error = Some(msg);
                        break;
                    }
                }
                SqlOutcome::Fatal(msg, unknown) => {
                    report.error_count += 1;
                    report.outcome_unknown = unknown;
                    report.session_lost = true;
                    report.fatal_error = Some(msg.clone());
                    on_event(DataGenerationEvent::LogLine(format!(
                        "FATAL emptying {}: {msg}",
                        spec.table_name
                    )));
                    break;
                }
            }
        }
    }

    let batch_size = config.options.batch_size.clamp(1, 10_000) as u64;
    let use_extended =
        config.options.extended_insert && dialect.features().supports_extended_insert;
    let multi_stmt = config.options.multiple_insert_statements
        && dialect.features().supports_multi_statement_batch;

    if !report.cancelled && report.fatal_error.is_none() {
        for (table_ix, (spec, gens)) in compiled_tables.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                report.cancelled = true;
                break;
            }

            // Refresh FK pools just before generating this table so parent rows inserted earlier in
            // the same run are available for sampling.
            let fk_pools = match load_fk_pools_for_table(rel, dialect, &config.scope, spec).await {
                Ok(pools) => pools,
                Err(msg) => {
                    report.error_count += 1;
                    on_event(DataGenerationEvent::LogLine(format!(
                        "ERROR loading FK pool for {}: {msg}",
                        spec.table_name
                    )));
                    if !config.options.continue_on_error {
                        report.fatal_error = Some(msg);
                        break;
                    }
                    HashMap::new()
                }
            };

            let target = dump_table_target(&config.scope, &spec.table_name, dialect);
            let quoted_cols = gens
                .iter()
                .map(|g| dialect.quote_ident(&g.meta.name))
                .collect::<Vec<_>>()
                .join(", ");
            let override_identity = gens
                .iter()
                .any(|g| g.meta.identity)
                .then(|| dialect.identity_values_override_sql())
                .flatten();

            let seed = spec
                .seed
                .unwrap_or_else(|| config.fallback_seed.wrapping_add(table_ix as u64));
            let mut rng = ChaCha8Rng::seed_from_u64(seed);
            let mut gens = gens;

            on_event(DataGenerationEvent::LogLine(format!(
                "Generating {} rows for {}…",
                spec.number_of_rows, spec.table_name
            )));

            let mut row_idx = 0u64;
            let mut table_failed = false;

            while row_idx < spec.number_of_rows {
                if cancel.load(Ordering::Relaxed) {
                    report.cancelled = true;
                    break;
                }
                let take = (spec.number_of_rows - row_idx).min(batch_size) as usize;
                let mut tuples = Vec::with_capacity(take);
                for _ in 0..take {
                    let mut tuple = Vec::with_capacity(gens.len());
                    for col_gen in &mut gens {
                        let val = match col_gen.next_value(row_idx, &mut rng, &fk_pools) {
                            Ok(v) => v,
                            Err(msg) => {
                                report.error_count += 1;
                                report.fatal_error = Some(msg.clone());
                                on_event(DataGenerationEvent::LogLine(format!("ERROR: {msg}")));
                                table_failed = true;
                                break;
                            }
                        };
                        match format_dump_value(&val, dialect) {
                            Ok(lit) => tuple.push(lit),
                            Err(e) => {
                                let msg = e.to_string();
                                report.error_count += 1;
                                report.fatal_error = Some(msg.clone());
                                on_event(DataGenerationEvent::LogLine(format!("ERROR: {msg}")));
                                table_failed = true;
                                break;
                            }
                        }
                    }
                    if table_failed {
                        break;
                    }
                    tuples.push(tuple);
                    row_idx += 1;
                }
                if table_failed {
                    break;
                }

                let batches = build_insert_batches(
                    &target,
                    Some(&quoted_cols),
                    override_identity,
                    &tuples,
                    use_extended,
                    MAX_INSERT_STATEMENT_BYTES,
                );

                let exec_units: Vec<(String, usize)> = if multi_stmt {
                    let mut combined_units = Vec::new();
                    let mut cur_sql = String::new();
                    let mut cur_rows = 0usize;
                    let mut cur_stmts = 0usize;
                    for (sql, cnt) in batches {
                        if cur_stmts > 0
                            && (cur_stmts >= 64
                                || cur_sql.len() + sql.len() + 2 > MAX_INSERT_STATEMENT_BYTES)
                        {
                            combined_units.push((std::mem::take(&mut cur_sql), cur_rows));
                            cur_rows = 0;
                            cur_stmts = 0;
                        }
                        if cur_stmts > 0 {
                            cur_sql.push_str("; ");
                        }
                        cur_sql.push_str(&sql);
                        cur_rows += cnt;
                        cur_stmts += 1;
                    }
                    if cur_stmts > 0 {
                        combined_units.push((cur_sql, cur_rows));
                    }
                    combined_units
                } else {
                    batches
                };

                for (sql, batch_row_cnt) in exec_units {
                    if cancel.load(Ordering::Relaxed) {
                        report.cancelled = true;
                        break;
                    }
                    report.processed_rows += batch_row_cnt as u64;
                    match exec_with_guard(rel, dialect, &sql, use_savepoints, &mut sp_seq).await {
                        SqlOutcome::Ok(_) => {
                            report.transferred_rows += batch_row_cnt as u64;
                        }
                        SqlOutcome::RowError(msg) => {
                            report.error_count += 1;
                            on_event(DataGenerationEvent::LogLine(format!(
                                "ERROR [{}]: {msg}",
                                spec.table_name
                            )));
                            if !config.options.continue_on_error {
                                report.fatal_error = Some(msg);
                                table_failed = true;
                                break;
                            }
                        }
                        SqlOutcome::Fatal(msg, unknown) => {
                            report.error_count += 1;
                            report.outcome_unknown = unknown;
                            report.session_lost = true;
                            report.fatal_error = Some(msg.clone());
                            on_event(DataGenerationEvent::LogLine(format!(
                                "FATAL [{}]: {msg}",
                                spec.table_name
                            )));
                            table_failed = true;
                            break;
                        }
                    }
                    on_event(DataGenerationEvent::Progress {
                        objects_done: report.objects_done,
                        objects_total: report.objects_total,
                        processed_rows: report.processed_rows,
                        transferred_rows: report.transferred_rows,
                        errors: report.error_count,
                        current_table: spec.table_name.clone(),
                    });
                }

                if table_failed || report.cancelled {
                    break;
                }
            }

            if report.cancelled
                || report.outcome_unknown
                || (table_failed && !config.options.continue_on_error)
            {
                break;
            }
            report.objects_done += 1;
            on_event(DataGenerationEvent::Progress {
                objects_done: report.objects_done,
                objects_total: report.objects_total,
                processed_rows: report.processed_rows,
                transferred_rows: report.transferred_rows,
                errors: report.error_count,
                current_table: spec.table_name.clone(),
            });
        }
    }

    if tx_open && !report.outcome_unknown {
        if report.cancelled || (report.fatal_error.is_some() && !config.options.continue_on_error) {
            let _ = rel.execute("ROLLBACK").await;
        } else if let Err(err) = rel.execute("COMMIT").await {
            report.outcome_unknown = err.is_outcome_unknown();
            report.session_lost = err.is_session_lost();
            report.fatal_error = Some(format!("COMMIT failed: {err}"));
        }
    }

    report
}

/// Loads up to `10,000` distinct parent column values per `ForeignKeyLookup` column in `spec`.
pub async fn load_fk_pools_for_table(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    spec: &TableGenerationSpec,
) -> Result<FkPoolMap, String> {
    let mut pools = FkPoolMap::new();
    for col in &spec.columns {
        if !col.included || col.config.kind != GeneratorKind::ForeignKeyLookup {
            continue;
        }
        let ref_table = col.config.fk_table.trim();
        let ref_col = col.config.fk_column.trim();
        if ref_table.is_empty() || ref_col.is_empty() {
            continue;
        }
        let key = fk_pool_key(&col.config.fk_schema, ref_table, ref_col);
        if pools.contains_key(&key) {
            continue;
        }
        let effective_schema = if !col.config.fk_schema.trim().is_empty() {
            col.config.fk_schema.clone()
        } else {
            scope.schema.clone().unwrap_or_default()
        };
        let fk = ForeignKey {
            column: col.meta.name.clone(),
            schema: effective_schema,
            table: ref_table.to_string(),
            referenced: ref_col.to_string(),
        };
        let sql = referenced_values_sql(dialect, &fk, "", Some(MAX_FK_POOL_ROWS));
        let sets = rel
            .execute_read(&sql)
            .await
            .map_err(|e| format!("failed to sample foreign key {ref_table}.{ref_col}: {e}"))?;
        let type_kind = sql_type::type_kind(&col.meta.type_name);
        let mut vals = Vec::new();
        for set in sets {
            for row in set.rows {
                if let Some(Some(cell)) = row.first() {
                    vals.push(parse_sampled_fk_value(cell, type_kind));
                }
            }
        }
        pools.insert(key, vals);
    }
    Ok(pools)
}

fn parse_sampled_fk_value(raw: &str, type_kind: TypeKind) -> ExportValue {
    match type_kind {
        TypeKind::Number => {
            if let Ok(i) = raw.trim().parse::<i64>() {
                ExportValue::Int(i)
            } else if is_plain_sql_number(raw) {
                ExportValue::Numeric(raw.trim().to_string())
            } else {
                ExportValue::Text(raw.to_string())
            }
        }
        TypeKind::Bool => {
            let lower = raw.trim().to_ascii_lowercase();
            ExportValue::Bool(matches!(lower.as_str(), "1" | "true" | "t"))
        }
        _ => ExportValue::Text(raw.to_string()),
    }
}

fn resolve_ordered_selected_tables<'a>(
    tables: &'a [TableGenerationSpec],
    order: &[String],
) -> Vec<&'a TableGenerationSpec> {
    let by_name: HashMap<&str, &TableGenerationSpec> = tables
        .iter()
        .filter(|t| t.selected)
        .map(|t| (t.table_name.as_str(), t))
        .collect();
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(by_name.len());
    for name in order {
        if let Some(spec) = by_name.get(name.as_str())
            && seen.insert(name.as_str())
        {
            out.push(*spec);
        }
    }
    for spec in tables {
        if spec.selected && seen.insert(spec.table_name.as_str()) {
            out.push(spec);
        }
    }
    out
}
