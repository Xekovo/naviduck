//! Shared guarded row-writing and SQL batching helpers for Import Wizard (`F-IO-001`),
//! Data Transfer (`F-XFER-001`), and Data Synchronization (`F-XFER-002`).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use naviduck_db::Relational;
use naviduck_model::object::Scope;
use naviduck_sql::dialect::Dialect;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SqlOutcome {
    Ok(u64),
    RowError(String),
    Fatal(String, bool),
}

pub async fn exec_with_guard(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    sql: &str,
    use_savepoint: bool,
    sp_seq: &mut u64,
) -> SqlOutcome {
    let sp_name = if use_savepoint {
        *sp_seq += 1;
        let name = format!("nd_imp_sp_{}", *sp_seq);
        if let Err(err) = rel.execute(&dialect.savepoint_sql(&name)).await {
            return SqlOutcome::Fatal(err.to_string(), err.is_outcome_unknown());
        }
        Some(name)
    } else {
        None
    };

    match rel.execute(sql).await {
        Ok(sets) => {
            if let Some(name) = sp_name
                && let Some(rel_sql) = dialect.release_savepoint_sql(&name)
            {
                let _ = rel.execute(&rel_sql).await;
            }
            let affected: u64 = sets.iter().filter_map(|s| s.affected_rows).sum();
            SqlOutcome::Ok(affected)
        }
        Err(err) => {
            if err.is_session_lost() || err.is_outcome_unknown() {
                return SqlOutcome::Fatal(err.to_string(), err.is_outcome_unknown());
            }
            if let Some(name) = sp_name {
                let _ = rel.execute(&dialect.rollback_savepoint_sql(&name)).await;
                if let Some(rel_sql) = dialect.release_savepoint_sql(&name) {
                    let _ = rel.execute(&rel_sql).await;
                }
            }
            SqlOutcome::RowError(err.to_string())
        }
    }
}

pub async fn probe_row_exists(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    sql: &str,
    use_savepoint: bool,
    sp_seq: &mut u64,
) -> Result<bool, (String, bool)> {
    let sp_name = if use_savepoint {
        *sp_seq += 1;
        let name = format!("nd_imp_probe_{}", *sp_seq);
        if let Err(err) = rel.execute(&dialect.savepoint_sql(&name)).await {
            return Err((err.to_string(), err.is_outcome_unknown()));
        }
        Some(name)
    } else {
        None
    };

    match rel.execute(sql).await {
        Ok(sets) => {
            if let Some(name) = sp_name
                && let Some(rel_sql) = dialect.release_savepoint_sql(&name)
            {
                let _ = rel.execute(&rel_sql).await;
            }
            Ok(sets.first().is_some_and(|s| !s.rows.is_empty()))
        }
        Err(err) => {
            if err.is_session_lost() || err.is_outcome_unknown() {
                return Err((err.to_string(), err.is_outcome_unknown()));
            }
            if let Some(name) = sp_name {
                let _ = rel.execute(&dialect.rollback_savepoint_sql(&name)).await;
                if let Some(rel_sql) = dialect.release_savepoint_sql(&name) {
                    let _ = rel.execute(&rel_sql).await;
                }
            }
            Err((err.to_string(), false))
        }
    }
}

pub fn build_where_clause(
    dialect: &dyn Dialect,
    cols: &[String],
    keys: &[String],
    tuple: &[String],
) -> String {
    cols.iter()
        .enumerate()
        .filter(|(_, c)| keys.iter().any(|k| k == *c))
        .map(|(i, c)| {
            let lit = tuple.get(i).map_or("NULL", String::as_str);
            if lit == "NULL" {
                format!("{} IS NULL", dialect.quote_ident(c))
            } else {
                format!("{} = {lit}", dialect.quote_ident(c))
            }
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

pub fn build_update_sql(
    dialect: &dyn Dialect,
    target_qualified: &str,
    cols: &[String],
    keys: &[String],
    tuple: &[String],
) -> Option<String> {
    let sets: Vec<String> = cols
        .iter()
        .enumerate()
        .filter(|(_, c)| !keys.iter().any(|k| k == *c))
        .map(|(i, c)| {
            let lit = tuple.get(i).map_or("NULL", String::as_str);
            format!("{} = {lit}", dialect.quote_ident(c))
        })
        .collect();
    if sets.is_empty() {
        return None;
    }
    let where_clause = build_where_clause(dialect, cols, keys, tuple);
    Some(format!(
        "UPDATE {target_qualified} SET {} WHERE {where_clause}",
        sets.join(", ")
    ))
}

/// Formats `INSERT INTO <target> [(cols)] [OVERRIDING SYSTEM VALUE] VALUES ...` batches,
/// splitting multi-row extended statements cleanly at `max_statement_bytes` while letting any
/// single oversized row emit intact as its own single-row `INSERT`.
pub fn build_insert_batches(
    target_qualified: &str,
    quoted_col_list: Option<&str>,
    identity_override: Option<&str>,
    rows: &[Vec<String>],
    extended: bool,
    max_statement_bytes: usize,
) -> Vec<(String, usize)> {
    if rows.is_empty() {
        return Vec::new();
    }
    let mut header = format!("INSERT INTO {target_qualified}");
    if let Some(cols) = quoted_col_list
        && !cols.is_empty()
    {
        header.push_str(&format!(" ({cols})"));
    }
    if let Some(ov) = identity_override
        && !ov.trim().is_empty()
    {
        header.push_str(&format!(" {}", ov.trim()));
    }
    header.push_str(" VALUES ");

    if !extended {
        return rows
            .iter()
            .map(|r| (format!("{header}({})", r.join(", ")), 1))
            .collect();
    }

    let mut out = Vec::new();
    let mut idx = 0usize;
    while idx < rows.len() {
        let mut sql = header.clone();
        let mut batch_count = 0usize;
        while idx < rows.len() {
            let tuple = format!("({})", rows[idx].join(", "));
            // Reserve room for ", " and trailing ';' when batching.
            if batch_count > 0 && sql.len() + tuple.len() + 3 > max_statement_bytes {
                break;
            }
            if batch_count > 0 {
                sql.push_str(", ");
            }
            sql.push_str(&tuple);
            batch_count += 1;
            idx += 1;
            if sql.len() + 1 >= max_statement_bytes {
                break;
            }
        }
        out.push((sql, batch_count));
    }
    out
}

/// Splits `rows` into slices whose approximate SQL tuple byte size fits within `max_statement_bytes`.
pub fn chunk_tuples_by_bytes(
    rows: &[Vec<String>],
    max_statement_bytes: usize,
) -> Vec<&[Vec<String>]> {
    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < rows.len() {
        let mut end = start;
        let mut approx_bytes = 128usize;
        while end < rows.len() {
            let row_len: usize = rows[end].iter().map(|s| s.len() + 2).sum::<usize>() + 4;
            if end > start && approx_bytes + row_len > max_statement_bytes {
                break;
            }
            approx_bytes += row_len;
            end += 1;
        }
        chunks.push(&rows[start..end]);
        start = end;
    }
    chunks
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowInsertMode {
    #[default]
    Normal,
    Ignore,
    Replace,
}

/// Builds SQL statements for one chunk of formatted value tuples under [`RowInsertMode`].
///
/// Returns `Ok(batches)` when batch SQL can be constructed upfront, or `Err(())` when the caller
/// must execute row-by-row `KeyProbe` checks on a live connection.
#[allow(clippy::too_many_arguments, clippy::result_unit_err)]
pub fn build_transfer_write_sql(
    dialect: &dyn Dialect,
    scope: &Scope,
    table: &str,
    col_names: &[String],
    key_cols: &[String],
    rows: &[Vec<String>],
    mode: RowInsertMode,
    complete_insert: bool,
    extended: bool,
    max_statement_bytes: usize,
    identity_override: Option<&str>,
) -> Result<Vec<(String, usize)>, ()> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let target_qualified = dialect.qualified(scope, table);
    let quoted_col_list = complete_insert.then(|| {
        col_names
            .iter()
            .map(|c| dialect.quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ")
    });
    match mode {
        RowInsertMode::Normal => Ok(build_insert_batches(
            &target_qualified,
            quoted_col_list.as_deref(),
            identity_override,
            rows,
            extended,
            max_statement_bytes,
        )),
        RowInsertMode::Ignore => {
            if key_cols.is_empty() {
                return Err(());
            }
            let mut out = Vec::new();
            let slice_list = if extended {
                chunk_tuples_by_bytes(rows, max_statement_bytes)
            } else {
                rows.chunks(1).collect()
            };
            for chunk in slice_list {
                let Some(sql) =
                    dialect.insert_ignore_batch_sql(scope, table, col_names, key_cols, chunk)
                else {
                    return Err(());
                };
                out.push((sql, chunk.len()));
            }
            Ok(out)
        }
        RowInsertMode::Replace => {
            if key_cols.is_empty() {
                return Err(());
            }
            let mut out = Vec::new();
            let slice_list = if extended {
                chunk_tuples_by_bytes(rows, max_statement_bytes)
            } else {
                rows.chunks(1).collect()
            };
            for chunk in slice_list {
                let Some(sql) = dialect.replace_batch_sql(scope, table, col_names, key_cols, chunk)
                else {
                    return Err(());
                };
                out.push((sql, chunk.len()));
            }
            Ok(out)
        }
    }
}

/// Executes `KeyProbe` ignore or replace for one formatted row on `rel`.
#[allow(clippy::too_many_arguments)]
pub async fn exec_key_probe_row(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    table: &str,
    col_names: &[String],
    key_cols: &[String],
    tuple: &[String],
    replace: bool,
    identity_override: Option<&str>,
    use_savepoints: bool,
    sp_seq: &mut u64,
) -> SqlOutcome {
    let target_qualified = dialect.qualified(scope, table);
    let where_clause = build_where_clause(dialect, col_names, key_cols, tuple);
    let probe_sql = format!("SELECT 1 FROM {target_qualified} WHERE {where_clause}");
    let exists = match probe_row_exists(rel, dialect, &probe_sql, use_savepoints, sp_seq).await {
        Ok(found) => found,
        Err((msg, unknown)) => {
            if unknown {
                return SqlOutcome::Fatal(msg, true);
            }
            return SqlOutcome::RowError(msg);
        }
    };
    if exists {
        if !replace {
            return SqlOutcome::Ok(0);
        }
        if let Some(upd_sql) =
            build_update_sql(dialect, &target_qualified, col_names, key_cols, tuple)
        {
            return exec_with_guard(rel, dialect, &upd_sql, use_savepoints, sp_seq).await;
        }
        return SqlOutcome::Ok(1);
    }
    let quoted_col_list = col_names
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let ov = identity_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!(" {s}"))
        .unwrap_or_default();
    let ins_sql = format!(
        "INSERT INTO {target_qualified} ({quoted_col_list}){ov} VALUES ({})",
        tuple.join(", ")
    );
    exec_with_guard(rel, dialect, &ins_sql, use_savepoints, sp_seq).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_insert_batches_respects_max_bytes_and_falls_back_for_oversized_single_row() {
        let rows = vec![
            vec!["1".into(), "'alpha'".into()],
            vec!["2".into(), "'beta'".into()],
            vec!["3".into(), format!("'{}'", "x".repeat(200))],
            vec!["4".into(), "'gamma'".into()],
        ];
        let batches = build_insert_batches(
            "\"t\"",
            Some("\"id\", \"name\""),
            Some("OVERRIDING SYSTEM VALUE"),
            &rows,
            true,
            100,
        );
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[0].1, 2);
        assert_eq!(
            batches[0].0,
            "INSERT INTO \"t\" (\"id\", \"name\") OVERRIDING SYSTEM VALUE VALUES (1, 'alpha'), (2, 'beta')"
        );
        assert_eq!(batches[1].1, 1);
        assert!(batches[1].0.contains(&"x".repeat(200)));
        assert_eq!(batches[2].1, 1);
        assert_eq!(
            batches[2].0,
            "INSERT INTO \"t\" (\"id\", \"name\") OVERRIDING SYSTEM VALUE VALUES (4, 'gamma')"
        );
    }
}
