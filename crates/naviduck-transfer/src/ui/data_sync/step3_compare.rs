//! Data Synchronization Step 3: Comparison Results Summary, Side-by-Side Diff Grid,
//! Filtering/Pagination, and Assistant Viewer (`DataSynchronizationCompareModule`,
//! `80-data-transfer-sync.md` §6.5).

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, actions, div,
};
use naviduck_model::transfer::{DataSyncCompareOptions, ExportValue};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::data_sync::{
    DiffFilter, DiffKind, DiffRecord, SpillDir, TableSyncResult, format_preview_cell,
};
use crate::pipeline::value_cmp::{KeyTuple, canonical_eq};
use crate::ui::bridge::{clamped_body_height, clamped_width};
use crate::ui::xfer_window::action_dialog_footer;

actions!(
    ds_step3,
    [SelectAllRows, DeselectAllRows, ShowAssistantViewer]
);

pub(crate) struct Step3CompareState {
    pub focus_handle: FocusHandle,
    pub tables: Vec<TableSyncResult>,
    pub spill_dir: Option<Arc<SpillDir>>,
    pub active_table_idx: Option<usize>,
    pub filter: DiffFilter,
    pub page_ix: usize,
    pub page_size: usize,
    pub selected_keys: HashSet<KeyTuple>,
    filter_select: Entity<SelectState<Vec<SharedString>>>,
    page_input: Entity<InputState>,
    page_size_input: Entity<InputState>,
    syncing_inputs: bool,
    _subs: Vec<Subscription>,
}

impl Step3CompareState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter_labels: Vec<SharedString> = DiffFilter::ALL
            .iter()
            .map(|f| SharedString::from(filter_label(*f)))
            .collect();
        let filter_select = cx.new(|cx| {
            SelectState::new(filter_labels, Some(IndexPath::default().row(1)), window, cx)
        });
        let page_input = cx.new(|cx| InputState::new(window, cx).default_value("1"));
        let page_size_input = cx.new(|cx| InputState::new(window, cx).default_value("100"));

        let subs = vec![
            cx.subscribe(
                &filter_select,
                |this, sel, ev: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(_) = ev;
                    if let Some(row) = sel.read(cx).selected_index(cx).map(|p| p.row)
                        && let Some(&f) = DiffFilter::ALL.get(row)
                    {
                        this.filter = f;
                        this.page_ix = 0;
                        this.selected_keys.clear();
                        cx.notify();
                    }
                },
            ),
            cx.subscribe(&page_input, |this, inp, ev: &InputEvent, cx| {
                if !this.syncing_inputs
                    && matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. })
                    && let Ok(p) = inp.read(cx).value().trim().parse::<usize>()
                    && p >= 1
                {
                    this.page_ix = p - 1;
                    cx.notify();
                }
            }),
            cx.subscribe(&page_size_input, |this, inp, ev: &InputEvent, cx| {
                if !this.syncing_inputs
                    && matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. })
                    && let Ok(sz) = inp.read(cx).value().trim().parse::<usize>()
                    && sz >= 1
                {
                    this.page_size = sz.clamp(1, 5_000);
                    this.page_ix = 0;
                    cx.notify();
                }
            }),
        ];

        Self {
            focus_handle: cx.focus_handle(),
            tables: Vec::new(),
            spill_dir: None,
            active_table_idx: None,
            filter: DiffFilter::Difference,
            page_ix: 0,
            page_size: 100,
            selected_keys: HashSet::new(),
            filter_select,
            page_input,
            page_size_input,
            syncing_inputs: false,
            _subs: subs,
        }
    }

    pub fn set_results(
        &mut self,
        tables: Vec<TableSyncResult>,
        spill_dir: Option<Arc<SpillDir>>,
        show_identical: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tables = tables;
        self.spill_dir = spill_dir;
        self.active_table_idx = self
            .tables
            .iter()
            .position(|t| show_identical || !t.is_identical())
            .or_else(|| (!self.tables.is_empty()).then_some(0));
        self.page_ix = 0;
        self.selected_keys.clear();
        self.sync_page_input(window, cx);
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.tables.clear();
        self.spill_dir = None;
        self.active_table_idx = None;
        self.page_ix = 0;
        self.selected_keys.clear();
        cx.notify();
    }

    pub fn apply_compare_options(&mut self, opts: &DataSyncCompareOptions, cx: &mut Context<Self>) {
        for t in &mut self.tables {
            if t.error.is_none() {
                t.enabled_insert = opts.insert;
                t.enabled_update = opts.update && t.can_update;
                t.enabled_delete = opts.delete;
            }
        }
        cx.notify();
    }

    pub fn any_deployable(&self) -> bool {
        self.tables.iter().any(|t| {
            t.error.is_none()
                && ((t.insert_count > 0 && t.enabled_insert)
                    || (t.update_count > 0 && t.enabled_update && t.can_update)
                    || (t.delete_count > 0 && t.enabled_delete))
        })
    }

    fn sync_page_input(&mut self, window: &mut Window, cx: &mut App) {
        self.syncing_inputs = true;
        let text = (self.page_ix + 1).to_string();
        self.page_input
            .update(cx, |inp, cx| inp.set_value(text, window, cx));
        self.syncing_inputs = false;
    }

    fn set_active_table(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active_table_idx = Some(idx);
        self.page_ix = 0;
        self.selected_keys.clear();
        self.sync_page_input(window, cx);
        cx.notify();
    }

    fn toggle_table_all(&mut self, idx: usize, checked: bool, cx: &mut Context<Self>) {
        if let Some(t) = self.tables.get_mut(idx) {
            if t.error.is_some() {
                return;
            }
            t.enabled_insert = checked;
            t.enabled_update = checked && t.can_update;
            t.enabled_delete = checked;
            if checked {
                t.excluded_record_keys.clear();
            }
            cx.notify();
        }
    }

    fn set_all_visible_rows(&mut self, checked: bool, cx: &mut Context<Self>) {
        let Some(t_ix) = self.active_table_idx else {
            return;
        };
        let filter = self.filter;
        if let Some(t) = self.tables.get_mut(t_ix) {
            let keys: Vec<(DiffKind, KeyTuple)> = t
                .filtered_preview_rows(filter)
                .into_iter()
                .filter(|r| r.kind != DiffKind::Same)
                .map(|r| (r.kind, r.key.clone()))
                .collect();
            for (kind, k) in keys {
                if checked {
                    t.excluded_record_keys.remove(&k);
                    match kind {
                        DiffKind::Insert => t.enabled_insert = true,
                        DiffKind::Update if t.can_update => t.enabled_update = true,
                        DiffKind::Delete => t.enabled_delete = true,
                        _ => {}
                    }
                } else {
                    t.excluded_record_keys.insert(k);
                }
            }
            cx.notify();
        }
    }

    fn toggle_record_row(
        &mut self,
        key: KeyTuple,
        kind: DiffKind,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        if kind == DiffKind::Same {
            return;
        }
        let Some(t_ix) = self.active_table_idx else {
            return;
        };
        if let Some(t) = self.tables.get_mut(t_ix) {
            if checked {
                t.excluded_record_keys.remove(&key);
                match kind {
                    DiffKind::Insert => t.enabled_insert = true,
                    DiffKind::Update if t.can_update => t.enabled_update = true,
                    DiffKind::Delete => t.enabled_delete = true,
                    _ => {}
                }
            } else {
                t.excluded_record_keys.insert(key);
            }
            cx.notify();
        }
    }

    fn open_assistant_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t_ix) = self.active_table_idx else {
            return;
        };
        let Some(table) = self.tables.get(t_ix) else {
            return;
        };
        let rows: Vec<DiffRecord> = {
            let filtered = table.filtered_preview_rows(self.filter);
            if self.selected_keys.is_empty() {
                filtered.into_iter().take(1).cloned().collect()
            } else {
                filtered
                    .into_iter()
                    .filter(|r| self.selected_keys.contains(&r.key))
                    .cloned()
                    .collect()
            }
        };
        if rows.is_empty() {
            return;
        }
        let src_cols = table.aligned_src_cols.clone();
        let dst_cols = table.aligned_dst_cols.clone();
        let key_len = table.key_pairs.len();
        let val_kinds = table.value_kinds.clone();
        let return_focus = self.focus_handle.clone();

        open_assistant_viewer_dialog(
            src_cols,
            dst_cols,
            key_len,
            val_kinds,
            rows,
            return_focus,
            window,
            cx,
        );
    }

    pub fn render_step3(
        &mut self,
        show_identical: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let visible_tables: Vec<(usize, &TableSyncResult)> = self
            .tables
            .iter()
            .enumerate()
            .filter(|(_, t)| show_identical || !t.is_identical())
            .collect();

        let active_table = self.active_table_idx.and_then(|i| self.tables.get(i));
        let (filtered_len, page_total, page_rows, preview_truncated, active_summary) =
            if let Some(t) = active_table {
                let all_filtered = t.filtered_preview_rows(self.filter);
                let len = all_filtered.len();
                let total_pages = len.max(1).div_ceil(self.page_size.max(1));
                let cur_page = self.page_ix.min(total_pages.saturating_sub(1));
                let start = cur_page * self.page_size;
                let end = (start + self.page_size).min(len);
                let slice: Vec<DiffRecord> = all_filtered[start..end]
                    .iter()
                    .map(|r| (*r).clone())
                    .collect();
                (
                    len,
                    total_pages,
                    slice,
                    t.preview_truncated,
                    Some((
                        t.source_table.clone(),
                        t.target_table.clone(),
                        t.aligned_src_cols.clone(),
                        t.aligned_dst_cols.clone(),
                        t.key_pairs.len(),
                        t.value_kinds.clone(),
                        t.insert_count,
                        t.update_count,
                        t.delete_count,
                        t.enabled_insert,
                        t.enabled_update,
                        t.enabled_delete,
                        t.can_update,
                        t.excluded_record_keys.clone(),
                    )),
                )
            } else {
                (0, 1, Vec::new(), false, None)
            };

        if let Some(t_ix) = self.active_table_idx
            && !visible_tables.iter().any(|(i, _)| *i == t_ix)
        {
            self.active_table_idx = visible_tables.first().map(|(i, _)| *i);
        }

        let cur_page_display = self.page_ix.min(page_total.saturating_sub(1));

        v_flex()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectAllRows, _, cx| {
                this.set_all_visible_rows(true, cx);
            }))
            .on_action(cx.listener(|this, _: &DeselectAllRows, _, cx| {
                this.set_all_visible_rows(false, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowAssistantViewer, window, cx| {
                this.open_assistant_viewer(window, cx);
            }))
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            // Upper summary table (~190pt)
            .child(
                v_flex()
                    .h(tokens::transfer::MAPPING_TABLE_HEIGHT.rems())
                    .flex_shrink_0()
                    .w_full()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .child(
                        h_flex()
                            .w_full()
                            .px(tokens::form::ROW_GAP.rems())
                            .py_1()
                            .gap(tokens::form::ROW_GAP.rems())
                            .bg(p.fill_tertiary)
                            .border_b_1()
                            .border_color(p.separator)
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(p.label_secondary)
                            .child(div().w(tokens::grid::ROW_NUMBER_WIDTH.rems()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t!("transfer.xfer.ds.col_source_table").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t!("transfer.xfer.ds.col_target_table").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                    .text_right()
                                    .child(t!("transfer.xfer.ds.col_insert").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                    .text_right()
                                    .child(t!("transfer.xfer.ds.col_update").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                    .text_right()
                                    .child(t!("transfer.xfer.ds.col_delete").to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id("ds-cmp-summary-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .children(visible_tables.into_iter().enumerate().map(
                                |(vis_ix, (t_ix, t))| {
                                    let is_sel = self.active_table_idx == Some(t_ix);
                                    let row_bg = if is_sel {
                                        p.row_selected
                                    } else if vis_ix % 2 == 1 {
                                        p.row_alt
                                    } else {
                                        p.window_bg
                                    };
                                    let tri = t.selection_tri_state();
                                    let partial = t.is_partially_selected();
                                    let checked = tri == Some(true) && !partial;
                                    let chk_disabled = t.error.is_some() || tri.is_none();
                                    let row_id = SharedString::from(format!(
                                        "ds-cmp-tbl-{}",
                                        t.source_table
                                    ));
                                    let chk_id = SharedString::from(format!(
                                        "ds-cmp-tbl-chk-{}",
                                        t.source_table
                                    ));
                                    let err_tip =
                                        t.error.clone().or_else(|| t.structure_warning.clone());

                                    h_flex()
                                        .id(row_id)
                                        .w_full()
                                        .px(tokens::form::ROW_GAP.rems())
                                        .py_1()
                                        .gap(tokens::form::ROW_GAP.rems())
                                        .items_center()
                                        .bg(row_bg)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.set_active_table(t_ix, window, cx);
                                        }))
                                        .child(
                                            Checkbox::new(chk_id)
                                                .checked(checked || partial)
                                                .disabled(chk_disabled)
                                                .on_click(cx.listener(
                                                    move |this, v: &bool, _, cx| {
                                                        this.toggle_table_all(t_ix, *v, cx);
                                                    },
                                                )),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .items_center()
                                                .when_some(err_tip, |r, tip| {
                                                    r.child(
                                                        Button::new(SharedString::from(format!(
                                                            "ds-cmp-err-{}",
                                                            t.source_table
                                                        )))
                                                        .xsmall()
                                                        .ghost()
                                                        .icon(lucide("triangle-alert"))
                                                        .tooltip(tip),
                                                    )
                                                })
                                                .child(truncated(
                                                    SharedString::from(format!(
                                                        "ds-cmp-src-{}",
                                                        t.source_table
                                                    )),
                                                    t.source_table.clone(),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_color(p.label_secondary)
                                                .child(truncated(
                                                    SharedString::from(format!(
                                                        "ds-cmp-dst-{}",
                                                        t.source_table
                                                    )),
                                                    t.target_table.clone(),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                                .text_right()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .child(t.insert_count.to_string()),
                                        )
                                        .child(
                                            div()
                                                .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                                .text_right()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .child(t.update_count.to_string()),
                                        )
                                        .child(
                                            div()
                                                .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                                .text_right()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .child(t.delete_count.to_string()),
                                        )
                                        .test_support()
                                },
                            )),
                    ),
            )
            // Middle filter, action checkboxes, and pagination bar
            .child(
                h_flex()
                    .w_full()
                    .gap(tokens::form::ROW_GAP.rems())
                    .items_center()
                    .child(
                        div()
                            .w(tokens::form::POPUP_WIDTH_SHORT.rems())
                            .child(Select::new(&self.filter_select).small()),
                    )
                    .when_some(active_summary.as_ref(), |row, sum| {
                        let (
                            _,
                            _,
                            _,
                            _,
                            _,
                            _,
                            ins_c,
                            upd_c,
                            del_c,
                            en_ins,
                            en_upd,
                            en_del,
                            can_upd,
                            _,
                        ) = sum;
                        let t_ix = self.active_table_idx.unwrap_or(0);
                        row.child(
                            h_flex()
                                .gap(tokens::form::ROW_GAP.rems())
                                .items_center()
                                .child(
                                    Checkbox::new("ds-act-insert")
                                        .checked(*en_ins)
                                        .disabled(*ins_c == 0)
                                        .label(t!("transfer.xfer.ds.col_insert").to_string())
                                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                            if let Some(t) = this.tables.get_mut(t_ix) {
                                                t.enabled_insert = *v;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("ds-act-update")
                                        .checked(*en_upd && *can_upd)
                                        .disabled(*upd_c == 0 || !*can_upd)
                                        .label(t!("transfer.xfer.ds.col_update").to_string())
                                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                            if let Some(t) = this.tables.get_mut(t_ix) {
                                                t.enabled_update = *v && t.can_update;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("ds-act-delete")
                                        .checked(*en_del)
                                        .disabled(*del_c == 0)
                                        .label(t!("transfer.xfer.ds.col_delete").to_string())
                                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                            if let Some(t) = this.tables.get_mut(t_ix) {
                                                t.enabled_delete = *v;
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("ds-page-first")
                                    .xsmall()
                                    .ghost()
                                    .icon(lucide("chevron-first"))
                                    .disabled(filtered_len == 0 || cur_page_display == 0)
                                    .tooltip(t!("transfer.xfer.ds.page_first").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.page_ix = 0;
                                        this.sync_page_input(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ds-page-prev")
                                    .xsmall()
                                    .ghost()
                                    .icon(lucide("chevron-left"))
                                    .disabled(filtered_len == 0 || cur_page_display == 0)
                                    .tooltip(t!("transfer.xfer.ds.page_prev").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.page_ix = this.page_ix.saturating_sub(1);
                                        this.sync_page_input(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .w(tokens::explain::THRESHOLD_WIDTH.rems())
                                    .child(Input::new(&self.page_input).xsmall()),
                            )
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(format!("/ {page_total}")),
                            )
                            .child(
                                Button::new("ds-page-next")
                                    .xsmall()
                                    .ghost()
                                    .icon(lucide("chevron-right"))
                                    .disabled(
                                        filtered_len == 0 || cur_page_display + 1 >= page_total,
                                    )
                                    .tooltip(t!("transfer.xfer.ds.page_next").to_string())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.page_ix + 1 < page_total {
                                            this.page_ix += 1;
                                        }
                                        this.sync_page_input(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ds-page-last")
                                    .xsmall()
                                    .ghost()
                                    .icon(lucide("chevron-last"))
                                    .disabled(
                                        filtered_len == 0 || cur_page_display + 1 >= page_total,
                                    )
                                    .tooltip(t!("transfer.xfer.ds.page_last").to_string())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.page_ix = page_total.saturating_sub(1);
                                        this.sync_page_input(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .w(tokens::explain::THRESHOLD_WIDTH.rems() * 1.3)
                                    .child(Input::new(&self.page_size_input).xsmall()),
                            )
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("transfer.xfer.ds.records_per_page").to_string()),
                            ),
                    ),
            )
            .when(preview_truncated, |col| {
                col.child(form_note(
                    t!("transfer.xfer.ds.preview_truncated_note").to_string(),
                    cx,
                ))
            })
            // Lower side-by-side record diff grid (custom flex rows, avoids DataTable context-menu focus pitfall)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .when_none(&active_summary, |col| {
                        col.items_center().justify_center().child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("transfer.xfer.ds.select_table_hint").to_string()),
                        )
                    })
                    .when_some(active_summary, |col, sum| {
                        let (
                            src_name,
                            dst_name,
                            src_cols,
                            dst_cols,
                            key_len,
                            val_kinds,
                            _,
                            _,
                            _,
                            en_ins,
                            en_upd,
                            en_del,
                            can_upd,
                            excluded,
                        ) = sum;
                        col.child(
                            // Dual-pane table titles
                            h_flex()
                                .w_full()
                                .px(tokens::form::ROW_GAP.rems())
                                .py_1()
                                .gap(tokens::form::ROW_GAP.rems())
                                .bg(p.fill_tertiary)
                                .border_b_1()
                                .border_color(p.separator)
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(div().w(tokens::grid::ROW_NUMBER_WIDTH.rems()))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .items_center()
                                        .child(lucide("table").xsmall())
                                        .child(truncated("ds-diff-hdr-src", src_name)),
                                )
                                .child(div().w(tokens::grid::ROW_NUMBER_WIDTH.rems() * 0.5))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .items_center()
                                        .child(lucide("table").xsmall())
                                        .child(truncated("ds-diff-hdr-dst", dst_name)),
                                ),
                        )
                        .child(
                            // Dual-pane column headers
                            h_flex()
                                .w_full()
                                .px(tokens::form::ROW_GAP.rems())
                                .py_1()
                                .gap(tokens::form::ROW_GAP.rems())
                                .bg(p.fill_tertiary)
                                .border_b_1()
                                .border_color(p.separator)
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(p.label_secondary)
                                .child(div().w(tokens::grid::ROW_NUMBER_WIDTH.rems()))
                                .child(h_flex().flex_1().min_w_0().gap_1().children(
                                    src_cols.iter().enumerate().map(|(ci, c)| {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(truncated(("ds-diff-sc", ci), c.clone()))
                                    }),
                                ))
                                .child(div().w(tokens::grid::ROW_NUMBER_WIDTH.rems() * 0.5))
                                .child(h_flex().flex_1().min_w_0().gap_1().children(
                                    dst_cols.iter().enumerate().map(|(ci, c)| {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(truncated(("ds-diff-dc", ci), c.clone()))
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .id("ds-diff-rows-scroll")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .children(page_rows.into_iter().enumerate().map(|(r_ix, rec)| {
                                    let is_checked = match rec.kind {
                                        DiffKind::Insert => en_ins && !excluded.contains(&rec.key),
                                        DiffKind::Update => {
                                            en_upd && can_upd && !excluded.contains(&rec.key)
                                        }
                                        DiffKind::Delete => en_del && !excluded.contains(&rec.key),
                                        DiffKind::Same => false,
                                    };
                                    let is_sel = self.selected_keys.contains(&rec.key);
                                    let row_bg = if is_sel {
                                        p.row_selected
                                    } else {
                                        match rec.kind {
                                            DiffKind::Insert => p.grid_inserted,
                                            DiffKind::Delete => p.grid_deleted,
                                            _ => {
                                                if r_ix % 2 == 1 {
                                                    p.row_alt
                                                } else {
                                                    p.window_bg
                                                }
                                            }
                                        }
                                    };
                                    let fg = if rec.kind != DiffKind::Same && !is_checked {
                                        p.disabled_text
                                    } else {
                                        p.label
                                    };
                                    let key_for_chk = rec.key.clone();
                                    let key_for_click = rec.key.clone();
                                    let key_for_menu = rec.key.clone();
                                    let kind = rec.kind;
                                    let col_count = src_cols.len().max(dst_cols.len());

                                    h_flex()
                                        .id(("ds-diff-row", r_ix))
                                        .w_full()
                                        .px(tokens::form::ROW_GAP.rems())
                                        .py_1()
                                        .gap(tokens::form::ROW_GAP.rems())
                                        .items_center()
                                        .bg(row_bg)
                                        .text_color(fg)
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(
                                                move |this, ev: &MouseDownEvent, window, cx| {
                                                    if ev.modifiers.platform || ev.modifiers.control
                                                    {
                                                        if !this
                                                            .selected_keys
                                                            .insert(key_for_click.clone())
                                                        {
                                                            this.selected_keys
                                                                .remove(&key_for_click);
                                                        }
                                                    } else {
                                                        this.selected_keys.clear();
                                                        this.selected_keys
                                                            .insert(key_for_click.clone());
                                                    }
                                                    if ev.click_count >= 2 {
                                                        this.open_assistant_viewer(window, cx);
                                                    }
                                                    cx.notify();
                                                },
                                            ),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(
                                                move |this, ev: &MouseDownEvent, window, cx| {
                                                    if !this.selected_keys.contains(&key_for_menu) {
                                                        this.selected_keys.clear();
                                                        this.selected_keys
                                                            .insert(key_for_menu.clone());
                                                    }
                                                    window.focus(&this.focus_handle, cx);
                                                    NativeMenu::new()
                                                        .menu(
                                                            t!("transfer.xfer.deploy.select_all")
                                                                .to_string(),
                                                            Box::new(SelectAllRows),
                                                        )
                                                        .menu(
                                                            t!("transfer.xfer.deploy.deselect_all")
                                                                .to_string(),
                                                            Box::new(DeselectAllRows),
                                                        )
                                                        .separator()
                                                        .menu(
                                                            t!("transfer.xfer.ds.show_assistant")
                                                                .to_string(),
                                                            Box::new(ShowAssistantViewer),
                                                        )
                                                        .show(ev.position, window, cx);
                                                    cx.notify();
                                                },
                                            ),
                                        )
                                        .child(
                                            Checkbox::new(("ds-diff-row-chk", r_ix))
                                                .checked(is_checked)
                                                .disabled(kind == DiffKind::Same)
                                                .on_click(cx.listener(
                                                    move |this, v: &bool, _, cx| {
                                                        this.toggle_record_row(
                                                            key_for_chk.clone(),
                                                            kind,
                                                            *v,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            // Source cells (truncated without hover tooltip per AGENTS.md)
                                            h_flex().flex_1().min_w_0().gap_1().children(
                                                (0..col_count).map(|ci| {
                                                    let sv = rec
                                                        .source_vals
                                                        .as_ref()
                                                        .and_then(|v| v.get(ci));
                                                    let tv = rec
                                                        .target_vals
                                                        .as_ref()
                                                        .and_then(|v| v.get(ci));
                                                    let cell_differs = kind == DiffKind::Update
                                                        && ci >= key_len
                                                        && sv.zip(tv).is_some_and(|(a, b)| {
                                                            let hint = val_kinds
                                                                .get(ci - key_len)
                                                                .copied()
                                                                .flatten();
                                                            !canonical_eq(a, b, hint)
                                                        });
                                                    let txt = sv
                                                        .map(format_preview_cell)
                                                        .unwrap_or_default();
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .when(cell_differs && !is_sel, |d| {
                                                            d.bg(p.grid_edited)
                                                        })
                                                        .child(plain_truncated(txt))
                                                }),
                                            ),
                                        )
                                        .child(
                                            div()
                                                .w(tokens::grid::ROW_NUMBER_WIDTH.rems() * 0.5)
                                                .border_l_1()
                                                .border_color(p.separator),
                                        )
                                        .child(
                                            // Target cells (truncated without hover tooltip per AGENTS.md)
                                            h_flex().flex_1().min_w_0().gap_1().children(
                                                (0..col_count).map(|ci| {
                                                    let sv = rec
                                                        .source_vals
                                                        .as_ref()
                                                        .and_then(|v| v.get(ci));
                                                    let tv = rec
                                                        .target_vals
                                                        .as_ref()
                                                        .and_then(|v| v.get(ci));
                                                    let cell_differs = kind == DiffKind::Update
                                                        && ci >= key_len
                                                        && sv.zip(tv).is_some_and(|(a, b)| {
                                                            let hint = val_kinds
                                                                .get(ci - key_len)
                                                                .copied()
                                                                .flatten();
                                                            !canonical_eq(a, b, hint)
                                                        });
                                                    let txt = tv
                                                        .map(format_preview_cell)
                                                        .unwrap_or_default();
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .when(cell_differs && !is_sel, |d| {
                                                            d.bg(p.grid_edited)
                                                        })
                                                        .child(plain_truncated(txt))
                                                }),
                                            ),
                                        )
                                        .test_support()
                                })),
                        )
                    }),
            )
    }
}

/// Grid-cell truncation without a hover hitbox/tooltip (per AGENTS.md scroll performance rule).
fn plain_truncated(text: String) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text)
}

fn filter_label(f: DiffFilter) -> String {
    match f {
        DiffFilter::AllRows => t!("transfer.xfer.ds.filter_all").to_string(),
        DiffFilter::Difference => t!("transfer.xfer.ds.filter_diff").to_string(),
        DiffFilter::Insert => t!("transfer.xfer.ds.filter_insert").to_string(),
        DiffFilter::Update => t!("transfer.xfer.ds.filter_update").to_string(),
        DiffFilter::Delete => t!("transfer.xfer.ds.filter_delete").to_string(),
        DiffFilter::Same => t!("transfer.xfer.ds.filter_same").to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn open_assistant_viewer_dialog(
    src_cols: Vec<String>,
    dst_cols: Vec<String>,
    key_len: usize,
    val_kinds: Vec<Option<naviduck_util::sql_type::TypeKind>>,
    rows: Vec<DiffRecord>,
    return_focus: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|_| AssistantViewerDialog {
        src_cols,
        dst_cols,
        key_len,
        val_kinds,
        rows,
        row_ix: 0,
        return_focus,
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::ASSISTANT_VIEWER_WIDTH,
                window,
            ))
            .title(t!("transfer.xfer.ds.assistant_title").to_string())
            .child(view.clone())
    });
}

struct AssistantViewerDialog {
    src_cols: Vec<String>,
    dst_cols: Vec<String>,
    key_len: usize,
    val_kinds: Vec<Option<naviduck_util::sql_type::TypeKind>>,
    rows: Vec<DiffRecord>,
    row_ix: usize,
    return_focus: FocusHandle,
}

impl gpui_kit::Render for AssistantViewerDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let list_h = clamped_body_height(tokens::transfer::ASSISTANT_VIEWER_HEIGHT, window) * 0.6;
        let rec = &self.rows[self.row_ix];
        let total = self.rows.len();
        let col_count = self.src_cols.len().max(self.dst_cols.len());

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(
                                t!(
                                    "transfer.xfer.ds.assistant_row_pos",
                                    idx = self.row_ix + 1,
                                    total = total
                                )
                                .to_string(),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("ds-asst-prev")
                                    .xsmall()
                                    .icon(lucide("chevron-left"))
                                    .disabled(self.row_ix == 0)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.row_ix = this.row_ix.saturating_sub(1);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ds-asst-next")
                                    .xsmall()
                                    .icon(lucide("chevron-right"))
                                    .disabled(self.row_ix + 1 >= total)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.row_ix + 1 < total {
                                            this.row_ix += 1;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .child(
                        h_flex()
                            .w_full()
                            .px(tokens::form::ROW_GAP.rems())
                            .py_1()
                            .gap(tokens::form::ROW_GAP.rems())
                            .bg(p.fill_tertiary)
                            .border_b_1()
                            .border_color(p.separator)
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(p.label_secondary)
                            .child(
                                div()
                                    .w(tokens::form::LABEL_COLUMN.rems())
                                    .child(t!("transfer.xfer.ds.assistant_field").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(t!("transfer.xfer.ds.assistant_src_val").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(t!("transfer.xfer.ds.assistant_dst_val").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                    .child(t!("transfer.xfer.ds.assistant_diff").to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id("ds-asst-scroll")
                            .flex()
                            .flex_col()
                            .h(list_h)
                            .overflow_y_scrollbar()
                            .children((0..col_count).map(|ci| {
                                let sc = self.src_cols.get(ci).cloned().unwrap_or_default();
                                let dc = self.dst_cols.get(ci).cloned().unwrap_or_default();
                                let field_lbl = if sc == dc {
                                    sc
                                } else {
                                    format!("{sc} ↔ {dc}")
                                };
                                let sv = rec.source_vals.as_ref().and_then(|v| v.get(ci));
                                let tv = rec.target_vals.as_ref().and_then(|v| v.get(ci));
                                let differs = match rec.kind {
                                    DiffKind::Insert | DiffKind::Delete => true,
                                    DiffKind::Same => false,
                                    DiffKind::Update => {
                                        if ci < self.key_len {
                                            false
                                        } else {
                                            let hint = self
                                                .val_kinds
                                                .get(ci - self.key_len)
                                                .copied()
                                                .flatten();
                                            sv.zip(tv)
                                                .is_none_or(|(a, b)| !canonical_eq(a, b, hint))
                                        }
                                    }
                                };
                                let row_bg = if differs {
                                    p.grid_edited
                                } else if ci % 2 == 1 {
                                    p.row_alt
                                } else {
                                    p.window_bg
                                };
                                let s_txt = sv
                                    .map(format_full_assistant_value)
                                    .unwrap_or_else(|| "-".to_string());
                                let d_txt = tv
                                    .map(format_full_assistant_value)
                                    .unwrap_or_else(|| "-".to_string());
                                let diff_lbl = if differs {
                                    t!("transfer.xfer.ds.assistant_changed").to_string()
                                } else {
                                    t!("transfer.xfer.ds.assistant_same").to_string()
                                };

                                h_flex()
                                    .id(("ds-asst-row", ci))
                                    .w_full()
                                    .px(tokens::form::ROW_GAP.rems())
                                    .py_1()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .bg(row_bg)
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .child(
                                        div()
                                            .w(tokens::form::LABEL_COLUMN.rems())
                                            .min_w_0()
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .child(truncated(("ds-asst-f", ci), field_lbl)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(truncated(("ds-asst-s", ci), s_txt)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(truncated(("ds-asst-d", ci), d_txt)),
                                    )
                                    .child(
                                        div()
                                            .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                            .text_color(if differs {
                                                p.danger
                                            } else {
                                                p.label_secondary
                                            })
                                            .child(diff_lbl),
                                    )
                            })),
                    ),
            )
            .child(action_dialog_footer(vec![
                Button::new("ds-assistant-close")
                    .small()
                    .primary()
                    .label(t!("transfer.xfer.common.close").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.close_dialog(cx);
                        window.focus(&this.return_focus, cx);
                    }))
                    .into_any_element(),
            ]))
    }
}

fn format_full_assistant_value(val: &ExportValue) -> String {
    match val {
        ExportValue::Null => "(NULL)".to_string(),
        ExportValue::Text(s) => s.clone(),
        ExportValue::Int(n) => n.to_string(),
        ExportValue::Numeric(s) => s.clone(),
        ExportValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        ExportValue::Bytes(bytes) => format!("0x{}", hex::encode(bytes)),
    }
}
