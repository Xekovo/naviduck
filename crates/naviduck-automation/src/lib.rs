//! GPUI UI for M9 built-in backup, restore, and offline SQL extraction (`F-AUTO-001`..`003`,
//! `F-QRY-017`). Never imports `naviduck-transfer` or compares `Dialect::id()`.

rust_i18n::i18n!("locales", fallback = "en");
const _: &str = include_str!("../locales/automation.yml");

mod ui;

use std::sync::Arc;

use gpui_kit::{Action, App, Global, Window};
use naviduck_app_state::actions::{
    OpenBackupWindow, OpenDataGeneration, OpenExtractSqlDialog, OpenRestoreWindow,
};
use naviduck_automation_core::AutomationError;
use rust_i18n::t;

pub use ui::automation::{
    BATCH_JOB_EDITOR_PANEL, BATCH_JOB_LIST_PANEL, BatchJobEditorPanel, BatchJobListPanel,
    open_automation_param_dialog, open_schedule_setup_dialog, set_launchd_controller_override,
    set_smtp_sender_override,
};
pub use ui::{
    open_backup_window, open_data_generation_window, open_extract_sql_dialog, open_restore_window,
};

type ForwardFn = Arc<dyn Fn(Box<dyn Action>, &mut App) + Send + Sync>;

struct MainWindowForwarder(ForwardFn);
impl Global for MainWindowForwarder {}

pub fn init(cx: &mut App) {
    ui::automation::init(cx);
}

/// Registers the shell hook used by independent automation windows to dispatch actions
/// (such as opening an extracted `.sql` script in Query Editor) onto the main window.
pub fn register_main_window_forwarder(
    f: impl Fn(Box<dyn Action>, &mut App) + Send + Sync + 'static,
    cx: &mut App,
) {
    cx.set_global(MainWindowForwarder(Arc::new(f)));
}

pub(crate) fn dispatch_in_main_window(action: Box<dyn Action>, cx: &mut App) {
    if let Some(hook) = cx
        .try_global::<MainWindowForwarder>()
        .map(|h| Arc::clone(&h.0))
    {
        hook(action, cx);
    }
}

/// Convenience dispatcher exposed for main-window action bindings.
pub fn handle_open_backup(action: &OpenBackupWindow, cx: &mut App) {
    open_backup_window(action.clone(), cx);
}

pub fn handle_open_restore(action: &OpenRestoreWindow, cx: &mut App) {
    open_restore_window(action.clone(), cx);
}

pub fn handle_open_extract_sql(action: &OpenExtractSqlDialog, _window: &mut Window, cx: &mut App) {
    open_extract_sql_dialog(action.clone(), cx);
}

pub fn handle_open_data_generation(action: &OpenDataGeneration, cx: &mut App) {
    open_data_generation_window(action.clone(), cx);
}

/// Translates structured core errors using literal localization keys in this crate.
pub fn automation_error_message(err: &AutomationError) -> String {
    match err {
        AutomationError::PasswordRequired => t!("automation.err.password_required").to_string(),
        AutomationError::WrongPasswordOrCorrupt => t!("automation.err.wrong_password").to_string(),
        AutomationError::ChecksumMismatch => t!("automation.err.checksum_mismatch").to_string(),
        AutomationError::TruncatedArchive => t!("automation.err.truncated").to_string(),
        AutomationError::OutcomeUnknown => t!("automation.err.outcome_unknown").to_string(),
        other => other.to_string(),
    }
}
