use std::{
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use oracledb::ErrorKind;

use crate::harness::{Harness, number, string};

pub fn ordinary_permission(h: &Harness) -> Result<String> {
    let victim = h.connect()?;
    let ordinary = h.connect()?;
    ensure!(
        number(
            &ordinary,
            "SELECT COUNT(*) FROM session_privs WHERE privilege='ALTER SYSTEM'",
            &[]
        )? == 0
    );
    let error = ordinary
        .execute(
            &format!(
                "ALTER SYSTEM CANCEL SQL '{},{}'",
                victim.session_id()?,
                victim.serial_num()?
            ),
            &[],
        )
        .expect_err("Ordinary user must not have administrator cancellation privileges");
    ensure!(
        error.db_error_code() == Some(1031),
        "Expected ORA-01031, got {error}"
    );
    victim.ping()?;
    Ok("CONFIRMED LIMITATION: beta.6 has no public cancel/break API; ordinary user's ALTER SYSTEM CANCEL SQL returns ORA-01031".into())
}

pub fn admin_cancel(h: &Harness) -> Result<String> {
    let victim = h.connect()?;
    let sid = victim.session_id()?;
    let serial = victim.serial_num()?;
    victim.execute(
        &format!(
            "INSERT INTO {} (id, txt) VALUES (40, 'pending before cancel')",
            h.table
        ),
        &[],
    )?;
    let admin = h.connect_as("SYSTEM")?;
    let worker = thread::spawn(move || {
        let result = victim.execute("BEGIN DBMS_SESSION.SLEEP(12); END;", &[]);
        (victim, result)
    });
    // Poll the actual server wait to avoid racing a cancellation against query submission.
    let cancelled = (|| -> Result<Instant> {
        let wait = Instant::now();
        loop {
            let event = string(
                &admin,
                "SELECT event FROM v$session WHERE sid=:1 AND serial#=:2 AND status='ACTIVE'",
                &[&(sid as i64), &(serial as i64)],
            );
            if event
                .as_deref()
                .is_ok_and(|event| event == "PL/SQL lock timer")
            {
                break;
            }
            ensure!(
                wait.elapsed() < Duration::from_secs(5),
                "Victim did not enter DBMS_SESSION.SLEEP"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let start = Instant::now();
        admin.execute(&format!("ALTER SYSTEM CANCEL SQL '{sid},{serial}'"), &[])?;
        Ok(start)
    })();
    // Always join, including when observation or cancellation fails. The sleep is bounded.
    let (victim, result) = worker
        .join()
        .map_err(|_| anyhow::anyhow!("Cancellation worker panicked"))?;
    let elapsed = cancelled?.elapsed();
    let error = result.expect_err("Cancelled statement must return an error");
    ensure!(
        error.db_error_code() == Some(1013),
        "Expected ORA-01013, got {error}"
    );
    victim.ping()?;
    ensure!(victim.session_id()? == sid && victim.serial_num()? == serial);
    let count = format!("SELECT COUNT(*) FROM {} WHERE id=40", h.table);
    ensure!(
        number(&victim, &count, &[])? == 1,
        "Cancellation lost the pending transaction"
    );
    let observer = h.connect()?;
    ensure!(
        number(&observer, &count, &[])? == 0,
        "Cancellation committed the pending transaction"
    );
    victim.rollback()?;
    ensure!(number(&victim, &count, &[])? == 0);
    Ok(format!(
        "SYSTEM CANCEL SQL in {} ms; victim=ORA-01013; same SID/serial reusable; pending DML remains uncommitted and rolls back",
        elapsed.as_millis()
    ))
}

pub fn call_timeout(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    conn.execute(
        &format!(
            "INSERT INTO {} (id, txt) VALUES (41, 'pending before timeout')",
            h.table
        ),
        &[],
    )?;
    conn.set_call_timeout(Some(Duration::from_millis(200)))?;
    let start = Instant::now();
    let error = conn
        .execute("BEGIN DBMS_SESSION.SLEEP(3); END;", &[])
        .expect_err("Configured call timeout must interrupt the wait");
    ensure!(
        matches!(
            error.kind(),
            ErrorKind::CallTimeoutExceeded | ErrorKind::UnableToRecover
        ),
        "Unexpected timeout error: {error}"
    );
    let elapsed = start.elapsed();
    let reset = conn.set_call_timeout(Some(Duration::from_secs(5)));
    // Probe even when setting the timeout on a closed connection fails.
    let reused = conn
        .ping()
        .and_then(|_| conn.query_row("SELECT 42 FROM DUAL", &[]));
    let observer = h.connect()?;
    let count = format!("SELECT COUNT(*) FROM {} WHERE id=41", h.table);
    ensure!(
        number(&observer, &count, &[])? == 0,
        "Timeout committed pending DML"
    );
    let evidence = match reused {
        Ok(row) => {
            reset?;
            ensure!(row.get::<i64>(0)? == 42);
            ensure!(
                number(&conn, &count, &[])? == 1,
                "Timeout lost the transaction"
            );
            conn.rollback()?;
            ensure!(number(&conn, &count, &[])? == 0);
            "session reusable; pending transaction retained and rolled back".to_string()
        }
        Err(reuse_error) => {
            ensure!(
                matches!(error.kind(), ErrorKind::UnableToRecover),
                "{reuse_error}"
            );
            ensure!(number(&observer, "SELECT 42 FROM DUAL", &[])? == 42);
            // The server can finish its bounded sleep before noticing the closed socket.
            // Acquiring this lock proves the old transaction has released its locks.
            observer.execute(
                &format!("LOCK TABLE {} IN EXCLUSIVE MODE WAIT 5", h.table),
                &[],
            )?;
            ensure!(number(&observer, &count, &[])? == 0);
            observer.rollback()?;
            format!(
                "CONFIRMED LIMITATION: session unusable ({reuse_error}); fresh connection works; old transaction released its lock without committing; reconnect must report lost transaction and never replay it"
            )
        }
    };
    ensure!(
        elapsed < Duration::from_secs(2),
        "Timeout exceeded bounded recovery time: {elapsed:?}"
    );
    Ok(format!(
        "200ms call timeout returned in {} ms: {error}; {evidence}; this does not provide an on-demand cancel handle",
        elapsed.as_millis()
    ))
}
