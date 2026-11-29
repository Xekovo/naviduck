use std::io::{Read, Write};

use anyhow::{Result, ensure};
use oracledb::{Connection, Lob, OracleTimestamp};

use crate::harness::{Harness, number, string};

pub fn unicode(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    let text = "中文、繁體、🦆𠮷; 'quoted' -- not SQL";
    conn.execute_named(
        &format!(
            "INSERT INTO \"{}\" (\"编号\", \"内容\") VALUES (:id, :txt)",
            h.chinese
        ),
        &[("id", &1_i64 as &dyn oracledb::ToDbValue), ("txt", &text)],
    )?;
    let row = conn.query_row(
        &format!("SELECT \"内容\" FROM \"{}\" WHERE \"编号\"=:1", h.chinese),
        &[&1_i64],
    )?;
    ensure!(row.get::<String>(0)? == text);
    let row = conn.query_row(
        "SELECT :1, :2, :3 FROM DUAL",
        &[&"", &Option::<String>::None, &"中文"],
    )?;
    ensure!(row.get::<Option<String>>(0)?.is_none());
    ensure!(row.get::<Option<String>>(1)?.is_none());
    ensure!(row.get::<String>(2)? == "中文");
    conn.rollback()?;
    Ok("quoted Chinese identifiers, supplementary characters, positional/named binds, SQL-looking text, empty string=NULL passed".into())
}

pub fn types(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    let sql = "SELECT CAST(12345678901234567890123456789012345678 AS NUMBER(38)) AS big_num, \
        CAST(-123.4500 AS NUMBER(12,4)) AS dec_num, DATE '2026-11-28' AS dt, \
        TIMESTAMP '2026-11-28 12:34:56.123456789' AS ts, \
        TO_TIMESTAMP_TZ('2026-11-28 12:34:56.123456789 +08:00','YYYY-MM-DD HH24:MI:SS.FF9 TZH:TZM') AS tz, \
        HEXTORAW('00FF2780') AS raw_value, CAST(NULL AS VARCHAR2(10)) AS nil, \
        CAST(1.25 AS BINARY_DOUBLE) AS dbl, CAST(2.5 AS BINARY_FLOAT) AS flt FROM DUAL";
    let mut cursor = conn.query(sql, &[])?;
    let metadata: Vec<_> = cursor
        .columns()
        .iter()
        .map(|c| {
            format!(
                "{}:{}({},{})",
                c.name(),
                c.data_type(),
                c.precision(),
                c.scale()
            )
        })
        .collect();
    ensure!(cursor.columns()[0].name() == "BIG_NUM" && cursor.columns()[0].precision() == 38);
    let row = cursor.next().transpose()?.expect("One row");
    ensure!(row.get::<String>(0)? == "12345678901234567890123456789012345678");
    ensure!(row.get::<String>(1)? == "-123.45");
    let date = row.get::<OracleTimestamp>(2)?.to_string();
    let timestamp = row.get::<OracleTimestamp>(3)?.to_string();
    let timezone = row.get::<OracleTimestamp>(4)?.to_string();
    ensure!(date == "2026-11-28T00:00:00", "{date}");
    ensure!(timestamp == "2026-11-28T12:34:56.123456789", "{timestamp}");
    // beta.6 returns timezone-aware values as UTC; the original offset is not retained.
    ensure!(timezone == "2026-11-28T04:34:56.123456789Z", "{timezone}");
    let original_timezone = string(
        &conn,
        "SELECT TO_CHAR(TO_TIMESTAMP_TZ('2026-11-28 12:34:56.123456789 +08:00', \
        'YYYY-MM-DD HH24:MI:SS.FF9 TZH:TZM'), 'YYYY-MM-DD HH24:MI:SS.FF9 TZH:TZM') FROM DUAL",
        &[],
    )?;
    ensure!(original_timezone == "2026-11-28 12:34:56.123456789 +08:00");
    ensure!(row.get::<Vec<u8>>(5)? == [0, 255, 39, 128]);
    ensure!(row.get::<Option<String>>(6)?.is_none());
    ensure!(row.get::<f64>(7)? == 1.25 && row.get::<f32>(8)? == 2.5);
    let insert = format!("INSERT INTO {} (id, txt) VALUES (:1, :2)", h.table);
    ensure!(conn.execute(&insert, &[&1_i64, &"before"])?.rows_affected() == 1);
    ensure!(
        conn.execute(
            &format!("UPDATE {} SET txt='after' WHERE id=1", h.table),
            &[]
        )?
        .rows_affected()
            == 1
    );
    ensure!(
        conn.execute(
            &format!("UPDATE {} SET txt='after' WHERE id=999", h.table),
            &[]
        )?
        .rows_affected()
            == 0
    );
    ensure!(
        conn.execute(&format!("DELETE FROM {} WHERE id=1", h.table), &[])?
            .rows_affected()
            == 1
    );
    let error = conn
        .execute(
            &format!(
                "INSERT INTO {} (id, short_value) VALUES (2, 'too-long')",
                h.table
            ),
            &[],
        )
        .expect_err("Value must not truncate silently");
    ensure!(error.db_error_code() == Some(12899), "{error}");
    let error = conn
        .query("SELECT * FROM ND_SPIKE_NO_SUCH_TABLE", &[])
        .expect_err("Missing table must fail");
    ensure!(error.db_error_code() == Some(942), "{error}");
    conn.ping()?;
    conn.rollback()?;
    Ok(format!(
        "{}; date={date}; timestamp={timestamp}; timezone={timezone} (normalized to UTC; TO_CHAR retains {original_timezone}); affected rows=1/1/0/1; ORA-12899/00942 recoverable",
        metadata.join(", ")
    ))
}

fn payloads() -> (String, Vec<u8>) {
    let text = "中文繁體🦆𠮷 'LOB'\n".repeat(16_000);
    let bytes = (0..200_000).map(|i| (i % 256) as u8).collect();
    (text, bytes)
}

fn insert_lobs(h: &Harness, conn: &Connection, id: i64) -> Result<(String, Vec<u8>)> {
    let (text, bytes) = payloads();
    conn.execute(
        &format!(
            "INSERT INTO {} (id, c, nc, b) VALUES (:1, :2, :3, :4)",
            h.table
        ),
        &[&id, &text, &text, &bytes],
    )?;
    conn.commit()?;
    Ok((text, bytes))
}

pub fn lob_materialized(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    let (text, bytes) = insert_lobs(h, &conn, 10)?;
    // Read through a different connection so local temporary LOBs cannot satisfy the check.
    let reader = h.connect()?;
    let row = reader.query_row(
        &format!("SELECT c, nc, b FROM {} WHERE id=10", h.table),
        &[],
    )?;
    ensure!(row.get::<String>(0)? == text, "CLOB content mismatch");
    ensure!(row.get::<String>(1)? == text, "NCLOB content mismatch");
    ensure!(row.get::<Vec<u8>>(2)? == bytes, "BLOB content mismatch");
    Ok(format!(
        "CLOB/NCLOB={} Unicode scalars/{} UTF-8 bytes each; BLOB={} bytes; exact content on second connection",
        text.chars().count(),
        text.len(),
        bytes.len()
    ))
}

pub fn lob_locators(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    let (text, bytes) = insert_lobs(h, &conn, 11)?;
    let write_sql = format!("SELECT c, nc, b FROM {} WHERE id=11 FOR UPDATE", h.table);
    let mut row = conn
        .statement(&write_sql)?
        .fetch_lobs()
        .build()?
        .query_row(&[])?;
    for (index, expected) in [text.as_bytes(), text.as_bytes(), bytes.as_slice()]
        .into_iter()
        .enumerate()
    {
        let mut lob: Lob = row.take(index)?;
        lob.trim(0)?;
        lob.write_all(expected)?;
    }
    conn.commit()?;
    let reader = h.connect()?;
    let sql = format!("SELECT c, nc, b FROM {} WHERE id=11", h.table);
    let mut row = reader
        .statement(&sql)?
        .fetch_lobs()
        .build()?
        .query_row(&[])?;
    let mut sizes = Vec::new();
    for (index, expected) in [text.as_bytes(), text.as_bytes(), bytes.as_slice()]
        .into_iter()
        .enumerate()
    {
        let mut lob: Lob = row.take(index)?;
        sizes.push(lob.get_size()?);
        let mut actual = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let count = lob.read(&mut chunk)?;
            if count == 0 {
                break;
            }
            actual.extend_from_slice(&chunk[..count]);
        }
        ensure!(
            actual == expected,
            "Locator {index} content mismatch: {} vs {} bytes",
            actual.len(),
            expected.len()
        );
    }
    Ok(format!(
        "CLOB/NCLOB/BLOB locator sizes={sizes:?}; 4096-byte buffers read exact content across chunk boundaries"
    ))
}

pub fn pagination(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    let source = "SELECT LEVEL AS n FROM DUAL CONNECT BY LEVEL <= 5000";
    let offset =
        format!("SELECT n FROM ({source}) ORDER BY n OFFSET 4990 ROWS FETCH NEXT 10 ROWS ONLY");
    let rownum = format!(
        "SELECT n FROM (SELECT n, ROWNUM rn FROM ({source} ORDER BY n) WHERE ROWNUM <= 5000) WHERE rn > 4990 ORDER BY n"
    );
    let fetch = |sql: &str| -> Result<Vec<i64>> {
        conn.query(sql, &[])?
            .map(|r| Ok(r?.get::<i64>(0)?))
            .collect()
    };
    let expected: Vec<_> = (4991..=5000).collect();
    ensure!(fetch(&offset)? == expected && fetch(&rownum)? == expected);
    let sql = format!("{source} ORDER BY n");
    let mut cursor = conn
        .statement(&sql)?
        .prefetch_rows(7)
        .fetch_array_size(13)
        .build()?
        .query(&[])?;
    let mut count = 0;
    for row in &mut cursor {
        count += 1;
        ensure!(
            row?.get::<i64>(0)? == count,
            "Missing/duplicate/out-of-order row {count}"
        );
    }
    ensure!(count == 5000);
    let mut cursor = conn
        .statement(&sql)?
        .prefetch_rows(0)
        .fetch_array_size(5)
        .build()?
        .query(&[])?;
    for expected in 1..=3 {
        ensure!(cursor.next().transpose()?.expect("Row").get::<i64>(0)? == expected);
    }
    drop(cursor);
    ensure!(number(&conn, "SELECT 42 FROM DUAL", &[])? == 42);
    Ok("OFFSET/FETCH and ROWNUM pages agree; prefetch=7/fetch=13 yielded all 5000 rows; early cursor drop preserves session".into())
}
