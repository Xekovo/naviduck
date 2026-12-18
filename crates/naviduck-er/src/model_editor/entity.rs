//! Conceptual and Logical model object editors: Entity (attributes + relationships) and
//! Relationship (entities + cardinality + optional/identifying).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::FormRow;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::document::model::{Cardinality, EntityAttribute, LogicalType, ModelObjectRef};
use crate::workspace_store::WorkspaceStore;

pub(super) struct EntityEditor {
    store: Entity<WorkspaceStore>,
    model_id: Uuid,
    entity_id: Uuid,
    name_input: Entity<InputState>,
    display_name_input: Entity<InputState>,
    comment_input: Entity<InputState>,
    selected_attr: Option<usize>,
    attr_name: Entity<InputState>,
    attr_type_select: Entity<SelectState<Vec<SharedString>>>,
    attr_comment: Entity<InputState>,
    syncing: bool,
    _subs: Vec<Subscription>,
}

impl EntityEditor {
    pub fn new(
        store: Entity<WorkspaceStore>,
        model_id: Uuid,
        entity_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (name, display_name, comment, has_attr) = {
            let st = store.read(cx);
            let ent = st
                .doc
                .model(model_id)
                .and_then(|m| m.find_entity(entity_id));
            (
                ent.map(|e| e.name.clone()).unwrap_or_default(),
                ent.map(|e| e.display_name.clone()).unwrap_or_default(),
                ent.map(|e| e.comment.clone()).unwrap_or_default(),
                ent.is_some_and(|e| !e.attributes.is_empty()),
            )
        };
        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let display_name_input =
            cx.new(|cx| InputState::new(window, cx).default_value(display_name));
        let comment_input = cx.new(|cx| InputState::new(window, cx).default_value(comment));
        let attr_name = cx.new(|cx| InputState::new(window, cx));
        let type_labels: Vec<SharedString> = LogicalType::PRESETS
            .iter()
            .map(|s| SharedString::from(*s))
            .collect();
        let attr_type_select = cx
            .new(|cx| SelectState::new(type_labels, Some(IndexPath::default().row(0)), window, cx));
        let attr_comment = cx.new(|cx| InputState::new(window, cx));

        let mut subs = Vec::new();
        subs.push(cx.subscribe(
            &name_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if !this.syncing && matches!(ev, InputEvent::Change) {
                    let v = input.read(cx).value().to_string();
                    this.mutate_entity(cx, |e| {
                        if e.name != v {
                            e.name = v;
                            true
                        } else {
                            false
                        }
                    });
                }
            },
        ));
        subs.push(cx.subscribe(
            &display_name_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if !this.syncing && matches!(ev, InputEvent::Change) {
                    let v = input.read(cx).value().to_string();
                    this.mutate_entity(cx, |e| {
                        if e.display_name != v {
                            e.display_name = v;
                            true
                        } else {
                            false
                        }
                    });
                }
            },
        ));
        subs.push(cx.subscribe(
            &comment_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if !this.syncing && matches!(ev, InputEvent::Change) {
                    let v = input.read(cx).value().to_string();
                    this.mutate_entity(cx, |e| {
                        if e.comment != v {
                            e.comment = v;
                            true
                        } else {
                            false
                        }
                    });
                }
            },
        ));
        subs.push(
            cx.subscribe(&attr_name, |this: &mut Self, input, ev: &InputEvent, cx| {
                if this.syncing || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let Some(ix) = this.selected_attr else {
                    return;
                };
                let v = input.read(cx).value().to_string();
                this.mutate_entity(cx, |e| {
                    if let Some(a) = e.attributes.get_mut(ix)
                        && a.name != v
                    {
                        a.name = v;
                        return true;
                    }
                    false
                });
            }),
        );
        subs.push(cx.subscribe(
            &attr_comment,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if this.syncing || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let Some(ix) = this.selected_attr else {
                    return;
                };
                let v = input.read(cx).value().to_string();
                this.mutate_entity(cx, |e| {
                    if let Some(a) = e.attributes.get_mut(ix)
                        && a.comment != v
                    {
                        a.comment = v;
                        return true;
                    }
                    false
                });
            },
        ));
        subs.push(cx.subscribe(
            &attr_type_select,
            |this: &mut Self, state, ev: &SelectEvent<_>, cx| {
                if this.syncing {
                    return;
                }
                if let SelectEvent::Confirm(_) = ev
                    && let Some(row) = state.read(cx).selected_index(cx)
                    && let Some(ix) = this.selected_attr
                    && let Some(&preset) = LogicalType::PRESETS.get(row.row)
                {
                    let ty = LogicalType::parse_lossy(preset);
                    this.mutate_entity(cx, |e| {
                        if let Some(a) = e.attributes.get_mut(ix) {
                            a.logical_type = ty;
                            return true;
                        }
                        false
                    });
                }
            },
        ));

        let mut ed = Self {
            store,
            model_id,
            entity_id,
            name_input,
            display_name_input,
            comment_input,
            selected_attr: has_attr.then_some(0),
            attr_name,
            attr_type_select,
            attr_comment,
            syncing: false,
            _subs: subs,
        };
        ed.sync_attr_inputs(window, cx);
        ed
    }

    fn mutate_entity(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::document::model::ModelEntity) -> bool,
    ) {
        let mid = self.model_id;
        let eid = self.entity_id;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                doc.model_mut(mid)
                    .and_then(|m| m.find_entity_mut(eid))
                    .is_some_and(f)
            });
        });
    }

    fn sync_attr_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        let attr = self.selected_attr.and_then(|ix| {
            self.store
                .read(cx)
                .doc
                .model(self.model_id)
                .and_then(|m| m.find_entity(self.entity_id))
                .and_then(|e| e.attributes.get(ix))
                .cloned()
        });
        let (name, ty_str, comment) = match attr {
            Some(a) => (a.name, a.logical_type.to_string(), a.comment),
            None => (String::new(), "VarChar(255)".into(), String::new()),
        };
        self.attr_name
            .update(cx, |s, cx| s.set_value(name, window, cx));
        self.attr_comment
            .update(cx, |s, cx| s.set_value(comment, window, cx));
        let preset_ix = LogicalType::PRESETS
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&ty_str));
        self.attr_type_select.update(cx, |s, cx| {
            s.set_selected_index(preset_ix.map(|r| IndexPath::default().row(r)), window, cx);
        });
        self.syncing = false;
    }

    fn add_attr(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let mut new_ix = 0;
        self.mutate_entity(cx, |ent| {
            let mut n = ent.attributes.len() + 1;
            let mut name = format!("attr_{n}");
            while ent
                .attributes
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case(&name))
            {
                n += 1;
                name = format!("attr_{n}");
            }
            let attr =
                EntityAttribute::new(name, LogicalType::VarChar { length: Some(255) }, false);
            let pos = at.unwrap_or(ent.attributes.len()).min(ent.attributes.len());
            ent.attributes.insert(pos, attr);
            new_ix = pos;
            true
        });
        self.selected_attr = Some(new_ix);
        self.sync_attr_inputs(window, cx);
        cx.notify();
    }

    fn delete_attr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_attr else {
            return;
        };
        let mut next_len = 0;
        self.mutate_entity(cx, |ent| {
            if ix >= ent.attributes.len() {
                return false;
            }
            ent.attributes.remove(ix);
            next_len = ent.attributes.len();
            true
        });
        self.selected_attr = if next_len == 0 {
            None
        } else {
            Some(ix.min(next_len - 1))
        };
        self.sync_attr_inputs(window, cx);
        cx.notify();
    }

    fn move_attr(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_attr else {
            return;
        };
        let mut moved = None;
        self.mutate_entity(cx, |ent| {
            let target = ix as isize + delta;
            if target < 0 || target as usize >= ent.attributes.len() {
                return false;
            }
            ent.attributes.swap(ix, target as usize);
            moved = Some(target as usize);
            true
        });
        if let Some(next) = moved {
            self.selected_attr = Some(next);
            self.sync_attr_inputs(window, cx);
            cx.notify();
        }
    }
}

impl Render for EntityEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let (entity, rels) = {
            let st = self.store.read(cx);
            let m = st.doc.model(self.model_id);
            let ent = m.and_then(|m| m.find_entity(self.entity_id)).cloned();
            let rels: Vec<(Uuid, String)> = m
                .map(|m| {
                    m.relationships
                        .iter()
                        .filter(|r| {
                            r.from_entity == self.entity_id || r.to_entity == self.entity_id
                        })
                        .map(|r| {
                            let from = m
                                .find_entity(r.from_entity)
                                .map_or("?", |e| e.name.as_str());
                            let to = m.find_entity(r.to_entity).map_or("?", |e| e.name.as_str());
                            (
                                r.id,
                                format!(
                                    "{}: {} ({}) -> {} ({})",
                                    r.name,
                                    from,
                                    r.from_cardinality.label(),
                                    to,
                                    r.to_cardinality.label()
                                ),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (ent, rels)
        };
        let Some(ent) = entity else {
            return div().into_any_element();
        };
        let has_sel = self.selected_attr.is_some();

        v_flex()
            .size_full()
            .p_3()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("er.model.entity_name").to_string(),
                                Input::new(&self.name_input).small().w_full().min_w_0(),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("er.model.entity_display_name").to_string(),
                                Input::new(&self.display_name_input)
                                    .small()
                                    .w_full()
                                    .min_w_0(),
                            )
                            .hug_label(),
                        ),
                    ),
            )
            .child(
                FormRow::new(
                    t!("er.model.table_comment").to_string(),
                    Input::new(&self.comment_input).small().w_full().min_w_0(),
                )
                .hug_label(),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("er-ent-add-attr")
                            .small()
                            .icon(lucide("plus"))
                            .label(t!("er.model.add_field").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_attr(None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("er-ent-ins-attr")
                            .ghost()
                            .small()
                            .disabled(!has_sel)
                            .label(t!("er.model.insert_field").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_attr(this.selected_attr, window, cx);
                            })),
                    )
                    .child(
                        Button::new("er-ent-del-attr")
                            .ghost()
                            .small()
                            .disabled(!has_sel)
                            .icon(lucide("trash"))
                            .label(t!("er.model.delete_field").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.delete_attr(window, cx);
                            })),
                    )
                    .child(
                        Button::new("er-ent-up-attr")
                            .ghost()
                            .small()
                            .disabled(!has_sel)
                            .icon(lucide("arrow-up"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.move_attr(-1, window, cx);
                            })),
                    )
                    .child(
                        Button::new("er-ent-down-attr")
                            .ghost()
                            .small()
                            .disabled(!has_sel)
                            .icon(lucide("arrow-down"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.move_attr(1, window, cx);
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .overflow_y_scrollbar()
                    .child(
                        h_flex()
                            .h(tokens::designer::HEADER_HEIGHT.rems())
                            .px_2()
                            .gap_2()
                            .bg(p.window_bg)
                            .border_b_1()
                            .border_color(p.separator)
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(
                                div()
                                    .w(tokens::designer::NAME_WIDTH.rems())
                                    .child(t!("er.model.col_field_name").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::designer::TYPE_WIDTH.rems())
                                    .child(t!("er.model.col_field_type").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::designer::FLAG_WIDTH.rems())
                                    .child(t!("er.model.col_field_pk").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::designer::FLAG_WIDTH.rems())
                                    .child(t!("er.model.col_field_index").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t!("er.model.col_field_comment").to_string()),
                            ),
                    )
                    .children(ent.attributes.iter().enumerate().map(|(ix, attr)| {
                        let is_sel = self.selected_attr == Some(ix);
                        h_flex()
                            .id(SharedString::from(format!("er-ent-attr-{ix}")))
                            .h(tokens::designer::ROW_HEIGHT.rems())
                            .px_2()
                            .gap_2()
                            .items_center()
                            .bg(if is_sel {
                                p.row_selected
                            } else if ix % 2 == 1 {
                                p.row_alt
                            } else {
                                p.control_bg
                            })
                            .border_b_1()
                            .border_color(p.separator)
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.selected_attr = Some(ix);
                                this.sync_attr_inputs(window, cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(tokens::designer::NAME_WIDTH.rems())
                                    .child(attr.name.clone()),
                            )
                            .child(
                                div()
                                    .w(tokens::designer::TYPE_WIDTH.rems())
                                    .child(attr.logical_type.to_string()),
                            )
                            .child(
                                div().w(tokens::designer::FLAG_WIDTH.rems()).child(
                                    Checkbox::new(SharedString::from(format!("er-attr-pk-{ix}")))
                                        .checked(attr.primary_key)
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                this.mutate_entity(cx, |e| {
                                                    if let Some(a) = e.attributes.get_mut(ix) {
                                                        a.primary_key = *checked;
                                                        return true;
                                                    }
                                                    false
                                                });
                                            },
                                        )),
                                ),
                            )
                            .child(
                                div().w(tokens::designer::FLAG_WIDTH.rems()).child(
                                    Checkbox::new(SharedString::from(format!("er-attr-ix-{ix}")))
                                        .checked(attr.indexed)
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                this.mutate_entity(cx, |e| {
                                                    if let Some(a) = e.attributes.get_mut(ix) {
                                                        a.indexed = *checked;
                                                        return true;
                                                    }
                                                    false
                                                });
                                            },
                                        )),
                                ),
                            )
                            .child(div().flex_1().min_w_0().child(attr.comment.clone()))
                    })),
            )
            .when(has_sel, |col| {
                col.child(
                    h_flex()
                        .p_2()
                        .gap_2()
                        .border_1()
                        .border_color(p.separator)
                        .rounded_sm()
                        .bg(p.window_bg)
                        .child(
                            div().flex_1().min_w_0().child(
                                FormRow::new(
                                    t!("er.model.col_field_name").to_string(),
                                    Input::new(&self.attr_name).small().w_full().min_w_0(),
                                )
                                .hug_label(),
                            ),
                        )
                        .child(
                            div().w(tokens::form::POPUP_WIDTH_SHORT.rems()).child(
                                FormRow::new(
                                    t!("er.model.col_field_type").to_string(),
                                    Select::new(&self.attr_type_select).small().w_full(),
                                )
                                .hug_label(),
                            ),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                FormRow::new(
                                    t!("er.model.col_field_comment").to_string(),
                                    Input::new(&self.attr_comment).small().w_full().min_w_0(),
                                )
                                .hug_label(),
                            ),
                        ),
                )
            })
            .when(!rels.is_empty(), |col| {
                col.child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("er.model.entity_relationships").to_string()),
                        )
                        .children(rels.into_iter().map(|(rid, desc)| {
                            div()
                                .id(SharedString::from(format!("er-ent-rel-{rid}")))
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .border_1()
                                .border_color(p.separator)
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mid = this.model_id;
                                    this.store.update(cx, |st, cx| {
                                        st.open_object_in_model(
                                            mid,
                                            ModelObjectRef::Relationship(rid),
                                            cx,
                                        );
                                    });
                                }))
                                .child(desc)
                        })),
                )
            })
            .into_any_element()
    }
}

pub(super) struct RelationshipEditor {
    store: Entity<WorkspaceStore>,
    model_id: Uuid,
    rel_id: Uuid,
    name_input: Entity<InputState>,
    comment_input: Entity<InputState>,
    entities: Vec<(Uuid, String)>,
    source_select: Entity<SelectState<Vec<SharedString>>>,
    target_select: Entity<SelectState<Vec<SharedString>>>,
    source_card: Entity<SelectState<Vec<SharedString>>>,
    target_card: Entity<SelectState<Vec<SharedString>>>,
    _subs: Vec<Subscription>,
}

impl RelationshipEditor {
    pub fn new(
        store: Entity<WorkspaceStore>,
        model_id: Uuid,
        rel_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (rel, entities) = {
            let st = store.read(cx);
            let m = st.doc.model(model_id);
            let rel = m.and_then(|m| m.find_relationship(rel_id)).cloned();
            let entities: Vec<(Uuid, String)> = m
                .map(|m| m.entities.iter().map(|e| (e.id, e.name.clone())).collect())
                .unwrap_or_default();
            (rel, entities)
        };
        let name = rel.as_ref().map(|r| r.name.clone()).unwrap_or_default();
        let comment = rel.as_ref().map(|r| r.comment.clone()).unwrap_or_default();
        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let comment_input = cx.new(|cx| InputState::new(window, cx).default_value(comment));

        let ent_labels: Vec<SharedString> = entities
            .iter()
            .map(|(_, n)| SharedString::from(n.clone()))
            .collect();
        let src_ix = rel
            .as_ref()
            .and_then(|r| entities.iter().position(|(id, _)| *id == r.from_entity));
        let dst_ix = rel
            .as_ref()
            .and_then(|r| entities.iter().position(|(id, _)| *id == r.to_entity));
        let source_select = cx.new(|cx| {
            SelectState::new(
                ent_labels.clone(),
                src_ix.map(|r| IndexPath::default().row(r)),
                window,
                cx,
            )
        });
        let target_select = cx.new(|cx| {
            SelectState::new(
                ent_labels,
                dst_ix.map(|r| IndexPath::default().row(r)),
                window,
                cx,
            )
        });

        let card_labels: Vec<SharedString> = Cardinality::ALL
            .iter()
            .map(|c| SharedString::from(c.label()))
            .collect();
        let sc_ix = rel
            .as_ref()
            .and_then(|r| {
                Cardinality::ALL
                    .iter()
                    .position(|c| *c == r.from_cardinality)
            })
            .unwrap_or(0);
        let tc_ix = rel
            .as_ref()
            .and_then(|r| Cardinality::ALL.iter().position(|c| *c == r.to_cardinality))
            .unwrap_or(3);
        let source_card = cx.new(|cx| {
            SelectState::new(
                card_labels.clone(),
                Some(IndexPath::default().row(sc_ix)),
                window,
                cx,
            )
        });
        let target_card = cx.new(|cx| {
            SelectState::new(
                card_labels,
                Some(IndexPath::default().row(tc_ix)),
                window,
                cx,
            )
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe(
            &name_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = input.read(cx).value().to_string();
                    this.mutate_rel(cx, |r| {
                        r.name = v;
                        true
                    });
                }
            },
        ));
        subs.push(cx.subscribe(
            &comment_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = input.read(cx).value().to_string();
                    this.mutate_rel(cx, |r| {
                        r.comment = v;
                        true
                    });
                }
            },
        ));
        subs.push(cx.subscribe(
            &source_select,
            |this: &mut Self, state, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some((eid, _)) = this.entities.get(ix.row).cloned()
                {
                    this.mutate_rel(cx, |r| {
                        r.from_entity = eid;
                        true
                    });
                }
            },
        ));
        subs.push(cx.subscribe(
            &target_select,
            |this: &mut Self, state, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some((eid, _)) = this.entities.get(ix.row).cloned()
                {
                    this.mutate_rel(cx, |r| {
                        r.to_entity = eid;
                        true
                    });
                }
            },
        ));
        subs.push(cx.subscribe(
            &source_card,
            |this: &mut Self, state, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some(&c) = Cardinality::ALL.get(ix.row)
                {
                    this.mutate_rel(cx, |r| {
                        r.from_cardinality = c;
                        true
                    });
                }
            },
        ));
        subs.push(cx.subscribe(
            &target_card,
            |this: &mut Self, state, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some(&c) = Cardinality::ALL.get(ix.row)
                {
                    this.mutate_rel(cx, |r| {
                        r.to_cardinality = c;
                        true
                    });
                }
            },
        ));

        Self {
            store,
            model_id,
            rel_id,
            name_input,
            comment_input,
            entities,
            source_select,
            target_select,
            source_card,
            target_card,
            _subs: subs,
        }
    }

    fn mutate_rel(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::document::model::ModelRelationship) -> bool,
    ) {
        let mid = self.model_id;
        let rid = self.rel_id;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                doc.model_mut(mid)
                    .and_then(|m| m.find_relationship_mut(rid))
                    .is_some_and(f)
            });
        });
    }
}

impl Render for RelationshipEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rel = self
            .store
            .read(cx)
            .doc
            .model(self.model_id)
            .and_then(|m| m.find_relationship(self.rel_id))
            .cloned();
        let Some(rel) = rel else {
            return div().into_any_element();
        };

        v_flex()
            .size_full()
            .p_3()
            .gap_3()
            .child(
                FormRow::new(
                    t!("er.model.rel_name").to_string(),
                    Input::new(&self.name_input).small().w_full().min_w_0(),
                )
                .hug_label(),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("er.model.rel_source").to_string(),
                                Select::new(&self.source_select).small().w_full(),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        div().w(tokens::form::POPUP_WIDTH_SHORT.rems()).child(
                            FormRow::new(
                                t!("er.model.rel_source_card").to_string(),
                                Select::new(&self.source_card).small().w_full(),
                            )
                            .hug_label(),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("er.model.rel_target").to_string(),
                                Select::new(&self.target_select).small().w_full(),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        div().w(tokens::form::POPUP_WIDTH_SHORT.rems()).child(
                            FormRow::new(
                                t!("er.model.rel_target_card").to_string(),
                                Select::new(&self.target_card).small().w_full(),
                            )
                            .hug_label(),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(
                        Checkbox::new("er-rel-optional")
                            .checked(rel.optional)
                            .label(t!("er.model.rel_optional").to_string())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.mutate_rel(cx, |r| {
                                    r.optional = *checked;
                                    true
                                });
                            })),
                    )
                    .child(
                        Checkbox::new("er-rel-identifying")
                            .checked(rel.identifying)
                            .label(t!("er.model.rel_identifying").to_string())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.mutate_rel(cx, |r| {
                                    r.identifying = *checked;
                                    true
                                });
                            })),
                    ),
            )
            .child(
                FormRow::new(
                    t!("er.model.table_comment").to_string(),
                    Input::new(&self.comment_input).small().w_full().min_w_0(),
                )
                .hug_label(),
            )
            .into_any_element()
    }
}
