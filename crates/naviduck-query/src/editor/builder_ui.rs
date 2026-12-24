//! Query builder lifecycle, SQL/model sync, target-switch confirmation and the
//! three-pane layout (71-query-builder.md §1, §2; criteria tabs in PR3).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Redo, Undo};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, ClipboardItem, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use naviduck_ui::palette;
use naviduck_ui::skin::truncated;
use naviduck_ui::tabs;
use naviduck_ui::tokens;
use rust_i18n::t;

use super::{PanelId, QueryEditor};
use crate::builder::{BuilderSession, SelectQuery};

type TargetSwitch = Box<dyn FnOnce(&mut QueryEditor, &mut Window, &mut Context<QueryEditor>)>;

impl QueryEditor {
    pub fn is_builder_active(&self) -> bool {
        self.builder.is_some()
    }

    pub fn builder_query(&self) -> Option<&SelectQuery> {
        self.builder.as_ref().map(|s| &s.query)
    }

    pub(crate) fn toggle_builder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.builder.is_some() {
            self.builder = None;
            self.builder_ui = None;
            self.builder_echo = None;
            self.publish_builder_menu(cx);
            self.editor.update(cx, |e, cx| e.focus(window, cx));
            cx.notify();
            return;
        }
        let text = self.text(cx);
        if text.trim().is_empty() {
            self.open_builder_session(SelectQuery::default(), window, cx);
            return;
        }
        let Some(d) = self.dialect(cx) else {
            // No dialect yet: open an empty builder without offering to replace existing text.
            self.open_builder_session(SelectQuery::default(), window, cx);
            return;
        };
        match SelectQuery::parse(&text, d.as_ref()) {
            Ok(q) => self.open_builder_session(q, window, cx),
            Err(_) => self.ask_replace_unsupported_sql(window, cx),
        }
    }

    pub(crate) fn open_builder_session(
        &mut self,
        q: SelectQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handles = self.create_builder_handles(window, cx);
        self.builder = Some(BuilderSession::new(q));
        self.builder_ui = Some(handles);
        self.builder_echo = None;
        window.focus(&self.builder_focus, cx);
        self.publish_builder_menu(cx);
        self.reload_builder_catalog(window, cx);
        self.sync_builder_canvas(cx);
        cx.notify();
    }

    /// Applies a structured edit from the builder UI (or tests) to both model and SQL text.
    pub fn set_builder_query(
        &mut self,
        q: SelectQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.builder.is_none() {
            self.builder = Some(BuilderSession::new(q.clone()));
        }
        let sql_model = {
            let session = self.builder.as_mut().unwrap();
            session.query = q;
            session.clamp_layer_path();
            session.sql_query()
        };
        if let Some(d) = self.dialect(cx) {
            let sql = sql_model.to_sql(d.as_ref());
            self.write_builder_text(&sql, window, cx);
        }
        self.publish_builder_menu(cx);
        self.sync_builder_canvas(cx);
        cx.notify();
    }

    pub(crate) fn builder_run_blocked(&self, cx: &App) -> bool {
        match &self.builder {
            None => false,
            Some(session) => !self
                .dialect(cx)
                .is_some_and(|d| session.sql_is_runnable(d.as_ref())),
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
            && let Some(session) = self.builder.as_mut()
            && session.query != q
        {
            session.query = q;
            session.clamp_layer_path();
            self.builder_echo = None;
            self.publish_builder_menu(cx);
            self.sync_builder_canvas(cx);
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
                .icon(naviduck_ui::assets::lucide("info"))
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
                            e.open_builder_session(SelectQuery::default(), window, cx);
                        });
                    },
                ))
        });
    }

    fn builder_has_objects(&self) -> bool {
        self.builder
            .as_ref()
            .is_some_and(|s| !s.query.root.items.is_empty())
    }

    fn on_builder_target_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.builder.is_none() {
            return;
        }
        if let Some(s) = self.builder.as_mut() {
            s.layer_path.clear();
            s.positions.clear();
            s.objects.clear();
            s.detail.clear();
            s.catalog_loaded = false;
            s.invalidate_catalog();
        }
        self.reload_builder_catalog(window, cx);
        self.sync_builder_canvas(cx);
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
            self.on_builder_target_changed(window, cx);
            return;
        }
        let this = cx.entity();
        let pending = std::rc::Rc::new(std::cell::RefCell::new(Some(next)));
        window.open_alert_dialog(cx, move |alert, _, _| {
            let pending = pending.clone();
            let entity = this.clone();
            alert
                .icon(naviduck_ui::assets::lucide("info"))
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
                                    if let Some(s) = e.builder.as_mut() {
                                        s.query = SelectQuery::default();
                                        s.layer_path.clear();
                                    }
                                    e.write_builder_text("", window, cx);
                                }
                                f(e, window, cx);
                                e.on_builder_target_changed(window, cx);
                                e.publish_builder_menu(cx);
                                window.focus(&e.builder_focus, cx);
                                cx.notify();
                            });
                        }
                    },
                ))
        });
    }

    pub(crate) fn render_sql_area(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        if self.builder.is_some() {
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
                                .child(self.render_builder_pane(window, cx)),
                        ),
                )
                .into_any_element()
        } else {
            self.render_editor(cx).into_any_element()
        }
    }

    /// Returns `(no_preview, text)` for the right-hand read-only SQL preview pane.
    /// Only affects the preview; editor SQL text always holds the full generated query.
    pub fn builder_preview_text(&self, cx: &App) -> (bool, String) {
        let Some(b) = self.builder.as_ref() else {
            return (true, t!("query.builder_no_preview").to_string());
        };
        let any_current_item = b.current_layer().items.iter().any(|item| match item {
            crate::builder::FromItem::Table(t) => {
                !b.catalog_loaded
                    || b.objects.iter().any(|o| {
                        o.name == t.name
                            && (t.schema.is_none() || o.schema.as_deref() == t.schema.as_deref())
                    })
            }
            _ => true,
        });
        if !any_current_item {
            return (true, t!("query.builder_no_preview").to_string());
        }
        let Some(d) = self.dialect(cx) else {
            return (true, t!("query.builder_no_preview").to_string());
        };
        let only_current = self
            .builder_ui
            .as_ref()
            .is_some_and(|h| h.only_current_layer);
        let sql = if only_current && !b.layer_path.is_empty() {
            // Take indices from canonical model so stripping missing tables cannot shift path.
            b.current_layer_preview_sql(d.as_ref())
        } else {
            b.sql_query().to_sql(d.as_ref())
        };
        (false, sql)
    }

    pub(crate) fn render_builder_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = palette(cx);
        // raw-px: rem base for converting Pt tokens to pixels
        let rem_px = px(tokens::BASE_PT);
        let object_w = tokens::builder::OBJECT_PANE_WIDTH.to_pixels(rem_px);
        let sql_w = tokens::builder::SQL_PANE_WIDTH.to_pixels(rem_px);
        let empty_hint = self
            .builder
            .as_ref()
            .is_some_and(|s| s.current_layer().items.is_empty());
        let diagram = self.builder_ui.as_ref().map(|h| h.diagram.clone());

        let drop_fill = p.fill;
        let mut graph = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .bg(p.control_bg)
            .drag_over::<super::builder_objects::BuilderObjectDrag>(move |s, _, _, _| {
                s.bg(drop_fill)
            })
            .on_drop(cx.listener(
                |this, d: &super::builder_objects::BuilderObjectDrag, window, cx| {
                    cx.stop_propagation();
                    let drop_pos = this.builder_ui.as_ref().map(|h| {
                        let view = h.diagram.read(cx);
                        let sz = view.canvas_size();
                        let w = view
                            .viewport
                            .screen_to_world(naviduck_util::diagram::Point::new(
                                sz.width / 2.0,
                                sz.height / 2.0,
                            ));
                        naviduck_util::diagram::Point::new(
                            w.x - tokens::builder::CARD_WIDTH.value() / 2.0,
                            w.y - 24.0,
                        )
                    });
                    this.add_builder_object(&d.name, drop_pos, window, cx);
                },
            ));
        if let Some(d) = diagram {
            graph = graph.child(d);
        }
        if empty_hint {
            graph = graph.child(
                div()
                    .id("builder-canvas-empty-hint")
                    .absolute()
                    .top_4()
                    .left_4()
                    .right_4()
                    .text_sm()
                    .text_color(p.label_secondary)
                    .child(truncated(
                        "builder-canvas-empty-text",
                        t!("query.builder_canvas_empty").to_string(),
                    )),
            );
        }

        let only_current = self
            .builder_ui
            .as_ref()
            .is_some_and(|h| h.only_current_layer);
        let in_subquery = self
            .builder
            .as_ref()
            .is_some_and(|b| !b.layer_path.is_empty());
        let (no_preview, sql_text) = self.builder_preview_text(cx);
        let mono_family = cx.theme().mono_font_family.clone();
        let font_pt = self.font_pt(cx);
        let this_entity = cx.entity();

        let mut sql_col = v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(p.control_bg)
            .child(
                h_flex()
                    .h(tokens::builder::PANE_HEADER_HEIGHT.rems())
                    .px_2()
                    .gap_1()
                    .min_w_0()
                    .items_center()
                    .border_b_1()
                    .border_color(p.separator)
                    .child(div().flex_1().min_w_0().text_sm().child(truncated(
                        "builder-sql-title",
                        t!("query.builder_sql_preview_title").to_string(),
                    )))
                    .child(
                        gpui_kit::component::button::Button::new("builder-copy-sql")
                            .xsmall()
                            .ghost()
                            .flex_none()
                            .label(t!("query.copy").to_string())
                            .disabled(no_preview)
                            .on_click({
                                let copy_text = if no_preview {
                                    String::new()
                                } else {
                                    sql_text.clone()
                                };
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                }
                            }),
                    ),
            );
        if in_subquery {
            sql_col = sql_col.child(
                h_flex()
                    .min_h(tokens::builder::PREVIEW_SWITCH_HEIGHT.rems())
                    .w_full()
                    .px_2()
                    .items_center()
                    .child(
                        Checkbox::new("builder-only-current-layer")
                            .xsmall()
                            .label(t!("query.builder_only_current_layer").to_string())
                            .checked(only_current)
                            .on_click(move |_, _, cx| {
                                this_entity.update(cx, |this, cx| {
                                    if let Some(h) = this.builder_ui.as_mut() {
                                        h.only_current_layer = !h.only_current_layer;
                                    }
                                    cx.notify();
                                });
                            }),
                    ),
            );
        }
        let preview_content = sql_text;
        sql_col = sql_col.child(
            div()
                .id("builder-sql-preview")
                .w_full()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .p_2()
                .font_family(mono_family)
                // raw-px: preview font size follows editor font pt setting
                .text_size(px(font_pt))
                .text_color(p.label)
                .child(preview_content),
        );

        let criteria_box = div()
            .w_full()
            .h_full()
            .flex_none()
            .border_t_1()
            .border_color(p.separator)
            .child(self.render_builder_criteria_pane(window, cx));

        h_resizable("query-builder-three-panes")
            .child(
                resizable_panel()
                    .size(object_w)
                    .flex_none()
                    .child(self.render_builder_object_pane(cx)),
            )
            .child(
                resizable_panel().child(
                    v_resizable("query-builder-center")
                        .child(
                            resizable_panel().child(
                                v_flex()
                                    .size_full()
                                    .min_w_0()
                                    .min_h_0()
                                    .bg(p.control_bg)
                                    .child(self.render_builder_graph_header(cx))
                                    .child(graph),
                            ),
                        )
                        .child(
                            resizable_panel()
                                .size(tokens::builder::CRITERIA_HEIGHT.to_pixels(rem_px))
                                .flex_none()
                                .child(criteria_box),
                        ),
                ),
            )
            .child(resizable_panel().size(sql_w).flex_none().child(sql_col))
            .into_any_element()
    }
}
