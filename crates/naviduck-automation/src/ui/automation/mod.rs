//! Batch Jobs, Schedule Setup, and Notification Parameters UI (`F-AUTO-004`, `F-AUTO-005`).

mod catalog;
mod editor_panel;
mod list_panel;
mod param_dialog;
mod schedule_dialog;

use std::sync::Arc;

use gpui_kit::component::dock::{panel_handle, register_panel};
use gpui_kit::{App, Global};
use naviduck_automation_core::schedule::{LaunchdController, default_launchd_controller};
use naviduck_automation_core::smtp::{LettreSmtpSender, SmtpSender};

pub use editor_panel::{BATCH_JOB_EDITOR_PANEL, BatchJobEditorPanel};
pub use list_panel::{BATCH_JOB_LIST_PANEL, BatchJobListPanel};
pub use param_dialog::open_automation_param_dialog;
pub use schedule_dialog::open_schedule_setup_dialog;

/// Global revision counter incremented whenever saved batch jobs change on disk.
#[derive(Default)]
pub struct BatchJobListRevision(pub u64);
impl Global for BatchJobListRevision {}

pub fn notify_batch_job_list_changed(cx: &mut App) {
    let rev = cx.default_global::<BatchJobListRevision>();
    rev.0 = rev.0.wrapping_add(1);
}

struct LaunchdOverride(Arc<dyn LaunchdController>);
impl Global for LaunchdOverride {}

struct SmtpOverride(Arc<dyn SmtpSender>);
impl Global for SmtpOverride {}

/// Overrides the system `launchd` controller (used by headless UI tests).
pub fn set_launchd_controller_override(ctrl: Arc<dyn LaunchdController>, cx: &mut App) {
    cx.set_global(LaunchdOverride(ctrl));
}

/// Overrides the SMTP sender (used by headless UI tests).
pub fn set_smtp_sender_override(sender: Arc<dyn SmtpSender>, cx: &mut App) {
    cx.set_global(SmtpOverride(sender));
}

pub(crate) fn current_launchd_controller(cx: &App) -> Arc<dyn LaunchdController> {
    cx.try_global::<LaunchdOverride>()
        .map(|g| Arc::clone(&g.0))
        .unwrap_or_else(|| Arc::from(default_launchd_controller()))
}

pub(crate) fn current_smtp_sender(cx: &App) -> Arc<dyn SmtpSender> {
    cx.try_global::<SmtpOverride>()
        .map(|g| Arc::clone(&g.0))
        .unwrap_or_else(|| Arc::new(LettreSmtpSender))
}

pub fn init(cx: &mut App) {
    register_panel(cx, BATCH_JOB_LIST_PANEL, |_, window, cx| {
        panel_handle(BatchJobListPanel::shared(window, cx))
    });
    register_panel(cx, BATCH_JOB_EDITOR_PANEL, |info, window, cx| {
        let job_id = match info.info() {
            gpui_kit::component::dock::PanelInfo::Panel(v) => v
                .get("job_id")
                .and_then(|s| s.as_str())
                .map(ToOwned::to_owned),
            _ => None,
        };
        if let Some(id) = job_id
            && let Ok(job) = naviduck_model::automation::load_job(&id)
        {
            return panel_handle(BatchJobEditorPanel::open_existing(job, window, cx));
        }
        panel_handle(BatchJobEditorPanel::new_untitled(window, cx))
    });
}
