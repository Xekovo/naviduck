//! Five-field cron schedule expression parser and macOS `launchd` user-agent backend
//! (`F-AUTO-005`, `90-backup-automation.md` §4.3). Zero GPUI dependencies.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use naviduck_model::automation::ScheduleSpec;
use naviduck_model::paths;

use crate::error::AutomationError;

/// Maximum number of `StartCalendarInterval` dictionaries generated for one plist.
pub const MAX_CALENDAR_INTERVALS: usize = 1000;

/// Five schedule fields corresponding to `ScheduleSetupWindowController`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleFieldKind {
    Hour,
    Minute,
    Weekday,
    Day,
    Month,
}

impl ScheduleFieldKind {
    pub fn range(self) -> (u32, u32) {
        match self {
            Self::Hour => (0, 23),
            Self::Minute => (0, 59),
            Self::Weekday => (0, 6),
            Self::Day => (1, 31),
            Self::Month => (1, 12),
        }
    }

    pub fn required(self) -> bool {
        matches!(self, Self::Hour | Self::Minute)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hour => "Hour",
            Self::Minute => "Minute",
            Self::Weekday => "Day of the Week",
            Self::Day => "Day",
            Self::Month => "Month",
        }
    }
}

/// Validated, sorted values for every schedule field (`None` = wildcard `*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSchedule {
    pub hour: Option<Vec<u32>>,
    pub minute: Option<Vec<u32>>,
    pub weekday: Option<Vec<u32>>,
    pub day: Option<Vec<u32>>,
    pub month: Option<Vec<u32>>,
}

/// One `launchd` `StartCalendarInterval` dictionary entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CalendarInterval {
    pub month: Option<u32>,
    pub day: Option<u32>,
    pub weekday: Option<u32>,
    pub hour: Option<u32>,
    pub minute: Option<u32>,
}

/// Parses one cron-like expression (`*`, `5`, `1,15`, `1-5`, `*/15`, `8-18/2`).
/// Returns `Ok(None)` when the field matches every value in its domain (`*`).
pub fn parse_cron_field(expr: &str, kind: ScheduleFieldKind) -> Result<Option<Vec<u32>>, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        if kind.required() {
            return Err(format!("{} is required", kind.label()));
        }
        return Ok(None);
    }
    if trimmed == "*" {
        return Ok(None);
    }

    let (min, max) = kind.range();
    let mut set = BTreeSet::new();

    for part in trimmed.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(format!("{}: empty list item in '{expr}'", kind.label()));
        }
        let (base, step) = match part.split_once('/') {
            Some((lhs, rhs)) => {
                let s = rhs
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("{}: invalid step '{rhs}'", kind.label()))?;
                if s == 0 {
                    return Err(format!("{}: step must be >= 1", kind.label()));
                }
                (lhs.trim(), Some(s))
            }
            None => (part, None),
        };

        let (start, end) = if base == "*" {
            (min, max)
        } else if let Some((a_str, b_str)) = base.split_once('-') {
            let a = a_str
                .trim()
                .parse::<u32>()
                .map_err(|_| format!("{}: invalid number '{a_str}'", kind.label()))?;
            let b = b_str
                .trim()
                .parse::<u32>()
                .map_err(|_| format!("{}: invalid number '{b_str}'", kind.label()))?;
            if a < min || b > max || a > b {
                return Err(format!(
                    "{}: range {a}-{b} out of bounds ({min}-{max})",
                    kind.label()
                ));
            }
            (a, b)
        } else {
            let a = base
                .parse::<u32>()
                .map_err(|_| format!("{}: invalid value '{base}'", kind.label()))?;
            if a < min || a > max {
                return Err(format!(
                    "{}: value {a} out of bounds ({min}-{max})",
                    kind.label()
                ));
            }
            if step.is_some() { (a, max) } else { (a, a) }
        };

        let step = step.unwrap_or(1);
        let mut cur = start;
        while cur <= end {
            set.insert(cur);
            match cur.checked_add(step) {
                Some(next) => cur = next,
                None => break,
            }
        }
    }

    if set.is_empty() {
        return Err(format!("{}: matched no values", kind.label()));
    }
    if set.len() == (max - min + 1) as usize {
        return Ok(None);
    }
    Ok(Some(set.into_iter().collect()))
}

/// Validates all five fields of `spec`.
pub fn validate_schedule(spec: &ScheduleSpec) -> Result<ParsedSchedule, String> {
    Ok(ParsedSchedule {
        hour: parse_cron_field(&spec.hour, ScheduleFieldKind::Hour)?,
        minute: parse_cron_field(&spec.minute, ScheduleFieldKind::Minute)?,
        weekday: parse_cron_field(&spec.weekday, ScheduleFieldKind::Weekday)?,
        day: parse_cron_field(&spec.day, ScheduleFieldKind::Day)?,
        month: parse_cron_field(&spec.month, ScheduleFieldKind::Month)?,
    })
}

/// Returns true when both `day` and `weekday` are constrained (non-wildcard), which macOS
/// `launchd` `StartCalendarInterval` evaluates with logical AND.
pub fn has_day_and_weekday_and_semantics(spec: &ScheduleSpec) -> bool {
    let day_set = parse_cron_field(&spec.day, ScheduleFieldKind::Day)
        .ok()
        .flatten()
        .is_some();
    let weekday_set = parse_cron_field(&spec.weekday, ScheduleFieldKind::Weekday)
        .ok()
        .flatten()
        .is_some();
    day_set && weekday_set
}

/// Expands a validated [`ScheduleSpec`] into macOS `launchd` `StartCalendarInterval` entries.
pub fn expand_calendar_intervals(spec: &ScheduleSpec) -> Result<Vec<CalendarInterval>, String> {
    let parsed = validate_schedule(spec)?;
    let months = opt_slice(&parsed.month);
    let days = opt_slice(&parsed.day);
    let weekdays = opt_slice(&parsed.weekday);
    let hours = opt_slice(&parsed.hour);
    let minutes = opt_slice(&parsed.minute);

    let total = months
        .len()
        .checked_mul(days.len())
        .and_then(|n| n.checked_mul(weekdays.len()))
        .and_then(|n| n.checked_mul(hours.len()))
        .and_then(|n| n.checked_mul(minutes.len()))
        .unwrap_or(usize::MAX);

    if total > MAX_CALENDAR_INTERVALS {
        return Err(format!(
            "Schedule expands to {total} calendar intervals (max {MAX_CALENDAR_INTERVALS}); simplify fields."
        ));
    }

    let mut out = Vec::with_capacity(total);
    for &month in &months {
        for &day in &days {
            for &weekday in &weekdays {
                for &hour in &hours {
                    for &minute in &minutes {
                        out.push(CalendarInterval {
                            month,
                            day,
                            weekday,
                            hour,
                            minute,
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

fn opt_slice(vals: &Option<Vec<u32>>) -> Vec<Option<u32>> {
    match vals {
        Some(v) => v.iter().copied().map(Some).collect(),
        None => vec![None],
    }
}

/// Sanitizes `job_id` into a canonical `launchd` label `com.ekovovo.naviduck.job.<id>`.
pub fn plist_label_for_job(job_id: &str) -> String {
    let sanitized: String = job_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let suffix = if sanitized.is_empty() {
        "job"
    } else {
        sanitized.as_str()
    };
    format!("com.ekovovo.naviduck.job.{suffix}")
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn render_interval_dict(interval: &CalendarInterval, indent: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("{indent}<dict>\n"));
    for (key, val) in [
        ("Month", interval.month),
        ("Day", interval.day),
        ("Weekday", interval.weekday),
        ("Hour", interval.hour),
        ("Minute", interval.minute),
    ] {
        if let Some(v) = val {
            out.push_str(&format!(
                "{indent}\t<key>{key}</key>\n{indent}\t<integer>{v}</integer>\n"
            ));
        }
    }
    out.push_str(&format!("{indent}</dict>\n"));
    out
}

/// Renders an XML macOS `launchd` user-agent `.plist` document with strict XML escaping.
pub fn render_launchd_plist(
    label: &str,
    executable: &Path,
    job_id: &str,
    config_dir: Option<&Path>,
    log_path: Option<&Path>,
    intervals: &[CalendarInterval],
) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
    );
    out.push_str("<plist version=\"1.0\">\n<dict>\n");
    out.push_str(&format!(
        "\t<key>Label</key>\n\t<string>{}</string>\n",
        xml_escape(label)
    ));
    out.push_str("\t<key>ProgramArguments</key>\n\t<array>\n");
    out.push_str(&format!(
        "\t\t<string>{}</string>\n",
        xml_escape(&executable.to_string_lossy())
    ));
    out.push_str("\t\t<string>--run-job</string>\n");
    out.push_str(&format!("\t\t<string>{}</string>\n", xml_escape(job_id)));
    out.push_str("\t\t<string>--trigger</string>\n\t\t<string>scheduled</string>\n");
    if let Some(dir) = config_dir {
        out.push_str("\t\t<string>--config-dir</string>\n");
        out.push_str(&format!(
            "\t\t<string>{}</string>\n",
            xml_escape(&dir.to_string_lossy())
        ));
    }
    out.push_str("\t</array>\n");

    out.push_str("\t<key>StartCalendarInterval</key>\n");
    if intervals.len() == 1 {
        out.push_str(&render_interval_dict(&intervals[0], "\t"));
    } else {
        out.push_str("\t<array>\n");
        for interval in intervals {
            out.push_str(&render_interval_dict(interval, "\t\t"));
        }
        out.push_str("\t</array>\n");
    }

    out.push_str("\t<key>RunAtLoad</key>\n\t<false/>\n");
    if let Some(log) = log_path {
        let escaped = xml_escape(&log.to_string_lossy());
        out.push_str(&format!(
            "\t<key>StandardOutPath</key>\n\t<string>{escaped}</string>\n"
        ));
        out.push_str(&format!(
            "\t<key>StandardErrorPath</key>\n\t<string>{escaped}</string>\n"
        ));
    }
    out.push_str("</dict>\n</plist>\n");
    out
}

/// System schedule agent controller (`MacosLaunchdController` or `MockLaunchdController`).
pub trait LaunchdController: Send + Sync {
    fn is_supported(&self) -> bool;
    fn plist_path(&self, label: &str) -> PathBuf;
    fn install_job(
        &self,
        job_id: &str,
        spec: &ScheduleSpec,
        executable: &Path,
        config_dir: Option<&Path>,
        log_path: Option<&Path>,
    ) -> Result<String, AutomationError>;
    fn uninstall_job(&self, job_id: &str, label: Option<&str>) -> Result<(), AutomationError>;
}

/// Abstraction over `launchctl` invocation so macOS controller tests never touch the host `launchd`.
pub trait LaunchctlRunner: Send + Sync {
    fn bootout(&self, domain_target: &str) -> Result<(), String>;
    fn bootstrap(&self, domain: &str, plist_path: &Path) -> Result<(), String>;
}

struct SystemLaunchctl;

impl LaunchctlRunner for SystemLaunchctl {
    fn bootout(&self, domain_target: &str) -> Result<(), String> {
        let output = Command::new("launchctl")
            .args(["bootout", domain_target])
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            return Ok(());
        }
        // `launchctl bootout` returns non-zero when the job is not currently loaded; ignore cleanly.
        Ok(())
    }

    fn bootstrap(&self, domain: &str, plist_path: &Path) -> Result<(), String> {
        let output = Command::new("launchctl")
            .arg("bootstrap")
            .arg(domain)
            .arg(plist_path)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            Err(if !stderr.is_empty() { stderr } else { stdout })
        }
    }
}

/// macOS `launchd` user-agent controller (`~/Library/LaunchAgents`).
pub struct MacosLaunchdController {
    agents_dir: PathBuf,
    uid: String,
    runner: Arc<dyn LaunchctlRunner>,
}

impl MacosLaunchdController {
    pub fn new(agents_dir: PathBuf, uid: String, runner: Arc<dyn LaunchctlRunner>) -> Self {
        Self {
            agents_dir,
            uid,
            runner,
        }
    }

    pub fn system_default() -> Self {
        let agents_dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library")
            .join("LaunchAgents");
        let uid = current_uid();
        Self::new(agents_dir, uid, Arc::new(SystemLaunchctl))
    }

    fn domain(&self) -> String {
        format!("gui/{}", self.uid)
    }
}

fn current_uid() -> String {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| o.status.success().then_some(o.stdout))
        .and_then(|b| String::from_utf8(b).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "501".to_string())
}

impl LaunchdController for MacosLaunchdController {
    fn is_supported(&self) -> bool {
        cfg!(target_os = "macos")
    }

    fn plist_path(&self, label: &str) -> PathBuf {
        self.agents_dir.join(format!("{label}.plist"))
    }

    fn install_job(
        &self,
        job_id: &str,
        spec: &ScheduleSpec,
        executable: &Path,
        config_dir: Option<&Path>,
        log_path: Option<&Path>,
    ) -> Result<String, AutomationError> {
        let intervals = expand_calendar_intervals(spec).map_err(AutomationError::Schedule)?;
        let label = spec
            .plist_label
            .clone()
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| plist_label_for_job(job_id));
        let plist_path = self.plist_path(&label);
        let xml =
            render_launchd_plist(&label, executable, job_id, config_dir, log_path, &intervals);

        // Unload any prior registration before rewriting the plist atomically.
        let _ = self.runner.bootout(&format!("{}/{label}", self.domain()));
        paths::write_atomic(&plist_path, xml.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&plist_path, std::fs::Permissions::from_mode(0o644));
        }
        self.runner
            .bootstrap(&self.domain(), &plist_path)
            .map_err(AutomationError::Launchd)?;
        Ok(label)
    }

    fn uninstall_job(&self, job_id: &str, label: Option<&str>) -> Result<(), AutomationError> {
        let label = label
            .filter(|l| !l.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| plist_label_for_job(job_id));
        let _ = self.runner.bootout(&format!("{}/{label}", self.domain()));
        let path = self.plist_path(&label);
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(AutomationError::Io(err)),
        }
    }
}

/// Non-macOS placeholder controller (preserves schedule metadata; system agent is macOS-first).
pub struct UnsupportedLaunchdController;

impl LaunchdController for UnsupportedLaunchdController {
    fn is_supported(&self) -> bool {
        false
    }

    fn plist_path(&self, label: &str) -> PathBuf {
        PathBuf::from(format!("{label}.plist"))
    }

    fn install_job(
        &self,
        _job_id: &str,
        spec: &ScheduleSpec,
        _executable: &Path,
        _config_dir: Option<&Path>,
        _log_path: Option<&Path>,
    ) -> Result<String, AutomationError> {
        validate_schedule(spec).map_err(AutomationError::Schedule)?;
        Err(AutomationError::Launchd(
            "System background scheduling via launchd is currently supported on macOS only."
                .to_string(),
        ))
    }

    fn uninstall_job(&self, _job_id: &str, _label: Option<&str>) -> Result<(), AutomationError> {
        Ok(())
    }
}

/// Returns the platform-appropriate [`LaunchdController`].
pub fn default_launchd_controller() -> Box<dyn LaunchdController> {
    if cfg!(target_os = "macos") {
        Box::new(MacosLaunchdController::system_default())
    } else {
        Box::new(UnsupportedLaunchdController)
    }
}

/// In-memory mock [`LaunchdController`] for UI & unit tests.
#[derive(Default)]
pub struct MockLaunchdController {
    pub agents_dir: Option<PathBuf>,
    pub installed: Mutex<Vec<(String, String, PathBuf)>>,
    pub uninstalled: Mutex<Vec<(String, Option<String>)>>,
}

impl LaunchdController for MockLaunchdController {
    fn is_supported(&self) -> bool {
        true
    }

    fn plist_path(&self, label: &str) -> PathBuf {
        self.agents_dir
            .as_deref()
            .unwrap_or_else(|| Path::new("/tmp"))
            .join(format!("{label}.plist"))
    }

    fn install_job(
        &self,
        job_id: &str,
        spec: &ScheduleSpec,
        executable: &Path,
        config_dir: Option<&Path>,
        log_path: Option<&Path>,
    ) -> Result<String, AutomationError> {
        let intervals = expand_calendar_intervals(spec).map_err(AutomationError::Schedule)?;
        let label = plist_label_for_job(job_id);
        let xml =
            render_launchd_plist(&label, executable, job_id, config_dir, log_path, &intervals);
        let path = self.plist_path(&label);
        if let Some(dir) = &self.agents_dir {
            std::fs::create_dir_all(dir)?;
            paths::write_atomic(&path, xml.as_bytes())?;
        }
        self.installed
            .lock()
            .unwrap()
            .push((label.clone(), xml, path));
        Ok(label)
    }

    fn uninstall_job(&self, job_id: &str, label: Option<&str>) -> Result<(), AutomationError> {
        let resolved = label
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| plist_label_for_job(job_id));
        if self.agents_dir.is_some() {
            let _ = std::fs::remove_file(self.plist_path(&resolved));
        }
        self.uninstalled
            .lock()
            .unwrap()
            .push((job_id.to_string(), label.map(ToOwned::to_owned)));
        Ok(())
    }
}

/// Formats a concise human-readable cron pattern (`m h d M w`).
pub fn format_cron_summary(spec: &ScheduleSpec) -> String {
    format!(
        "{} {} {} {} {}",
        spec.minute.trim(),
        spec.hour.trim(),
        spec.day.trim(),
        spec.month.trim(),
        spec.weekday.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RecordingLaunchctl {
        calls: Mutex<Vec<String>>,
    }

    impl LaunchctlRunner for RecordingLaunchctl {
        fn bootout(&self, domain_target: &str) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("bootout {domain_target}"));
            Ok(())
        }

        fn bootstrap(&self, domain: &str, plist_path: &Path) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("bootstrap {domain} {}", plist_path.display()));
            Ok(())
        }
    }

    #[test]
    fn parses_cron_expressions_and_rejects_invalid_ranges() {
        assert_eq!(
            parse_cron_field("*", ScheduleFieldKind::Hour).unwrap(),
            None
        );
        assert_eq!(
            parse_cron_field("0", ScheduleFieldKind::Minute).unwrap(),
            Some(vec![0])
        );
        assert_eq!(
            parse_cron_field("1,15", ScheduleFieldKind::Day).unwrap(),
            Some(vec![1, 15])
        );
        assert_eq!(
            parse_cron_field("1-5", ScheduleFieldKind::Weekday).unwrap(),
            Some(vec![1, 2, 3, 4, 5])
        );
        assert_eq!(
            parse_cron_field("*/15", ScheduleFieldKind::Minute).unwrap(),
            Some(vec![0, 15, 30, 45])
        );
        assert_eq!(
            parse_cron_field("8-14/2", ScheduleFieldKind::Hour).unwrap(),
            Some(vec![8, 10, 12, 14])
        );

        assert!(parse_cron_field("", ScheduleFieldKind::Hour).is_err());
        assert!(parse_cron_field("", ScheduleFieldKind::Minute).is_err());
        assert_eq!(parse_cron_field("", ScheduleFieldKind::Day).unwrap(), None);
        assert!(parse_cron_field("24", ScheduleFieldKind::Hour).is_err());
        assert!(parse_cron_field("0", ScheduleFieldKind::Day).is_err());
        assert!(parse_cron_field("13", ScheduleFieldKind::Month).is_err());
        assert!(parse_cron_field("7", ScheduleFieldKind::Weekday).is_err());
        assert!(parse_cron_field("5-2", ScheduleFieldKind::Hour).is_err());
        assert!(parse_cron_field("*/0", ScheduleFieldKind::Minute).is_err());
    }

    #[test]
    fn expands_intervals_and_enforces_bound() {
        let spec = ScheduleSpec {
            enabled: true,
            hour: "2,14".into(),
            minute: "0,30".into(),
            weekday: "1-5".into(),
            day: "*".into(),
            month: "*".into(),
            plist_label: None,
        };
        let intervals = expand_calendar_intervals(&spec).unwrap();
        assert_eq!(intervals.len(), 2 * 2 * 5);
        assert_eq!(intervals[0].hour, Some(2));
        assert_eq!(intervals[0].minute, Some(0));
        assert_eq!(intervals[0].weekday, Some(1));
        assert_eq!(intervals[0].day, None);
        assert_eq!(intervals[0].month, None);

        let too_many = ScheduleSpec {
            enabled: true,
            hour: "0-22".into(),
            minute: "0-58".into(),
            weekday: "*".into(),
            day: "*".into(),
            month: "*".into(),
            plist_label: None,
        };
        let err = expand_calendar_intervals(&too_many).unwrap_err();
        assert!(err.contains("1357"));
    }

    #[test]
    fn macos_launchd_controller_installs_escapes_xml_and_uninstalls_idempotently() {
        let dir = std::env::temp_dir().join(format!(
            "naviduck-launchd-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let runner = Arc::new(RecordingLaunchctl {
            calls: Mutex::new(Vec::new()),
        });
        let ctrl = MacosLaunchdController::new(dir.clone(), "501".into(), runner.clone());

        let spec = ScheduleSpec {
            enabled: true,
            hour: "3".into(),
            minute: "15".into(),
            weekday: "*".into(),
            day: "*".into(),
            month: "*".into(),
            plist_label: None,
        };
        let job_id = "job/a&b<1>";
        let label = ctrl
            .install_job(
                job_id,
                &spec,
                Path::new("/Applications/Naviduck & Tools/naviduck"),
                Some(&dir.join("cfg&dir")),
                Some(&dir.join("log.txt")),
            )
            .unwrap();
        assert_eq!(label, "com.ekovovo.naviduck.job.job_a_b_1_");

        let plist_path = ctrl.plist_path(&label);
        let xml = std::fs::read_to_string(&plist_path).unwrap();
        assert!(xml.contains("&amp;"));
        assert!(xml.contains("&lt;1&gt;"));
        assert!(xml.contains("<key>Hour</key>\n\t\t<integer>3</integer>"));
        assert!(xml.contains("<key>Minute</key>\n\t\t<integer>15</integer>"));
        assert!(xml.contains("<string>--run-job</string>"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&plist_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o644);
        }

        // Reinstall + uninstall idempotency
        ctrl.uninstall_job(job_id, Some(&label)).unwrap();
        assert!(!plist_path.exists());
        ctrl.uninstall_job(job_id, Some(&label)).unwrap();

        let calls = runner.calls.lock().unwrap().clone();
        assert_eq!(
            calls[0],
            "bootout gui/501/com.ekovovo.naviduck.job.job_a_b_1_"
        );
        assert!(calls[1].starts_with("bootstrap gui/501 "));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
