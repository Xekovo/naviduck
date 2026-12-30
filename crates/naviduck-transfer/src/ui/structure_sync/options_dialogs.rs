//! Structure Synchronization modal options dialogs (`80-data-transfer-sync.md` §§7.2, 7.5):
//! - Step 1 Comparison Options (`StructureSynchronizationOptionModule`, `660 × 590`)
//! - Step 3 Deployment Options (`StructureSynchronizationDeploymentOptionModule`, `544 × 145`)

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{IdentifierCase, StructureCompareOptions, StructureDeployOptions};
use naviduck_sql::TableOptionStyle;
use naviduck_sql::dialect::Dialect;
use naviduck_ui::skin::FormRow;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::ui::bridge::{clamped_body_height, clamped_width};
use crate::ui::xfer_window::action_dialog_footer;

#[derive(Clone, Debug)]
pub(crate) struct StructureOptionCapabilities {
    pub supports_tables: bool,
    pub supports_views: bool,
    pub supports_functions: bool,
    pub supports_sequences: bool,
    pub supports_triggers: bool,
    pub supports_events: bool,
    pub supports_exclude: bool,
    pub supports_partitions: bool,
    pub supports_drop_cascade: bool,
    pub supports_storage: bool,
    pub supports_sequence_restart: bool,
}

impl StructureOptionCapabilities {
    pub fn from_dialects(
        src: Option<&dyn Dialect>,
        src_driver: &str,
        src_ver: &str,
        dst: Option<&dyn Dialect>,
        dst_driver: &str,
        dst_ver: &str,
    ) -> Self {
        let both = |pred: fn(&dyn Dialect) -> bool| -> bool {
            src.is_some_and(pred) && dst.is_some_and(pred)
        };
        let dummy = Scope::new("", "db", Some("public".into()));
        Self {
            supports_tables: both(|d| d.object_kinds().contains(&ObjectKind::Table)),
            supports_views: both(|d| d.object_kinds().contains(&ObjectKind::View)),
            supports_functions: both(|d| d.object_kinds().contains(&ObjectKind::Function)),
            supports_sequences: src
                .is_some_and(|d| d.lists_kind(ObjectKind::Sequence, src_driver, src_ver))
                && dst.is_some_and(|d| d.lists_kind(ObjectKind::Sequence, dst_driver, dst_ver)),
            supports_triggers: both(|d| {
                d.features().rebuilds_tables
                    || d.trigger_definitions_sql(&Scope::new("", "db", None), "t")
                        .is_some()
                    || d.object_kinds().contains(&ObjectKind::Trigger)
            }),
            supports_events: both(|d| d.object_kinds().contains(&ObjectKind::Event)),
            supports_exclude: both(|d| d.features().supports_exclude),
            supports_partitions: both(|d| d.features().supports_partitions),
            supports_drop_cascade: dst.is_some_and(|d| d.features().supports_drop_cascade),
            supports_storage: dst.is_some_and(|d| {
                d.table_option_style() == TableOptionStyle::StorageParameters
                    || d.table_option_keys().contains(&"tablespace")
            }),
            supports_sequence_restart: dst
                .is_some_and(|d| d.sequence_restart_sql(&dummy, "seq", 1).is_some()),
        }
    }
}

type OnApplyCompareOpts = Arc<dyn Fn(StructureCompareOptions, &mut Window, &mut App) + 'static>;
type OnApplyDeployOpts = Arc<dyn Fn(StructureDeployOptions, &mut Window, &mut App) + 'static>;

/// Opens the `660 × 590` Structure Synchronization Comparison Options dialog.
pub(crate) fn open_structure_compare_options_dialog(
    initial: StructureCompareOptions,
    caps: StructureOptionCapabilities,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(StructureCompareOptions, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|cx| CompareOptionsDialog::new(initial, caps, window, cx, on_apply));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::STRUCTURE_OPTION_WIDTH,
                window,
            ))
            .title(t!("transfer.xfer.ss.compare_opt_title").to_string())
            .child(view.clone())
    });
}

struct CompareOptionsDialog {
    opts: StructureCompareOptions,
    caps: StructureOptionCapabilities,
    case_select: Entity<SelectState<Vec<SharedString>>>,
    on_apply: OnApplyCompareOpts,
    _sub: Subscription,
}

impl CompareOptionsDialog {
    fn new(
        opts: StructureCompareOptions,
        caps: StructureOptionCapabilities,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_apply: impl Fn(StructureCompareOptions, &mut Window, &mut App) + 'static,
    ) -> Self {
        let items: Vec<SharedString> = vec![
            t!("transfer.xfer.ss.case_default").to_string().into(),
            t!("transfer.xfer.ss.case_sensitive").to_string().into(),
            t!("transfer.xfer.ss.case_insensitive").to_string().into(),
        ];
        let sel_idx = match opts.identifier_case {
            IdentifierCase::ServerDefault => 0,
            IdentifierCase::Respect => 1,
            IdentifierCase::Ignore => 2,
        };
        let case_select = cx
            .new(|cx| SelectState::new(items, Some(IndexPath::default().row(sel_idx)), window, cx));
        let sub = cx.subscribe(
            &case_select,
            |this, sel, ev: &SelectEvent<Vec<SharedString>>, cx| {
                let SelectEvent::Confirm(_) = ev;
                if let Some(row) = sel.read(cx).selected_index(cx).map(|p| p.row) {
                    this.opts.identifier_case = match row {
                        1 => IdentifierCase::Respect,
                        2 => IdentifierCase::Ignore,
                        _ => IdentifierCase::ServerDefault,
                    };
                    cx.notify();
                }
            },
        );
        Self {
            opts,
            caps,
            case_select,
            on_apply: Arc::new(on_apply),
            _sub: sub,
        }
    }
}

impl Render for CompareOptionsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body_h = clamped_body_height(tokens::transfer::STRUCTURE_OPTION_HEIGHT, window);
        let tables_on = self.opts.tables && self.caps.supports_tables;
        let seq_on = self.opts.sequences && self.caps.supports_sequences;

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                div()
                    .id("ss-opt-scroll")
                    .w_full()
                    .h(body_h)
                    .overflow_y_scrollbar()
                    .pr(tokens::form::ROW_GAP.rems())
                    .child(
                        v_flex()
                            .w_full()
                            .gap(tokens::form::LABEL_GAP.rems())
                            .child(
                                Checkbox::new("ss-opt-tables")
                                    .checked(tables_on)
                                    .disabled(!self.caps.supports_tables)
                                    .label(t!("transfer.xfer.ss.opt_tables").to_string())
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.opts.tables = *v;
                                        cx.notify();
                                    })),
                            )
                            // Table sub-items indented by 20pt (`TREE_SUB_INDENT`), only one
                            // "Compare indexes" control to prevent duplicate CREATE INDEX.
                            .child(
                                v_flex()
                                    .pl(tokens::transfer::TREE_SUB_INDENT.rems())
                                    .gap(tokens::form::LABEL_GAP.rems())
                                    .child(sub_chk(
                                        "ss-opt-pk",
                                        self.opts.primary_keys && tables_on,
                                        !tables_on,
                                        t!("transfer.xfer.ss.opt_pk").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.primary_keys = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-fk",
                                        self.opts.foreign_keys && tables_on,
                                        !tables_on,
                                        t!("transfer.xfer.ss.opt_fk").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.foreign_keys = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-indexes",
                                        self.opts.indexes && tables_on,
                                        !tables_on,
                                        t!("transfer.xfer.ss.opt_indexes").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.indexes = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-excludes",
                                        self.opts.excludes
                                            && tables_on
                                            && self.caps.supports_exclude,
                                        !tables_on || !self.caps.supports_exclude,
                                        t!("transfer.xfer.ss.opt_excludes").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.excludes = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-uniques",
                                        self.opts.uniques && tables_on,
                                        !tables_on,
                                        t!("transfer.xfer.ss.opt_uniques").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.uniques = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-checks",
                                        self.opts.checks && tables_on,
                                        !tables_on,
                                        t!("transfer.xfer.ss.opt_checks").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.checks = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-charset",
                                        self.opts.charset && tables_on,
                                        !tables_on,
                                        t!("transfer.xfer.ss.opt_charset").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.charset = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-autoinc",
                                        self.opts.auto_increment && tables_on,
                                        !tables_on,
                                        t!("transfer.xfer.ss.opt_auto_increment").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.auto_increment = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-partitions",
                                        self.opts.partitions
                                            && tables_on
                                            && self.caps.supports_partitions,
                                        !tables_on || !self.caps.supports_partitions,
                                        t!("transfer.xfer.ss.opt_partitions").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.partitions = *v;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(sub_chk(
                                        "ss-opt-table-options",
                                        self.opts.table_options && tables_on,
                                        !tables_on,
                                        t!("transfer.xfer.ss.opt_table_options").to_string(),
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.opts.table_options = *v;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .child(div().h_px().w_full().bg(p.separator).my_1())
                            .child(sub_chk(
                                "ss-opt-views",
                                self.opts.views && self.caps.supports_views,
                                !self.caps.supports_views,
                                t!("transfer.xfer.ss.opt_views").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.views = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(sub_chk(
                                "ss-opt-functions",
                                self.opts.functions && self.caps.supports_functions,
                                !self.caps.supports_functions,
                                t!("transfer.xfer.ss.opt_functions").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.functions = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(sub_chk(
                                "ss-opt-sequences",
                                seq_on,
                                !self.caps.supports_sequences,
                                t!("transfer.xfer.ss.opt_sequences").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.sequences = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(sub_chk(
                                "ss-opt-triggers",
                                self.opts.triggers && self.caps.supports_triggers,
                                !self.caps.supports_triggers,
                                t!("transfer.xfer.ss.opt_triggers").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.triggers = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(sub_chk(
                                "ss-opt-events",
                                self.opts.events && self.caps.supports_events,
                                !self.caps.supports_events,
                                t!("transfer.xfer.ss.opt_events").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.events = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(sub_chk(
                                "ss-opt-storage",
                                self.opts.storage && self.caps.supports_storage,
                                !self.caps.supports_storage,
                                t!("transfer.xfer.ss.opt_storage").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.storage = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                Checkbox::new("ss-opt-rules")
                                    .checked(false)
                                    .disabled(true)
                                    .label(t!("transfer.xfer.ss.opt_rules").to_string())
                                    .tooltip(
                                        t!("transfer.xfer.ss.opt_rules_unsupported").to_string(),
                                    ),
                            )
                            .child(sub_chk(
                                "ss-opt-definer",
                                self.opts.definer,
                                false,
                                t!("transfer.xfer.ss.opt_definer").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.definer = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(sub_chk(
                                "ss-opt-cascade",
                                self.opts.use_cascade && self.caps.supports_drop_cascade,
                                !self.caps.supports_drop_cascade,
                                t!("transfer.xfer.ss.opt_cascade").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.use_cascade = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(sub_chk(
                                "ss-opt-seq-last",
                                self.opts.sequence_last_value
                                    && seq_on
                                    && self.caps.supports_sequence_restart,
                                !seq_on || !self.caps.supports_sequence_restart,
                                t!("transfer.xfer.ss.opt_seq_last_value").to_string(),
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.opts.sequence_last_value = *v;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div().pt(tokens::form::ROW_GAP.rems()).child(
                                    FormRow::new(
                                        t!("transfer.xfer.ss.identifier_case").to_string(),
                                        Select::new(&self.case_select).small(),
                                    )
                                    .hug_label(),
                                ),
                            ),
                    ),
            )
            .child(action_dialog_footer(vec![
                Button::new("ss-opt-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("ss-opt-ok")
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

fn sub_chk(
    id: &'static str,
    checked: bool,
    disabled: bool,
    label: String,
    on_click: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Checkbox {
    Checkbox::new(id)
        .checked(checked)
        .disabled(disabled)
        .label(label)
        .on_click(on_click)
}

/// Opens the `544 × 145` Structure Synchronization Deployment Options dialog (`continue_on_error`
/// and `log_queries` only, both defaulting to `false`).
pub(crate) fn open_structure_deploy_options_dialog(
    initial: StructureDeployOptions,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(StructureDeployOptions, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|_| DeployOptionsDialog {
        opts: initial,
        on_apply: Arc::new(on_apply),
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::STRUCTURE_DEPLOY_OPTION_WIDTH,
                window,
            ))
            .title(t!("transfer.xfer.ds.deploy_opt_title").to_string())
            .child(view.clone())
    });
}

struct DeployOptionsDialog {
    opts: StructureDeployOptions,
    on_apply: OnApplyDeployOpts,
}

impl Render for DeployOptionsDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("ss-deploy-opt-continue")
                    .checked(self.opts.continue_on_error)
                    .label(t!("transfer.xfer.ds.deploy_opt_continue").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.opts.continue_on_error = *v;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("ss-deploy-opt-log")
                    .checked(self.opts.log_queries)
                    .label(t!("transfer.xfer.ds.deploy_opt_log").to_string())
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.opts.log_queries = *v;
                        cx.notify();
                    })),
            )
            .child(h_flex().w_full().child(action_dialog_footer(vec![
                Button::new("ss-deploy-opt-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("ss-deploy-opt-ok")
                    .small()
                    .primary()
                    .label(t!("transfer.xfer.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        (this.on_apply)(this.opts.clone(), window, cx);
                        window.close_dialog(cx);
                    }))
                    .into_any_element(),
            ])))
    }
}
