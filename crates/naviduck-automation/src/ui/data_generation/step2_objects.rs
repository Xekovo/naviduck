//! Step 2 Object Selection & Column Generator configuration (`DataGenerationObjectSelectionModule`,
//! `91-data-generation.md` §2.2, §3.1).

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div,
};
use naviduck_automation_core::datagen::{
    TableGenerationSpec, auto_match_generator, validate_regex_pattern,
};
use naviduck_model::datagen::{GeneratorKind, GeneratorLocale, StringCharset, UuidVariant};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

pub(crate) type TableActionCb = Arc<dyn Fn(String, &mut Window, &mut App) + 'static>;

/// Localized display label for every built-in [`GeneratorKind`].
pub(crate) fn generator_kind_label(kind: GeneratorKind) -> String {
    match kind {
        GeneratorKind::AutoIncrement => t!("automation.datagen.gen.auto_increment").to_string(),
        GeneratorKind::RandomInteger => t!("automation.datagen.gen.random_integer").to_string(),
        GeneratorKind::RandomDecimal => t!("automation.datagen.gen.random_decimal").to_string(),
        GeneratorKind::Boolean => t!("automation.datagen.gen.boolean").to_string(),
        GeneratorKind::Constant => t!("automation.datagen.gen.constant").to_string(),
        GeneratorKind::NullValue => t!("automation.datagen.gen.null_value").to_string(),
        GeneratorKind::BitFlags => t!("automation.datagen.gen.bit_flags").to_string(),
        GeneratorKind::Uuid => t!("automation.datagen.gen.uuid").to_string(),
        GeneratorKind::RandomString => t!("automation.datagen.gen.random_string").to_string(),
        GeneratorKind::Regex => t!("automation.datagen.gen.regex").to_string(),
        GeneratorKind::LoremWords => t!("automation.datagen.gen.lorem_words").to_string(),
        GeneratorKind::CustomList => t!("automation.datagen.gen.custom_list").to_string(),
        GeneratorKind::EnumSet => t!("automation.datagen.gen.enum_set").to_string(),
        GeneratorKind::JsonDocument => t!("automation.datagen.gen.json_document").to_string(),
        GeneratorKind::RandomBytes => t!("automation.datagen.gen.random_bytes").to_string(),
        GeneratorKind::FullName => t!("automation.datagen.gen.full_name").to_string(),
        GeneratorKind::FirstName => t!("automation.datagen.gen.first_name").to_string(),
        GeneratorKind::LastName => t!("automation.datagen.gen.last_name").to_string(),
        GeneratorKind::Username => t!("automation.datagen.gen.username").to_string(),
        GeneratorKind::Email => t!("automation.datagen.gen.email").to_string(),
        GeneratorKind::Phone => t!("automation.datagen.gen.phone").to_string(),
        GeneratorKind::Gender => t!("automation.datagen.gen.gender").to_string(),
        GeneratorKind::Age => t!("automation.datagen.gen.age").to_string(),
        GeneratorKind::CompanyName => t!("automation.datagen.gen.company_name").to_string(),
        GeneratorKind::JobTitle => t!("automation.datagen.gen.job_title").to_string(),
        GeneratorKind::Country => t!("automation.datagen.gen.country").to_string(),
        GeneratorKind::ProvinceState => t!("automation.datagen.gen.province_state").to_string(),
        GeneratorKind::City => t!("automation.datagen.gen.city").to_string(),
        GeneratorKind::StreetAddress => t!("automation.datagen.gen.street_address").to_string(),
        GeneratorKind::PostalCode => t!("automation.datagen.gen.postal_code").to_string(),
        GeneratorKind::Ipv4 => t!("automation.datagen.gen.ipv4").to_string(),
        GeneratorKind::Ipv6 => t!("automation.datagen.gen.ipv6").to_string(),
        GeneratorKind::MacAddress => t!("automation.datagen.gen.mac_address").to_string(),
        GeneratorKind::Url => t!("automation.datagen.gen.url").to_string(),
        GeneratorKind::DomainName => t!("automation.datagen.gen.domain_name").to_string(),
        GeneratorKind::CurrencyAmount => t!("automation.datagen.gen.currency_amount").to_string(),
        GeneratorKind::CreditCardLuhn => t!("automation.datagen.gen.credit_card_luhn").to_string(),
        GeneratorKind::Date => t!("automation.datagen.gen.date").to_string(),
        GeneratorKind::Time => t!("automation.datagen.gen.time").to_string(),
        GeneratorKind::DateTime => t!("automation.datagen.gen.date_time").to_string(),
        GeneratorKind::Year => t!("automation.datagen.gen.year").to_string(),
        GeneratorKind::ForeignKeyLookup => {
            t!("automation.datagen.gen.foreign_key_lookup").to_string()
        }
        GeneratorKind::ColorHex => t!("automation.datagen.gen.color_hex").to_string(),
    }
}

pub(crate) struct ColumnUiRow {
    pub kind_select: Entity<SelectState<Vec<SharedString>>>,
    pub null_input: Entity<InputState>,
    pub param_a: Entity<InputState>,
    pub param_b: Entity<InputState>,
    pub param_c: Entity<InputState>,
    _subs: Vec<Subscription>,
}

pub(crate) struct Step2State {
    pub table_names: Vec<String>,
    pub table_selected: HashMap<String, bool>,
    pub table_specs: HashMap<String, TableGenerationSpec>,
    pub loading_tables: HashMap<String, bool>,
    pub table_errors: HashMap<String, String>,
    pub active_table: Option<String>,
    pub search_input: Entity<InputState>,
    pub rows_input: Entity<InputState>,
    pub seed_input: Entity<InputState>,
    pub column_rows: Vec<ColumnUiRow>,
    pub syncing: bool,
    _subs: Vec<Subscription>,
}

impl Step2State {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("automation.common.search_objects").to_string())
        });
        let rows_input = cx.new(|cx| InputState::new(window, cx).default_value("1000"));
        let seed_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("automation.datagen.seed_placeholder").to_string())
        });
        let subs = vec![
            cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&rows_input, |this, _, ev: &InputEvent, cx| {
                if !this.syncing && matches!(ev, InputEvent::Change) {
                    this.on_rows_edited(cx);
                }
            }),
            cx.subscribe(&seed_input, |this, _, ev: &InputEvent, cx| {
                if !this.syncing && matches!(ev, InputEvent::Change) {
                    this.on_seed_edited(cx);
                }
            }),
        ];
        Self {
            table_names: Vec::new(),
            table_selected: HashMap::new(),
            table_specs: HashMap::new(),
            loading_tables: HashMap::new(),
            table_errors: HashMap::new(),
            active_table: None,
            search_input,
            rows_input,
            seed_input,
            column_rows: Vec::new(),
            syncing: false,
            _subs: subs,
        }
    }

    pub fn selected_table_names(&self) -> Vec<String> {
        self.table_names
            .iter()
            .filter(|name| self.table_selected.get(*name).copied().unwrap_or(false))
            .cloned()
            .collect()
    }

    pub fn select_all(&mut self, checked: bool, cx: &mut Context<Self>) {
        for name in &self.table_names {
            self.table_selected.insert(name.clone(), checked);
            if let Some(spec) = self.table_specs.get_mut(name) {
                spec.selected = checked;
            }
        }
        cx.notify();
    }

    pub fn set_table_checked(&mut self, name: &str, checked: bool, cx: &mut Context<Self>) {
        self.table_selected.insert(name.to_string(), checked);
        if let Some(spec) = self.table_specs.get_mut(name) {
            spec.selected = checked;
        }
        cx.notify();
    }

    pub fn sync_active_table_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        self.column_rows.clear();

        let Some(active) = self.active_table.clone() else {
            self.syncing = false;
            cx.notify();
            return;
        };
        let Some(spec) = self.table_specs.get(&active).cloned() else {
            self.syncing = false;
            cx.notify();
            return;
        };

        self.rows_input.update(cx, |s, cx| {
            s.set_value(spec.number_of_rows.to_string(), window, cx)
        });
        let seed_str = spec.seed.map(|v| v.to_string()).unwrap_or_default();
        self.seed_input
            .update(cx, |s, cx| s.set_value(seed_str, window, cx));

        let kind_labels: Vec<SharedString> = GeneratorKind::ALL
            .iter()
            .map(|k| SharedString::from(generator_kind_label(*k)))
            .collect();

        for (col_ix, col) in spec.columns.iter().enumerate() {
            let selected_ix = GeneratorKind::ALL
                .iter()
                .position(|k| *k == col.config.kind)
                .map(|r| IndexPath::default().row(r));
            let kind_select = cx.new(|cx| {
                SelectState::new(kind_labels.clone(), selected_ix, window, cx).searchable(true)
            });
            let null_input = cx
                .new(|cx| InputState::new(window, cx).default_value(col.null_percent.to_string()));
            let (a_val, b_val, c_val) = param_strings(&col.config);
            let param_a = cx.new(|cx| InputState::new(window, cx).default_value(a_val));
            let param_b = cx.new(|cx| InputState::new(window, cx).default_value(b_val));
            let param_c = cx.new(|cx| InputState::new(window, cx).default_value(c_val));

            let subs = vec![
                cx.subscribe_in(
                    &kind_select,
                    window,
                    move |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                        if let SelectEvent::Confirm(Some(_)) = ev {
                            let row = this
                                .column_rows
                                .get(col_ix)
                                .and_then(|r| r.kind_select.read(cx).selected_index(cx))
                                .map(|idx| idx.row);
                            if let Some(r_ix) = row
                                && let Some(&kind) = GeneratorKind::ALL.get(r_ix)
                            {
                                this.set_column_generator_kind(col_ix, kind, window, cx);
                            }
                        }
                    },
                ),
                cx.subscribe(&null_input, move |this, _, ev: &InputEvent, cx| {
                    if !this.syncing && matches!(ev, InputEvent::Change) {
                        this.on_null_edited(col_ix, cx);
                    }
                }),
                cx.subscribe(&param_a, move |this, _, ev: &InputEvent, cx| {
                    if !this.syncing && matches!(ev, InputEvent::Change) {
                        this.on_param_edited(col_ix, cx);
                    }
                }),
                cx.subscribe(&param_b, move |this, _, ev: &InputEvent, cx| {
                    if !this.syncing && matches!(ev, InputEvent::Change) {
                        this.on_param_edited(col_ix, cx);
                    }
                }),
                cx.subscribe(&param_c, move |this, _, ev: &InputEvent, cx| {
                    if !this.syncing && matches!(ev, InputEvent::Change) {
                        this.on_param_edited(col_ix, cx);
                    }
                }),
            ];

            self.column_rows.push(ColumnUiRow {
                kind_select,
                null_input,
                param_a,
                param_b,
                param_c,
                _subs: subs,
            });
        }

        self.syncing = false;
        cx.notify();
    }

    fn on_rows_edited(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_table.as_deref() else {
            return;
        };
        let raw = self.rows_input.read(cx).value().to_string();
        if let Ok(n) = raw.trim().parse::<u64>()
            && let Some(spec) = self.table_specs.get_mut(active)
        {
            spec.number_of_rows = n.clamp(1, 10_000_000);
        }
    }

    fn on_seed_edited(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_table.as_deref() else {
            return;
        };
        let raw = self.seed_input.read(cx).value().to_string();
        if let Some(spec) = self.table_specs.get_mut(active) {
            let trimmed = raw.trim();
            spec.seed = if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<u64>().ok()
            };
        }
    }

    fn set_column_generator_kind(
        &mut self,
        col_ix: usize,
        kind: GeneratorKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_table.clone() else {
            return;
        };
        let Some(spec) = self.table_specs.get_mut(&active) else {
            return;
        };
        let Some(col) = spec.columns.get_mut(col_ix) else {
            return;
        };
        col.config.kind = kind;
        let (a_val, b_val, c_val) = param_strings(&col.config);
        if let Some(row_ui) = self.column_rows.get(col_ix) {
            self.syncing = true;
            row_ui
                .param_a
                .update(cx, |s, cx| s.set_value(a_val, window, cx));
            row_ui
                .param_b
                .update(cx, |s, cx| s.set_value(b_val, window, cx));
            row_ui
                .param_c
                .update(cx, |s, cx| s.set_value(c_val, window, cx));
            self.syncing = false;
        }
        cx.notify();
    }

    fn on_null_edited(&mut self, col_ix: usize, cx: &mut Context<Self>) {
        let Some(active) = self.active_table.as_deref() else {
            return;
        };
        let Some(row_ui) = self.column_rows.get(col_ix) else {
            return;
        };
        let raw = row_ui.null_input.read(cx).value().to_string();
        if let Some(spec) = self.table_specs.get_mut(active)
            && let Some(col) = spec.columns.get_mut(col_ix)
        {
            if !col.meta.allows_null_percent() {
                col.null_percent = 0;
            } else if let Ok(v) = raw.trim().parse::<u8>() {
                col.null_percent = v.min(100);
            }
        }
    }

    fn on_param_edited(&mut self, col_ix: usize, cx: &mut Context<Self>) {
        let Some(active) = self.active_table.as_deref() else {
            return;
        };
        let Some(row_ui) = self.column_rows.get(col_ix) else {
            return;
        };
        let a = row_ui.param_a.read(cx).value().to_string();
        let b = row_ui.param_b.read(cx).value().to_string();
        let c = row_ui.param_c.read(cx).value().to_string();
        if let Some(spec) = self.table_specs.get_mut(active)
            && let Some(col) = spec.columns.get_mut(col_ix)
        {
            apply_param_strings(&mut col.config, &a, &b, &c);
        }
        cx.notify();
    }

    pub fn auto_match_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_table.clone() else {
            return;
        };
        if let Some(spec) = self.table_specs.get_mut(&active) {
            for col in &mut spec.columns {
                col.config = auto_match_generator(&col.meta);
                col.included = col.meta.default_included();
                col.null_percent = 0;
                col.unique = false;
            }
        }
        self.sync_active_table_controls(window, cx);
    }

    pub fn randomize_active_seed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_table.as_deref() else {
            return;
        };
        let new_seed = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(42))
            ^ 0x9E37_79B9_7F4A_7C15;
        if let Some(spec) = self.table_specs.get_mut(active) {
            spec.seed = Some(new_seed);
        }
        self.syncing = true;
        self.seed_input
            .update(cx, |s, cx| s.set_value(new_seed.to_string(), window, cx));
        self.syncing = false;
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_pane(
        &self,
        on_select_table: TableActionCb,
        on_sql_preview: TableActionCb,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let filter = self
            .search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let selected_count = self
            .table_names
            .iter()
            .filter(|n| self.table_selected.get(*n).copied().unwrap_or(false))
            .count();

        let left = v_flex()
            .w(tokens::automation::DATAGEN_OBJECT_TREE_WIDTH.rems())
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(p.separator)
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.separator)
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.label)
                            .child(format!(
                                "{} ({selected_count}/{})",
                                t!("automation.datagen.database_objects"),
                                self.table_names.len()
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("dg-select-all")
                                    .xsmall()
                                    .ghost()
                                    .label(t!("automation.common.select_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.select_all(true, cx);
                                    })),
                            )
                            .child(
                                Button::new("dg-deselect-all")
                                    .xsmall()
                                    .ghost()
                                    .label(t!("automation.common.deselect_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.select_all(false, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("dg-object-tree-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .bg(p.control_bg)
                    .when(self.table_names.is_empty(), |d| {
                        d.p_3().child(form_note(
                            t!("automation.datagen.no_tables").to_string(),
                            cx,
                        ))
                    })
                    .children(
                        self.table_names
                            .iter()
                            .enumerate()
                            .filter(|(_, name)| {
                                filter.is_empty() || name.to_ascii_lowercase().contains(&filter)
                            })
                            .map(|(ix, name)| {
                                let checked =
                                    self.table_selected.get(name).copied().unwrap_or(false);
                                let is_active = self.active_table.as_deref() == Some(name.as_str());
                                let name_chk = name.clone();
                                let name_sel = name.clone();
                                let on_sel = Arc::clone(&on_select_table);
                                h_flex()
                                    .id(("dg-table-row", ix))
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .gap_2()
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if is_active {
                                        p.row_selected
                                    } else {
                                        p.control_bg
                                    })
                                    .hover(|s| if is_active { s } else { s.bg(p.fill_tertiary) })
                                    .on_click(move |_, window, cx| {
                                        on_sel(name_sel.clone(), window, cx);
                                    })
                                    .child(
                                        Checkbox::new(("dg-table-chk", ix))
                                            .checked(checked)
                                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                                this.set_table_checked(&name_chk, *v, cx);
                                            })),
                                    )
                                    .child(lucide("table").xsmall().text_color(p.icon_blue))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(tokens::font::SIZE_BODY.rems())
                                            .text_color(p.label)
                                            .child(truncated(("dg-table-lbl", ix), name.clone())),
                                    )
                            }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .p_2()
                    .border_t_1()
                    .border_color(p.separator)
                    .child(Input::new(&self.search_input).small().w_full()),
            );

        let right = self.render_right_panel(on_sql_preview, cx);

        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .border_1()
            .border_color(p.separator)
            .rounded_sm()
            .overflow_hidden()
            .child(left)
            .child(right)
            .into_any_element()
    }

    fn render_right_panel(
        &self,
        on_sql_preview: TableActionCb,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let Some(active) = self.active_table.clone() else {
            return div()
                .flex_1()
                .min_w_0()
                .h_full()
                .p_4()
                .child(form_note(
                    t!("automation.datagen.select_table_prompt").to_string(),
                    cx,
                ))
                .into_any_element();
        };

        if self.loading_tables.get(&active).copied().unwrap_or(false) {
            return h_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .p_4()
                .gap_2()
                .items_center()
                .child(Spinner::new().small())
                .child(
                    div()
                        .text_size(tokens::font::SIZE_BODY.rems())
                        .text_color(p.label_secondary)
                        .child(t!("automation.datagen.loading_columns").to_string()),
                )
                .into_any_element();
        }

        if let Some(err) = self.table_errors.get(&active) {
            return div()
                .flex_1()
                .min_w_0()
                .h_full()
                .p_4()
                .text_size(tokens::font::SIZE_BODY.rems())
                .text_color(p.danger)
                .child(err.clone())
                .into_any_element();
        }

        let Some(spec) = self.table_specs.get(&active) else {
            return div().flex_1().min_w_0().h_full().into_any_element();
        };

        let table_for_preview = active.clone();

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.window_bg)
            .child(
                v_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(p.separator)
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_base()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.label)
                                    .child(truncated("dg-active-table-title", active)),
                            )
                            .child(
                                Button::new("dg-auto-match")
                                    .small()
                                    .icon(lucide("wand-sparkles"))
                                    .label(t!("automation.datagen.auto_match").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.auto_match_active(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("dg-sql-preview")
                                    .small()
                                    .icon(lucide("code"))
                                    .label(t!("automation.datagen.sql_preview_btn").to_string())
                                    .on_click(move |_, window, cx| {
                                        on_sql_preview(table_for_preview.clone(), window, cx);
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_3()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .child(
                                                t!("automation.datagen.rows_to_generate")
                                                    .to_string(),
                                            ),
                                    )
                                    .child(
                                        Input::new(&self.rows_input)
                                            .small()
                                            .w(tokens::form::FIELD_WIDTH_SHORT.rems()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .child(t!("automation.datagen.seed_label").to_string()),
                                    )
                                    .child(
                                        Input::new(&self.seed_input)
                                            .small()
                                            .w(tokens::form::FIELD_WIDTH_SHORT.rems()),
                                    )
                                    .child(
                                        Button::new("dg-seed-reset")
                                            .xsmall()
                                            .ghost()
                                            .icon(lucide("rotate-ccw"))
                                            .tooltip(
                                                t!("automation.datagen.reset_seed").to_string(),
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.randomize_active_seed(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .id("dg-columns-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .p_2()
                    .child(
                        v_flex().w_full().gap_2().children(
                            spec.columns
                                .iter()
                                .enumerate()
                                .map(|(col_ix, col)| self.render_column_card(col_ix, col, cx)),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_column_card(
        &self,
        col_ix: usize,
        col: &naviduck_automation_core::datagen::ColumnGenerationSpec,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let Some(row_ui) = self.column_rows.get(col_ix) else {
            return div().into_any_element();
        };

        let mut badges = Vec::new();
        if col.meta.primary_key {
            badges.push(t!("automation.datagen.badge_pk").to_string());
        }
        if col.meta.foreign_key.is_some() {
            badges.push(t!("automation.datagen.badge_fk").to_string());
        }
        if col.meta.auto_increment {
            badges.push(t!("automation.datagen.badge_auto").to_string());
        }
        if col.meta.generated {
            badges.push(t!("automation.datagen.badge_gen").to_string());
        }
        if col.meta.identity {
            badges.push(t!("automation.datagen.badge_id").to_string());
        }

        let regex_err = if col.config.kind == GeneratorKind::Regex {
            validate_regex_pattern(&col.config.regex_pattern).err()
        } else {
            None
        };

        v_flex()
            .w_full()
            .p_2()
            .gap_1p5()
            .rounded_sm()
            .border_1()
            .border_color(p.separator)
            .bg(p.control_bg)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        Checkbox::new(("dg-col-inc", col_ix))
                            .checked(col.included)
                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                if let Some(active) = this.active_table.as_deref()
                                    && let Some(spec) = this.table_specs.get_mut(active)
                                    && let Some(c) = spec.columns.get_mut(col_ix)
                                {
                                    c.included = *v;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_BODY.rems())
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(if col.included {
                                        p.label
                                    } else {
                                        p.disabled_text
                                    })
                                    .child(truncated(
                                        ("dg-col-name", col_ix),
                                        col.meta.name.clone(),
                                    )),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(truncated(
                                        ("dg-col-type", col_ix),
                                        col.meta.type_name.clone(),
                                    )),
                            )
                            .children(badges.into_iter().map(|b| {
                                div()
                                    .flex_shrink_0()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(p.fill_tertiary)
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(b)
                            })),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("automation.datagen.col_null_pct").to_string()),
                            )
                            .child(
                                Input::new(&row_ui.null_input)
                                    .small()
                                    .disabled(!col.included || !col.meta.allows_null_percent())
                                    .w(tokens::transfer::DIFF_LINE_NUMBER_WIDTH.rems()),
                            ),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Checkbox::new(("dg-col-uniq", col_ix))
                                .checked(col.unique)
                                .disabled(!col.included)
                                .label(t!("automation.datagen.col_unique").to_string())
                                .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                    if let Some(active) = this.active_table.as_deref()
                                        && let Some(spec) = this.table_specs.get_mut(active)
                                        && let Some(c) = spec.columns.get_mut(col_ix)
                                    {
                                        c.unique = *v;
                                        cx.notify();
                                    }
                                })),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .pl_6()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(t!("automation.datagen.col_generator").to_string()),
                    )
                    .child(
                        Select::new(&row_ui.kind_select)
                            .small()
                            .disabled(!col.included)
                            .w(tokens::form::POPUP_WIDTH_SHORT.rems()),
                    ),
            )
            .when(col.included, |card| {
                let param_row = self.render_param_row(col_ix, col, row_ui, cx);
                card.when_some(param_row, |c, el| c.child(el))
            })
            .when_some(regex_err, |card, err| {
                card.child(
                    div()
                        .pl_6()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.danger)
                        .child(err),
                )
            })
            .into_any_element()
    }

    fn render_param_row(
        &self,
        col_ix: usize,
        col: &naviduck_automation_core::datagen::ColumnGenerationSpec,
        row_ui: &ColumnUiRow,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = palette(cx);
        let cfg = &col.config;
        let lbl = |text: String| {
            div()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .text_color(p.label_secondary)
                .child(text)
        };
        let short_in = |ent: &Entity<InputState>| {
            Input::new(ent)
                .small()
                .w(tokens::form::FIELD_WIDTH_SHORT.rems())
        };
        let wide_in =
            |ent: &Entity<InputState>| Input::new(ent).small().w(tokens::form::FIELD_WIDTH.rems());

        let locale_toggle = |locale: GeneratorLocale| {
            let label = match locale {
                GeneratorLocale::En => t!("automation.datagen.locale_en").to_string(),
                GeneratorLocale::ZhCn => t!("automation.datagen.locale_zh").to_string(),
            };
            Button::new(("dg-p-locale", col_ix))
                .xsmall()
                .label(format!(
                    "{}: {label}",
                    t!("automation.datagen.param_locale")
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(active) = this.active_table.as_deref()
                        && let Some(spec) = this.table_specs.get_mut(active)
                        && let Some(c) = spec.columns.get_mut(col_ix)
                    {
                        c.config.locale = match c.config.locale {
                            GeneratorLocale::En => GeneratorLocale::ZhCn,
                            GeneratorLocale::ZhCn => GeneratorLocale::En,
                        };
                        cx.notify();
                    }
                }))
        };

        let mut items: Vec<AnyElement> = Vec::new();
        match cfg.kind {
            GeneratorKind::AutoIncrement => {
                items
                    .push(lbl(t!("automation.datagen.param_start").to_string()).into_any_element());
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(lbl(t!("automation.datagen.param_step").to_string()).into_any_element());
                items.push(short_in(&row_ui.param_b).into_any_element());
            }
            GeneratorKind::RandomInteger | GeneratorKind::Age | GeneratorKind::Year => {
                items.push(lbl(t!("automation.datagen.param_min").to_string()).into_any_element());
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(lbl(t!("automation.datagen.param_max").to_string()).into_any_element());
                items.push(short_in(&row_ui.param_b).into_any_element());
            }
            GeneratorKind::RandomDecimal | GeneratorKind::CurrencyAmount => {
                items.push(lbl(t!("automation.datagen.param_min").to_string()).into_any_element());
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(lbl(t!("automation.datagen.param_max").to_string()).into_any_element());
                items.push(short_in(&row_ui.param_b).into_any_element());
                items
                    .push(lbl(t!("automation.datagen.param_scale").to_string()).into_any_element());
                items.push(
                    Input::new(&row_ui.param_c)
                        .small()
                        .w(tokens::transfer::DIFF_LINE_NUMBER_WIDTH.rems())
                        .into_any_element(),
                );
            }
            GeneratorKind::Boolean => {
                items.push(
                    lbl(t!("automation.datagen.param_true_weight").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
            }
            GeneratorKind::Constant => {
                items
                    .push(lbl(t!("automation.datagen.param_value").to_string()).into_any_element());
                items.push(wide_in(&row_ui.param_a).into_any_element());
            }
            GeneratorKind::BitFlags => {
                items
                    .push(lbl(t!("automation.datagen.param_width").to_string()).into_any_element());
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(
                    Checkbox::new(("dg-p-bit-int", col_ix))
                        .checked(cfg.bit_as_integer)
                        .label(t!("automation.datagen.param_as_int").to_string())
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.bit_as_integer = *v;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            GeneratorKind::Uuid => {
                let ver_lbl = match cfg.uuid_variant {
                    UuidVariant::V4 => "UUID v4",
                    UuidVariant::V7 => "UUID v7",
                };
                items.push(
                    Button::new(("dg-p-uuid-ver", col_ix))
                        .xsmall()
                        .label(ver_lbl)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.uuid_variant = match c.config.uuid_variant {
                                    UuidVariant::V4 => UuidVariant::V7,
                                    UuidVariant::V7 => UuidVariant::V4,
                                };
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
                items.push(
                    Checkbox::new(("dg-p-upper", col_ix))
                        .checked(cfg.uppercase)
                        .label(t!("automation.datagen.param_uppercase").to_string())
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.uppercase = *v;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
                items.push(
                    Checkbox::new(("dg-p-hyphens", col_ix))
                        .checked(cfg.uuid_hyphens)
                        .label(t!("automation.datagen.param_hyphens").to_string())
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.uuid_hyphens = *v;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            GeneratorKind::RandomString => {
                items.push(
                    lbl(t!("automation.datagen.param_min_len").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(
                    lbl(t!("automation.datagen.param_max_len").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_b).into_any_element());
                let cs_label = match cfg.charset {
                    StringCharset::Alphanumeric => {
                        t!("automation.datagen.charset_alnum").to_string()
                    }
                    StringCharset::Alphabetic => t!("automation.datagen.charset_alpha").to_string(),
                    StringCharset::Numeric => t!("automation.datagen.charset_num").to_string(),
                    StringCharset::PrintableAscii => {
                        t!("automation.datagen.charset_ascii").to_string()
                    }
                    StringCharset::Cjk => t!("automation.datagen.charset_cjk").to_string(),
                };
                items.push(
                    Button::new(("dg-p-charset", col_ix))
                        .xsmall()
                        .label(format!(
                            "{}: {cs_label}",
                            t!("automation.datagen.param_charset")
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.charset = match c.config.charset {
                                    StringCharset::Alphanumeric => StringCharset::Alphabetic,
                                    StringCharset::Alphabetic => StringCharset::Numeric,
                                    StringCharset::Numeric => StringCharset::PrintableAscii,
                                    StringCharset::PrintableAscii => StringCharset::Cjk,
                                    StringCharset::Cjk => StringCharset::Alphanumeric,
                                };
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            GeneratorKind::LoremWords => {
                items.push(
                    lbl(t!("automation.datagen.param_min_len").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(
                    lbl(t!("automation.datagen.param_max_len").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_b).into_any_element());
                items.push(locale_toggle(cfg.locale).into_any_element());
            }
            GeneratorKind::RandomBytes => {
                items.push(
                    lbl(t!("automation.datagen.param_min_len").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(
                    lbl(t!("automation.datagen.param_max_len").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_b).into_any_element());
            }
            GeneratorKind::Regex => {
                items
                    .push(lbl(t!("automation.datagen.param_regex").to_string()).into_any_element());
                items.push(wide_in(&row_ui.param_a).into_any_element());
            }
            GeneratorKind::CustomList | GeneratorKind::Gender => {
                items
                    .push(lbl(t!("automation.datagen.param_items").to_string()).into_any_element());
                items.push(wide_in(&row_ui.param_a).into_any_element());
                items.push(
                    Checkbox::new(("dg-p-seq", col_ix))
                        .checked(cfg.sequential)
                        .label(t!("automation.datagen.param_sequential").to_string())
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.sequential = *v;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            GeneratorKind::EnumSet => {
                items.push(lbl(cfg.custom_items.join(", ")).into_any_element());
            }
            GeneratorKind::JsonDocument => {
                items.push(
                    lbl(t!("automation.datagen.param_max_len").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
                items
                    .push(lbl(t!("automation.datagen.param_depth").to_string()).into_any_element());
                items.push(short_in(&row_ui.param_b).into_any_element());
                items.push(
                    Checkbox::new(("dg-p-json-arr", col_ix))
                        .checked(cfg.json_as_array)
                        .label(t!("automation.datagen.param_json_array").to_string())
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.json_as_array = *v;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            GeneratorKind::FullName
            | GeneratorKind::FirstName
            | GeneratorKind::LastName
            | GeneratorKind::CompanyName
            | GeneratorKind::JobTitle
            | GeneratorKind::ProvinceState
            | GeneratorKind::City
            | GeneratorKind::StreetAddress
            | GeneratorKind::PostalCode => {
                items.push(locale_toggle(cfg.locale).into_any_element());
            }
            GeneratorKind::Email => {
                items.push(
                    lbl(t!("automation.datagen.param_domain").to_string()).into_any_element(),
                );
                items.push(wide_in(&row_ui.param_a).into_any_element());
            }
            GeneratorKind::Phone => {
                items.push(locale_toggle(cfg.locale).into_any_element());
                items.push(
                    lbl(t!("automation.datagen.param_phone_pattern").to_string())
                        .into_any_element(),
                );
                items.push(wide_in(&row_ui.param_a).into_any_element());
            }
            GeneratorKind::Country => {
                items.push(
                    Checkbox::new(("dg-p-iso", col_ix))
                        .checked(cfg.iso_code)
                        .label(t!("automation.datagen.param_iso_code").to_string())
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.iso_code = *v;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            GeneratorKind::Ipv4 => {
                items.push(
                    Checkbox::new(("dg-p-excl-res", col_ix))
                        .checked(cfg.exclude_reserved_ip)
                        .label(t!("automation.datagen.param_exclude_reserved").to_string())
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.exclude_reserved_ip = *v;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            GeneratorKind::MacAddress | GeneratorKind::ColorHex => {
                items.push(
                    Checkbox::new(("dg-p-upper-hex", col_ix))
                        .checked(cfg.uppercase)
                        .label(t!("automation.datagen.param_uppercase").to_string())
                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                            if let Some(active) = this.active_table.as_deref()
                                && let Some(spec) = this.table_specs.get_mut(active)
                                && let Some(c) = spec.columns.get_mut(col_ix)
                            {
                                c.config.uppercase = *v;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            GeneratorKind::CreditCardLuhn => {
                items.push(
                    lbl(t!("automation.datagen.param_card_prefix").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
            }
            GeneratorKind::Date => {
                items.push(
                    lbl(t!("automation.datagen.param_start_date").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(
                    lbl(t!("automation.datagen.param_end_date").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_b).into_any_element());
            }
            GeneratorKind::Time => {
                items.push(
                    lbl(t!("automation.datagen.param_start_time").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(
                    lbl(t!("automation.datagen.param_end_time").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_b).into_any_element());
            }
            GeneratorKind::DateTime => {
                items.push(
                    lbl(t!("automation.datagen.param_start_dt").to_string()).into_any_element(),
                );
                items.push(wide_in(&row_ui.param_a).into_any_element());
                items.push(
                    lbl(t!("automation.datagen.param_end_dt").to_string()).into_any_element(),
                );
                items.push(wide_in(&row_ui.param_b).into_any_element());
            }
            GeneratorKind::ForeignKeyLookup => {
                items.push(
                    lbl(t!("automation.datagen.param_fk_table").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_a).into_any_element());
                items.push(
                    lbl(t!("automation.datagen.param_fk_col").to_string()).into_any_element(),
                );
                items.push(short_in(&row_ui.param_b).into_any_element());
            }
            GeneratorKind::NullValue
            | GeneratorKind::Username
            | GeneratorKind::Ipv6
            | GeneratorKind::Url
            | GeneratorKind::DomainName => {}
        }

        if items.is_empty() {
            None
        } else {
            Some(
                h_flex()
                    .w_full()
                    .pl_6()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .children(items)
                    .into_any_element(),
            )
        }
    }
}

fn param_strings(cfg: &naviduck_model::datagen::ColumnGeneratorConfig) -> (String, String, String) {
    match cfg.kind {
        GeneratorKind::AutoIncrement => {
            (cfg.start.to_string(), cfg.step.to_string(), String::new())
        }
        GeneratorKind::RandomInteger | GeneratorKind::Age | GeneratorKind::Year => (
            cfg.min_int.to_string(),
            cfg.max_int.to_string(),
            String::new(),
        ),
        GeneratorKind::RandomDecimal | GeneratorKind::CurrencyAmount => (
            cfg.min_decimal.clone(),
            cfg.max_decimal.clone(),
            cfg.scale.to_string(),
        ),
        GeneratorKind::Boolean => (cfg.true_weight.to_string(), String::new(), String::new()),
        GeneratorKind::Constant => (cfg.constant_value.clone(), String::new(), String::new()),
        GeneratorKind::BitFlags => (cfg.bit_width.to_string(), String::new(), String::new()),
        GeneratorKind::RandomString | GeneratorKind::LoremWords | GeneratorKind::RandomBytes => (
            cfg.min_len.to_string(),
            cfg.max_len.to_string(),
            String::new(),
        ),
        GeneratorKind::Regex => (cfg.regex_pattern.clone(), String::new(), String::new()),
        GeneratorKind::CustomList | GeneratorKind::Gender => {
            (cfg.custom_items.join(", "), String::new(), String::new())
        }
        GeneratorKind::JsonDocument => (
            cfg.max_len.to_string(),
            cfg.json_max_depth.to_string(),
            String::new(),
        ),
        GeneratorKind::Email => (cfg.domain.clone(), String::new(), String::new()),
        GeneratorKind::Phone => (cfg.phone_pattern.clone(), String::new(), String::new()),
        GeneratorKind::CreditCardLuhn => (cfg.card_prefix.clone(), String::new(), String::new()),
        GeneratorKind::Date => (cfg.start_date.clone(), cfg.end_date.clone(), String::new()),
        GeneratorKind::Time => (cfg.start_time.clone(), cfg.end_time.clone(), String::new()),
        GeneratorKind::DateTime => (
            cfg.start_datetime.clone(),
            cfg.end_datetime.clone(),
            String::new(),
        ),
        GeneratorKind::ForeignKeyLookup => (
            cfg.fk_table.clone(),
            cfg.fk_column.clone(),
            cfg.fk_schema.clone(),
        ),
        _ => (String::new(), String::new(), String::new()),
    }
}

fn apply_param_strings(
    cfg: &mut naviduck_model::datagen::ColumnGeneratorConfig,
    a: &str,
    b: &str,
    c: &str,
) {
    match cfg.kind {
        GeneratorKind::AutoIncrement => {
            if let Ok(v) = a.trim().parse::<i64>() {
                cfg.start = v;
            }
            if let Ok(v) = b.trim().parse::<i64>() {
                cfg.step = v;
            }
        }
        GeneratorKind::RandomInteger | GeneratorKind::Age | GeneratorKind::Year => {
            if let Ok(v) = a.trim().parse::<i64>() {
                cfg.min_int = v;
            }
            if let Ok(v) = b.trim().parse::<i64>() {
                cfg.max_int = v;
            }
        }
        GeneratorKind::RandomDecimal | GeneratorKind::CurrencyAmount => {
            cfg.min_decimal = a.trim().to_string();
            cfg.max_decimal = b.trim().to_string();
            if let Ok(v) = c.trim().parse::<u8>() {
                cfg.scale = v.min(10);
            }
        }
        GeneratorKind::Boolean => {
            if let Ok(v) = a.trim().parse::<u8>() {
                cfg.true_weight = v.min(100);
            }
        }
        GeneratorKind::Constant => {
            cfg.constant_value = a.to_string();
        }
        GeneratorKind::BitFlags => {
            if let Ok(v) = a.trim().parse::<u8>() {
                cfg.bit_width = v.clamp(1, 63);
            }
        }
        GeneratorKind::RandomString | GeneratorKind::LoremWords | GeneratorKind::RandomBytes => {
            if let Ok(v) = a.trim().parse::<usize>() {
                cfg.min_len = v;
            }
            if let Ok(v) = b.trim().parse::<usize>() {
                cfg.max_len = v;
            }
        }
        GeneratorKind::Regex => {
            cfg.regex_pattern = a.to_string();
        }
        GeneratorKind::CustomList | GeneratorKind::Gender => {
            cfg.custom_items = a
                .split([',', '\n'])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        GeneratorKind::JsonDocument => {
            if let Ok(v) = a.trim().parse::<usize>() {
                cfg.max_len = v.clamp(1, 8);
            }
            if let Ok(v) = b.trim().parse::<u8>() {
                cfg.json_max_depth = v.clamp(1, 4);
            }
        }
        GeneratorKind::Email => {
            cfg.domain = a.trim().to_string();
        }
        GeneratorKind::Phone => {
            cfg.phone_pattern = a.trim().to_string();
        }
        GeneratorKind::CreditCardLuhn => {
            cfg.card_prefix = a.trim().to_string();
        }
        GeneratorKind::Date => {
            cfg.start_date = a.trim().to_string();
            cfg.end_date = b.trim().to_string();
        }
        GeneratorKind::Time => {
            cfg.start_time = a.trim().to_string();
            cfg.end_time = b.trim().to_string();
        }
        GeneratorKind::DateTime => {
            cfg.start_datetime = a.trim().to_string();
            cfg.end_datetime = b.trim().to_string();
        }
        GeneratorKind::ForeignKeyLookup => {
            cfg.fk_table = a.trim().to_string();
            cfg.fk_column = b.trim().to_string();
            if !c.trim().is_empty() {
                cfg.fk_schema = c.trim().to_string();
            }
        }
        _ => {}
    }
}
