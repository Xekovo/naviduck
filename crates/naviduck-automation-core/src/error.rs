//! Structured errors for non-GPUI automation core operations.

use naviduck_model::transfer::TransferError;

#[derive(Debug, thiserror::Error)]
pub enum AutomationError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid archive format: {0}")]
    InvalidArchive(String),
    #[error("unsupported archive version: {0}")]
    UnsupportedVersion(u32),
    #[error("password required to open encrypted backup")]
    PasswordRequired,
    #[error("wrong backup password or corrupted ciphertext")]
    WrongPasswordOrCorrupt,
    #[error("archive checksum mismatch (file is corrupted or truncated)")]
    ChecksumMismatch,
    #[error("archive ended unexpectedly (truncated)")]
    TruncatedArchive,
    #[error("database error: {0}")]
    Db(#[from] naviduck_db::DbError),
    #[error("operation cancelled")]
    Cancelled,
    #[error("session connection lost with unknown statement outcome")]
    OutcomeUnknown,
    #[error("invalid option: {0}")]
    InvalidOption(String),
    #[error("invalid schedule: {0}")]
    Schedule(String),
    #[error("system schedule agent error: {0}")]
    Launchd(String),
    #[error("SMTP email delivery failed: {0}")]
    Smtp(String),
    #[error("cannot unlock credentials non-interactively: {0}")]
    CannotUnlockNonInteractively(String),
    #[error("missing target reference: {0}")]
    MissingReference(String),
}

impl AutomationError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    pub fn is_password_required(&self) -> bool {
        matches!(self, Self::PasswordRequired)
    }

    pub fn is_wrong_password(&self) -> bool {
        matches!(self, Self::WrongPasswordOrCorrupt)
    }
}

impl From<TransferError> for AutomationError {
    fn from(value: TransferError) -> Self {
        match value {
            TransferError::Cancelled => Self::Cancelled,
            TransferError::Io(e) => Self::Io(e),
            other => Self::InvalidArchive(other.to_string()),
        }
    }
}
