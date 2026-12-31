//! Data Dictionary Step 5: Output Path, Generation Progress & Result View
//! (`DataDictionaryFileModule` + `DataDictionaryResultModule`, 81-data-dictionary.md §5.5).

use std::path::{Path, PathBuf};

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, Subscription, Window, div,
};
use naviduck_schema::dictionary::resolve_output_path;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, form_note, truncated};
use naviduck_ui::{palette, tokens};
use naviduck_util::format::file_url_from_path;
use rust_i18n::t;

use crate::pipeline::dictionary::DictionaryLiveReport;
use crate::ui::bridge::default_export_dir;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GeneratePhase {
    Config,
    Running {
        done: usize,
        total: usize,
        current_label: String,
        stage: GenerateStage,
        elapsed_tenths: u64,
        cancelling: bool,
    },
    Result {
        report: DictionaryLiveReport,
        log_text: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GenerateStage {
    Fetching,
    Rendering,
    Writing,
}

pub(crate) struct Step5GenerateState {
    pub phase: GeneratePhase,
    pub path_input: Entity<InputState>,
    pub append_timestamp: bool,
    pub overwrite_existing: bool,
    pub continue_on_error: bool,
    pub cancelled_notice: bool,
    suppress_sync: bool,
    _subs: Vec<Subscription>,
}

impl Step5GenerateState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let default_path = default_export_dir().join("DataDictionary.html");
        let path_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(default_path.to_string_lossy().into_owned())
        });
        let subs = vec![cx.subscribe(&path_input, |this, _, ev: &InputEvent, cx| {
            if !this.suppress_sync && matches!(ev, InputEvent::Change) {
                this.cancelled_notice = false;
                cx.notify();
            }
        })];
        Self {
            phase: GeneratePhase::Config,
            path_input,
            append_timestamp: true,
            overwrite_existing: false,
            continue_on_error: true,
            cancelled_notice: false,
            suppress_sync: false,
            _subs: subs,
        }
    }

    pub fn raw_path(&self, cx: &gpui_kit::App) -> String {
        self.path_input.read(cx).value().trim().to_string()
    }

    pub fn resolved_preview_path(&self, cx: &gpui_kit::App) -> PathBuf {
        let raw = self.raw_path(cx);
        if raw.is_empty() {
            return PathBuf::new();
        }
        resolve_output_path(Path::new(&raw), self.append_timestamp)
    }

    pub fn is_overwrite_blocked(&self, cx: &gpui_kit::App) -> bool {
        if self.overwrite_existing {
            return false;
        }
        let resolved = self.resolved_preview_path(cx);
        !resolved.as_os_str().is_empty() && resolved.exists()
    }

    pub fn apply_profile_fields(
        &mut self,
        output_path: &str,
        append_timestamp: bool,
        overwrite_existing: bool,
        continue_on_error: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suppress_sync = true;
        let path_val = if output_path.trim().is_empty() {
            default_export_dir()
                .join("DataDictionary.html")
                .to_string_lossy()
                .into_owned()
        } else {
            output_path.to_string()
        };
        self.path_input
            .update(cx, |s, cx| s.set_value(path_val, window, cx));
        self.append_timestamp = append_timestamp;
        self.overwrite_existing = overwrite_existing;
        self.continue_on_error = continue_on_error;
        self.phase = GeneratePhase::Config;
        self.cancelled_notice = false;
        self.suppress_sync = false;
        cx.notify();
    }

    fn browse_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = PathBuf::from(self.raw_path(cx));
        let dir = current
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && p.exists())
            .map(Path::to_path_buf)
            .unwrap_or_else(default_export_dir);
        let suggested = current
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("DataDictionary.html")
            .to_string();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        let input = self.path_input.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let text = path.to_string_lossy().into_owned();
                let _ = input.update_in(cx, |s, window, cx| s.set_value(text, window, cx));
            }
        })
        .detach();
    }

    pub fn render_step(
        &self,
        scope_count: usize,
        valid_object_count: usize,
        renderable_count: usize,
        on_cancel_generate: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        match &self.phase {
            GeneratePhase::Config => {
                let resolved = self.resolved_preview_path(cx);
                let resolved_name = resolved
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("DataDictionary.html")
                    .to_string();
                let overwrite_blocked = self.is_overwrite_blocked(cx);
                let all_filtered = valid_object_count > 0 && renderable_count == 0;

                v_flex()
                    .size_full()
                    .p(tokens::form::MARGIN.rems())
                    .gap(tokens::form::ROW_GAP.rems())
                    .when(self.cancelled_notice, |col| {
                        col.child(Alert::warning(
                            "dd-s5-cancelled-alert",
                            t!("transfer.dd.cancelled_notice").to_string(),
                        ))
                    })
                    .when(all_filtered, |col| {
                        col.child(Alert::warning(
                            "dd-s5-all-filtered-alert",
                            t!("transfer.dd.err_all_filtered").to_string(),
                        ))
                    })
                    .child(FormRow::new(
                        t!("transfer.dd.export_to_file").to_string(),
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.path_input).small().w_full()),
                            )
                            .child(
                                Button::new("dd-s5-browse")
                                    .small()
                                    .outline()
                                    .label(t!("transfer.dd.browse").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.browse_path(window, cx);
                                    })),
                            ),
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Checkbox::new("dd-s5-timestamp")
                                    .label(t!("transfer.dd.append_timestamp").to_string())
                                    .checked(self.append_timestamp)
                                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                                        this.append_timestamp = *on;
                                        cx.notify();
                                    })),
                            )
                            .when(self.append_timestamp && !resolved_name.is_empty(), |row| {
                                row.child(form_note(
                                    t!("transfer.dd.timestamp_preview", name = resolved_name)
                                        .to_string(),
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        Checkbox::new("dd-s5-overwrite")
                            .label(t!("transfer.dd.overwrite_existing").to_string())
                            .checked(self.overwrite_existing)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.overwrite_existing = *on;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("dd-s5-continue")
                            .label(t!("transfer.dd.continue_on_error").to_string())
                            .checked(self.continue_on_error)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.continue_on_error = *on;
                                cx.notify();
                            })),
                    )
                    .when(overwrite_blocked, |col| {
                        col.child(
                            div()
                                .id("dd-s5-overwrite-err")
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.danger)
                                .child(t!("transfer.dd.err_file_exists_inline").to_string()),
                        )
                    })
                    .child(
                        v_flex()
                            .mt_2()
                            .p_3()
                            .gap_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(p.separator)
                            .bg(p.fill_tertiary)
                            .child(form_note(
                                t!(
                                    "transfer.dd.summary_line",
                                    scopes = scope_count,
                                    objects = renderable_count
                                )
                                .to_string(),
                                cx,
                            ))
                            .when(!resolved.as_os_str().is_empty(), |box_col| {
                                box_col.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(p.label_secondary)
                                        .child(truncated(
                                            "dd-s5-resolved-path",
                                            resolved.display().to_string(),
                                        )),
                                )
                            }),
                    )
                    .into_any_element()
            }
            GeneratePhase::Running {
                done,
                total,
                current_label,
                stage,
                elapsed_tenths,
                cancelling,
            } => {
                let secs = *elapsed_tenths as f32 / 10.0;
                let stage_text = match stage {
                    GenerateStage::Fetching => t!("transfer.dd.stage_fetch").to_string(),
                    GenerateStage::Rendering => t!("transfer.dd.stage_render").to_string(),
                    GenerateStage::Writing => t!("transfer.dd.stage_write").to_string(),
                };
                let pct = if *total == 0 {
                    0.0
                } else {
                    (*done as f32 / *total as f32) * 100.0
                };
                let cancel_lbl = if *cancelling {
                    t!("transfer.dd.cancelling").to_string()
                } else {
                    t!("transfer.xfer.common.cancel").to_string()
                };

                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .p(tokens::form::MARGIN.rems())
                    .child(
                        v_flex()
                            .w(tokens::dictionary::RESULT_STATUS_CARD_WIDTH.rems())
                            .min_w(tokens::dictionary::PREVIEW_MIN_WIDTH.rems())
                            .p_4()
                            .gap_3()
                            .rounded_md()
                            .border_1()
                            .border_color(p.separator)
                            .bg(p.control_bg)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(Spinner::new().small())
                                    .child(
                                        div()
                                            .text_size(tokens::font::SIZE_BODY.rems())
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.label)
                                            .child(t!("transfer.dd.banner_running").to_string()),
                                    )
                                    .child(
                                        div()
                                            .id("dd-s5-elapsed")
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .child(format!("({secs:.1}s)")),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(truncated(
                                        "dd-s5-stage-lbl",
                                        if current_label.is_empty() {
                                            stage_text
                                        } else {
                                            format!("{stage_text}: {current_label}")
                                        },
                                    )),
                            )
                            .child(Progress::new("dd-s5-progress").w_full().value(pct))
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(form_note(
                                        t!(
                                            "transfer.dd.progress_objects",
                                            done = done,
                                            total = total
                                        )
                                        .to_string(),
                                        cx,
                                    ))
                                    .child(
                                        Button::new("dd-s5-cancel")
                                            .small()
                                            .outline()
                                            .disabled(*cancelling)
                                            .label(cancel_lbl)
                                            .on_click(move |_, window, cx| {
                                                on_cancel_generate(window, cx);
                                            }),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            GeneratePhase::Result { report, log_text } => {
                let is_ok = report.fatal_error.is_none() && !report.cancelled;
                let has_warnings = !report.warnings.is_empty();
                let open_path = report.output_path.clone();
                let reveal_path = report.output_path.clone();

                v_flex()
                    .size_full()
                    .p(tokens::form::MARGIN.rems())
                    .gap(tokens::form::ROW_GAP.rems())
                    .when(is_ok, |col| {
                        col.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(lucide("circle-check").small().text_color(p.success))
                                .child(
                                    div()
                                        .text_size(tokens::font::SIZE_BODY.rems())
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.label)
                                        .child(t!("transfer.dd.banner_success").to_string()),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(p.label_secondary)
                                        .child(t!("transfer.dd.file_path_label").to_string()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(p.label)
                                        .child(truncated(
                                            "dd-s5-result-path",
                                            report.output_path.display().to_string(),
                                        )),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("dd-s5-open-file")
                                        .small()
                                        .primary()
                                        .icon(lucide("external-link"))
                                        .label(t!("transfer.dd.open_btn").to_string())
                                        .on_click(move |_, _, cx| {
                                            cx.open_url(&file_url_from_path(&open_path));
                                        }),
                                )
                                .child(
                                    Button::new("dd-s5-open-folder")
                                        .small()
                                        .outline()
                                        .icon(lucide("folder-open"))
                                        .label(t!("transfer.dd.open_folder_btn").to_string())
                                        .on_click(move |_, _, cx| {
                                            cx.reveal_path(&reveal_path);
                                        }),
                                ),
                        )
                        .when(has_warnings, |inner| {
                            inner.child(Alert::warning(
                                "dd-s5-partial-warn",
                                t!("transfer.dd.partial_warning", count = report.warnings.len())
                                    .to_string(),
                            ))
                        })
                    })
                    .when(!is_ok, |col| {
                        let err_title = if report.preflight_failed {
                            t!("transfer.dd.banner_unable").to_string()
                        } else {
                            t!("transfer.dd.banner_error").to_string()
                        };
                        let err_msg = report.fatal_error.clone().unwrap_or_default();
                        col.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(lucide("circle-x").small().text_color(p.danger))
                                .child(
                                    div()
                                        .text_size(tokens::font::SIZE_BODY.rems())
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.danger)
                                        .child(err_title),
                                ),
                        )
                        .child(Alert::error("dd-s5-err-alert", err_msg))
                    })
                    .child(
                        div()
                            .id("dd-s5-log-box")
                            .flex_1()
                            .min_h(tokens::transfer::LOG_VIEW_HEIGHT.rems())
                            .w_full()
                            .p_2()
                            .border_1()
                            .border_color(p.separator)
                            .rounded_sm()
                            .bg(p.control_bg)
                            .overflow_y_scrollbar()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label)
                            .child(log_text.clone()),
                    )
                    .into_any_element()
            }
        }
    }
}
