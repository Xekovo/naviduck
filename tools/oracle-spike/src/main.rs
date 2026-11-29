mod basic;
mod cancellation;
mod data;
mod harness;
mod transactions;

use std::{env, fs, time::Instant};

use anyhow::{Context, Result, ensure};
use harness::Harness;
use serde_json::json;

type Check = (&'static str, fn(&Harness) -> Result<String>);

fn main() -> Result<()> {
    let harness = Harness::from_env()?;
    println!(
        "Oracle Thin spike: oracledb 26.0.0-beta.6; {}",
        harness.connect_string()
    );
    let checks: &[Check] = &[
        ("connection_and_authentication", basic::connection),
        ("descriptor_tns_sid", basic::connection_forms),
        ("catalog_and_ddl", basic::catalog),
        ("unicode_and_bindings", data::unicode),
        ("types_and_metadata", data::types),
        ("lob_materialized", data::lob_materialized),
        ("lob_locators", data::lob_locators),
        ("transactions_and_savepoints", transactions::transactions),
        ("ddl_implicit_commit", transactions::ddl_commit),
        ("pagination_and_incremental_fetch", data::pagination),
        ("explain_and_schema_context", basic::explain_context),
        (
            "ordinary_cancel_permission",
            cancellation::ordinary_permission,
        ),
        ("admin_cancel_and_session_reuse", cancellation::admin_cancel),
        ("call_timeout_and_session_reuse", cancellation::call_timeout),
        ("blocking_worker_contract", basic::blocking_worker),
        ("tls_configuration_surface", basic::tls_configuration),
    ];
    if let Err(error) = harness.prepare() {
        let cleanup = harness.cleanup();
        return Err(error).context(format!("Fixture setup failed; cleanup: {cleanup:?}"));
    }
    let mut results = Vec::new();
    for (name, check) in checks {
        let start = Instant::now();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(&harness)));
        let result = match outcome {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!("Driver or probe panicked; see stderr")),
        };
        let passed = result.is_ok();
        let evidence = match result {
            Ok(evidence) => evidence,
            Err(error) => format!("{error:#}"),
        };
        println!(
            "{} {name}: {evidence}",
            if passed { "PASS" } else { "FAIL" }
        );
        results.push(json!({
            "name": name, "passed": passed, "elapsed_ms": start.elapsed().as_millis(),
            "evidence": evidence,
        }));
    }
    let cleanup = harness.cleanup();
    let failed = results.iter().filter(|r| r["passed"] == false).count();
    let report = json!({
        "driver": "oracledb 26.0.0-beta.6",
        "endpoint": harness.connect_string(),
        "passed": results.len() - failed, "failed": failed,
        "cleanup": cleanup.as_ref().map(|_| "ok".to_string()).unwrap_or_else(ToString::to_string),
        "checks": results,
    });
    if let Ok(path) = env::var("NAVIDUCK_ORACLE_REPORT") {
        fs::write(&path, serde_json::to_string_pretty(&report)?)
            .with_context(|| format!("Write report {path}"))?;
    }
    println!(
        "RESULT: {} passed, {failed} failed; cleanup {}",
        checks.len() - failed,
        if cleanup.is_ok() { "ok" } else { "FAILED" }
    );
    cleanup?;
    ensure!(failed == 0, "{failed} Oracle spike checks failed");
    Ok(())
}
