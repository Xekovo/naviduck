//! SMTP email notification sender using `lettre` + `rustls` (`ring`) with attachment size
//! bounds and mockable transport (`F-AUTO-004`, `90-backup-automation.md` §4.2).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Mutex;

use lettre::message::{Attachment, MultiPart, SinglePart, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport as _, Message, Tokio1Executor};
use naviduck_model::automation::SmtpSecurity;

use crate::error::AutomationError;

/// Default total email attachment cap (25 MiB).
pub const DEFAULT_MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtpCredentials {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub username: String,
    pub password: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailPayload {
    pub from: String,
    pub to: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<PathBuf>,
    pub max_attachment_bytes: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SmtpSendReport {
    pub attached_files: Vec<PathBuf>,
    pub skipped_attachments: Vec<(PathBuf, String)>,
}

pub trait SmtpSender: Send + Sync {
    fn send<'a>(
        &'a self,
        creds: &'a SmtpCredentials,
        payload: &'a EmailPayload,
    ) -> Pin<Box<dyn Future<Output = Result<SmtpSendReport, AutomationError>> + Send + 'a>>;
}

fn content_type_for(path: &Path) -> ContentType {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("sql") | Some("txt") | Some("log") => {
            ContentType::parse("text/plain; charset=utf-8").unwrap()
        }
        Some("csv") => ContentType::parse("text/csv; charset=utf-8").unwrap(),
        Some("html") | Some("htm") => ContentType::parse("text/html; charset=utf-8").unwrap(),
        Some("json") => ContentType::parse("application/json").unwrap(),
        Some("xml") => ContentType::parse("application/xml").unwrap(),
        Some("xlsx") => {
            ContentType::parse("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
                .unwrap()
        }
        _ => ContentType::parse("application/octet-stream").unwrap(),
    }
}

pub type PreparedAttachment = (PathBuf, String, Vec<u8>, ContentType);
pub type SkippedAttachment = (PathBuf, String);

/// Validates and loads attachments up to `max_total_bytes` without exceeding memory limits.
pub fn prepare_attachments(
    attachments: &[PathBuf],
    max_total_bytes: usize,
) -> (Vec<PreparedAttachment>, Vec<SkippedAttachment>) {
    let mut loaded = Vec::new();
    let mut skipped = Vec::new();
    let mut total_bytes = 0usize;

    for path in attachments {
        let meta = match std::fs::metadata(path) {
            Ok(m) if m.is_file() => m,
            Ok(_) => {
                skipped.push((path.clone(), "not a regular file".to_string()));
                continue;
            }
            Err(err) => {
                skipped.push((path.clone(), format!("cannot access file: {err}")));
                continue;
            }
        };
        let len = meta.len() as usize;
        if total_bytes.saturating_add(len) > max_total_bytes {
            skipped.push((
                path.clone(),
                format!("skipped: exceeds total attachment limit ({max_total_bytes} bytes)"),
            ));
            continue;
        }
        match std::fs::read(path) {
            Ok(bytes) => {
                total_bytes = total_bytes.saturating_add(bytes.len());
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "attachment.bin".to_string());
                loaded.push((path.clone(), name, bytes, content_type_for(path)));
            }
            Err(err) => {
                skipped.push((path.clone(), format!("failed to read file: {err}")));
            }
        }
    }

    (loaded, skipped)
}

pub fn build_lettre_message(
    payload: &EmailPayload,
) -> Result<(Message, SmtpSendReport), AutomationError> {
    if payload.from.trim().is_empty() {
        return Err(AutomationError::Smtp(
            "sender address (From) is empty".into(),
        ));
    }
    let from_mbox = payload
        .from
        .trim()
        .parse()
        .map_err(|e| AutomationError::Smtp(format!("invalid sender address: {e}")))?;

    let mut builder = Message::builder()
        .from(from_mbox)
        .subject(payload.subject.clone());

    let mut any_to = false;
    for raw_to in &payload.to {
        let trimmed = raw_to.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mbox = trimmed
            .parse()
            .map_err(|e| AutomationError::Smtp(format!("invalid recipient '{trimmed}': {e}")))?;
        builder = builder.to(mbox);
        any_to = true;
    }
    if !any_to {
        return Err(AutomationError::Smtp(
            "no valid recipients specified".into(),
        ));
    }

    let (loaded, skipped) = prepare_attachments(&payload.attachments, payload.max_attachment_bytes);
    let attached_files: Vec<PathBuf> = loaded.iter().map(|(p, _, _, _)| p.clone()).collect();

    let message = if loaded.is_empty() {
        builder
            .body(payload.body.clone())
            .map_err(|e| AutomationError::Smtp(format!("failed to compose email: {e}")))?
    } else {
        let mut multi = MultiPart::mixed().singlepart(SinglePart::plain(payload.body.clone()));
        for (_, filename, bytes, ct) in loaded {
            multi = multi.singlepart(Attachment::new(filename).body(bytes, ct));
        }
        builder
            .multipart(multi)
            .map_err(|e| AutomationError::Smtp(format!("failed to compose email: {e}")))?
    };

    Ok((
        message,
        SmtpSendReport {
            attached_files,
            skipped_attachments: skipped,
        },
    ))
}

/// Real `lettre` SMTP sender using `tokio1-rustls-tls` + `ring`.
#[derive(Default)]
pub struct LettreSmtpSender;

impl SmtpSender for LettreSmtpSender {
    fn send<'a>(
        &'a self,
        creds: &'a SmtpCredentials,
        payload: &'a EmailPayload,
    ) -> Pin<Box<dyn Future<Output = Result<SmtpSendReport, AutomationError>> + Send + 'a>> {
        Box::pin(async move {
            if creds.host.trim().is_empty() {
                return Err(AutomationError::Smtp("SMTP host is empty".into()));
            }
            let (message, report) = build_lettre_message(payload)?;

            let mut transport_builder = match creds.security {
                SmtpSecurity::StartTls => {
                    AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(creds.host.trim())
                        .map_err(|e| AutomationError::Smtp(format!("SMTP STARTTLS init: {e}")))?
                        .port(creds.port)
                }
                SmtpSecurity::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(creds.host.trim())
                    .map_err(|e| AutomationError::Smtp(format!("SMTP TLS init: {e}")))?
                    .port(creds.port),
                SmtpSecurity::None => {
                    AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(creds.host.trim())
                        .port(creds.port)
                }
            };

            if !creds.username.trim().is_empty() || creds.password.is_some() {
                transport_builder = transport_builder.credentials(Credentials::new(
                    creds.username.trim().to_string(),
                    creds.password.clone().unwrap_or_default(),
                ));
            }

            let transport = transport_builder.build();
            transport
                .send(message)
                .await
                .map_err(|e| AutomationError::Smtp(e.to_string()))?;
            Ok(report)
        })
    }
}

/// Recording mock SMTP sender for headless tests.
#[derive(Default)]
pub struct MockSmtpSender {
    pub sent: Mutex<Vec<(SmtpCredentials, EmailPayload, SmtpSendReport)>>,
    pub fail_with: Mutex<Option<String>>,
}

impl SmtpSender for MockSmtpSender {
    fn send<'a>(
        &'a self,
        creds: &'a SmtpCredentials,
        payload: &'a EmailPayload,
    ) -> Pin<Box<dyn Future<Output = Result<SmtpSendReport, AutomationError>> + Send + 'a>> {
        Box::pin(async move {
            if let Some(err) = self.fail_with.lock().unwrap().clone() {
                return Err(AutomationError::Smtp(err));
            }
            let (_, report) = build_lettre_message(payload)?;
            self.sent
                .lock()
                .unwrap()
                .push((creds.clone(), payload.clone(), report.clone()));
            Ok(report)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_attachment_size_cap_and_records_skips() {
        let dir = std::env::temp_dir().join(format!(
            "naviduck-smtp-att-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let small = dir.join("summary.sql");
        let big = dir.join("huge.ndbak");
        let missing = dir.join("missing.csv");
        std::fs::write(&small, b"SELECT 1;\n").unwrap();
        std::fs::write(&big, vec![b'A'; 1024]).unwrap();

        let (loaded, skipped) =
            prepare_attachments(&[small.clone(), big.clone(), missing.clone()], 512);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].0, small);
        assert_eq!(skipped.len(), 2);
        assert_eq!(skipped[0].0, big);
        assert!(skipped[0].1.contains("limit"));
        assert_eq!(skipped[1].0, missing);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_lettre_mime_message_with_attachments_and_validates_addresses() {
        let dir = std::env::temp_dir().join(format!(
            "naviduck-smtp-mime-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let att_path = dir.join("report.csv");
        std::fs::write(&att_path, "id,name\n1,alice\n").unwrap();

        let payload = EmailPayload {
            from: "naviduck@example.com".into(),
            to: vec!["ops@example.com".into(), "dba@example.com".into()],
            subject: "Batch Job Report".into(),
            body: "Batch job finished cleanly.".into(),
            attachments: vec![att_path.clone()],
            max_attachment_bytes: DEFAULT_MAX_ATTACHMENT_BYTES,
        };
        let (message, report) = build_lettre_message(&payload).unwrap();
        assert_eq!(report.attached_files, vec![att_path]);
        assert!(report.skipped_attachments.is_empty());

        let mime = String::from_utf8(message.formatted()).unwrap();
        assert!(mime.contains("From: naviduck@example.com"));
        assert!(mime.contains("ops@example.com"));
        assert!(mime.contains("dba@example.com"));
        assert!(mime.contains("Subject: Batch Job Report"));
        assert!(mime.contains("filename=\"report.csv\""));
        assert!(mime.contains("Batch job finished cleanly."));

        let empty_to = EmailPayload {
            to: Vec::new(),
            ..payload
        };
        assert!(build_lettre_message(&empty_to).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
