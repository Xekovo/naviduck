//! Criteria tab bodies for WHERE/HAVING, GROUP BY, ORDER BY and LIMIT (71 §4).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use super::QueryEditor;
use super::builder_criteria::{
    BuilderCriteriaMenuAction, CriteriaRowKind, small_icon_button, small_text_button,
};
use crate::builder::{Condition, ConditionValue, Connector, ExprRef, Operator, SortDir};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CondRowOp {
    ToggleNot,
    ToggleConnector,
    OpenParen,
    CloseParen,
}

impl QueryEditor {
    fn default_condition_left(&self) -> ExprRef {
        if let Some(s) = self.builder.as_ref() {
            for (ix, item) in s.current_layer().items.iter().enumerate() {
                let (fields, _) = s.item_columns(ix);
                if let Some(f) = fields.first() {
                    return ExprRef::Column {
                        table: Some(item.effective_name()),
                        name: f.name.clone(),
                    };
                }
            }
        }
        ExprRef::Column {
            table: None,
            name: "1".into(),
        }
    }

    pub(crate) fn add_condition_row(
        &mut self,
        having: bool,
        custom: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let left = self.default_condition_left();
        let op = if custom {
            Operator::Custom(String::new())
        } else {
            Operator::Eq
        };
        let row = Condition {
            not: false,
            left,
            op,
            value: ConditionValue::Text(String::new()),
            connector: Connector::And,
            open: 0,
            close: 0,
        };
        if let Some(s) = self.builder.as_mut() {
            s.with_current_layer_mut(|layer| {
                if having {
                    layer.having.push(row);
                } else {
                    layer.where_conditions.push(row);
                }
            });
        }
        self.finish_structural_edit(window, cx);
    }

    pub(crate) fn condition_row_action(
        &mut self,
        having: bool,
        ix: usize,
        action: CondRowOp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = self.builder.as_mut() {
            s.with_current_layer_mut(|layer| {
                let list = if having {
                    &mut layer.having
                } else {
                    &mut layer.where_conditions
                };
                if ix >= list.len() {
                    return;
                }
                match action {
                    CondRowOp::ToggleNot => list[ix].not = !list[ix].not,
                    CondRowOp::ToggleConnector => {
                        list[ix].connector = if list[ix].connector == Connector::And {
                            Connector::Or
                        } else {
                            Connector::And
                        };
                    }
                    CondRowOp::OpenParen => list[ix].open = list[ix].open.saturating_add(1),
                    CondRowOp::CloseParen => list[ix].close = list[ix].close.saturating_add(1),
                }
            });
        }
        self.finish_structural_edit(window, cx);
    }

    pub(crate) fn render_criteria_condition_tab(
        &mut self,
        having: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = palette(cx);
        let kind = if having {
            CriteriaRowKind::Having
        } else {
            CriteriaRowKind::Where
        };
        let kind_str = if having { "having" } else { "where" };
        let d = self.dialect(cx);

        let toolbar = h_flex()
            .h(tokens::builder::TAB_HEIGHT.rems())
            .px_1()
            .gap_1()
            .items_center()
            .min_w_0()
            .overflow_hidden()
            .child(small_text_button(
                gpui_kit::SharedString::from(format!("builder-{kind_str}-add")),
                t!("query.builder_add_condition").to_string(),
                move |this, window, cx| this.add_condition_row(having, false, window, cx),
                cx,
            ))
            .child(small_text_button(
                gpui_kit::SharedString::from(format!("builder-{kind_str}-add-custom")),
                t!("query.builder_add_custom_condition").to_string(),
                move |this, window, cx| this.add_condition_row(having, true, window, cx),
                cx,
            ))
            .child(small_text_button(
                gpui_kit::SharedString::from(format!("builder-{kind_str}-paren")),
                t!("query.builder_insert_parens").to_string(),
                move |this, window, cx| {
                    let has_rows = this.builder.as_ref().is_some_and(|s| {
                        let l = if having {
                            &s.current_layer().having
                        } else {
                            &s.current_layer().where_conditions
                        };
                        !l.is_empty()
                    });
                    if !has_rows {
                        this.add_condition_row(having, false, window, cx);
                    }
                    if let Some(s) = this.builder.as_mut() {
                        s.with_current_layer_mut(|layer| {
                            let list = if having {
                                &mut layer.having
                            } else {
                                &mut layer.where_conditions
                            };
                            if let Some(last) = list.last_mut() {
                                last.open = last.open.saturating_add(1);
                                last.close = last.close.saturating_add(1);
                            }
                        });
                    }
                    this.finish_structural_edit(window, cx);
                },
                cx,
            ))
            .child(small_text_button(
                gpui_kit::SharedString::from(format!("builder-{kind_str}-unparen")),
                t!("query.builder_clear_parens").to_string(),
                move |this, window, cx| {
                    if let Some(s) = this.builder.as_mut() {
                        s.with_current_layer_mut(|layer| {
                            let list = if having {
                                &mut layer.having
                            } else {
                                &mut layer.where_conditions
                            };
                            for c in list.iter_mut() {
                                c.open = 0;
                                c.close = 0;
                            }
                        });
                    }
                    this.finish_structural_edit(window, cx);
                },
                cx,
            ));

        let conds: Vec<Condition> = self
            .builder
            .as_ref()
            .map(|s| {
                let list = if having {
                    &s.current_layer().having
                } else {
                    &s.current_layer().where_conditions
                };
                list.clone()
            })
            .unwrap_or_default();
        let field_refs = self.available_field_refs();

        let mut list = v_flex()
            .id("builder-rows-list-0")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_1()
            .py_1()
            .gap_2();
        for (ix, cond) in conds.into_iter().enumerate() {
            let incomplete = d
                .as_ref()
                .is_some_and(|d| cond.complete_sql(d.as_ref()).is_none());
            let conn_label = if cond.connector == Connector::Or {
                "OR"
            } else {
                "AND"
            };
            let op_label = cond.op.sql();
            let is_custom = matches!(cond.op, Operator::Custom(_));

            // Line 1: connector, NOT, left operand, column picker, operator, custom operator input.
            let mut line1 = h_flex().w_full().min_w_0().items_center().gap_1();
            if ix > 0 {
                line1 = line1.child(small_text_button(
                    SharedString::from(format!("builder-{kind_str}-conn-{ix}")),
                    conn_label.to_string(),
                    move |this, window, cx| {
                        this.condition_row_action(
                            having,
                            ix,
                            CondRowOp::ToggleConnector,
                            window,
                            cx,
                        )
                    },
                    cx,
                ));
            }
            let mut not_btn =
                Button::new(SharedString::from(format!("builder-{kind_str}-not-{ix}")))
                    .xsmall()
                    .ghost()
                    .flex_none()
                    .label("NOT");
            if cond.not {
                not_btn = not_btn.bg(p.chrome_active);
            }
            line1 = line1
                .child(not_btn.on_click(cx.listener(move |this, _, window, cx| {
                    this.condition_row_action(having, ix, CondRowOp::ToggleNot, window, cx)
                })))
                .child(div().flex_1().min_w_0().child({
                    let inp = self.criteria_input(
                        &format!("cond_lval:{kind_str}:{ix}"),
                        &expr_text(&cond.left),
                        "expr",
                        window,
                        cx,
                    );
                    Input::new(&inp).small().bordered(false)
                }))
                .child(
                    Button::new(SharedString::from(format!(
                        "builder-{kind_str}-pickcol-{ix}"
                    )))
                    .xsmall()
                    .ghost()
                    .flex_none()
                    .label("▾")
                    .on_click({
                        let refs = field_refs.clone();
                        cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                            this.pick_condition_field_menu(
                                refs.clone(),
                                kind_str,
                                ix,
                                ev.position(),
                                window,
                                cx,
                            );
                        })
                    }),
                )
                .child(
                    Button::new(SharedString::from(format!("builder-{kind_str}-op-{ix}")))
                        .xsmall()
                        .flex_none()
                        .label(op_label)
                        .on_click(cx.listener(
                            move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                let mut menu = NativeMenu::new();
                                for (label, code) in OP_MENU_ITEMS {
                                    menu = menu.menu(
                                        label,
                                        Box::new(BuilderCriteriaMenuAction {
                                            kind: "cond-op".into(),
                                            index: format!("{kind_str}:{ix}").into(),
                                            value: code.into(),
                                        }),
                                    );
                                }
                                menu = menu.separator().menu(
                                    "Custom…",
                                    Box::new(BuilderCriteriaMenuAction {
                                        kind: "cond-op".into(),
                                        index: format!("{kind_str}:{ix}").into(),
                                        value: "custom".into(),
                                    }),
                                );
                                this.focus_for_menu(window, cx);
                                menu.show(ev.position(), window, cx);
                            },
                        )),
                );
            if is_custom {
                let init = match &cond.op {
                    Operator::Custom(s) => s.clone(),
                    _ => String::new(),
                };
                let inp = self.criteria_input(
                    &format!("cond_cop:{kind_str}:{ix}"),
                    &init,
                    &t!("query.builder_custom_operator_placeholder"),
                    window,
                    cx,
                );
                line1 = line1.child(
                    div()
                        .w(tokens::query::PICKER_WIDTH.rems())
                        .flex_none()
                        .child(Input::new(&inp).small().bordered(false)),
                );
            }

            // Line 2: value input(s), incomplete marker, parens, move, remove.
            let mut line2 = h_flex().w_full().min_w_0().items_center().gap_1();
            match &cond.op {
                Operator::IsNull | Operator::IsNotNull => {}
                Operator::In | Operator::NotIn => {
                    let init = match &cond.value {
                        ConditionValue::List(items) => items.join(", "),
                        ConditionValue::Text(t) => t.clone(),
                        _ => String::new(),
                    };
                    let inp = self.criteria_input(
                        &format!("cond_in:{kind_str}:{ix}"),
                        &init,
                        &t!("query.builder_value_placeholder"),
                        window,
                        cx,
                    );
                    line2 = line2.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&inp).small().bordered(false)),
                    );
                }
                Operator::Between => {
                    let (a, b) = match &cond.value {
                        ConditionValue::Range(a, b) => (a.clone(), b.clone()),
                        ConditionValue::Text(t) => (t.clone(), String::new()),
                        _ => (String::new(), String::new()),
                    };
                    let in1 = self.criteria_input(
                        &format!("cond_b1:{kind_str}:{ix}"),
                        &a,
                        &t!("query.builder_value_placeholder"),
                        window,
                        cx,
                    );
                    let in2 = self.criteria_input(
                        &format!("cond_b2:{kind_str}:{ix}"),
                        &b,
                        &t!("query.builder_value_placeholder"),
                        window,
                        cx,
                    );
                    line2 = line2
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&in1).small().bordered(false)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.label_secondary)
                                .flex_none()
                                .child("AND"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&in2).small().bordered(false)),
                        );
                }
                _ => {
                    let init = match &cond.value {
                        ConditionValue::Text(t) => t.clone(),
                        _ => String::new(),
                    };
                    let inp = self.criteria_input(
                        &format!("cond_val:{kind_str}:{ix}"),
                        &init,
                        &t!("query.builder_value_placeholder"),
                        window,
                        cx,
                    );
                    line2 = line2.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&inp).small().bordered(false)),
                    );
                }
            }
            if incomplete {
                line2 = line2.child(
                    div()
                        .text_xs()
                        .text_color(p.danger)
                        .flex_none()
                        .child(t!("query.builder_incomplete_row").to_string()),
                );
            }
            line2 = line2
                .child(small_text_button(
                    SharedString::from(format!("builder-{kind_str}-open-{ix}")),
                    "(".to_string(),
                    move |this, window, cx| {
                        this.condition_row_action(having, ix, CondRowOp::OpenParen, window, cx)
                    },
                    cx,
                ))
                .child(small_text_button(
                    SharedString::from(format!("builder-{kind_str}-close-{ix}")),
                    ")".to_string(),
                    move |this, window, cx| {
                        this.condition_row_action(having, ix, CondRowOp::CloseParen, window, cx)
                    },
                    cx,
                ))
                .child(small_icon_button(
                    SharedString::from(format!("builder-{kind_str}-up-{ix}")),
                    "arrow-up",
                    move |this, window, cx| {
                        this.move_criteria_row(kind, ix, -1, window, cx);
                    },
                    cx,
                ))
                .child(small_icon_button(
                    SharedString::from(format!("builder-{kind_str}-down-{ix}")),
                    "arrow-down",
                    move |this, window, cx| {
                        this.move_criteria_row(kind, ix, 1, window, cx);
                    },
                    cx,
                ))
                .child(small_icon_button(
                    SharedString::from(format!("builder-{kind_str}-del-{ix}")),
                    "x",
                    move |this, window, cx| {
                        this.remove_criteria_row(kind, ix, window, cx);
                    },
                    cx,
                ));

            list = list.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p_1()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .child(line1)
                    .child(line2),
            );
        }

        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(toolbar)
            .child(list)
            .into_any_element()
    }

    pub(crate) fn pick_condition_field_menu(
        &mut self,
        refs: Vec<(String, String)>,
        kind_str: &str,
        ix: usize,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if refs.is_empty() {
            return;
        }
        let mut menu = NativeMenu::new();
        for (label, value) in refs {
            menu = menu.menu(
                label,
                Box::new(BuilderCriteriaMenuAction {
                    kind: "cond-field".into(),
                    index: format!("{kind_str}:{ix}").into(),
                    value: value.into(),
                }),
            );
        }
        self.focus_for_menu(window, cx);
        menu.show(position, window, cx);
    }

    pub(crate) fn toggle_order_dir(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = self.builder.as_mut() {
            s.with_current_layer_mut(|layer| {
                if let Some((_, dir)) = layer.order_by.get_mut(ix) {
                    *dir = if *dir == SortDir::Asc {
                        SortDir::Desc
                    } else {
                        SortDir::Asc
                    };
                }
            });
        }
        self.finish_structural_edit(window, cx);
    }

    pub(crate) fn render_criteria_group_tab(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = palette(cx);
        let d = self.dialect(cx);
        let refs = self.available_field_refs();
        let rows: Vec<String> = self
            .builder
            .as_ref()
            .map(|s| {
                s.current_layer()
                    .group_by
                    .iter()
                    .map(|e| {
                        d.as_ref()
                            .map(|d| e.sql(d.as_ref()))
                            .unwrap_or_else(|| format!("{:?}", e))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let toolbar = h_flex()
            .h(tokens::builder::TAB_HEIGHT.rems())
            .px_1()
            .gap_1()
            .items_center()
            .child(
                Button::new("builder-group-add")
                    .xsmall()
                    .ghost()
                    .disabled(refs.is_empty())
                    .label(t!("query.builder_add_group_field").to_string())
                    .on_click(
                        cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                            let refs_local = this.available_field_refs();
                            if refs_local.is_empty() {
                                return;
                            }
                            let mut menu = NativeMenu::new();
                            for (label, value) in refs_local {
                                menu = menu.menu(
                                    label,
                                    Box::new(BuilderCriteriaMenuAction {
                                        kind: "expr-add".into(),
                                        index: "group".into(),
                                        value: value.into(),
                                    }),
                                );
                            }
                            this.focus_for_menu(window, cx);
                            menu.show(ev.position(), window, cx);
                        }),
                    ),
            );

        let mut list = v_flex()
            .id("builder-rows-list-1")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_1()
            .py_1()
            .gap_1();
        for (ix, label) in rows.into_iter().enumerate() {
            list = list.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.label)
                            .child(truncated(("builder-grp-label", ix), label)),
                    )
                    .child(small_icon_button(
                        format!("builder-grp-up-{ix}").into(),
                        "arrow-up",
                        move |this, window, cx| {
                            this.move_criteria_row(CriteriaRowKind::Group, ix, -1, window, cx)
                        },
                        cx,
                    ))
                    .child(small_icon_button(
                        format!("builder-grp-down-{ix}").into(),
                        "arrow-down",
                        move |this, window, cx| {
                            this.move_criteria_row(CriteriaRowKind::Group, ix, 1, window, cx)
                        },
                        cx,
                    ))
                    .child(small_icon_button(
                        format!("builder-grp-del-{ix}").into(),
                        "x",
                        move |this, window, cx| {
                            this.remove_criteria_row(CriteriaRowKind::Group, ix, window, cx)
                        },
                        cx,
                    )),
            );
        }
        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(toolbar)
            .child(list)
            .into_any_element()
    }

    pub(crate) fn render_criteria_order_tab(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = palette(cx);
        let d = self.dialect(cx);
        let rows: Vec<(String, SortDir)> = self
            .builder
            .as_ref()
            .map(|s| {
                s.current_layer()
                    .order_by
                    .iter()
                    .map(|(e, dir)| {
                        let label = d
                            .as_ref()
                            .map(|d| e.sql(d.as_ref()))
                            .unwrap_or_else(|| format!("{:?}", e));
                        (label, *dir)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let toolbar = h_flex()
            .h(tokens::builder::TAB_HEIGHT.rems())
            .px_1()
            .gap_1()
            .items_center()
            .child(
                Button::new("builder-order-add")
                    .xsmall()
                    .ghost()
                    .disabled(self.available_field_refs().is_empty())
                    .label(t!("query.builder_add_order_field").to_string())
                    .on_click(
                        cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                            let refs_local = this.available_field_refs();
                            if refs_local.is_empty() {
                                return;
                            }
                            let mut menu = NativeMenu::new();
                            for (label, value) in refs_local {
                                menu = menu.menu(
                                    label,
                                    Box::new(BuilderCriteriaMenuAction {
                                        kind: "expr-add".into(),
                                        index: "order".into(),
                                        value: value.into(),
                                    }),
                                );
                            }
                            this.focus_for_menu(window, cx);
                            menu.show(ev.position(), window, cx);
                        }),
                    ),
            );

        let mut list = v_flex()
            .id("builder-rows-list-2")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_1()
            .py_1()
            .gap_1();
        for (ix, (label, dir)) in rows.into_iter().enumerate() {
            list = list.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(small_text_button(
                        SharedString::from(format!("builder-ord-dir-{ix}")),
                        match dir {
                            SortDir::Asc => "ASC",
                            SortDir::Desc => "DESC",
                        }
                        .to_string(),
                        move |this, window, cx| this.toggle_order_dir(ix, window, cx),
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.label)
                            .child(truncated(("builder-ord-label", ix), label)),
                    )
                    .child(small_icon_button(
                        format!("builder-ord-up-{ix}").into(),
                        "arrow-up",
                        move |this, window, cx| {
                            this.move_criteria_row(CriteriaRowKind::Order, ix, -1, window, cx)
                        },
                        cx,
                    ))
                    .child(small_icon_button(
                        format!("builder-ord-down-{ix}").into(),
                        "arrow-down",
                        move |this, window, cx| {
                            this.move_criteria_row(CriteriaRowKind::Order, ix, 1, window, cx)
                        },
                        cx,
                    ))
                    .child(small_icon_button(
                        format!("builder-ord-del-{ix}").into(),
                        "x",
                        move |this, window, cx| {
                            this.remove_criteria_row(CriteriaRowKind::Order, ix, window, cx)
                        },
                        cx,
                    )),
            );
        }
        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(toolbar)
            .child(list)
            .into_any_element()
    }

    pub(crate) fn render_criteria_limit_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = palette(cx);
        let supports = self.dialect(cx).is_some_and(|d| d.supports_limit_offset());
        if !supports {
            return div()
                .p_2()
                .text_sm()
                .text_color(p.label_secondary)
                .child(t!("query.builder_limit_unsupported").to_string())
                .into_any_element();
        }
        let (l_init, o_init) = self
            .builder
            .as_ref()
            .and_then(|s| s.current_layer().limit)
            .map(|l| {
                (
                    l.limit.map(|n| n.to_string()).unwrap_or_default(),
                    l.offset.map(|n| n.to_string()).unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        let l_input = self.criteria_input("limit_val", &l_init, "100", window, cx);
        let o_input = self.criteria_input("limit_offset", &o_init, "0", window, cx);
        let invalid = self.builder_ui.as_ref().is_some_and(|h| h.limit_invalid);
        let border_color = if invalid { p.danger } else { p.separator };

        let mut pane = v_flex().w_full().flex_1().min_h_0().p_2().gap_2().child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(tokens::query::PICKER_WIDTH.rems())
                        .text_xs()
                        .text_color(p.label_secondary)
                        .child(t!("query.builder_limit_label").to_string()),
                )
                .child(
                    div()
                        .w(tokens::query::PICKER_WIDTH.rems())
                        .rounded_sm()
                        .border_1()
                        .border_color(border_color)
                        .child(Input::new(&l_input).small().bordered(false)),
                ),
        );
        pane = pane.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(tokens::query::PICKER_WIDTH.rems())
                        .text_xs()
                        .text_color(p.label_secondary)
                        .child(t!("query.builder_offset_label").to_string()),
                )
                .child(
                    div()
                        .w(tokens::query::PICKER_WIDTH.rems())
                        .rounded_sm()
                        .border_1()
                        .border_color(border_color)
                        .child(Input::new(&o_input).small().bordered(false)),
                ),
        );
        if invalid {
            pane = pane.child(
                div()
                    .text_xs()
                    .text_color(p.danger)
                    .child(t!("query.builder_limit_invalid").to_string()),
            );
        }
        pane.into_any_element()
    }
}

const OP_MENU_ITEMS: [(&str, &str); 13] = [
    ("=", "eq"),
    ("<>", "ne"),
    ("<", "lt"),
    ("<=", "le"),
    (">", "gt"),
    (">=", "ge"),
    ("LIKE", "like"),
    ("NOT LIKE", "not-like"),
    ("IN", "in"),
    ("NOT IN", "not-in"),
    ("BETWEEN", "between"),
    ("IS NULL", "is-null"),
    ("IS NOT NULL", "is-not-null"),
];

fn expr_text(e: &ExprRef) -> String {
    match e {
        ExprRef::Column {
            table: Some(t),
            name,
        } => format!("{t}.{name}"),
        ExprRef::Column { table: None, name } => name.clone(),
        ExprRef::AllColumns(Some(t)) => format!("{t}.*"),
        ExprRef::AllColumns(None) => "*".into(),
        ExprRef::Expr(s) => s.clone(),
    }
}
