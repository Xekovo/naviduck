//! Reusable modal progress dialog for Data Synchronization (`F-XFER-002`) and
//! Structure Synchronization (`F-XFER-003`) (`SynchronizationCompareProgressWindowController`,
//! `480 × 177`, `80-data-transfer-sync.md` §6.5 / §8.1).

use std::sync::Arc;

use gpui_kit::component::button::Button;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
};
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::data_sync::CompareStage;
use crate::ui::bridge::clamped_width;
use crate::ui::xfer_window::action_dialog_footer;

type OnCancelCompare = Arc<dyn Fn(&mut Window, &mut App) + 'static>;

#[derive(Clone)]
pub(crate) struct CompareProgressState {
    pub tables_done: usize,
    pub tables_total: usize,
    pub current_table: String,
    pub stage: CompareStage,
    pub cancelling: bool,
    on_cancel: OnCancelCompare,
}

impl CompareProgressState {
    pub fn new(tables_total: usize, on_cancel: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self {
            tables_done: 0,
            tables_total,
            current_table: String::new(),
            stage: CompareStage::FetchingColumns,
            cancelling: false,
            on_cancel: Arc::new(on_cancel),
        }
    }

    pub fn update_progress(
        &mut self,
        tables_done: usize,
        tables_total: usize,
        current_table: String,
        stage: CompareStage,
        cx: &mut Context<Self>,
    ) {
        self.tables_done = tables_done;
        self.tables_total = tables_total;
        self.current_table = current_table;
        self.stage = stage;
        cx.notify();
    }

    fn stage_text(&self) -> String {
        match self.stage {
            CompareStage::FetchingColumns => {
                t!("transfer.xfer.compare.stage_fetching_fields").to_string()
            }
            CompareStage::FetchingSourceInfo => {
                t!("transfer.xfer.compare.stage_fetching_source").to_string()
            }
            CompareStage::FetchingTargetInfo => {
                t!("transfer.xfer.compare.stage_fetching_target").to_string()
            }
            CompareStage::ComparingData => {
                if self.current_table.is_empty() {
                    t!("transfer.xfer.compare.comparing").to_string()
                } else {
                    t!(
                        "transfer.xfer.compare.stage_comparing",
                        table = self.current_table
                    )
                    .to_string()
                }
            }
        }
    }
}

impl Render for CompareProgressState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let pct = if self.tables_total == 0 {
            0.0
        } else {
            (self.tables_done as f32 / self.tables_total as f32) * 100.0
        };
        let stage_lbl = self.stage_text();
        let on_cancel = Arc::clone(&self.on_cancel);

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                div()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label_secondary)
                    .child(truncated(
                        "xfer-compare-stage",
                        SharedString::from(stage_lbl),
                    )),
            )
            .child(if self.tables_total == 0 {
                Progress::new("xfer-compare-progress-bar")
                    .w_full()
                    .loading(true)
            } else {
                Progress::new("xfer-compare-progress-bar")
                    .w_full()
                    .value(pct)
            })
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(format!("{}/{}", self.tables_done, self.tables_total)),
                    )
                    .child(action_dialog_footer(vec![
                        Button::new("xfer-compare-cancel")
                            .small()
                            .disabled(self.cancelling)
                            .label(t!("transfer.xfer.common.cancel").to_string())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.cancelling = true;
                                on_cancel(window, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    ])),
            )
    }
}

/// Opens the `480 × 177` modal comparison progress dialog backed by `state`.
pub(crate) fn open_compare_progress_dialog(
    state: gpui_kit::Entity<CompareProgressState>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::COMPARE_PROGRESS_WIDTH,
                window,
            ))
            .title(t!("transfer.xfer.compare.comparing").to_string())
            .child(state.clone())
    });
}
