//! Reusable searchable, grouped database-object checklist shared by Backup, Restore, and
//! Extract SQL windows.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div,
};
use naviduck_model::object::ObjectKind;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChecklistItem {
    pub kind: ObjectKind,
    pub name: String,
    pub row_hint: Option<u64>,
}

pub(crate) struct ObjectChecklist {
    id_prefix: &'static str,
    filter_input: Entity<InputState>,
    filter_query: String,
    items: Vec<ChecklistItem>,
    selected: BTreeSet<(ObjectKind, String)>,
    loading: bool,
    disabled: bool,
    _sub: Subscription,
}

impl ObjectChecklist {
    pub fn new(id_prefix: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("automation.common.search_objects").to_string())
        });
        let sub = cx.subscribe(&filter_input, |this, inp, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.filter_query = inp.read(cx).value().trim().to_ascii_lowercase();
                cx.notify();
            }
        });
        Self {
            id_prefix,
            filter_input,
            filter_query: String::new(),
            items: Vec::new(),
            selected: BTreeSet::new(),
            loading: false,
            disabled: false,
            _sub: sub,
        }
    }

    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.loading = loading;
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        cx.notify();
    }

    pub fn set_items(
        &mut self,
        items: Vec<ChecklistItem>,
        select_all: bool,
        cx: &mut Context<Self>,
    ) {
        self.items = items;
        self.loading = false;
        if select_all {
            self.selected = self
                .items
                .iter()
                .map(|i| (i.kind, i.name.clone()))
                .collect();
        } else {
            self.selected.clear();
        }
        cx.notify();
    }

    pub fn set_explicit_selection(
        &mut self,
        selected: &HashSet<(ObjectKind, String)>,
        cx: &mut Context<Self>,
    ) {
        self.selected = self
            .items
            .iter()
            .filter(|i| selected.contains(&(i.kind, i.name.clone())))
            .map(|i| (i.kind, i.name.clone()))
            .collect();
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = self
            .items
            .iter()
            .map(|i| (i.kind, i.name.clone()))
            .collect();
        cx.notify();
    }

    pub fn deselect_all(&mut self, cx: &mut Context<Self>) {
        self.selected.clear();
        cx.notify();
    }

    pub fn is_all_selected(&self) -> bool {
        !self.items.is_empty() && self.selected.len() == self.items.len()
    }

    pub fn selected_pairs(&self) -> Vec<(ObjectKind, String)> {
        self.items
            .iter()
            .filter(|i| self.selected.contains(&(i.kind, i.name.clone())))
            .map(|i| (i.kind, i.name.clone()))
            .collect()
    }

    pub fn selected_set(&self) -> HashSet<(ObjectKind, String)> {
        self.selected.iter().cloned().collect()
    }

    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    fn toggle_item(&mut self, kind: ObjectKind, name: String, cx: &mut Context<Self>) {
        let key = (kind, name);
        if self.selected.contains(&key) {
            self.selected.remove(&key);
        } else {
            self.selected.insert(key);
        }
        cx.notify();
    }

    pub fn render_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let mut grouped: BTreeMap<u8, Vec<(usize, &ChecklistItem)>> = BTreeMap::new();
        for (ix, item) in self.items.iter().enumerate() {
            if !self.filter_query.is_empty()
                && !item.name.to_ascii_lowercase().contains(&self.filter_query)
            {
                continue;
            }
            grouped
                .entry(kind_order(item.kind))
                .or_default()
                .push((ix, item));
        }

        v_flex()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.filter_input).small().flex_1())
                    .child(
                        Button::new((self.id_prefix, 1usize))
                            .ghost()
                            .small()
                            .disabled(self.disabled || self.items.is_empty())
                            .label(t!("automation.common.select_all").to_string())
                            .on_click(cx.listener(|this, _, _, cx| this.select_all(cx))),
                    )
                    .child(
                        Button::new((self.id_prefix, 2usize))
                            .ghost()
                            .small()
                            .disabled(self.disabled || self.items.is_empty())
                            .label(t!("automation.common.deselect_all").to_string())
                            .on_click(cx.listener(|this, _, _, cx| this.deselect_all(cx))),
                    ),
            )
            .child(
                div()
                    .id((self.id_prefix, 3usize))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .p_2()
                    .when(self.loading, |el| {
                        el.child(
                            div()
                                .p_3()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("automation.backup.loading_objects").to_string()),
                        )
                    })
                    .when(!self.loading && grouped.is_empty(), |el| {
                        el.child(
                            div()
                                .p_3()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("automation.common.empty_objects").to_string()),
                        )
                    })
                    .when(!self.loading && !grouped.is_empty(), |el| {
                        let id_prefix = self.id_prefix;
                        el.child(v_flex().gap_2().children(grouped.into_iter().map(
                            |(order, entries)| {
                                let kind = entries[0].1.kind;
                                let group_title: SharedString =
                                    format!("{} ({})", kind_title(kind), entries.len()).into();
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .px_1()
                                            .child(group_title),
                                    )
                                    .children(entries.into_iter().map(|(ix, item)| {
                                        let kind = item.kind;
                                        let name = item.name.clone();
                                        let checked = self.selected.contains(&(kind, name.clone()));
                                        let row_hint = item.row_hint;
                                        h_flex()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .px_2()
                                            .py_1()
                                            .gap_2()
                                            .child(
                                                h_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        Checkbox::new((id_prefix, 1000 + ix))
                                                            .checked(checked)
                                                            .disabled(self.disabled)
                                                            .on_click(cx.listener({
                                                                let name = name.clone();
                                                                move |this, _, _, cx| {
                                                                    this.toggle_item(
                                                                        kind,
                                                                        name.clone(),
                                                                        cx,
                                                                    );
                                                                }
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_size(
                                                                tokens::font::SIZE_BODY.rems(),
                                                            )
                                                            .text_color(p.label)
                                                            .child(truncated(
                                                                (id_prefix, 10_000 + ix),
                                                                name,
                                                            )),
                                                    ),
                                            )
                                            .when_some(row_hint, |row, count| {
                                                row.child(
                                                    div()
                                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                                        .text_color(p.label_secondary)
                                                        .child(
                                                            t!(
                                                                "automation.common.row_count",
                                                                count = count
                                                            )
                                                            .to_string(),
                                                        ),
                                                )
                                            })
                                    }))
                                    .id((id_prefix, 50 + order as usize))
                            },
                        )))
                    }),
            )
            .into_any_element()
    }
}

fn kind_order(kind: ObjectKind) -> u8 {
    match kind {
        ObjectKind::Table => 0,
        ObjectKind::View => 1,
        ObjectKind::MaterializedView => 2,
        ObjectKind::Function => 3,
        ObjectKind::Event => 4,
        ObjectKind::Sequence => 5,
        ObjectKind::Type => 6,
        ObjectKind::Domain => 7,
        ObjectKind::Trigger => 8,
        ObjectKind::Index => 9,
        _ => 10,
    }
}

fn kind_title(kind: ObjectKind) -> String {
    match kind {
        ObjectKind::Table => t!("automation.kinds.table"),
        ObjectKind::View => t!("automation.kinds.view"),
        ObjectKind::MaterializedView => t!("automation.kinds.materialized_view"),
        ObjectKind::Function => t!("automation.kinds.function"),
        ObjectKind::Event => t!("automation.kinds.event"),
        ObjectKind::Sequence => t!("automation.kinds.sequence"),
        ObjectKind::Type => t!("automation.kinds.type"),
        ObjectKind::Domain => t!("automation.kinds.domain"),
        ObjectKind::Trigger => t!("automation.kinds.trigger"),
        ObjectKind::Index => t!("automation.kinds.index"),
        _ => t!("automation.kinds.other"),
    }
    .to_string()
}
