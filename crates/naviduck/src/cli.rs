//! Non-GUI CLI entry points (`naviduck --run-job <id>`, `90-backup-automation.md` §2.2).
//! Runs before GPUI / AppKit initialization so macOS `launchd` triggers never open a window or
//! bounce a Dock icon.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use naviduck_automation_core::batch::{BatchRunOptions, BatchRunTrigger, run_batch_job};
use naviduck_automation_core::smtp::LettreSmtpSender;
use naviduck_model::automation::{JobRunStatus, load_job_in};
use naviduck_model::crypto::Key;
use naviduck_model::queries::encode_segment;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliRunJobArgs {
    pub job_id: String,
    pub config_dir: Option<PathBuf>,
    pub trigger: BatchRunTrigger,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliParseResult {
    RunGui,
    RunJob(CliRunJobArgs),
    Error(String),
}

/// Parses process arguments. Returns [`CliParseResult::RunGui`] unless `--run-job` is given.
pub fn parse_cli_args<I>(args: I) -> CliParseResult
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter().skip(1);
    let mut job_id: Option<String> = None;
    let mut config_dir: Option<PathBuf> = None;
    let mut trigger = BatchRunTrigger::Manual;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--run-job" => {
                let Some(val) = iter.next() else {
                    return CliParseResult::Error("missing value for --run-job <job_id>".into());
                };
                if val.trim().is_empty() {
                    return CliParseResult::Error("--run-job <job_id> cannot be empty".into());
                }
                job_id = Some(val);
            }
            "--config-dir" => {
                let Some(val) = iter.next() else {
                    return CliParseResult::Error("missing value for --config-dir <path>".into());
                };
                config_dir = Some(PathBuf::from(val));
            }
            "--trigger" => {
                let Some(val) = iter.next() else {
                    return CliParseResult::Error(
                        "missing value for --trigger <manual|scheduled>".into(),
                    );
                };
                trigger = match val.as_str() {
                    "manual" => BatchRunTrigger::Manual,
                    "scheduled" => BatchRunTrigger::Scheduled,
                    other => {
                        return CliParseResult::Error(format!(
                            "invalid --trigger '{other}' (expected manual or scheduled)"
                        ));
                    }
                };
            }
            _ if arg.starts_with("--run-job=") => {
                let val = arg.trim_start_matches("--run-job=").trim();
                if val.is_empty() {
                    return CliParseResult::Error("--run-job <job_id> cannot be empty".into());
                }
                job_id = Some(val.to_string());
            }
            _ if arg.starts_with("--config-dir=") => {
                let val = arg.trim_start_matches("--config-dir=");
                if !val.is_empty() {
                    config_dir = Some(PathBuf::from(val));
                }
            }
            _ if arg.starts_with("--trigger=") => {
                let val = arg.trim_start_matches("--trigger=");
                trigger = match val {
                    "manual" => BatchRunTrigger::Manual,
                    "scheduled" => BatchRunTrigger::Scheduled,
                    other => {
                        return CliParseResult::Error(format!(
                            "invalid --trigger '{other}' (expected manual or scheduled)"
                        ));
                    }
                };
            }
            _ => {}
        }
    }

    match job_id {
        Some(id) => CliParseResult::RunJob(CliRunJobArgs {
            job_id: id,
            config_dir,
            trigger,
        }),
        None => CliParseResult::RunGui,
    }
}

/// Runs a batch job headlessly and returns the process exit code (`0` on full success).
pub fn run_job_cli(args: CliRunJobArgs) -> i32 {
    run_job_cli_with_key(args, None)
}

pub fn run_job_cli_with_key(args: CliRunJobArgs, key_override: Option<Key>) -> i32 {
    let config_root = args
        .config_dir
        .clone()
        .unwrap_or_else(naviduck_model::paths::config_dir);

    let migration = naviduck_model::migration::migrate_config_dir(&config_root);
    let log_root = if args.config_dir.is_some() {
        config_root.join("logs")
    } else {
        naviduck_model::paths::log_dir()
    };
    let auto_log_dir = log_root.join("automation");
    let _ = std::fs::create_dir_all(&auto_log_dir);
    naviduck_db::log::set_dir(log_root);

    let log_name = format!("{}.log", encode_segment(&args.job_id));
    let appender = tracing_appender::rolling::never(&auto_log_dir, log_name);
    let (writer, _guard) = tracing_appender::non_blocking(appender);
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("NAVIDUCK_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .with_writer(writer)
        .with_ansi(false)
        .try_init();

    if migration.has_failures() {
        for f in &migration.failures {
            tracing::warn!(path = %f.path.display(), detail = %f.detail, "config migration warning");
        }
    }

    let job = match load_job_in(&config_root, &args.job_id) {
        Ok(job) => job,
        Err(err) => {
            tracing::error!(job_id = %args.job_id, %err, "failed to load batch job");
            eprintln!("failed to load batch job '{}': {err}", args.job_id);
            return 2;
        }
    };

    let opts = BatchRunOptions {
        config_root,
        trigger: args.trigger,
        non_interactive: true,
        key_override,
        smtp_sender: Arc::new(LettreSmtpSender),
    };

    let record = naviduck_db::runtime::runtime().block_on(run_batch_job(
        job,
        opts,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(None)),
        |ev| {
            if let naviduck_automation_core::batch::BatchJobEvent::LogLine(line) = ev {
                tracing::info!("{line}");
            }
        },
    ));

    println!(
        "job={} status={} succeeded={}/{} failed={} elapsed_ms={}",
        record.job_id,
        record.summary.status.key(),
        record.summary.tasks_succeeded,
        record.summary.tasks_total,
        record.summary.tasks_failed,
        record.summary.elapsed_ms
    );

    if record.summary.status == JobRunStatus::Success {
        0
    } else {
        if let Some(err) = record.summary.error_summary {
            eprintln!("error: {err}");
        }
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_run_job_flags_and_defaults_to_gui() {
        assert_eq!(
            parse_cli_args(["naviduck".to_string()]),
            CliParseResult::RunGui
        );
        assert_eq!(
            parse_cli_args([
                "naviduck".into(),
                "--run-job".into(),
                "job-123".into(),
                "--config-dir".into(),
                "/tmp/nv".into(),
                "--trigger".into(),
                "scheduled".into(),
            ]),
            CliParseResult::RunJob(CliRunJobArgs {
                job_id: "job-123".into(),
                config_dir: Some(PathBuf::from("/tmp/nv")),
                trigger: BatchRunTrigger::Scheduled,
            })
        );
        assert!(matches!(
            parse_cli_args(["naviduck".into(), "--run-job".into()]),
            CliParseResult::Error(_)
        ));
        assert!(matches!(
            parse_cli_args([
                "naviduck".into(),
                "--run-job".into(),
                "j1".into(),
                "--trigger".into(),
                "bogus".into(),
            ]),
            CliParseResult::Error(_)
        ));
    }
}
