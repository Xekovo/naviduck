//! Offline View, Function, and Procedure editor using `EditorState` and
//! `naviduck_sql::span::check` for quote/parenthesis balance checking.

use std::sync::Arc;

use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div,
};
use naviduck_sql::dialect::Dialect;
use naviduck_sql::span::{self, Lex};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::FormRow;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::workspace_store::WorkspaceStore;

pub(super) struct RoutineEditor {
    store: Entity<WorkspaceStore>,
    model_id: Uuid,
    def_id: Uuid,
    is_view: bool,
    dialect: Option<Arc<dyn Dialect>>,
    name_input: Entity<InputState>,
    body_editor: Entity<EditorState>,
    balance_ok: bool,
    _subs: Vec<Subscription>,
}

impl RoutineEditor {
    pub fn new(
        store: Entity<WorkspaceStore>,
        model_id: Uuid,
        def_id: Uuid,
        is_view: bool,
        dialect: Option<Arc<dyn Dialect>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (name, body) = {
            let st = store.read(cx);
            let m = st.doc.model(model_id);
            let def = if is_view {
                m.and_then(|m| m.find_view(def_id))
            } else {
                m.and_then(|m| m.find_routine(def_id))
            };
            def.map(|(_, _, d)| (d.name.clone(), d.body.clone()))
                .unwrap_or_default()
        };
        let lex = dialect.as_deref().map(|d| d.lex()).unwrap_or(Lex::POSTGRES);
        let balance_ok = span::check(&body, lex).is_ok();

        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let body_editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .default_value(body)
        });

        let sub_name = cx.subscribe(
            &name_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = input.read(cx).value().to_string();
                    this.mutate_def(cx, |d| {
                        if d.name != v {
                            d.name = v;
                            true
                        } else {
                            false
                        }
                    });
                }
            },
        );

        let sub_body = cx.subscribe(&body_editor, |this: &mut Self, ed, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = ed.read(cx).value().to_string();
                let lex = this
                    .dialect
                    .as_deref()
                    .map(|d| d.lex())
                    .unwrap_or(Lex::POSTGRES);
                this.balance_ok = span::check(&v, lex).is_ok();
                this.mutate_def(cx, |d| {
                    if d.body != v {
                        d.body = v;
                        true
                    } else {
                        false
                    }
                });
            }
        });

        Self {
            store,
            model_id,
            def_id,
            is_view,
            dialect,
            name_input,
            body_editor,
            balance_ok,
            _subs: vec![sub_name, sub_body],
        }
    }

    fn mutate_def(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::document::model::ModelDefinition) -> bool,
    ) {
        let mid = self.model_id;
        let did = self.def_id;
        let is_view = self.is_view;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let Some(m) = doc.model_mut(mid) else {
                    return false;
                };
                let target = if is_view {
                    m.find_view_mut(did)
                } else {
                    m.find_routine_mut(did)
                };
                target.is_some_and(f)
            });
        });
    }
}

impl Render for RoutineEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let label = if self.is_view {
            t!("er.model.view_name").to_string()
        } else {
            t!("er.model.routine_name").to_string()
        };

        v_flex()
            .size_full()
            .p_3()
            .gap_3()
            .child(
                FormRow::new(
                    label,
                    Input::new(&self.name_input).small().w_full().min_w_0(),
                )
                .hug_label(),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(t!("er.model.definition_sql").to_string()),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(if self.balance_ok { p.success } else { p.danger })
                            .child(
                                lucide(if self.balance_ok {
                                    "circle-check"
                                } else {
                                    "triangle-alert"
                                })
                                .size(tokens::font::SIZE_SMALL.rems()),
                            )
                            .child(if self.balance_ok {
                                t!("er.model.syntax_ok").to_string()
                            } else {
                                t!("er.model.syntax_balance_err").to_string()
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .child(Editor::new(&self.body_editor).h_full().w_full()),
            )
    }
}
