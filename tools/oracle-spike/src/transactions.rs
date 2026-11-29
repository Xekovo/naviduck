use anyhow::{Result, ensure};

use crate::harness::{Harness, number};

pub fn transactions(h: &Harness) -> Result<String> {
    let writer = h.connect()?;
    let observer = h.connect()?;
    let count_sql = format!(
        "SELECT COUNT(*) FROM {} WHERE id BETWEEN 20 AND 22",
        h.table
    );
    writer.execute(
        &format!("INSERT INTO {} (id, txt) VALUES (20, 'first')", h.table),
        &[],
    )?;
    ensure!(
        number(&observer, &count_sql, &[])? == 0,
        "Unexpected autocommit"
    );
    writer.execute("SAVEPOINT nd_sp", &[])?;
    writer.execute(
        &format!("INSERT INTO {} (id, txt) VALUES (21, 'second')", h.table),
        &[],
    )?;
    writer.execute("ROLLBACK TO SAVEPOINT nd_sp", &[])?;
    ensure!(number(&writer, &count_sql, &[])? == 1);
    let release = writer
        .execute("RELEASE SAVEPOINT nd_sp", &[])
        .expect_err("Oracle has no RELEASE SAVEPOINT");
    ensure!(
        release.db_error_code() == Some(900),
        "Unexpected RELEASE error: {release}"
    );
    writer.commit()?;
    ensure!(number(&observer, &count_sql, &[])? == 1);
    writer.execute(
        &format!("INSERT INTO {} (id, txt) VALUES (22, 'third')", h.table),
        &[],
    )?;
    writer.rollback()?;
    ensure!(number(&observer, &count_sql, &[])? == 1);
    let begin = writer
        .execute("BEGIN TRANSACTION", &[])
        .expect_err("Oracle does not use BEGIN TRANSACTION");
    ensure!(begin.db_error_code().is_some(), "{begin}");
    writer.ping()?;
    Ok(format!(
        "No autocommit; commit/rollback and SAVEPOINT/ROLLBACK TO verified across two sessions; RELEASE=ORA-00900; BEGIN TRANSACTION={begin}"
    ))
}

pub fn ddl_commit(h: &Harness) -> Result<String> {
    let writer = h.connect()?;
    let observer = h.connect()?;
    writer.execute(
        &format!(
            "INSERT INTO {} (id, txt) VALUES (30, 'implicitly committed')",
            h.table
        ),
        &[],
    )?;
    writer.execute(
        &format!("ALTER TABLE {} ADD (ddl_probe NUMBER)", h.table),
        &[],
    )?;
    writer.rollback()?;
    ensure!(
        number(
            &observer,
            &format!("SELECT COUNT(*) FROM {} WHERE id=30", h.table),
            &[]
        )? == 1
    );
    ensure!(
        number(
            &observer,
            "SELECT COUNT(*) FROM user_tab_columns WHERE table_name=:1 AND column_name='DDL_PROBE'",
            &[&h.table]
        )? == 1
    );
    writer.execute(
        &format!("ALTER TABLE {} DROP COLUMN ddl_probe", h.table),
        &[],
    )?;
    Ok(
        "ALTER TABLE committed preceding INSERT; subsequent rollback undoes neither DML nor DDL"
            .into(),
    )
}
