//! Data Synchronization Step 2: Table, Key, and Field Mapping UI
//! (`DataSynchronizationMappingModule`, `80-data-transfer-sync.md` §6.3).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, actions, div,
};
use naviduck_model::transfer::DataSyncTableMappingProfile;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::data_sync::{
    FieldMapPair, TableMeta, TableSyncMapping, apply_profile_table_mappings,
    compute_auto_table_mappings, default_field_mapping, default_key_mapping,
    validate_table_mapping,
};
use crate::ui::bridge::{clamped_body_height, clamped_width};
use crate::ui::xfer_window::action_dialog_footer;

actions!(
    ds_step2,
    [
        SelectAllTables,
        DeselectAllTables,
        AutoMapActiveRow,
        EditActiveKeyMapping,
        EditActiveFieldMapping,
        DisableActiveRow
    ]
);

pub(crate) struct Step2MappingState {
    pub focus_handle: FocusHandle,
    pub loading: bool,
    pub load_error: Option<String>,
    pub source_metas: Vec<TableMeta>,
    pub target_metas: Vec<TableMeta>,
    pub mappings: Vec<TableSyncMapping>,
    pub active_source_table: Option<String>,
    pub pending_saved_profile: Vec<DataSyncTableMappingProfile>,
    search_input: Entity<InputState>,
    target_selects: HashMap<String, Entity<SelectState<Vec<SharedString>>>>,
    select_subs: Vec<Subscription>,
    _subs: Vec<Subscription>,
}

impl Step2MappingState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("transfer.xfer.ds.search_tables").to_string())
        });
        let sub = cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            focus_handle: cx.focus_handle(),
            loading: false,
            load_error: None,
            source_metas: Vec::new(),
            target_metas: Vec::new(),
            mappings: Vec::new(),
            active_source_table: None,
            pending_saved_profile: Vec::new(),
            search_input,
            target_selects: HashMap::new(),
            select_subs: Vec::new(),
            _subs: vec![sub],
        }
    }

    pub fn set_metadata(
        &mut self,
        source_metas: Vec<TableMeta>,
        target_metas: Vec<TableMeta>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_metas = source_metas;
        self.target_metas = target_metas;
        if self.pending_saved_profile.is_empty() {
            self.mappings = compute_auto_table_mappings(&self.source_metas, &self.target_metas);
        } else {
            let saved = std::mem::take(&mut self.pending_saved_profile);
            self.mappings =
                apply_profile_table_mappings(&self.source_metas, &self.target_metas, &saved);
        }
        self.active_source_table = self.mappings.first().map(|m| m.source_table.clone());
        self.rebuild_target_selects(window, cx);
        cx.notify();
    }

    fn rebuild_target_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.target_selects.clear();
        self.select_subs.clear();

        let mut items = vec![SharedString::from(
            t!("transfer.xfer.ds.none_target").to_string(),
        )];
        for t in &self.target_metas {
            items.push(SharedString::from(t.name.clone()));
        }

        for m in &self.mappings {
            let selected = m
                .target_table
                .as_deref()
                .and_then(|name| self.target_metas.iter().position(|t| t.name == name))
                .map(|idx| IndexPath::default().row(idx + 1))
                .or_else(|| Some(IndexPath::default().row(0)));
            let items_c = items.clone();
            let sel = cx.new(|cx| SelectState::new(items_c, selected, window, cx));
            let src_name = m.source_table.clone();
            let sub = cx.subscribe_in(
                &sel,
                window,
                move |this, entity, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                    let SelectEvent::Confirm(_) = ev;
                    let row = entity
                        .read(cx)
                        .selected_index(cx)
                        .map(|i| i.row)
                        .unwrap_or(0);
                    let next_target = if row == 0 {
                        None
                    } else {
                        this.target_metas.get(row - 1).map(|t| t.name.clone())
                    };
                    this.on_target_table_changed(&src_name, next_target, window, cx);
                },
            );
            self.select_subs.push(sub);
            self.target_selects.insert(m.source_table.clone(), sel);
        }
    }

    fn on_target_table_changed(
        &mut self,
        source_table: &str,
        next_target: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(src_meta) = self
            .source_metas
            .iter()
            .find(|t| t.name == source_table)
            .cloned()
        else {
            return;
        };
        let dst_meta = next_target
            .as_deref()
            .and_then(|n| self.target_metas.iter().find(|t| t.name == n))
            .cloned();
        if let Some(m) = self
            .mappings
            .iter_mut()
            .find(|m| m.source_table == source_table)
        {
            m.target_table = next_target;
            m.user_customized = true;
            if let Some(dst) = dst_meta.as_ref() {
                m.key_pairs = default_key_mapping(&src_meta, dst);
                m.field_pairs = default_field_mapping(&src_meta, dst, &m.key_pairs);
                m.enabled = !m.key_pairs.is_empty();
            } else {
                m.key_pairs.clear();
                m.field_pairs.clear();
                m.enabled = false;
            }
            validate_table_mapping(m, &src_meta, dst_meta.as_ref());
        }
        self.sync_target_select_index(source_table, window, cx);
        cx.notify();
    }

    fn sync_target_select_index(&self, source_table: &str, window: &mut Window, cx: &mut App) {
        let Some(sel) = self.target_selects.get(source_table) else {
            return;
        };
        let target_name = self
            .mappings
            .iter()
            .find(|m| m.source_table == source_table)
            .and_then(|m| m.target_table.as_deref());
        let idx = target_name
            .and_then(|name| self.target_metas.iter().position(|t| t.name == name))
            .map(|i| IndexPath::default().row(i + 1))
            .unwrap_or_else(|| IndexPath::default().row(0));
        sel.update(cx, |s, cx| {
            s.set_selected_index(Some(idx), window, cx);
        });
    }

    pub fn set_all_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        for m in &mut self.mappings {
            if enabled {
                if m.validation_error.is_none() && m.target_table.is_some() {
                    m.enabled = true;
                }
            } else {
                m.enabled = false;
            }
        }
        cx.notify();
    }

    pub fn auto_map_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let customized = self.mappings.iter().any(|m| m.user_customized);
        if !customized {
            self.run_auto_map_now(window, cx);
            return;
        }
        let this = cx.entity().clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .icon(lucide("triangle-alert"))
                .title(t!("transfer.xfer.ds.auto_map_confirm_title").to_string())
                .description(t!("transfer.xfer.ds.auto_map_confirm_desc").to_string())
                .show_cancel(true)
                .ok_text(t!("transfer.xfer.common.continue_btn").to_string())
                .cancel_text(t!("transfer.xfer.common.cancel").to_string())
                .on_ok(move |_, window, cx| {
                    this.update(cx, |s, cx| s.run_auto_map_now(window, cx));
                    true
                })
        });
    }

    fn run_auto_map_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mappings = compute_auto_table_mappings(&self.source_metas, &self.target_metas);
        self.rebuild_target_selects(window, cx);
        cx.notify();
    }

    fn auto_map_row(&mut self, source_table: &str, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<String> = self.target_metas.iter().map(|t| t.name.clone()).collect();
        let matched = names
            .iter()
            .find(|n| n.as_str() == source_table)
            .or_else(|| {
                let mut m = names
                    .iter()
                    .filter(|n| n.eq_ignore_ascii_case(source_table));
                let first = m.next()?;
                if m.next().is_some() {
                    None
                } else {
                    Some(first)
                }
            })
            .cloned();
        self.on_target_table_changed(source_table, matched, window, cx);
    }

    fn open_key_mapping_for(
        &mut self,
        source_table: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mapping) = self
            .mappings
            .iter()
            .find(|m| m.source_table == source_table)
            .cloned()
        else {
            return;
        };
        let Some(src_meta) = self
            .source_metas
            .iter()
            .find(|t| t.name == source_table)
            .cloned()
        else {
            return;
        };
        let Some(dst_name) = mapping.target_table.as_deref() else {
            return;
        };
        let Some(dst_meta) = self
            .target_metas
            .iter()
            .find(|t| t.name == dst_name)
            .cloned()
        else {
            return;
        };

        let this = cx.entity().clone();
        let src_table_name = source_table.to_string();
        open_key_mapping_dialog(
            src_meta.clone(),
            dst_meta.clone(),
            mapping.key_pairs.clone(),
            window,
            cx,
            move |next_keys, _, cx| {
                this.update(cx, |s, cx| {
                    if let Some(m) = s
                        .mappings
                        .iter_mut()
                        .find(|m| m.source_table == src_table_name)
                    {
                        m.key_pairs = next_keys;
                        m.user_customized = true;
                        let key_map: HashMap<&str, &str> = m
                            .key_pairs
                            .iter()
                            .map(|(sk, dk)| (sk.as_str(), dk.as_str()))
                            .collect();
                        for f in &mut m.field_pairs {
                            if let Some(&dk) = key_map.get(f.source_col.as_str()) {
                                f.is_key = true;
                                f.included = true;
                                f.target_col = dk.to_string();
                            } else {
                                f.is_key = false;
                            }
                        }
                        validate_table_mapping(m, &src_meta, Some(&dst_meta));
                        if m.validation_error.is_none() && !m.key_pairs.is_empty() {
                            m.enabled = true;
                        }
                        cx.notify();
                    }
                });
            },
        );
    }

    fn open_field_mapping_for(
        &mut self,
        source_table: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mapping) = self
            .mappings
            .iter()
            .find(|m| m.source_table == source_table)
            .cloned()
        else {
            return;
        };
        let Some(src_meta) = self
            .source_metas
            .iter()
            .find(|t| t.name == source_table)
            .cloned()
        else {
            return;
        };
        let Some(dst_name) = mapping.target_table.as_deref() else {
            return;
        };
        let Some(dst_meta) = self
            .target_metas
            .iter()
            .find(|t| t.name == dst_name)
            .cloned()
        else {
            return;
        };

        let this = cx.entity().clone();
        let src_table_name = source_table.to_string();
        open_field_mapping_dialog(
            src_meta.clone(),
            dst_meta.clone(),
            mapping.key_pairs.clone(),
            mapping.field_pairs.clone(),
            window,
            cx,
            move |next_fields, _, cx| {
                this.update(cx, |s, cx| {
                    if let Some(m) = s
                        .mappings
                        .iter_mut()
                        .find(|m| m.source_table == src_table_name)
                    {
                        m.field_pairs = next_fields;
                        m.user_customized = true;
                        validate_table_mapping(m, &src_meta, Some(&dst_meta));
                        cx.notify();
                    }
                });
            },
        );
    }

    pub fn render_step2(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let filter = self.search_input.read(cx).value().trim().to_lowercase();
        let mapped_count = self
            .mappings
            .iter()
            .filter(|m| m.enabled && m.validation_error.is_none() && m.target_table.is_some())
            .count();
        let total_count = self.mappings.len();

        let visible: Vec<TableSyncMapping> = self
            .mappings
            .iter()
            .filter(|m| {
                filter.is_empty()
                    || m.source_table.to_lowercase().contains(&filter)
                    || m.target_table
                        .as_deref()
                        .is_some_and(|t| t.to_lowercase().contains(&filter))
            })
            .cloned()
            .collect();

        v_flex()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectAllTables, _, cx| {
                this.set_all_enabled(true, cx);
            }))
            .on_action(cx.listener(|this, _: &DeselectAllTables, _, cx| {
                this.set_all_enabled(false, cx);
            }))
            .on_action(cx.listener(|this, _: &AutoMapActiveRow, window, cx| {
                if let Some(src) = this.active_source_table.clone() {
                    this.auto_map_row(&src, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &EditActiveKeyMapping, window, cx| {
                if let Some(src) = this.active_source_table.clone() {
                    this.open_key_mapping_for(&src, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &EditActiveFieldMapping, window, cx| {
                if let Some(src) = this.active_source_table.clone() {
                    this.open_field_mapping_for(&src, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DisableActiveRow, window, cx| {
                if let Some(src) = this.active_source_table.clone() {
                    this.on_target_table_changed(&src, None, window, cx);
                }
            }))
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .when_some(self.load_error.clone(), |col, err| {
                col.child(Alert::error("ds-step2-load-err", err))
            })
            // Top toolbar
            .child(
                h_flex()
                    .w_full()
                    .gap(tokens::form::ROW_GAP.rems())
                    .items_center()
                    .child(
                        div()
                            .w(tokens::form::FIELD_WIDTH.rems() * 0.9)
                            .min_w_0()
                            .child(Input::new(&self.search_input).small()),
                    )
                    .child(
                        Button::new("ds-auto-map")
                            .small()
                            .icon(lucide("wand-sparkles"))
                            .label(t!("transfer.xfer.ds.auto_map").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.auto_map_all(window, cx);
                            })),
                    )
                    .child(div().flex_1())
                    .when(self.loading, |row| row.child(Spinner::new().small()))
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(
                                t!(
                                    "transfer.xfer.ds.mapped_count",
                                    mapped = mapped_count,
                                    total = total_count
                                )
                                .to_string(),
                            ),
                    ),
            )
            // Table container
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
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
                                    .flex_1()
                                    .min_w_0()
                                    .child(t!("transfer.xfer.ds.col_key_mapping").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::form::LABEL_COLUMN.rems())
                                    .child(t!("transfer.xfer.ds.col_field_mapping").to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id("ds-map-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .children(visible.into_iter().enumerate().map(|(idx, m)| {
                                let src_name = m.source_table.clone();
                                let is_sel = self.active_source_table.as_deref() == Some(&src_name);
                                let row_bg = if is_sel {
                                    p.row_selected
                                } else if idx % 2 == 1 {
                                    p.row_alt
                                } else {
                                    p.window_bg
                                };
                                let key_text = if m.key_pairs.is_empty() {
                                    t!("transfer.xfer.ds.no_key_set").to_string()
                                } else {
                                    let s_side: Vec<&str> =
                                        m.key_pairs.iter().map(|(s, _)| s.as_str()).collect();
                                    let d_side: Vec<&str> =
                                        m.key_pairs.iter().map(|(_, d)| d.as_str()).collect();
                                    format!("{} ↔ {}", s_side.join(", "), d_side.join(", "))
                                };
                                let inc_count = m.field_pairs.iter().filter(|f| f.included).count();
                                let tot_fields = m.field_pairs.len();
                                let field_text = t!(
                                    "transfer.xfer.ds.mapped_fields_summary",
                                    included = inc_count,
                                    total = tot_fields
                                )
                                .to_string();

                                let has_target = m.target_table.is_some();
                                let can_enable = has_target && m.validation_error.is_none();
                                let key_err =
                                    m.key_pairs.is_empty() || m.validation_error.is_some();

                                let row_id = SharedString::from(format!("ds-map-row-{src_name}"));
                                let chk_id = SharedString::from(format!("ds-map-chk-{src_name}"));
                                let key_btn_id =
                                    SharedString::from(format!("ds-map-key-btn-{src_name}"));
                                let fld_btn_id =
                                    SharedString::from(format!("ds-map-fld-btn-{src_name}"));

                                let src_for_row = src_name.clone();
                                let src_for_menu = src_name.clone();
                                let src_for_chk = src_name.clone();
                                let src_for_keys = src_name.clone();
                                let src_for_fields = src_name.clone();

                                h_flex()
                                    .id(row_id)
                                    .w_full()
                                    .px(tokens::form::ROW_GAP.rems())
                                    .py_1()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .items_center()
                                    .bg(row_bg)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_source_table = Some(src_for_row.clone());
                                        cx.notify();
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(
                                            move |this, ev: &MouseDownEvent, window, cx| {
                                                this.active_source_table =
                                                    Some(src_for_menu.clone());
                                                window.focus(&this.focus_handle, cx);
                                                NativeMenu::new()
                                                    .menu(
                                                        t!("transfer.xfer.deploy.select_all")
                                                            .to_string(),
                                                        Box::new(SelectAllTables),
                                                    )
                                                    .menu(
                                                        t!("transfer.xfer.deploy.deselect_all")
                                                            .to_string(),
                                                        Box::new(DeselectAllTables),
                                                    )
                                                    .separator()
                                                    .menu(
                                                        t!("transfer.xfer.ds.menu_auto_map_row")
                                                            .to_string(),
                                                        Box::new(AutoMapActiveRow),
                                                    )
                                                    .menu_with_disabled(
                                                        t!("transfer.xfer.ds.menu_edit_keys")
                                                            .to_string(),
                                                        !has_target,
                                                        Box::new(EditActiveKeyMapping),
                                                    )
                                                    .menu_with_disabled(
                                                        t!("transfer.xfer.ds.menu_edit_fields")
                                                            .to_string(),
                                                        !has_target,
                                                        Box::new(EditActiveFieldMapping),
                                                    )
                                                    .menu(
                                                        t!("transfer.xfer.ds.menu_disable_row")
                                                            .to_string(),
                                                        Box::new(DisableActiveRow),
                                                    )
                                                    .show(ev.position, window, cx);
                                            },
                                        ),
                                    )
                                    .child(
                                        Checkbox::new(chk_id)
                                            .checked(m.enabled && can_enable)
                                            .disabled(!can_enable)
                                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                                if let Some(item) = this
                                                    .mappings
                                                    .iter_mut()
                                                    .find(|x| x.source_table == src_for_chk)
                                                {
                                                    item.enabled = *v;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_1()
                                            .items_center()
                                            .child(lucide("table").xsmall())
                                            .child(truncated(
                                                SharedString::from(format!(
                                                    "ds-map-src-{src_name}"
                                                )),
                                                src_name.clone(),
                                            )),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().when_some(
                                            self.target_selects.get(&src_name),
                                            |d, sel| d.child(Select::new(sel).xsmall()),
                                        ),
                                    )
                                    .child(
                                        h_flex().flex_1().min_w_0().items_center().child(
                                            Button::new(key_btn_id)
                                                .xsmall()
                                                .ghost()
                                                .disabled(!has_target)
                                                .w_full()
                                                .label(key_text)
                                                .when(key_err && has_target, |b| {
                                                    b.tooltip(
                                                        m.validation_error
                                                            .clone()
                                                            .unwrap_or_default(),
                                                    )
                                                })
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.open_key_mapping_for(
                                                            &src_for_keys,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                    )
                                    .child(
                                        div().w(tokens::form::LABEL_COLUMN.rems()).child(
                                            Button::new(fld_btn_id)
                                                .xsmall()
                                                .ghost()
                                                .disabled(!has_target)
                                                .w_full()
                                                .label(field_text)
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.open_field_mapping_for(
                                                            &src_for_fields,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                    )
                                    .test_support()
                            })),
                    ),
            )
            .child(form_note(
                t!("transfer.xfer.ds.mapping_hint").to_string(),
                cx,
            ))
    }
}

type OnApplyKeys = Arc<dyn Fn(Vec<(String, String)>, &mut Window, &mut App) + 'static>;
type OnApplyFields = Arc<dyn Fn(Vec<FieldMapPair>, &mut Window, &mut App) + 'static>;

fn open_key_mapping_dialog(
    src_meta: TableMeta,
    dst_meta: TableMeta,
    initial_keys: Vec<(String, String)>,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(Vec<(String, String)>, &mut Window, &mut App) + 'static,
) {
    let view =
        cx.new(|cx| KeyMappingDialog::new(src_meta, dst_meta, initial_keys, window, cx, on_apply));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(tokens::transfer::MAPPING_EDIT_WIDTH, window))
            .title(t!("transfer.xfer.ds.key_map_title").to_string())
            .child(view.clone())
    });
}

struct KeyRowState {
    src_col: String,
    dst_col: String,
    src_sel: Entity<SelectState<Vec<SharedString>>>,
    dst_sel: Entity<SelectState<Vec<SharedString>>>,
    _subs: Vec<Subscription>,
}

struct KeyMappingDialog {
    src_non_null: Vec<String>,
    dst_non_null: Vec<String>,
    rows: Vec<KeyRowState>,
    on_apply: OnApplyKeys,
}

impl KeyMappingDialog {
    fn new(
        src_meta: TableMeta,
        dst_meta: TableMeta,
        initial_keys: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_apply: impl Fn(Vec<(String, String)>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let src_non_null: Vec<String> = src_meta
            .columns
            .iter()
            .filter(|c| c.is_valid_key_column())
            .map(|c| c.name.clone())
            .collect();
        let dst_non_null: Vec<String> = dst_meta
            .columns
            .iter()
            .filter(|c| c.is_valid_key_column())
            .map(|c| c.name.clone())
            .collect();

        let mut dlg = Self {
            src_non_null,
            dst_non_null,
            rows: Vec::new(),
            on_apply: Arc::new(on_apply),
        };
        for (sk, dk) in initial_keys {
            dlg.push_row(sk, dk, window, cx);
        }
        dlg
    }

    fn push_row(
        &mut self,
        src_col: String,
        dst_col: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row_ix = self.rows.len();
        let s_items: Vec<SharedString> = self
            .src_non_null
            .iter()
            .map(|c| SharedString::from(c.clone()))
            .collect();
        let s_idx = self
            .src_non_null
            .iter()
            .position(|c| c == &src_col)
            .map(|i| IndexPath::default().row(i));
        let src_sel = cx.new(|cx| SelectState::new(s_items, s_idx, window, cx));

        let d_items: Vec<SharedString> = self
            .dst_non_null
            .iter()
            .map(|c| SharedString::from(c.clone()))
            .collect();
        let d_idx = self
            .dst_non_null
            .iter()
            .position(|c| c == &dst_col)
            .map(|i| IndexPath::default().row(i));
        let dst_sel = cx.new(|cx| SelectState::new(d_items, d_idx, window, cx));

        let sub1 = cx.subscribe(
            &src_sel,
            move |this, sel, ev: &SelectEvent<Vec<SharedString>>, cx| {
                let SelectEvent::Confirm(_) = ev;
                if let Some(i) = sel.read(cx).selected_index(cx).map(|p| p.row)
                    && let Some(name) = this.src_non_null.get(i).cloned()
                    && let Some(row) = this.rows.get_mut(row_ix)
                {
                    row.src_col = name;
                    cx.notify();
                }
            },
        );
        let sub2 = cx.subscribe(
            &dst_sel,
            move |this, sel, ev: &SelectEvent<Vec<SharedString>>, cx| {
                let SelectEvent::Confirm(_) = ev;
                if let Some(i) = sel.read(cx).selected_index(cx).map(|p| p.row)
                    && let Some(name) = this.dst_non_null.get(i).cloned()
                    && let Some(row) = this.rows.get_mut(row_ix)
                {
                    row.dst_col = name;
                    cx.notify();
                }
            },
        );
        self.rows.push(KeyRowState {
            src_col,
            dst_col,
            src_sel,
            dst_sel,
            _subs: vec![sub1, sub2],
        });
    }

    fn add_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let used_src: HashSet<&str> = self.rows.iter().map(|r| r.src_col.as_str()).collect();
        let used_dst: HashSet<&str> = self.rows.iter().map(|r| r.dst_col.as_str()).collect();
        let Some(next_s) = self
            .src_non_null
            .iter()
            .find(|c| !used_src.contains(c.as_str()))
            .cloned()
        else {
            return;
        };
        let Some(next_d) = self
            .dst_non_null
            .iter()
            .find(|c| !used_dst.contains(c.as_str()))
            .cloned()
        else {
            return;
        };
        self.push_row(next_s, next_d, window, cx);
        cx.notify();
    }

    fn remove_key(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pairs: Vec<(String, String)> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != idx)
            .map(|(_, r)| (r.src_col.clone(), r.dst_col.clone()))
            .collect();
        self.rows.clear();
        for (s, d) in pairs {
            self.push_row(s, d, window, cx);
        }
        cx.notify();
    }

    fn is_valid(&self) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let mut seen_s = HashSet::new();
        let mut seen_d = HashSet::new();
        for r in &self.rows {
            if r.src_col.is_empty()
                || r.dst_col.is_empty()
                || !seen_s.insert(r.src_col.as_str())
                || !seen_d.insert(r.dst_col.as_str())
            {
                return false;
            }
        }
        true
    }
}

impl Render for KeyMappingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let max_keys = self.src_non_null.len().min(self.dst_non_null.len());
        let no_cols = max_keys == 0;
        let valid = self.is_valid();
        let list_h = clamped_body_height(tokens::transfer::MAPPING_EDIT_HEIGHT, window) * 0.55;

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .when(no_cols, |col| {
                col.child(Alert::warning(
                    "ds-key-no-nonnull",
                    t!("transfer.xfer.ds.no_non_null_cols").to_string(),
                ))
            })
            .child(
                h_flex().w_full().justify_between().child(
                    Button::new("ds-key-add")
                        .small()
                        .icon(lucide("plus"))
                        .disabled(no_cols || self.rows.len() >= max_keys)
                        .label(t!("transfer.xfer.ds.add_key").to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.add_key(window, cx);
                        })),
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
                                    .flex_1()
                                    .child(t!("transfer.xfer.ds.src_key_col").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(t!("transfer.xfer.ds.dst_key_col").to_string()),
                            )
                            .child(div().w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())),
                    )
                    .child(
                        div()
                            .id("ds-key-rows-scroll")
                            .flex()
                            .flex_col()
                            .h(list_h)
                            .overflow_y_scrollbar()
                            .children(self.rows.iter().enumerate().map(|(i, row)| {
                                h_flex()
                                    .id(("ds-key-row", i))
                                    .w_full()
                                    .px(tokens::form::ROW_GAP.rems())
                                    .py_1()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Select::new(&row.src_sel).xsmall()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Select::new(&row.dst_sel).xsmall()),
                                    )
                                    .child(
                                        div()
                                            .w(tokens::transfer::OPTION_BUTTON_WIDTH.rems())
                                            .child(
                                                Button::new(("ds-key-remove", i))
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(lucide("minus"))
                                                    .label(
                                                        t!("transfer.xfer.ds.remove_key")
                                                            .to_string(),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.remove_key(i, window, cx);
                                                        },
                                                    )),
                                            ),
                                    )
                            })),
                    ),
            )
            .child(action_dialog_footer(vec![
                Button::new("ds-key-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("ds-key-ok")
                    .small()
                    .primary()
                    .disabled(!valid)
                    .label(t!("transfer.xfer.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        let pairs: Vec<(String, String)> = this
                            .rows
                            .iter()
                            .map(|r| (r.src_col.clone(), r.dst_col.clone()))
                            .collect();
                        (this.on_apply)(pairs, window, cx);
                        window.close_dialog(cx);
                    }))
                    .into_any_element(),
            ]))
    }
}

fn open_field_mapping_dialog(
    src_meta: TableMeta,
    dst_meta: TableMeta,
    key_pairs: Vec<(String, String)>,
    initial_fields: Vec<FieldMapPair>,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(Vec<FieldMapPair>, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|cx| {
        FieldMappingDialog::new(
            src_meta,
            dst_meta,
            key_pairs,
            initial_fields,
            window,
            cx,
            on_apply,
        )
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(tokens::transfer::FIELD_MAPPING_WIDTH, window))
            .title(t!("transfer.xfer.ds.field_map_title").to_string())
            .child(view.clone())
    });
}

struct FieldMappingDialog {
    src_meta: TableMeta,
    dst_meta: TableMeta,
    key_pairs: Vec<(String, String)>,
    fields: Vec<FieldMapPair>,
    dst_selects: Vec<Entity<SelectState<Vec<SharedString>>>>,
    _subs: Vec<Subscription>,
    on_apply: OnApplyFields,
}

impl FieldMappingDialog {
    fn new(
        src_meta: TableMeta,
        dst_meta: TableMeta,
        key_pairs: Vec<(String, String)>,
        initial_fields: Vec<FieldMapPair>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_apply: impl Fn(Vec<FieldMapPair>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let mut dlg = Self {
            src_meta,
            dst_meta,
            key_pairs,
            fields: initial_fields,
            dst_selects: Vec::new(),
            _subs: Vec::new(),
            on_apply: Arc::new(on_apply),
        };
        dlg.rebuild_selects(window, cx);
        dlg
    }

    fn rebuild_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dst_selects.clear();
        self._subs.clear();

        let mut items = vec![SharedString::from(
            t!("transfer.xfer.ds.none_target").to_string(),
        )];
        for col in &self.dst_meta.columns {
            items.push(SharedString::from(col.name.clone()));
        }

        for (i, f) in self.fields.iter().enumerate() {
            let sel_idx = if f.target_col.is_empty() {
                Some(IndexPath::default().row(0))
            } else {
                self.dst_meta
                    .columns
                    .iter()
                    .position(|c| c.name == f.target_col)
                    .map(|p| IndexPath::default().row(p + 1))
                    .or_else(|| Some(IndexPath::default().row(0)))
            };
            let items_c = items.clone();
            let sel = cx.new(|cx| SelectState::new(items_c, sel_idx, window, cx));
            let sub = cx.subscribe(
                &sel,
                move |this, entity, ev: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(_) = ev;
                    let row = entity
                        .read(cx)
                        .selected_index(cx)
                        .map(|p| p.row)
                        .unwrap_or(0);
                    if let Some(item) = this.fields.get_mut(i) {
                        if row == 0 {
                            item.target_col.clear();
                            item.included = false;
                        } else if let Some(dc) = this.dst_meta.columns.get(row - 1) {
                            item.target_col = dc.name.clone();
                            item.included = true;
                        }
                        cx.notify();
                    }
                },
            );
            self._subs.push(sub);
            self.dst_selects.push(sel);
        }
    }

    fn match_by_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields = default_field_mapping(&self.src_meta, &self.dst_meta, &self.key_pairs);
        self.rebuild_selects(window, cx);
        cx.notify();
    }

    fn set_all_included(&mut self, included: bool, cx: &mut Context<Self>) {
        for f in &mut self.fields {
            if f.is_key {
                f.included = true;
            } else if included {
                f.included = !f.target_col.is_empty();
            } else {
                f.included = false;
            }
        }
        cx.notify();
    }

    fn validation_error(&self) -> Option<String> {
        let mut seen = HashSet::new();
        for f in &self.fields {
            if !f.included {
                continue;
            }
            if f.target_col.is_empty() {
                return Some(format!("Target field for '{}' is missing.", f.source_col));
            }
            if !seen.insert(f.target_col.as_str()) {
                return Some(format!("Duplicate target column '{}'.", f.target_col));
            }
        }
        None
    }
}

impl Render for FieldMappingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let err = self.validation_error();
        let list_h = clamped_body_height(tokens::transfer::FIELD_MAPPING_HEIGHT, window) * 0.55;

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                h_flex()
                    .w_full()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(
                        Button::new("ds-fld-match-name")
                            .small()
                            .label(t!("transfer.xfer.ds.match_by_name").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.match_by_name(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ds-fld-all")
                            .small()
                            .label(t!("transfer.xfer.deploy.select_all").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_all_included(true, cx);
                            })),
                    )
                    .child(
                        Button::new("ds-fld-none")
                            .small()
                            .label(t!("transfer.xfer.deploy.deselect_all").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_all_included(false, cx);
                            })),
                    ),
            )
            .when_some(err.clone(), |col, msg| {
                col.child(Alert::error("ds-fld-err", msg))
            })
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
                            .child(div().w(tokens::grid::ROW_NUMBER_WIDTH.rems() * 2.))
                            .child(
                                div()
                                    .flex_1()
                                    .child(t!("transfer.xfer.ds.col_src_field").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::form::LABEL_COLUMN.rems() * 0.7)
                                    .child(t!("transfer.xfer.ds.col_src_type").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(t!("transfer.xfer.ds.col_dst_field").to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id("ds-fld-rows-scroll")
                            .flex()
                            .flex_col()
                            .h(list_h)
                            .overflow_y_scrollbar()
                            .children(self.fields.iter().enumerate().map(|(i, f)| {
                                h_flex()
                                    .id(("ds-fld-row", i))
                                    .w_full()
                                    .px(tokens::form::ROW_GAP.rems())
                                    .py_1()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .items_center()
                                    .child(
                                        Checkbox::new(("ds-fld-chk", i))
                                            .checked(f.included)
                                            .disabled(f.is_key)
                                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                                if let Some(item) = this.fields.get_mut(i)
                                                    && !item.is_key
                                                {
                                                    item.included = *v;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_1()
                                            .items_center()
                                            .when(f.is_key, |r| r.child(lucide("key").xsmall()))
                                            .child(truncated(
                                                ("ds-fld-src", i),
                                                f.source_col.clone(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w(tokens::form::LABEL_COLUMN.rems() * 0.7)
                                            .min_w_0()
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .child(truncated(
                                                ("ds-fld-type", i),
                                                f.source_type.clone(),
                                            )),
                                    )
                                    .child(div().flex_1().min_w_0().when_some(
                                        self.dst_selects.get(i),
                                        |d, sel| {
                                            d.child(Select::new(sel).xsmall().disabled(f.is_key))
                                        },
                                    ))
                            })),
                    ),
            )
            .child(form_note(
                t!("transfer.xfer.ds.field_map_note").to_string(),
                cx,
            ))
            .child(action_dialog_footer(vec![
                Button::new("ds-fld-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("ds-fld-ok")
                    .small()
                    .primary()
                    .disabled(err.is_some())
                    .label(t!("transfer.xfer.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        (this.on_apply)(this.fields.clone(), window, cx);
                        window.close_dialog(cx);
                    }))
                    .into_any_element(),
            ]))
    }
}
