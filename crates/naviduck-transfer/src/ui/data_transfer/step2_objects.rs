//! Data Transfer Step 2: Object Selection + Transfer Mode Customization, Recordset Generator
//! (`474 × 211`), and SQL Preview (`600 × 400`) dialogs (80-data-transfer-sync.md §5.3).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, actions, div,
};
use naviduck_db::ColumnInfo;
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    FieldMapItem, ObjectTransferMode, RecordRangeMode, SelectionSpec, TransferAdvancedOptions,
};
use naviduck_sql::dialect::Dialect;
use naviduck_sql::span::Lex;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, form_note, truncated};
use naviduck_ui::{palette, tokens};
use naviduck_util::sql_type::{TypeKind, is_integer_sql_type, temporal_kind, type_kind};
use rust_i18n::t;

use crate::pipeline::recordset::{
    GeneratorKind, build_preview_sql_list, generate_recordset_filters, resolve_active_field_map,
    validate_custom_filter,
};
use crate::pipeline::transfer::ResolvedTransferObject;
use crate::pipeline::type_map_ddl::convert_target_name;
use crate::ui::bridge::{clamped_body_height, clamped_width};
use crate::ui::xfer_window::action_dialog_footer;

actions!(
    dt_step2,
    [SelectAll, DeselectAll, Invert, ResetAuto, CustomizeAdvanced]
);

#[derive(Clone, Debug)]
pub(crate) struct SourceObjectMeta {
    pub kind: ObjectKind,
    pub name: String,
    pub columns: Vec<ColumnInfo>,
}

pub(crate) struct Step2State {
    pub focus_handle: FocusHandle,
    pub loading: bool,
    pub load_error: Option<String>,
    pub objects: Vec<SourceObjectMeta>,
    pub selection: SelectionSpec,
    pub object_modes: HashMap<String, ObjectTransferMode>,
    pub active_object: Option<String>,
    search_input: Entity<InputState>,
    target_name_input: Entity<InputState>,
    batch_rows_input: Entity<InputState>,
    filter_inputs: Vec<Entity<InputState>>,
    field_target_inputs: Vec<Entity<InputState>>,
    syncing_inputs: bool,
    _subs: Vec<Subscription>,
}

impl Step2State {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("transfer.xfer.dt.search_objects").to_string())
        });
        let target_name_input = cx.new(|cx| InputState::new(window, cx));
        let batch_rows_input = cx.new(|cx| InputState::new(window, cx).default_value("1000"));
        let subs = vec![
            cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&target_name_input, |this, _, ev: &InputEvent, cx| {
                if !this.syncing_inputs && matches!(ev, InputEvent::Change) {
                    this.on_target_name_edited(cx);
                }
            }),
            cx.subscribe(&batch_rows_input, |this, _, ev: &InputEvent, cx| {
                if !this.syncing_inputs && matches!(ev, InputEvent::Change) {
                    this.on_batch_rows_edited(cx);
                }
            }),
        ];
        Self {
            focus_handle: cx.focus_handle(),
            loading: false,
            load_error: None,
            objects: Vec::new(),
            selection: SelectionSpec::AllMatching,
            object_modes: HashMap::new(),
            active_object: None,
            search_input,
            target_name_input,
            batch_rows_input,
            filter_inputs: Vec::new(),
            field_target_inputs: Vec::new(),
            syncing_inputs: false,
            _subs: subs,
        }
    }

    pub fn is_checked(&self, name: &str) -> bool {
        match &self.selection {
            SelectionSpec::AllMatching => true,
            SelectionSpec::Explicit { selected } => selected.contains(name),
        }
    }

    pub fn count_badge(&self) -> String {
        match &self.selection {
            SelectionSpec::AllMatching => "(*)".to_string(),
            SelectionSpec::Explicit { selected } => {
                let n = self.objects.len();
                let k = self
                    .objects
                    .iter()
                    .filter(|o| selected.contains(&o.name))
                    .count();
                format!("({k}/{n})")
            }
        }
    }

    pub fn all_checked(&self) -> bool {
        match &self.selection {
            SelectionSpec::AllMatching => !self.objects.is_empty(),
            SelectionSpec::Explicit { selected } => {
                !self.objects.is_empty() && self.objects.iter().all(|o| selected.contains(&o.name))
            }
        }
    }

    pub fn toggle_all(&mut self, checked: bool, cx: &mut Context<Self>) {
        if checked {
            self.selection = SelectionSpec::AllMatching;
        } else {
            self.selection = SelectionSpec::Explicit {
                selected: BTreeSet::new(),
            };
        }
        cx.notify();
    }

    pub fn invert_selection(&mut self, cx: &mut Context<Self>) {
        let next: BTreeSet<String> = self
            .objects
            .iter()
            .filter(|o| !self.is_checked(&o.name))
            .map(|o| o.name.clone())
            .collect();
        self.selection = SelectionSpec::Explicit { selected: next };
        cx.notify();
    }

    pub fn toggle_object(&mut self, name: &str, checked: bool, cx: &mut Context<Self>) {
        let mut set: BTreeSet<String> = match &self.selection {
            SelectionSpec::AllMatching => self.objects.iter().map(|o| o.name.clone()).collect(),
            SelectionSpec::Explicit { selected } => selected.clone(),
        };
        if checked {
            set.insert(name.to_string());
        } else {
            set.remove(name);
        }
        self.selection = SelectionSpec::Explicit { selected: set };
        cx.notify();
    }

    pub fn resolved_objects(&self, adv: &TransferAdvancedOptions) -> Vec<ResolvedTransferObject> {
        self.objects
            .iter()
            .filter(|o| self.is_checked(&o.name))
            .map(|o| {
                let mut mode = self.object_modes.get(&o.name).cloned().unwrap_or_default();
                if !mode.target_name_overridden {
                    mode.target_name = convert_target_name(&o.name, adv, false, "");
                }
                ResolvedTransferObject {
                    kind: o.kind,
                    source_name: o.name.clone(),
                    mode,
                }
            })
            .collect()
    }

    pub fn validate(&self, adv: &TransferAdvancedOptions, lex: Lex, _cx: &App) -> Option<String> {
        let resolved = self.resolved_objects(adv);
        if resolved.is_empty() {
            return Some(t!("transfer.xfer.dt.err_no_objects").to_string());
        }
        let mut seen_targets: HashMap<String, String> = HashMap::new();
        for obj in &resolved {
            let eff_target = convert_target_name(
                &obj.source_name,
                adv,
                obj.mode.target_name_overridden,
                &obj.mode.target_name,
            );
            if eff_target.trim().is_empty() {
                return Some(t!("transfer.xfer.dt.err_empty_target_name").to_string());
            }
            let lower = eff_target.to_lowercase();
            if let Some(other) = seen_targets.get(&lower) {
                return Some(
                    t!(
                        "transfer.xfer.dt.err_duplicate_target",
                        name = eff_target,
                        other = other
                    )
                    .to_string(),
                );
            }
            seen_targets.insert(lower, obj.source_name.clone());

            if obj.mode.is_advanced {
                if let Some(fields) = &obj.mode.custom_fields {
                    let any_inc = fields.iter().any(|f| {
                        f.included
                            && !(adv.ignore_lob
                                && matches!(type_kind(&f.type_name), TypeKind::Binary))
                    });
                    if !any_inc {
                        return Some(t!("transfer.xfer.dt.err_no_fields").to_string());
                    }
                }
                match &obj.mode.range {
                    RecordRangeMode::AllRows => {}
                    RecordRangeMode::BatchRows { rows } => {
                        if *rows == 0 || *rows > 10_000_000 {
                            return Some(t!("transfer.xfer.dt.err_invalid_batch_rows").to_string());
                        }
                    }
                    RecordRangeMode::CustomRecordsets { filters, .. } => {
                        for expr in filters {
                            if let Err(err) = validate_custom_filter(expr, lex) {
                                return Some(
                                    t!("transfer.xfer.dt.err_invalid_filter", err = err)
                                        .to_string(),
                                );
                            }
                        }
                    }
                }
            }
        }
        None
    }

    pub fn set_objects(
        &mut self,
        objects: Vec<SourceObjectMeta>,
        adv: &TransferAdvancedOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.objects = objects;
        if self
            .active_object
            .as_ref()
            .is_none_or(|a| !self.objects.iter().any(|o| &o.name == a))
        {
            self.active_object = self.objects.first().map(|o| o.name.clone());
        }
        self.sync_active_detail_inputs(adv, window, cx);
        cx.notify();
    }

    pub fn select_active_object(
        &mut self,
        name: String,
        adv: &TransferAdvancedOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_object = Some(name);
        self.sync_active_detail_inputs(adv, window, cx);
        cx.notify();
    }

    pub fn set_active_mode_kind(
        &mut self,
        is_advanced: bool,
        adv: &TransferAdvancedOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.active_object.clone() else {
            return;
        };
        let entry = self.object_modes.entry(name.clone()).or_default();
        entry.is_advanced = is_advanced;
        if !is_advanced {
            entry.target_name.clear();
            entry.target_name_overridden = false;
            entry.custom_fields = None;
            entry.range = RecordRangeMode::AllRows;
        } else if entry.target_name.is_empty() {
            entry.target_name = convert_target_name(&name, adv, false, "");
        }
        self.sync_active_detail_inputs(adv, window, cx);
        cx.notify();
    }

    fn sync_active_detail_inputs(
        &mut self,
        adv: &TransferAdvancedOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.syncing_inputs = true;
        let Some(name) = self.active_object.clone() else {
            self.filter_inputs.clear();
            self.field_target_inputs.clear();
            self.syncing_inputs = false;
            return;
        };
        let mode = self.object_modes.entry(name.clone()).or_default().clone();
        let eff_target =
            convert_target_name(&name, adv, mode.target_name_overridden, &mode.target_name);
        self.target_name_input
            .update(cx, |s, cx| s.set_value(eff_target, window, cx));

        let batch_txt = match &mode.range {
            RecordRangeMode::BatchRows { rows } => rows.to_string(),
            _ => "1000".to_string(),
        };
        self.batch_rows_input
            .update(cx, |s, cx| s.set_value(batch_txt, window, cx));

        self.filter_inputs.clear();
        if let RecordRangeMode::CustomRecordsets { filters, .. } = &mode.range {
            for (idx, expr) in filters.iter().enumerate() {
                let expr_val = expr.clone();
                let inp = cx.new(|cx| InputState::new(window, cx).default_value(expr_val));
                let obj_name = name.clone();
                let sub = cx.subscribe(&inp, move |this, ent, ev: &InputEvent, cx| {
                    if !this.syncing_inputs && matches!(ev, InputEvent::Change) {
                        let txt = ent.read(cx).value().to_string();
                        if let Some(m) = this.object_modes.get_mut(&obj_name)
                            && let RecordRangeMode::CustomRecordsets { filters, .. } = &mut m.range
                            && let Some(slot) = filters.get_mut(idx)
                        {
                            *slot = txt;
                            cx.notify();
                        }
                    }
                });
                self._subs.push(sub);
                self.filter_inputs.push(inp);
            }
        }

        self.field_target_inputs.clear();
        if let Some(fields) = &mode.custom_fields {
            for (idx, item) in fields.iter().enumerate() {
                let val = item.target_name.clone();
                let inp = cx.new(|cx| InputState::new(window, cx).default_value(val));
                let obj_name = name.clone();
                let sub = cx.subscribe(&inp, move |this, ent, ev: &InputEvent, cx| {
                    if !this.syncing_inputs && matches!(ev, InputEvent::Change) {
                        let txt = ent.read(cx).value().to_string();
                        if let Some(m) = this.object_modes.get_mut(&obj_name)
                            && let Some(custom) = &mut m.custom_fields
                            && let Some(slot) = custom.get_mut(idx)
                        {
                            slot.target_name = txt;
                            cx.notify();
                        }
                    }
                });
                self._subs.push(sub);
                self.field_target_inputs.push(inp);
            }
        }
        self.syncing_inputs = false;
    }

    fn on_target_name_edited(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.active_object.clone() else {
            return;
        };
        let txt = self.target_name_input.read(cx).value().to_string();
        let entry = self.object_modes.entry(name).or_default();
        entry.is_advanced = true;
        entry.target_name = txt;
        entry.target_name_overridden = true;
        cx.notify();
    }

    fn on_batch_rows_edited(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.active_object.clone() else {
            return;
        };
        let parsed = self
            .batch_rows_input
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
            .unwrap_or(0);
        let entry = self.object_modes.entry(name).or_default();
        entry.range = RecordRangeMode::BatchRows { rows: parsed };
        cx.notify();
    }

    pub fn render_step2(
        &mut self,
        adv: &TransferAdvancedOptions,
        src_scope: Option<&Scope>,
        src_dialect: Option<&Arc<dyn Dialect>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let lex = src_dialect
            .map(|d| d.lex())
            .unwrap_or(crate::ui::data_transfer::STANDARD_LEX);
        let query = self.search_input.read(cx).value().trim().to_lowercase();
        let visible_rows: Vec<&SourceObjectMeta> = self
            .objects
            .iter()
            .filter(|o| query.is_empty() || o.name.to_lowercase().contains(&query))
            .collect();
        let all_chk = self.all_checked();
        let badge = self.count_badge();
        let validation = self.validate(adv, lex, cx);
        let active_meta = self
            .active_object
            .as_deref()
            .and_then(|a| self.objects.iter().find(|o| o.name == a))
            .cloned();

        let adv_for_menu = adv.clone();
        v_flex()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.toggle_all(true, cx);
            }))
            .on_action(cx.listener(|this, _: &DeselectAll, _, cx| {
                this.toggle_all(false, cx);
            }))
            .on_action(cx.listener(|this, _: &Invert, _, cx| {
                this.invert_selection(cx);
            }))
            .on_action(cx.listener({
                let adv_m = adv_for_menu.clone();
                move |this, _: &ResetAuto, window, cx| {
                    this.set_active_mode_kind(false, &adv_m, window, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &CustomizeAdvanced, window, cx| {
                this.set_active_mode_kind(true, &adv_for_menu, window, cx);
            }))
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .when_some(
                validation.or_else(|| self.load_error.clone()),
                |col, err| col.child(Alert::error("dt-step2-err", err)),
            )
            // Upper half: Database Objects table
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
                            .items_center()
                            .border_b_1()
                            .border_color(p.separator)
                            .child(Checkbox::new("dt-select-all").checked(all_chk).on_click(
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.toggle_all(*v, cx);
                                }),
                            ))
                            .child(
                                div()
                                    .w(tokens::form::FIELD_WIDTH.rems() * 0.9)
                                    .min_w_0()
                                    .child(Input::new(&self.search_input).small()),
                            )
                            .child(
                                Button::new("dt-invert-sel")
                                    .small()
                                    .ghost()
                                    .label(t!("transfer.xfer.dt.invert_selection").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invert_selection(cx);
                                    })),
                            )
                            .child(div().flex_1())
                            .when(self.loading, |row| row.child(Spinner::new().small()))
                            .child(
                                div()
                                    .id("dt-object-count-badge")
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(p.label_secondary)
                                    .child(badge)
                                    .test_support(),
                            ),
                    )
                    // Column headers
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
                                    .child(t!("transfer.xfer.dt.col_source_object").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t!("transfer.xfer.dt.col_target_name").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                    .child(t!("transfer.xfer.dt.col_transfer_mode").to_string()),
                            ),
                    )
                    // Rows
                    .child(
                        div()
                            .id("dt-obj-list-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .children(visible_rows.into_iter().enumerate().map(|(idx, o)| {
                                let name = o.name.clone();
                                let kind = o.kind;
                                let checked = self.is_checked(&name);
                                let is_sel = self.active_object.as_deref() == Some(name.as_str());
                                let mode =
                                    self.object_modes.get(&name).cloned().unwrap_or_default();
                                let target_display = convert_target_name(
                                    &name,
                                    adv,
                                    mode.target_name_overridden,
                                    &mode.target_name,
                                );
                                let mode_lbl = if mode.is_advanced {
                                    t!("transfer.xfer.dt.mode_advanced").to_string()
                                } else {
                                    t!("transfer.xfer.dt.mode_auto").to_string()
                                };
                                let icon_name = if kind == ObjectKind::View {
                                    "eye"
                                } else {
                                    "table"
                                };
                                let row_bg = if is_sel {
                                    p.row_selected
                                } else if idx % 2 == 1 {
                                    p.row_alt
                                } else {
                                    p.window_bg
                                };
                                let adv_copy = adv.clone();
                                let adv_menu = adv.clone();
                                let name_chk = name.clone();
                                let name_row = name.clone();
                                let name_menu = name.clone();
                                h_flex()
                                    .id(("dt-obj-row", idx))
                                    .w_full()
                                    .px(tokens::form::ROW_GAP.rems())
                                    .py_1()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .items_center()
                                    .bg(row_bg)
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(
                                            move |this, ev: &MouseDownEvent, window, cx| {
                                                this.select_active_object(
                                                    name_menu.clone(),
                                                    &adv_menu,
                                                    window,
                                                    cx,
                                                );
                                                window.focus(&this.focus_handle, cx);
                                                NativeMenu::new()
                                                    .menu(
                                                        t!("transfer.xfer.deploy.select_all")
                                                            .to_string(),
                                                        Box::new(SelectAll),
                                                    )
                                                    .menu(
                                                        t!("transfer.xfer.deploy.deselect_all")
                                                            .to_string(),
                                                        Box::new(DeselectAll),
                                                    )
                                                    .menu(
                                                        t!("transfer.xfer.dt.invert_selection")
                                                            .to_string(),
                                                        Box::new(Invert),
                                                    )
                                                    .separator()
                                                    .menu(
                                                        t!("transfer.xfer.dt.reset_auto")
                                                            .to_string(),
                                                        Box::new(ResetAuto),
                                                    )
                                                    .menu(
                                                        t!("transfer.xfer.dt.customize_advanced")
                                                            .to_string(),
                                                        Box::new(CustomizeAdvanced),
                                                    )
                                                    .show(ev.position, window, cx);
                                            },
                                        ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_active_object(
                                            name_row.clone(),
                                            &adv_copy,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        div().w(tokens::grid::ROW_NUMBER_WIDTH.rems()).child(
                                            Checkbox::new(("dt-obj-chk", idx))
                                                .checked(checked)
                                                .on_click(cx.listener(
                                                    move |this, v: &bool, _, cx| {
                                                        this.toggle_object(&name_chk, *v, cx);
                                                    },
                                                )),
                                        ),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_1()
                                            .items_center()
                                            .text_color(if checked {
                                                p.label
                                            } else {
                                                p.disabled_text
                                            })
                                            .child(lucide(icon_name).xsmall())
                                            .child(truncated(("dt-obj-src", idx), name)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(if checked {
                                                p.label_secondary
                                            } else {
                                                p.disabled_text
                                            })
                                            .child(truncated(("dt-obj-dst", idx), target_display)),
                                    )
                                    .child(
                                        div()
                                            .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(if mode.is_advanced {
                                                p.accent
                                            } else {
                                                p.label_secondary
                                            })
                                            .child(mode_lbl),
                                    )
                                    .test_support()
                            })),
                    ),
            )
            // Lower half: Transfer Mode Details
            .child(self.render_detail_panel(
                active_meta.as_ref(),
                adv,
                src_scope,
                src_dialect,
                window,
                cx,
            ))
    }

    fn render_detail_panel(
        &self,
        meta: Option<&SourceObjectMeta>,
        adv: &TransferAdvancedOptions,
        src_scope: Option<&Scope>,
        src_dialect: Option<&Arc<dyn Dialect>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let Some(meta) = meta else {
            return v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .p(tokens::form::MARGIN.rems())
                .border_1()
                .border_color(p.separator)
                .rounded_sm()
                .items_center()
                .justify_center()
                .child(form_note(
                    t!("transfer.xfer.dt.select_object_hint").to_string(),
                    cx,
                ))
                .into_any_element();
        };

        let obj_name = meta.name.clone();
        let mode = self
            .object_modes
            .get(&obj_name)
            .cloned()
            .unwrap_or_default();
        let mode_idx = usize::from(mode.is_advanced);
        let adv_clone = adv.clone();
        let obj_for_view_chk = obj_name.clone();

        div()
            .id("dt-detail-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .p(tokens::form::ROW_GAP.rems())
            .gap(tokens::form::ROW_GAP.rems())
            .border_1()
            .border_color(p.separator)
            .rounded_sm()
            .overflow_y_scrollbar()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_base()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child(truncated("dt-detail-obj-name", obj_name.clone())),
                    )
                    .child(
                        RadioGroup::horizontal("dt-detail-mode-radio")
                            .selected_index(Some(mode_idx))
                            .child(
                                Radio::new("dt-mode-auto")
                                    .label(t!("transfer.xfer.dt.mode_auto").to_string()),
                            )
                            .child(
                                Radio::new("dt-mode-adv")
                                    .label(t!("transfer.xfer.dt.mode_advanced").to_string()),
                            )
                            .on_click(cx.listener(move |this, ix: &usize, window, cx| {
                                this.set_active_mode_kind(*ix == 1, &adv_clone, window, cx);
                            })),
                    ),
            )
            .when(!mode.is_advanced, |col| {
                col.child(form_note(t!("transfer.xfer.dt.auto_summary").to_string(), cx))
                    .when(meta.kind == ObjectKind::View, |c| {
                        let name_c = obj_for_view_chk.clone();
                        c.child(
                            Checkbox::new("dt-view-as-table-auto")
                                .checked(mode.transfer_as_table)
                                .label(t!("transfer.xfer.dt.transfer_as_table").to_string())
                                .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                    this.object_modes
                                        .entry(name_c.clone())
                                        .or_default()
                                        .transfer_as_table = *v;
                                    cx.notify();
                                })),
                        )
                    })
            })
            .when(mode.is_advanced, |col| {
                let is_custom_fields = mode.custom_fields.is_some();
                let range_idx = match &mode.range {
                    RecordRangeMode::AllRows => 0,
                    RecordRangeMode::BatchRows { .. } => 1,
                    RecordRangeMode::CustomRecordsets { .. } => 2,
                };
                let (filters, tx_per_rs) = match &mode.range {
                    RecordRangeMode::CustomRecordsets {
                        filters,
                        use_transaction_per_recordset,
                    } => (filters.clone(), *use_transaction_per_recordset),
                    _ => (Vec::new(), false),
                };

                let cols_for_fields = meta.columns.clone();
                let name_fields = obj_name.clone();
                let name_range = obj_name.clone();
                let name_add_rs = obj_name.clone();
                let name_tx_rs = obj_name.clone();
                let name_view_tbl = obj_name.clone();
                let meta_for_recgen = meta.clone();
                let name_for_recgen = obj_name.clone();
                let cols_for_preview: Vec<String> =
                    meta.columns.iter().map(|c| c.name.clone()).collect();
                let types_for_preview: Vec<String> =
                    meta.columns.iter().map(|c| c.type_name.clone()).collect();
                let pk_for_preview: Vec<String> = meta
                    .columns
                    .iter()
                    .filter(|c| c.primary_key)
                    .map(|c| c.name.clone())
                    .collect();
                let scope_for_preview = src_scope.cloned();
                let dialect_for_preview = src_dialect.cloned();
                let adv_for_fields = adv.clone();
                let adv_for_preview = adv.clone();
                let dialect_for_recgen = src_dialect.cloned();
                let mode_for_preview = mode.clone();
                let name_for_preview = obj_name.clone();

                col.child(
                    FormRow::new(
                        t!("transfer.xfer.dt.col_target_name").to_string(),
                        Input::new(&self.target_name_input).small(),
                    )
                    .hug_label(),
                )
                .child(
                    h_flex()
                        .gap(tokens::form::MARGIN.rems())
                        .items_center()
                        .child(
                            RadioGroup::horizontal("dt-fields-mode")
                                .selected_index(Some(usize::from(is_custom_fields)))
                                .child(
                                    Radio::new("dt-fields-all")
                                        .label(t!("transfer.xfer.dt.all_fields").to_string()),
                                )
                                .child(
                                    Radio::new("dt-fields-custom")
                                        .label(t!("transfer.xfer.dt.custom_fields").to_string()),
                                )
                                .on_click(cx.listener(move |this, ix: &usize, window, cx| {
                                    let custom = *ix == 1;
                                    let entry =
                                        this.object_modes.entry(name_fields.clone()).or_default();
                                    if custom && entry.custom_fields.is_none() {
                                        entry.custom_fields = Some(
                                            cols_for_fields
                                                .iter()
                                                .map(|c| FieldMapItem {
                                                    source_name: c.name.clone(),
                                                    target_name: c.name.clone(),
                                                    type_name: c.type_name.clone(),
                                                    included: !(adv_for_preview.ignore_lob
                                                        && matches!(
                                                            type_kind(&c.type_name),
                                                            TypeKind::Binary
                                                        )),
                                                })
                                                .collect(),
                                        );
                                    } else if !custom {
                                        entry.custom_fields = None;
                                    }
                                    this.sync_active_detail_inputs(&adv_for_fields, window, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .when_some(mode.custom_fields.as_ref(), |c, fields| {
                    let obj_f = obj_name.clone();
                    let ignore_lob = adv.ignore_lob;
                    let adv_f = adv.clone();
                    let missing_cols: Vec<ColumnInfo> = meta
                        .columns
                        .iter()
                        .filter(|mc| !fields.iter().any(|f| f.source_name == mc.name))
                        .cloned()
                        .collect();
                    let obj_add_f = obj_name.clone();
                    c.child(
                        v_flex()
                            .w_full()
                            .p_1()
                            .gap_1()
                            .border_1()
                            .border_color(p.separator)
                            .rounded_sm()
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(p.label_secondary)
                                    .child(div().w(tokens::grid::ROW_NUMBER_WIDTH.rems()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(t!("transfer.xfer.dt.field_source").to_string()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(t!("transfer.xfer.dt.field_target").to_string()),
                                    )
                                    .child(
                                        div()
                                            .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                            .child(t!("transfer.xfer.dt.field_type").to_string()),
                                    ),
                            )
                            .children(fields.iter().enumerate().map(|(fi, item)| {
                                let is_lob = matches!(type_kind(&item.type_name), TypeKind::Binary);
                                let obj_tog = obj_f.clone();
                                let obj_del = obj_f.clone();
                                let adv_del = adv_f.clone();
                                h_flex()
                                    .w_full()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .items_center()
                                    .child(
                                        div().w(tokens::grid::ROW_NUMBER_WIDTH.rems()).child(
                                            Checkbox::new(("dt-field-inc", fi))
                                                .checked(item.included && !(ignore_lob && is_lob))
                                                .disabled(ignore_lob && is_lob)
                                                .on_click(cx.listener(
                                                    move |this, v: &bool, _, cx| {
                                                        if let Some(m) =
                                                            this.object_modes.get_mut(&obj_tog)
                                                            && let Some(list) = &mut m.custom_fields
                                                            && let Some(it) = list.get_mut(fi)
                                                        {
                                                            it.included = *v;
                                                            cx.notify();
                                                        }
                                                    },
                                                )),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .child(truncated(
                                                ("dt-field-src", fi),
                                                item.source_name.clone(),
                                            )),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().children(
                                            self.field_target_inputs
                                                .get(fi)
                                                .map(|inp| Input::new(inp).small()),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                            .min_w_0()
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .child(truncated(
                                                ("dt-field-type", fi),
                                                item.type_name.clone(),
                                            )),
                                    )
                                    .child(
                                        Button::new(("dt-field-rm", fi))
                                            .ghost()
                                            .small()
                                            .icon(lucide("minus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(m) = this.object_modes.get_mut(&obj_del)
                                                    && let Some(list) = &mut m.custom_fields
                                                    && fi < list.len()
                                                {
                                                    list.remove(fi);
                                                }
                                                this.sync_active_detail_inputs(&adv_del, window, cx);
                                                cx.notify();
                                            })),
                                    )
                            }))
                            .when(!missing_cols.is_empty(), |box_el| {
                                let adv_add = adv.clone();
                                box_el.child(
                                    h_flex().child(
                                        Button::new("dt-add-field")
                                            .small()
                                            .ghost()
                                            .icon(lucide("plus"))
                                            .label(t!("transfer.xfer.dt.add_field").to_string())
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(first) = missing_cols.first()
                                                    && let Some(m) =
                                                        this.object_modes.get_mut(&obj_add_f)
                                                    && let Some(list) = &mut m.custom_fields
                                                {
                                                    list.push(FieldMapItem {
                                                        source_name: first.name.clone(),
                                                        target_name: first.name.clone(),
                                                        type_name: first.type_name.clone(),
                                                        included: true,
                                                    });
                                                }
                                                this.sync_active_detail_inputs(&adv_add, window, cx);
                                                cx.notify();
                                            })),
                                    ),
                                )
                            }),
                    )
                })
                .child(
                    h_flex()
                        .gap(tokens::form::ROW_GAP.rems())
                        .items_center()
                        .child(
                            RadioGroup::horizontal("dt-range-mode")
                                .selected_index(Some(range_idx))
                                .child(
                                    Radio::new("dt-range-all")
                                        .label(t!("transfer.xfer.dt.all_rows").to_string()),
                                )
                                .child(
                                    Radio::new("dt-range-batch")
                                        .label(t!("transfer.xfer.dt.rows_per_batch").to_string()),
                                )
                                .child(
                                    Radio::new("dt-range-custom")
                                        .label(t!("transfer.xfer.dt.custom_recordsets").to_string()),
                                )
                                .on_click(cx.listener({
                                    let adv_r = adv.clone();
                                    move |this, ix: &usize, window, cx| {
                                        let entry =
                                            this.object_modes.entry(name_range.clone()).or_default();
                                        entry.range = match *ix {
                                            1 => RecordRangeMode::BatchRows { rows: 1000 },
                                            2 => RecordRangeMode::CustomRecordsets {
                                                filters: Vec::new(),
                                                use_transaction_per_recordset: false,
                                            },
                                            _ => RecordRangeMode::AllRows,
                                        };
                                        this.sync_active_detail_inputs(&adv_r, window, cx);
                                        cx.notify();
                                    }
                                })),
                        )
                        .when(range_idx == 1, |row| {
                            row.child(
                                div()
                                    .w(tokens::form::FIELD_WIDTH_SHORT.rems())
                                    .child(Input::new(&self.batch_rows_input).small()),
                            )
                        }),
                )
                .when(range_idx == 2, |col_rs| {
                    let adv_rs = adv.clone();
                    col_rs
                        .child(
                            h_flex()
                                .gap(tokens::form::ROW_GAP.rems())
                                .items_center()
                                .child(
                                    Button::new("dt-add-recordset")
                                        .small()
                                        .icon(lucide("plus"))
                                        .label(t!("transfer.xfer.dt.add_recordset").to_string())
                                        .on_click(cx.listener({
                                            let adv_add = adv_rs.clone();
                                            move |this, _, window, cx| {
                                                let entry = this
                                                    .object_modes
                                                    .entry(name_add_rs.clone())
                                                    .or_default();
                                                if let RecordRangeMode::CustomRecordsets {
                                                    filters,
                                                    ..
                                                } = &mut entry.range
                                                {
                                                    filters.push(String::new());
                                                }
                                                this.sync_active_detail_inputs(
                                                    &adv_add, window, cx,
                                                );
                                                cx.notify();
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("dt-open-recgen")
                                        .small()
                                        .label(t!("transfer.xfer.dt.recordset_gen_btn").to_string())
                                        .on_click(cx.listener({
                                            let adv_gen = adv_rs.clone();
                                            let step2_ent = cx.entity().clone();
                                            let dialect_c = dialect_for_recgen.clone();
                                            move |_, _, window, cx| {
                                                let step2 = step2_ent.clone();
                                                let target_obj = name_for_recgen.clone();
                                                let adv_c = adv_gen.clone();
                                                open_recordset_generator_dialog(
                                                    meta_for_recgen.columns.clone(),
                                                    dialect_c.clone(),
                                                    window,
                                                    cx,
                                                    move |generated, window, cx| {
                                                        step2.update(cx, |s2, cx| {
                                                            let entry = s2
                                                                .object_modes
                                                                .entry(target_obj.clone())
                                                                .or_default();
                                                            if let RecordRangeMode::CustomRecordsets {
                                                                filters,
                                                                ..
                                                            } = &mut entry.range
                                                            {
                                                                filters.extend(generated);
                                                            }
                                                            s2.sync_active_detail_inputs(
                                                                &adv_c, window, cx,
                                                            );
                                                            cx.notify();
                                                        });
                                                    },
                                                );
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("dt-open-sql-preview")
                                        .small()
                                        .icon(lucide("code"))
                                        .label(t!("transfer.xfer.dt.sql_preview_btn").to_string())
                                        .on_click(move |_, window, cx| {
                                            let Some(d) = dialect_for_preview.as_ref() else {
                                                return;
                                            };
                                            let scope = scope_for_preview
                                                .clone()
                                                .unwrap_or_else(|| Scope::new("src", "", None));
                                            let fields = resolve_active_field_map(
                                                &cols_for_preview,
                                                &types_for_preview,
                                                &mode_for_preview,
                                                adv_for_preview.ignore_lob,
                                            );
                                            let col_names: Vec<String> = fields
                                                .iter()
                                                .map(|f| f.source_name.clone())
                                                .collect();
                                            let order_cols = if pk_for_preview.is_empty() {
                                                col_names.iter().take(1).cloned().collect()
                                            } else {
                                                pk_for_preview.clone()
                                            };
                                            let sqls = build_preview_sql_list(
                                                d.as_ref(),
                                                &scope,
                                                &name_for_preview,
                                                &col_names,
                                                &order_cols,
                                                &mode_for_preview,
                                            );
                                            let joined = sqls
                                                .into_iter()
                                                .enumerate()
                                                .map(|(i, s)| {
                                                    format!("-- Recordset {}\n{s};", i + 1)
                                                })
                                                .collect::<Vec<_>>()
                                                .join("\n\n");
                                            open_sql_preview_dialog(joined, window, cx);
                                        }),
                                ),
                        )
                        .children(filters.iter().enumerate().map(|(fi, _)| {
                            let obj_rm = obj_name.clone();
                            let adv_rm = adv_rs.clone();
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div().flex_1().min_w_0().children(
                                        self.filter_inputs
                                            .get(fi)
                                            .map(|inp| Input::new(inp).small()),
                                    ),
                                )
                                .child(
                                    Button::new(("dt-rm-rs", fi))
                                        .ghost()
                                        .small()
                                        .icon(lucide("trash"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if let Some(m) = this.object_modes.get_mut(&obj_rm)
                                                && let RecordRangeMode::CustomRecordsets {
                                                    filters,
                                                    ..
                                                } = &mut m.range
                                                && fi < filters.len()
                                            {
                                                filters.remove(fi);
                                            }
                                            this.sync_active_detail_inputs(&adv_rm, window, cx);
                                            cx.notify();
                                        })),
                                )
                        }))
                        .child(
                            Checkbox::new("dt-tx-per-rs")
                                .checked(tx_per_rs)
                                .disabled(!adv.use_transaction || adv.use_single_transaction)
                                .label(t!("transfer.xfer.dt.tx_per_recordset").to_string())
                                .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                    if let Some(m) = this.object_modes.get_mut(&name_tx_rs)
                                        && let RecordRangeMode::CustomRecordsets {
                                            use_transaction_per_recordset,
                                            ..
                                        } = &mut m.range
                                    {
                                        *use_transaction_per_recordset = *v;
                                        cx.notify();
                                    }
                                })),
                        )
                })
                .when(meta.kind == ObjectKind::View, |c| {
                    c.child(
                        Checkbox::new("dt-view-as-table-adv")
                            .checked(mode.transfer_as_table)
                            .label(t!("transfer.xfer.dt.transfer_as_table").to_string())
                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                this.object_modes
                                    .entry(name_view_tbl.clone())
                                    .or_default()
                                    .transfer_as_table = *v;
                                cx.notify();
                            })),
                    )
                })
            })
            .into_any_element()
    }
}

/// Opens the `474 × 211` Recordset Generator modal dialog (`DataTransferRecordsetGenerator`).
pub(crate) fn open_recordset_generator_dialog(
    columns: Vec<ColumnInfo>,
    src_dialect: Option<Arc<dyn Dialect>>,
    window: &mut Window,
    cx: &mut App,
    on_generate: impl Fn(Vec<String>, &mut Window, &mut App) + 'static,
) {
    let eligible: Vec<ColumnInfo> = columns
        .into_iter()
        .filter(|c| is_integer_sql_type(&c.type_name) || temporal_kind(&c.type_name).is_some())
        .collect();
    let view = cx.new(|cx| RecordsetGenDialog::new(eligible, src_dialect, window, cx, on_generate));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(tokens::transfer::RECORDSET_GEN_WIDTH, window))
            .title(t!("transfer.xfer.dt.recgen_title").to_string())
            .child(view.clone())
    });
}

type OnGenerateFilters = Arc<dyn Fn(Vec<String>, &mut Window, &mut App) + 'static>;

struct RecordsetGenDialog {
    fields: Vec<ColumnInfo>,
    dialect: Option<Arc<dyn Dialect>>,
    field_select: Entity<SelectState<Vec<SharedString>>>,
    gen_type: GeneratorKind,
    start_input: Entity<InputState>,
    end_input: Entity<InputState>,
    count_input: Entity<InputState>,
    error: Option<String>,
    on_generate: OnGenerateFilters,
    _sub: Subscription,
}

impl RecordsetGenDialog {
    fn new(
        fields: Vec<ColumnInfo>,
        dialect: Option<Arc<dyn Dialect>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_generate: impl Fn(Vec<String>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let labels: Vec<SharedString> = fields
            .iter()
            .map(|f| SharedString::from(f.name.clone()))
            .collect();
        let selected = (!labels.is_empty()).then(|| IndexPath::default().row(0));
        let gen_type = fields
            .first()
            .filter(|f| temporal_kind(&f.type_name).is_some())
            .map(|_| GeneratorKind::Date)
            .unwrap_or(GeneratorKind::Integer);
        let field_select = cx.new(|cx| SelectState::new(labels, selected, window, cx));
        let sub = cx.subscribe(
            &field_select,
            |this, _, ev: &SelectEvent<Vec<SharedString>>, cx| {
                let SelectEvent::Confirm(_) = ev;
                if let Some(idx) = this.field_select.read(cx).selected_index(cx).map(|i| i.row)
                    && let Some(col) = this.fields.get(idx)
                {
                    this.gen_type = if temporal_kind(&col.type_name).is_some() {
                        GeneratorKind::Date
                    } else {
                        GeneratorKind::Integer
                    };
                    cx.notify();
                }
            },
        );
        Self {
            fields,
            dialect,
            field_select,
            gen_type,
            start_input: cx.new(|cx| InputState::new(window, cx)),
            end_input: cx.new(|cx| InputState::new(window, cx)),
            count_input: cx.new(|cx| InputState::new(window, cx).default_value("10")),
            error: None,
            on_generate: Arc::new(on_generate),
            _sub: sub,
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.field_select.read(cx).selected_index(cx).map(|i| i.row) else {
            self.error = Some(t!("transfer.xfer.dt.recgen_err_no_field").to_string());
            cx.notify();
            return;
        };
        let Some(col) = self.fields.get(idx) else {
            self.error = Some(t!("transfer.xfer.dt.recgen_err_no_field").to_string());
            cx.notify();
            return;
        };
        let count_str = self.count_input.read(cx).value().to_string();
        let start_str = self.start_input.read(cx).value().to_string();
        let end_str = self.end_input.read(cx).value().to_string();
        let Some(dialect) = &self.dialect else {
            return;
        };
        match generate_recordset_filters(
            dialect.as_ref(),
            &col.name,
            self.gen_type,
            &start_str,
            &end_str,
            &count_str,
        ) {
            Ok(filters) => {
                (self.on_generate)(filters, window, cx);
                window.close_dialog(cx);
            }
            Err(err) => {
                self.error = Some(localize_recgen_err(err));
                cx.notify();
            }
        }
    }
}

fn localize_recgen_err(err: crate::pipeline::recordset::RecordsetGenError) -> String {
    use crate::pipeline::recordset::RecordsetGenError as E;
    match err {
        E::CountOutOfRange => t!("transfer.xfer.dt.recgen_err_count").to_string(),
        E::InvalidStartInt => t!("transfer.xfer.dt.recgen_err_int_start").to_string(),
        E::InvalidEndInt => t!("transfer.xfer.dt.recgen_err_int_end").to_string(),
        E::StartNotLessThanEnd => t!("transfer.xfer.dt.recgen_err_int_order").to_string(),
        E::IntegerSpanTooNarrow => t!("transfer.xfer.dt.recgen_err_span").to_string(),
        E::InvalidStartDate => t!("transfer.xfer.dt.recgen_err_date_start").to_string(),
        E::InvalidEndDate => t!("transfer.xfer.dt.recgen_err_date_end").to_string(),
        E::StartDateNotEarlier | E::DateSpanTooNarrow => {
            t!("transfer.xfer.dt.recgen_err_date_order").to_string()
        }
    }
}

impl Render for RecordsetGenDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let type_idx = match self.gen_type {
            GeneratorKind::Integer => 0,
            GeneratorKind::Date => 1,
        };
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                FormRow::new(
                    t!("transfer.xfer.dt.recgen_field").to_string(),
                    Select::new(&self.field_select).small(),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.xfer.dt.recgen_type").to_string(),
                    RadioGroup::horizontal("dt-recgen-type")
                        .selected_index(Some(type_idx))
                        .child(
                            Radio::new("dt-recgen-int")
                                .label(t!("transfer.xfer.dt.recgen_type_int").to_string()),
                        )
                        .child(
                            Radio::new("dt-recgen-date")
                                .label(t!("transfer.xfer.dt.recgen_type_date").to_string()),
                        )
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            this.gen_type = if *ix == 1 {
                                GeneratorKind::Date
                            } else {
                                GeneratorKind::Integer
                            };
                            cx.notify();
                        })),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.xfer.dt.recgen_start").to_string(),
                    Input::new(&self.start_input).small(),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.xfer.dt.recgen_end").to_string(),
                    Input::new(&self.end_input).small(),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.xfer.dt.recgen_count").to_string(),
                    Input::new(&self.count_input).small(),
                )
                .hug_label(),
            )
            .child(form_note(
                t!("transfer.xfer.dt.recgen_note").to_string(),
                cx,
            ))
            .when_some(self.error.as_ref(), |col, err| {
                col.child(Alert::error("dt-recgen-err", err.clone()))
            })
            .child(action_dialog_footer(vec![
                Button::new("dt-recgen-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
                Button::new("dt-recgen-ok")
                    .small()
                    .primary()
                    .label(t!("transfer.xfer.common.ok").to_string())
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                    .into_any_element(),
            ]))
    }
}

/// Opens the `600 × 400` SQL Preview modal dialog (`DataTransferSQLPreviewDialog`).
pub(crate) fn open_sql_preview_dialog(sql: String, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .default_value(sql.clone())
        });
        editor.update(cx, |s, cx| s.set_readonly(true, cx));
        SqlPreviewDialog { editor, sql }
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_width(
                tokens::transfer::SQL_PREVIEW_DIALOG_WIDTH,
                window,
            ))
            .title(t!("transfer.xfer.dt.preview_title").to_string())
            .child(view.clone())
    });
}

struct SqlPreviewDialog {
    editor: Entity<EditorState>,
    sql: String,
}

impl Render for SqlPreviewDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let preview_h =
            clamped_body_height(tokens::transfer::SQL_PREVIEW_DIALOG_HEIGHT, window) * 0.72;
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                div()
                    .h(preview_h)
                    .w_full()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .child(Editor::new(&self.editor).size_full()),
            )
            .child(action_dialog_footer(vec![
                Button::new("dt-preview-copy")
                    .small()
                    .icon(lucide("copy"))
                    .label(t!("transfer.xfer.common.copy_clipboard").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(this.sql.clone()));
                        window.push_notification(
                            gpui_kit::component::notification::Notification::info(
                                t!("transfer.xfer.common.copied").to_string(),
                            ),
                            cx,
                        );
                    }))
                    .into_any_element(),
                Button::new("dt-preview-close")
                    .small()
                    .primary()
                    .label(t!("transfer.xfer.common.close").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
            ]))
    }
}
