//! Data Transfer Step 1 Advanced Options dialog (`DataTransferOptionModule`, `600 × 600`,
//! 80-data-transfer-sync.md §5.2).

use std::sync::Arc;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
};
use naviduck_model::transfer::{ObjectNameCase, TransferAdvancedOptions};
use naviduck_sql::dialect::{Dialect, TableOptionStyle};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::ui::bridge::{clamped_body_height, clamped_width};
use crate::ui::xfer_window::action_dialog_footer;

#[derive(Clone, Copy)]
struct OptionCaps {
    is_file_target: bool,
    same_family: bool,
    supports_engine: bool,
    supports_charset: bool,
    supports_excludes: bool,
    supports_storage: bool,
    supports_owners: bool,
    supports_lock_target: bool,
    supports_lock_source: bool,
    supports_extended_insert: bool,
    supports_drop_cascade: bool,
}

impl OptionCaps {
    fn resolve(is_file_target: bool, src: Option<&dyn Dialect>, dst: Option<&dyn Dialect>) -> Self {
        let same_family = match (src, dst) {
            (Some(s), Some(d)) => s.structure_sync_compatible(d),
            _ => false,
        };
        let dst_feat = dst.map(|d| d.features());
        Self {
            is_file_target,
            same_family,
            supports_engine: dst
                .is_some_and(|d| d.table_option_style() == TableOptionStyle::Clauses),
            supports_charset: dst.is_some_and(|d| {
                d.table_option_style() == TableOptionStyle::Clauses
                    || d.features().supports_column_charset
            }),
            supports_excludes: dst_feat.is_some_and(|f| f.supports_exclude),
            supports_storage: dst_feat.is_some_and(|f| f.has_schemas && f.table_designer),
            supports_owners: same_family
                && dst.is_some_and(|d| d.table_owner_sql("t", "o").is_some()),
            supports_lock_target: !is_file_target
                && dst.is_some_and(|d| d.lock_table_sql("t", true).is_some()),
            supports_lock_source: src.is_some_and(|d| d.lock_table_sql("t", false).is_some()),
            supports_extended_insert: dst_feat.is_none_or(|f| f.supports_extended_insert),
            supports_drop_cascade: dst_feat.is_some_and(|f| f.supports_drop_cascade),
        }
    }
}

/// Opens the `600 × 600` Data Transfer Advanced Options modal dialog.
pub(crate) fn open_transfer_options_dialog(
    initial: TransferAdvancedOptions,
    is_file_target: bool,
    src_dialect: Option<&Arc<dyn Dialect>>,
    dst_dialect: Option<&Arc<dyn Dialect>>,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(TransferAdvancedOptions, &mut Window, &mut App) + 'static,
) {
    let caps = OptionCaps::resolve(
        is_file_target,
        src_dialect.map(|d| d.as_ref()),
        dst_dialect.map(|d| d.as_ref()),
    );
    let view = cx.new(|cx| TransferOptionsDialog::new(initial, caps, window, cx, on_apply));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::TRANSFER_OPTION_WIDTH,
                window,
            ))
            .title(t!("transfer.xfer.dt.options_title").to_string())
            .child(view.clone())
    });
}

type OnApplyOptions = Arc<dyn Fn(TransferAdvancedOptions, &mut Window, &mut App) + 'static>;

struct TransferOptionsDialog {
    opts: TransferAdvancedOptions,
    caps: OptionCaps,
    max_kb_input: Entity<InputState>,
    on_apply: OnApplyOptions,
}

impl TransferOptionsDialog {
    fn new(
        mut opts: TransferAdvancedOptions,
        caps: OptionCaps,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_apply: impl Fn(TransferAdvancedOptions, &mut Window, &mut App) + 'static,
    ) -> Self {
        if !caps.supports_lock_target {
            opts.lock_target_tables = false;
        }
        if !caps.supports_lock_source {
            opts.lock_source_tables = false;
        }
        if !caps.same_family {
            opts.use_show_create_ddl = false;
        }
        if caps.is_file_target {
            opts.continue_on_error = false;
            opts.create_target_db_schema = false;
            opts.use_single_transaction = false;
        }
        opts.blob_hex_format = true;
        opts.use_delayed_insert = false;
        opts.include_rules = false;

        let max_kb = opts.max_statement_kb.to_string();
        let max_kb_input = cx.new(|cx| InputState::new(window, cx).default_value(max_kb));
        Self {
            opts,
            caps,
            max_kb_input,
            on_apply: Arc::new(on_apply),
        }
    }

    fn apply_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kb = self
            .max_kb_input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(self.opts.max_statement_kb)
            .clamp(16, 65_536);
        self.opts.max_statement_kb = kb;
        (self.on_apply)(self.opts.clone(), window, cx);
        window.close_dialog(cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn chk(
        &self,
        id: &'static str,
        label: String,
        checked: bool,
        disabled: bool,
        indented: bool,
        tooltip: Option<String>,
        on_toggle: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut box_el = Checkbox::new(id)
            .checked(checked)
            .disabled(disabled)
            .label(label)
            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                on_toggle(this, *v, cx);
                cx.notify();
            }));
        if let Some(tip) = tooltip {
            box_el = box_el.tooltip(tip);
        }
        div()
            .when(indented, |d| d.pl(tokens::transfer::TREE_SUB_INDENT.rems()))
            .child(box_el)
    }
}

impl Render for TransferOptionsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let caps = self.caps;
        let rem = window.rem_size();
        let raw_h = clamped_body_height(tokens::transfer::TRANSFER_OPTION_HEIGHT, window) * 0.90;
        let body_h = if caps.is_file_target {
            (raw_h - tokens::transfer::FOOTER_HEIGHT.to_pixels(rem))
                .max(tokens::transfer::PREVIEW_HEIGHT.to_pixels(rem))
        } else {
            raw_h
        };
        let tables_on = self.opts.create_tables;
        let records_on = self.opts.create_records;
        let tx_allowed = !self.opts.lock_target_tables;
        let case_idx = match self.opts.name_case {
            ObjectNameCase::Lower => 0,
            ObjectNameCase::Upper => 1,
        };

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .when(caps.is_file_target, |col| {
                col.child(Alert::info(
                    "dt-opt-file-hint",
                    t!("transfer.xfer.dt.options_file_hint").to_string(),
                ))
            })
            .child(
                div()
                    .id("dt-opt-scroll")
                    .h(body_h)
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .gap(tokens::form::MARGIN.rems())
                            // Left column: Table Options
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .p(tokens::form::ROW_GAP.rems())
                                    .gap_1()
                                    .border_1()
                                    .border_color(p.separator)
                                    .rounded_sm()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .child(t!("transfer.xfer.dt.group_table").to_string()),
                                    )
                                    .child(self.chk(
                                        "opt-create-tables",
                                        t!("transfer.xfer.dt.opt_create_tables").to_string(),
                                        tables_on,
                                        false,
                                        false,
                                        None,
                                        |this, v, _| {
                                            this.opts.create_tables = v;
                                            if !v {
                                                this.opts.drop_before_create = false;
                                                this.opts.drop_cascade = false;
                                            }
                                        },
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-indexes",
                                        t!("transfer.xfer.dt.opt_include_indexes").to_string(),
                                        self.opts.include_indexes,
                                        !tables_on,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_indexes = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-fk",
                                        t!("transfer.xfer.dt.opt_include_fk").to_string(),
                                        self.opts.include_foreign_keys,
                                        !tables_on,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_foreign_keys = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-uniques",
                                        t!("transfer.xfer.dt.opt_include_uniques").to_string(),
                                        self.opts.include_uniques,
                                        !tables_on,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_uniques = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-rules",
                                        t!("transfer.xfer.dt.opt_include_rules").to_string(),
                                        self.opts.include_rules,
                                        true,
                                        true,
                                        Some(t!("transfer.xfer.dt.opt_rules_unsupported").to_string()),
                                        |this, v, _| this.opts.include_rules = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-checks",
                                        t!("transfer.xfer.dt.opt_include_checks").to_string(),
                                        self.opts.include_checks,
                                        !tables_on,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_checks = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-engine",
                                        t!("transfer.xfer.dt.opt_include_engine").to_string(),
                                        self.opts.include_engine,
                                        !tables_on || !caps.supports_engine,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_engine = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-charset",
                                        t!("transfer.xfer.dt.opt_include_charset").to_string(),
                                        self.opts.include_charset,
                                        !tables_on || !caps.supports_charset,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_charset = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-ai",
                                        t!("transfer.xfer.dt.opt_include_ai").to_string(),
                                        self.opts.include_auto_increment,
                                        !tables_on,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_auto_increment = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-other",
                                        t!("transfer.xfer.dt.opt_include_other_opts").to_string(),
                                        self.opts.include_other_table_options,
                                        !tables_on || !caps.same_family,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_other_table_options = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-triggers",
                                        t!("transfer.xfer.dt.opt_include_triggers").to_string(),
                                        self.opts.include_triggers,
                                        !tables_on,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_triggers = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-excludes",
                                        t!("transfer.xfer.dt.opt_include_excludes").to_string(),
                                        self.opts.include_excludes,
                                        !tables_on || !caps.supports_excludes,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_excludes = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-include-storage",
                                        t!("transfer.xfer.dt.opt_include_storage").to_string(),
                                        self.opts.include_storage,
                                        !tables_on || !caps.supports_storage,
                                        true,
                                        None,
                                        |this, v, _| this.opts.include_storage = v,
                                        cx,
                                    ))
                                    .child(self.chk(
                                        "opt-convert-case",
                                        t!("transfer.xfer.dt.opt_convert_case").to_string(),
                                        self.opts.convert_object_name,
                                        false,
                                        false,
                                        None,
                                        |this, v, _| this.opts.convert_object_name = v,
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .pl(tokens::transfer::TREE_SUB_INDENT.rems())
                                            .child(
                                                RadioGroup::horizontal("opt-case-radio")
                                                    .disabled(!self.opts.convert_object_name)
                                                    .selected_index(Some(case_idx))
                                                    .child(
                                                        Radio::new("opt-case-lower").label(
                                                            t!("transfer.xfer.dt.opt_case_lower")
                                                                .to_string(),
                                                        ),
                                                    )
                                                    .child(
                                                        Radio::new("opt-case-upper").label(
                                                            t!("transfer.xfer.dt.opt_case_upper")
                                                                .to_string(),
                                                        ),
                                                    )
                                                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                        this.opts.name_case = if *ix == 1 {
                                                            ObjectNameCase::Upper
                                                        } else {
                                                            ObjectNameCase::Lower
                                                        };
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            )
                            // Right column: Record Options + Other Options
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .p(tokens::form::ROW_GAP.rems())
                                            .gap_1()
                                            .border_1()
                                            .border_color(p.separator)
                                            .rounded_sm()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                    .child(
                                                        t!("transfer.xfer.dt.group_record")
                                                            .to_string(),
                                                    ),
                                            )
                                            .child(self.chk(
                                                "opt-create-records",
                                                t!("transfer.xfer.dt.opt_create_records").to_string(),
                                                records_on,
                                                false,
                                                false,
                                                None,
                                                |this, v, _| {
                                                    this.opts.create_records = v;
                                                    if !v {
                                                        this.opts.empty_target_before_insert = false;
                                                    }
                                                },
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-ignore-lob",
                                                t!("transfer.xfer.dt.opt_ignore_lob").to_string(),
                                                self.opts.ignore_lob,
                                                !records_on,
                                                true,
                                                Some(
                                                    t!("transfer.xfer.dt.opt_ignore_lob_tip")
                                                        .to_string(),
                                                ),
                                                |this, v, _| this.opts.ignore_lob = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-lock-target",
                                                t!("transfer.xfer.dt.opt_lock_target").to_string(),
                                                self.opts.lock_target_tables,
                                                !records_on || !caps.supports_lock_target,
                                                true,
                                                None,
                                                |this, v, _| {
                                                    this.opts.lock_target_tables = v;
                                                    if v {
                                                        this.opts.use_transaction = false;
                                                        this.opts.use_single_transaction = false;
                                                    }
                                                },
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-use-tx",
                                                t!("transfer.xfer.dt.opt_use_tx").to_string(),
                                                self.opts.use_transaction,
                                                !records_on || !tx_allowed,
                                                true,
                                                None,
                                                |this, v, _| {
                                                    this.opts.use_transaction = v;
                                                    if v {
                                                        this.opts.lock_target_tables = false;
                                                    } else {
                                                        this.opts.use_single_transaction = false;
                                                    }
                                                },
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-multi-insert",
                                                t!("transfer.xfer.dt.opt_multi_insert").to_string(),
                                                self.opts.multi_insert_batch,
                                                !records_on,
                                                true,
                                                Some(
                                                    t!("transfer.xfer.dt.opt_multi_insert_tip")
                                                        .to_string(),
                                                ),
                                                |this, v, _| this.opts.multi_insert_batch = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-complete-insert",
                                                t!("transfer.xfer.dt.opt_complete_insert")
                                                    .to_string(),
                                                self.opts.use_complete_insert,
                                                !records_on,
                                                true,
                                                None,
                                                |this, v, _| this.opts.use_complete_insert = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-extended-insert",
                                                t!("transfer.xfer.dt.opt_extended_insert")
                                                    .to_string(),
                                                self.opts.use_extended_insert,
                                                !records_on || !caps.supports_extended_insert,
                                                true,
                                                None,
                                                |this, v, _| this.opts.use_extended_insert = v,
                                                cx,
                                            ))
                                            .child(
                                                h_flex()
                                                    .pl(tokens::transfer::TREE_SUB_INDENT.rems()
                                                        * 1.5)
                                                    .gap_1()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                                            .text_color(p.label_secondary)
                                                            .child(
                                                                t!("transfer.xfer.dt.opt_max_stmt_kb")
                                                                    .to_string(),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(tokens::form::FIELD_WIDTH_SHORT.rems())
                                                            .child(
                                                                Input::new(&self.max_kb_input)
                                                                    .small()
                                                                    .disabled(
                                                                        !records_on
                                                                            || !self
                                                                                .opts
                                                                                .use_extended_insert,
                                                                    ),
                                                            ),
                                                    )
                                                    .child("KB"),
                                            )
                                            .child(self.chk(
                                                "opt-delayed-insert",
                                                t!("transfer.xfer.dt.opt_delayed_insert").to_string(),
                                                false,
                                                true,
                                                true,
                                                Some(
                                                    t!("transfer.xfer.dt.opt_delayed_tip")
                                                        .to_string(),
                                                ),
                                                |_, _, _| {},
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-ignore-insert",
                                                t!("transfer.xfer.dt.opt_ignore_insert").to_string(),
                                                self.opts.use_ignore_insert,
                                                !records_on,
                                                true,
                                                None,
                                                |this, v, _| {
                                                    this.opts.use_ignore_insert = v;
                                                    if v {
                                                        this.opts.use_replace_insert = false;
                                                    }
                                                },
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-replace-insert",
                                                t!("transfer.xfer.dt.opt_replace_insert").to_string(),
                                                self.opts.use_replace_insert,
                                                !records_on,
                                                true,
                                                None,
                                                |this, v, _| {
                                                    this.opts.use_replace_insert = v;
                                                    if v {
                                                        this.opts.use_ignore_insert = false;
                                                    }
                                                },
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-blob-hex",
                                                t!("transfer.xfer.dt.opt_blob_hex").to_string(),
                                                true,
                                                true,
                                                true,
                                                Some(
                                                    t!("transfer.xfer.dt.opt_blob_hex_tip")
                                                        .to_string(),
                                                ),
                                                |_, _, _| {},
                                                cx,
                                            )),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .p(tokens::form::ROW_GAP.rems())
                                            .gap_1()
                                            .border_1()
                                            .border_color(p.separator)
                                            .rounded_sm()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                    .child(
                                                        t!("transfer.xfer.dt.group_other")
                                                            .to_string(),
                                                    ),
                                            )
                                            .child(self.chk(
                                                "opt-continue-on-error",
                                                t!("transfer.xfer.dt.opt_continue_on_error")
                                                    .to_string(),
                                                self.opts.continue_on_error,
                                                caps.is_file_target,
                                                false,
                                                None,
                                                |this, v, _| this.opts.continue_on_error = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-lock-source",
                                                t!("transfer.xfer.dt.opt_lock_source").to_string(),
                                                self.opts.lock_source_tables,
                                                !caps.supports_lock_source,
                                                false,
                                                Some(
                                                    t!("transfer.xfer.dt.opt_lock_source_tip")
                                                        .to_string(),
                                                ),
                                                |this, v, _| this.opts.lock_source_tables = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-create-db-schema",
                                                t!("transfer.xfer.dt.opt_create_db").to_string(),
                                                self.opts.create_target_db_schema,
                                                caps.is_file_target,
                                                false,
                                                None,
                                                |this, v, _| this.opts.create_target_db_schema = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-show-create",
                                                t!("transfer.xfer.dt.opt_show_create").to_string(),
                                                self.opts.use_show_create_ddl,
                                                !caps.same_family,
                                                false,
                                                None,
                                                |this, v, _| this.opts.use_show_create_ddl = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-include-definers",
                                                t!("transfer.xfer.dt.opt_definers").to_string(),
                                                self.opts.include_definers,
                                                false,
                                                false,
                                                None,
                                                |this, v, _| this.opts.include_definers = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-single-tx",
                                                t!("transfer.xfer.dt.opt_single_tx").to_string(),
                                                self.opts.use_single_transaction,
                                                caps.is_file_target
                                                    || !self.opts.use_transaction
                                                    || self.opts.lock_target_tables,
                                                false,
                                                Some(
                                                    t!("transfer.xfer.dt.opt_single_tx_tip")
                                                        .to_string(),
                                                ),
                                                |this, v, _| this.opts.use_single_transaction = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-drop-before",
                                                t!("transfer.xfer.dt.opt_drop_before").to_string(),
                                                self.opts.drop_before_create,
                                                false,
                                                false,
                                                None,
                                                |this, v, _| {
                                                    this.opts.drop_before_create = v;
                                                    if v {
                                                        this.opts.create_tables = true;
                                                    } else {
                                                        this.opts.drop_cascade = false;
                                                    }
                                                },
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-drop-cascade",
                                                t!("transfer.xfer.dt.opt_drop_cascade").to_string(),
                                                self.opts.drop_cascade,
                                                !self.opts.drop_before_create
                                                    || !caps.supports_drop_cascade,
                                                true,
                                                None,
                                                |this, v, _| this.opts.drop_cascade = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-empty-before",
                                                t!("transfer.xfer.dt.opt_empty_before").to_string(),
                                                self.opts.empty_target_before_insert,
                                                !records_on || caps.is_file_target,
                                                false,
                                                None,
                                                |this, v, _| {
                                                    this.opts.empty_target_before_insert = v;
                                                },
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-include-src-schema",
                                                t!("transfer.xfer.dt.opt_include_src_schema")
                                                    .to_string(),
                                                self.opts.include_source_schema,
                                                false,
                                                false,
                                                None,
                                                |this, v, _| this.opts.include_source_schema = v,
                                                cx,
                                            ))
                                            .child(self.chk(
                                                "opt-include-owners",
                                                t!("transfer.xfer.dt.opt_include_owners").to_string(),
                                                self.opts.include_owners,
                                                !caps.supports_owners,
                                                false,
                                                None,
                                                |this, v, _| this.opts.include_owners = v,
                                                cx,
                                            )),
                                    ),
                            ),
                    ),
            )
            .child(action_dialog_footer(vec![
                Button::new("dt-opt-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("dt-opt-ok")
                    .small()
                    .primary()
                    .label(t!("transfer.xfer.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| this.apply_and_close(window, cx)))
                    .into_any_element(),
            ]))
    }
}
