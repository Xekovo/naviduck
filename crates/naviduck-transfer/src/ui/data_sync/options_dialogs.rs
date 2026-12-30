//! Data Synchronization modal options dialogs (`80-data-transfer-sync.md` §§6.2, 6.6):
//! - Step 1 Comparison Options (`DataSynchronizationOptionModule`, `544 × 165`)
//! - Step 4 Deployment Options (`DataSynchronizationDeploymentOptionModule`, `544 × 181`)

use std::sync::Arc;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window,
};
use naviduck_model::transfer::{DataSyncCompareOptions, DataSyncDeployOptions};
use naviduck_ui::tokens;
use rust_i18n::t;

use crate::ui::bridge::clamped_width;
use crate::ui::xfer_window::action_dialog_footer;

type OnApplyCompareOpts = Arc<dyn Fn(DataSyncCompareOptions, &mut Window, &mut App) + 'static>;
type OnApplyDeployOpts = Arc<dyn Fn(DataSyncDeployOptions, &mut Window, &mut App) + 'static>;

/// Opens the `544 × 165` Data Synchronization Comparison Options dialog.
pub(crate) fn open_data_sync_compare_options_dialog(
    initial: DataSyncCompareOptions,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(DataSyncCompareOptions, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|_| CompareOptionsDialog {
        opts: initial,
        on_apply: Arc::new(on_apply),
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::DATA_SYNC_OPTION_WIDTH,
                window,
            ))
            .title(t!("transfer.xfer.common.options").to_string())
            .child(view.clone())
    });
}

struct CompareOptionsDialog {
    opts: DataSyncCompareOptions,
    on_apply: OnApplyCompareOpts,
}

impl Render for CompareOptionsDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let none_checked = !self.opts.insert && !self.opts.delete && !self.opts.update;
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("ds-opt-insert")
                    .checked(self.opts.insert)
                    .label(t!("transfer.xfer.ds.opt_insert").to_string())
                    .on_click(_cx.listener(|this, v: &bool, _, cx| {
                        this.opts.insert = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("ds-opt-delete")
                    .checked(self.opts.delete)
                    .label(t!("transfer.xfer.ds.opt_delete").to_string())
                    .on_click(_cx.listener(|this, v: &bool, _, cx| {
                        this.opts.delete = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("ds-opt-update")
                    .checked(self.opts.update)
                    .label(t!("transfer.xfer.ds.opt_update").to_string())
                    .on_click(_cx.listener(|this, v: &bool, _, cx| {
                        this.opts.update = *v;
                        cx.notify();
                    })),
            )
            .when(none_checked, |col| {
                col.child(Alert::warning(
                    "ds-opt-warn",
                    t!("transfer.xfer.ds.opt_require_one").to_string(),
                ))
            })
            .child(action_dialog_footer(vec![
                Button::new("ds-opt-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("ds-opt-ok")
                    .small()
                    .primary()
                    .disabled(none_checked)
                    .label(t!("transfer.xfer.common.ok").to_string())
                    .on_click(_cx.listener(|this, _, window, cx| {
                        (this.on_apply)(this.opts.clone(), window, cx);
                        window.close_dialog(cx);
                    }))
                    .into_any_element(),
            ]))
    }
}

/// Opens the `544 × 181` Data Synchronization Deployment Options dialog.
pub(crate) fn open_data_sync_deploy_options_dialog(
    initial: DataSyncDeployOptions,
    supports_multi_statement_batch: bool,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(DataSyncDeployOptions, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|_| DeployOptionsDialog {
        opts: initial,
        supports_multi_statement_batch,
        on_apply: Arc::new(on_apply),
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::DATA_SYNC_DEPLOY_OPTION_WIDTH,
                window,
            ))
            .title(t!("transfer.xfer.ds.deploy_opt_title").to_string())
            .child(view.clone())
    });
}

struct DeployOptionsDialog {
    opts: DataSyncDeployOptions,
    supports_multi_statement_batch: bool,
    on_apply: OnApplyDeployOpts,
}

impl Render for DeployOptionsDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let batch_disabled = !self.supports_multi_statement_batch;
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("ds-deploy-opt-tx")
                    .checked(self.opts.use_transaction)
                    .label(t!("transfer.xfer.ds.deploy_opt_tx").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.opts.use_transaction = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("ds-deploy-opt-continue")
                    .checked(self.opts.continue_on_error)
                    .label(t!("transfer.xfer.ds.deploy_opt_continue").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.opts.continue_on_error = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("ds-deploy-opt-batch")
                    .checked(self.opts.batch_multiple && !batch_disabled)
                    .disabled(batch_disabled)
                    .label(t!("transfer.xfer.ds.deploy_opt_batch").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.opts.batch_multiple = *v;
                        cx.notify();
                    })),
            )
            .when(batch_disabled, |col| {
                col.child(naviduck_ui::skin::form_note(
                    t!("transfer.xfer.ds.deploy_opt_batch_unsupported").to_string(),
                    cx,
                ))
            })
            .child(
                Checkbox::new("ds-deploy-opt-log")
                    .checked(self.opts.log_queries)
                    .label(t!("transfer.xfer.ds.deploy_opt_log").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.opts.log_queries = *v;
                        cx.notify();
                    })),
            )
            .child(action_dialog_footer(vec![
                Button::new("ds-deploy-opt-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("ds-deploy-opt-ok")
                    .small()
                    .primary()
                    .label(t!("transfer.xfer.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        (this.on_apply)(this.opts.clone(), window, cx);
                        window.close_dialog(cx);
                    }))
                    .into_any_element(),
            ]))
    }
}
