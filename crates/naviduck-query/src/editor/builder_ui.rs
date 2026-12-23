//! Query builder toggle, SQL/model sync, target-switch confirmation and interim surface
//! (71-query-builder.md §1, §2; the three-pane canvas and criteria tabs land in PR2/PR3).

use super::*;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{Redo, Undo};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
    Window, div,
};
use naviduck_ui::palette;
use naviduck_ui::skin::truncated;
use naviduck_ui::tabs;
use rust_i18n::t;

use crate::builder::SelectQuery;

type TargetSwitch = Box<dyn FnOnce(&mut QueryEditor, &mut Window, &mut Context<QueryEditor>)>;

impl QueryEditor {
    pub fn is_builder_active(&self) -> bool {
        self.builder.is_some()
    }

    pub fn builder_query(&self) -> Option<&SelectQuery> {
        self.builder.as_ref()
    }

    pub(crate) fn toggle_builder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.builder.is_some() {
            self.builder = None;
            self.builder_echo = None;
            self.publish_builder_menu(cx);
            self.editor.update(cx, |e, cx| e.focus(window, cx));
            cx.notify();
            return;
        }
        let text = self.text(cx);
        if text.trim().is_empty() {
            self.builder = Some(SelectQuery::default());
            window.focus(&self.builder_focus, cx);
            self.publish_builder_menu(cx);
            cx.notify();
            return;
        }
        let Some(d) = self.dialect(cx) else {
            // No dialect yet: open an empty builder without offering to replace existing text.
            self.builder = Some(SelectQuery::default());
            window.focus(&self.builder_focus, cx);
            self.publish_builder_menu(cx);
            cx.notify();
            return;
        };
        let parsed = SelectQuery::parse(&text, d.as_ref());
        match parsed {
            Ok(q) => {
                self.builder = Some(q);
                window.focus(&self.builder_focus, cx);
                self.publish_builder_menu(cx);
                cx.notify();
            }
            Err(_) => self.ask_replace_unsupported_sql(window, cx),
        }
    }

    /// Applies a structured edit from the builder UI (or tests) to both model and SQL text.
    pub fn set_builder_query(
        &mut self,
        q: SelectQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.builder = Some(q.clone());
        if let Some(d) = self.dialect(cx) {
            let sql = q.to_sql(d.as_ref());
            self.write_builder_text(&sql, window, cx);
        }
        self.publish_builder_menu(cx);
        cx.notify();
    }

    pub(crate) fn builder_run_blocked(&self, cx: &App) -> bool {
        match &self.builder {
            None => false,
            Some(q) => !self.dialect(cx).is_some_and(|d| q.is_runnable(d.as_ref())),
        }
    }

    pub(crate) fn sync_builder_from_text(&mut self, cx: &mut Context<Self>) {
        if self.builder.is_none() || self.syncing_builder {
            return;
        }
        let text = self.text(cx);
        if self.builder_echo.as_deref() == Some(text.as_str()) {
            return;
        }
        let next = if text.trim().is_empty() {
            Some(SelectQuery::default())
        } else {
            self.dialect(cx)
                .and_then(|d| SelectQuery::parse(&text, d.as_ref()).ok())
        };
        if let Some(q) = next
            && self.builder.as_ref() != Some(&q)
        {
            self.builder_echo = None;
            self.builder = Some(q);
            self.publish_builder_menu(cx);
        }
        cx.notify();
    }

    fn publish_builder_menu(&self, cx: &mut Context<Self>) {
        tabs::set_query_builder_menu(PanelId::from(cx.entity_id()), self.builder.is_some(), cx);
    }

    fn write_builder_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.builder_echo = Some(text.to_string());
        if self.text(cx) == text {
            return;
        }
        self.syncing_builder = true;
        self.editor
            .update(cx, |e, cx| e.replace_all(text, window, cx));
        self.syncing_builder = false;
        self.dirty = true;
    }

    fn ask_replace_unsupported_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let replace = this.clone();
            alert
                .icon(lucide("info"))
                .title(t!("query.builder_replace_confirm_title").to_string())
                .footer(naviduck_ui::skin::two_choice_footer(
                    "builder-parse",
                    t!("query.cancel").to_string(),
                    t!("query.builder_replace_empty").to_string(),
                    |_, window, cx| window.close_dialog(cx),
                    move |_, window, cx| {
                        window.close_dialog(cx);
                        replace.update(cx, |e, cx| {
                            e.write_builder_text("", window, cx);
                            e.builder = Some(SelectQuery::default());
                            window.focus(&e.builder_focus, cx);
                            e.publish_builder_menu(cx);
                            cx.notify();
                        });
                    },
                ))
        });
    }

    fn builder_has_objects(&self) -> bool {
        self.builder
            .as_ref()
            .is_some_and(|q| !q.root.items.is_empty())
    }

    /// 71 §2: switching target with builder objects confirms; confirm clears model and SQL.
    pub(crate) fn guard_target_switch(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        next: TargetSwitch,
    ) {
        if !self.builder_has_objects() {
            next(self, window, cx);
            return;
        }
        let this = cx.entity();
        let pending = std::rc::Rc::new(std::cell::RefCell::new(Some(next)));
        window.open_alert_dialog(cx, move |alert, _, _| {
            let pending = pending.clone();
            let entity = this.clone();
            alert
                .icon(lucide("info"))
                .title(t!("query.builder_target_clear_title").to_string())
                .footer(naviduck_ui::skin::two_choice_footer(
                    "builder-target",
                    t!("query.cancel").to_string(),
                    t!("query.builder_clear_and_switch").to_string(),
                    |_, window, cx| window.close_dialog(cx),
                    move |_, window, cx| {
                        window.close_dialog(cx);
                        if let Some(f) = pending.borrow_mut().take() {
                            entity.update(cx, |e, cx| {
                                if e.builder.is_some() {
                                    e.builder = Some(SelectQuery::default());
                                    e.write_builder_text("", window, cx);
                                }
                                f(e, window, cx);
                                if e.builder.is_some() {
                                    window.focus(&e.builder_focus, cx);
                                }
                                e.publish_builder_menu(cx);
                                cx.notify();
                            });
                        }
                    },
                ))
        });
    }

    pub(crate) fn render_sql_area(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.builder.is_some() {
            // Keep the Editor mounted underneath so its Undo/Redo on_action listeners
            // and key context stay alive while the interim builder pane covers it.
            div()
                .relative()
                .size_full()
                .child(self.render_editor(cx))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .child(
                            div()
                                .id("query-builder-surface")
                                .size_full()
                                .track_focus(&self.builder_focus)
                                .key_context("QueryBuilder")
                                .on_action(cx.listener(|this, _: &Undo, window, cx| {
                                    cx.stop_propagation();
                                    this.editor.update(cx, |e, cx| e.focus(window, cx));
                                    window.dispatch_action(Box::new(Undo), cx);
                                }))
                                .on_action(cx.listener(|this, _: &Redo, window, cx| {
                                    cx.stop_propagation();
                                    this.editor.update(cx, |e, cx| e.focus(window, cx));
                                    window.dispatch_action(Box::new(Redo), cx);
                                }))
                                .child(self.render_builder_pane(cx)),
                        ),
                )
                .into_any_element()
        } else {
            self.render_editor(cx).into_any_element()
        }
    }

    pub(crate) fn render_builder_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let mut pane = v_flex()
            .id("query-builder-pane")
            .size_full()
            .min_w_0()
            .min_h_0()
            .p_3()
            .gap_2()
            .bg(p.control_bg);
        let has_target = self.dialect(cx).is_some()
            && self.target.connection.is_some()
            && self.target.database.is_some();
        let prompt = if has_target {
            match &self.builder {
                Some(q) if self.dialect(cx).is_some_and(|d| q.is_runnable(d.as_ref())) => {
                    t!("query.builder_ready_hint").to_string()
                }
                _ => t!("query.builder_incomplete_hint").to_string(),
            }
        } else {
            t!("query.builder_select_target").to_string()
        };
        pane = pane.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(truncated("builder-status", prompt)),
        );
        pane = pane.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .child(truncated(
                    "builder-placeholder-note",
                    t!("query.builder_placeholder_note").to_string(),
                ))
                .opacity(0.75),
        );
        if let (true, Some(d), Some(q)) = (has_target, self.dialect(cx), self.builder.as_ref()) {
            pane = pane.child(
                div()
                    .id("builder-sql-preview")
                    .w_full()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .text_sm()
                    .text_color(p.label)
                    .child(q.to_sql(d.as_ref())),
            );
        }
        pane.into_any_element()
    }
}
