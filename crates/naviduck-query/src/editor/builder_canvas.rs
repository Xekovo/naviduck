//! Query builder graph canvas: cards, connectors, inline alias, context menus and
//! relation view controls on top of `naviduck_ui::diagram::DiagramView` (71 §1, §3).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task,
    Window, div, px,
};
use naviduck_ui::assets::lucide;
use naviduck_ui::diagram::scene::Rgba;
use naviduck_ui::diagram::{
    ConnectorCap, DiagramCard, DiagramCardRow, DiagramConnector, DiagramItem, DiagramView,
    DiagramViewEvent,
};
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::{
    AutoLayoutOptions, ConnectorStyle, LayoutEdge, LayoutNode, Point, Rect, Size, auto_layout,
};
use rust_i18n::t;

use super::QueryEditor;
use crate::builder::{BuilderSession, ExprRef, FromItem, JoinCondition, JoinKind, Operator};

#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = query, no_json)]
pub(crate) struct BuilderItemAction {
    pub key: SharedString,
    pub verb: SharedString,
}

#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = query, no_json)]
pub(crate) struct BuilderJoinAction {
    pub right: SharedString,
    pub verb: SharedString,
}

#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = query, no_json)]
pub(crate) struct BuilderFieldAction {
    pub key: SharedString,
    pub column: SharedString,
    pub target: SharedString,
}

pub(crate) struct BuilderDragLabel(pub SharedString);

impl Render for BuilderDragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        h_flex()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(p.separator)
            .bg(p.control_bg)
            .shadow_sm()
            .child(div().text_sm().text_color(p.label).child(self.0.clone()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuilderRelationMode {
    Fields,
    Tables,
}

pub(crate) struct AliasEditState {
    pub key: String,
    pub world_rect: Rect,
}

pub(crate) struct BuilderUiHandles {
    pub diagram: Entity<DiagramView>,
    pub search_input: Entity<InputState>,
    pub inline_input: Entity<InputState>,
    pub alias_edit: Option<AliasEditState>,
    pub relation_mode: BuilderRelationMode,
    pub status_message: Option<String>,
    pub highlight_object: Option<String>,
    pub tasks: Vec<Task<()>>,
    pub active_tab: super::builder_criteria::BuilderTab,
    pub only_current_layer: bool,
    pub inputs: std::collections::HashMap<String, Entity<InputState>>,
    pub input_subs: Vec<Subscription>,
    pub limit_invalid: bool,
    pub subquery_editor: Option<(String, Entity<InputState>, Option<String>)>,
    pub _subscriptions: Vec<Subscription>,
}

pub(crate) fn card_rows_count(fields_len: usize) -> usize {
    // Star row plus field rows.
    fields_len + 1
}

fn short_join_label(kind: &JoinKind) -> String {
    match kind {
        JoinKind::Inner => "INNER".to_string(),
        JoinKind::Left => "LEFT".to_string(),
        JoinKind::Right => "RIGHT".to_string(),
        JoinKind::Full => "FULL".to_string(),
        JoinKind::Cross => "CROSS".to_string(),
        JoinKind::Custom(text) => text
            .split_whitespace()
            .next()
            .unwrap_or("JOIN")
            .to_ascii_uppercase(),
    }
}

fn card_height(rows: usize) -> f32 {
    tokens::diagram::NODE_HEADER_HEIGHT.value()
        + rows as f32 * tokens::diagram::NODE_ROW_HEIGHT.value()
        + 6.0
}

impl QueryEditor {
    pub(crate) fn create_builder_handles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> BuilderUiHandles {
        let diagram = cx.new(|cx| {
            let mut d = DiagramView::new(cx);
            d.row_drag_connect = true;
            d.show_page_borders = false;
            d
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("query.builder_search_placeholder").to_string())
        });
        let inline_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("query.builder_alias_placeholder").to_string())
        });
        let workspace_sub = cx.subscribe_in(
            &naviduck_app_state::workspace::Workspace::global(cx),
            window,
            |this: &mut Self, _, ev: &naviduck_app_state::workspace::WorkspaceEvent, window, cx| {
                if let naviduck_app_state::workspace::WorkspaceEvent::DatabaseChanged(conn) = ev
                    && this.target.connection.as_deref() == Some(conn.as_str())
                    && this.builder.is_some()
                {
                    this.reload_builder_catalog(window, cx);
                }
            },
        );
        let subscriptions = vec![
            workspace_sub,
            cx.subscribe_in(
                &diagram,
                window,
                |this: &mut Self, _, ev: &DiagramViewEvent, window, cx| {
                    this.handle_builder_canvas_event(ev, window, cx);
                },
            ),
            cx.subscribe_in(
                &search_input,
                window,
                |this: &mut Self, _, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.builder_filter_changed(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &inline_input,
                window,
                |this: &mut Self, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.commit_builder_alias(window, cx);
                    }
                },
            ),
        ];
        BuilderUiHandles {
            diagram,
            search_input,
            inline_input,
            alias_edit: None,
            relation_mode: BuilderRelationMode::Fields,
            status_message: None,
            highlight_object: None,
            tasks: Vec::new(),
            active_tab: super::builder_criteria::BuilderTab::From,
            only_current_layer: false,
            inputs: std::collections::HashMap::new(),
            input_subs: Vec::new(),
            limit_invalid: false,
            subquery_editor: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn builder_filter_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    pub(crate) fn set_builder_relation_mode(
        &mut self,
        mode: BuilderRelationMode,
        cx: &mut Context<Self>,
    ) {
        if let Some(h) = self.builder_ui.as_mut() {
            h.relation_mode = mode;
        }
        self.sync_builder_canvas(cx);
        cx.notify();
    }

    pub(crate) fn run_builder_auto_layout(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.builder.as_mut() else {
            return;
        };
        let items = &session.current_layer().items;
        let nodes: Vec<LayoutNode> = items
            .iter()
            .enumerate()
            .map(|(i, _)| LayoutNode {
                id: BuilderSession::item_view_id(i),
                size: Size::new(
                    tokens::builder::CARD_WIDTH.value(),
                    tokens::diagram::NODE_HEADER_HEIGHT.value() + 80.0,
                ),
            })
            .collect();
        let eff_ids: Vec<(String, u64)> = items
            .iter()
            .enumerate()
            .map(|(i, item)| (item.effective_name(), BuilderSession::item_view_id(i)))
            .collect();
        let mut edges = Vec::new();
        for j in &session.current_layer().joins {
            let from = eff_ids
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&j.left))
                .map(|(_, id)| *id);
            let to = eff_ids
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&j.right))
                .map(|(_, id)| *id);
            if let (Some(from), Some(to)) = (from, to) {
                edges.push(LayoutEdge { from, to });
            }
        }
        let placed = auto_layout(&nodes, &edges, &AutoLayoutOptions::default());
        for (id, pt) in placed {
            if let Some(ix) = BuilderSession::item_index_from_view(id) {
                session.set_position(ix, pt);
            }
        }
        self.sync_builder_canvas(cx);
        cx.notify();
    }

    pub(crate) fn commit_builder_session_change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.builder.as_ref() else {
            return;
        };
        let q = session.query.clone();
        self.set_builder_query(q, window, cx);
        self.sync_builder_canvas(cx);
    }

    pub(crate) fn sync_builder_canvas(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.builder.as_ref() else {
            return;
        };
        let Some(handles) = self.builder_ui.as_ref() else {
            return;
        };
        let p = palette(cx);
        let card_w = tokens::builder::CARD_WIDTH.value();
        let layer = session.current_layer();
        let relation_fields = handles.relation_mode == BuilderRelationMode::Fields;
        let mut cards = Vec::new();
        let mut eff_to_view: Vec<(String, u64)> = Vec::new();
        for (i, item) in layer.items.iter().enumerate() {
            let view_id = BuilderSession::item_view_id(i);
            let key = item.effective_name();
            eff_to_view.push((key.clone(), view_id));
            let pos = session.position_for(i);
            let (fields, missing) = session.item_columns(i);
            let star_on = layer.is_table_star_selected(&key);
            let mut rows = Vec::with_capacity(card_rows_count(fields.len()));
            rows.push(DiagramCardRow {
                checkbox: Some(star_on),
                text: "*".into(),
                detail: None,
                is_pk: false,
                is_fk: false,
                is_index: false,
                highlighted: star_on,
            });
            for f in &fields {
                let sel = layer.is_column_selected(&key, &f.name);
                rows.push(DiagramCardRow {
                    checkbox: Some(sel),
                    text: f.name.clone(),
                    detail: if f.type_name.is_empty() {
                        None
                    } else {
                        Some(f.type_name.clone())
                    },
                    is_pk: f.primary_key,
                    is_fk: f.is_fk,
                    is_index: f.is_index,
                    highlighted: sel,
                });
            }
            let (title, badge, header_color) = match item {
                FromItem::Table(t) => {
                    let title = t
                        .alias
                        .as_deref()
                        .filter(|a| !a.trim().is_empty())
                        .map(|a| format!("{} ({})", t.name, a))
                        .unwrap_or_else(|| t.name.clone());
                    if missing {
                        (
                            title,
                            Some(t!("query.builder_missing_badge").to_string()),
                            Some(Rgba::from_hsla(p.danger)),
                        )
                    } else {
                        let is_view = session
                            .object_detail(t.schema.as_deref(), &t.name)
                            .map(|m| m.is_view)
                            .or_else(|| {
                                session
                                    .objects
                                    .iter()
                                    .find(|o| o.name == t.name)
                                    .map(|o| o.is_view)
                            })
                            .unwrap_or(false);
                        (
                            title,
                            if is_view {
                                Some(t!("query.builder_view_badge").to_string())
                            } else {
                                None
                            },
                            None,
                        )
                    }
                }
                FromItem::Subquery { alias, .. } => (
                    alias.clone(),
                    Some(t!("query.builder_subquery_badge").to_string()),
                    None,
                ),
                FromItem::Expr { sql, alias } => {
                    (alias.clone().unwrap_or_else(|| sql.clone()), None, None)
                }
            };
            cards.push(DiagramItem::Card(DiagramCard {
                id: view_id,
                rect: Rect::new(pos.x, pos.y, card_w, card_height(rows.len())),
                title,
                badge,
                header_color,
                bold_border: false,
                compact: false,
                icon: None,
                rows,
                locked: false,
                constrain_proportions: false,
                z_index: i as i32,
            }));
        }

        let mut connectors = Vec::new();
        for (j, join) in layer.joins.iter().enumerate() {
            let from_id = eff_to_view
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&join.left))
                .map(|(_, id)| *id);
            let to_id = eff_to_view
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&join.right))
                .map(|(_, id)| *id);
            let (Some(from_id), Some(to_id)) = (from_id, to_id) else {
                continue;
            };
            let (mut start_off, mut end_off) = (0.0, 0.0);
            if relation_fields
                && let Some(JoinCondition::On(conds)) = &join.condition
                && let Some(cond) = conds.first()
            {
                if let ExprRef::Column { name, .. } = &cond.left {
                    start_off = column_row_offset(session, join.left.as_str(), name);
                }
                if let crate::builder::ConditionValue::Text(v) = &cond.value {
                    let col = v
                        .trim()
                        .rsplit('.')
                        .next()
                        .unwrap_or(v.trim())
                        .trim_matches('"')
                        .trim_matches('`');
                    end_off = column_row_offset(session, join.right.as_str(), col);
                }
            }
            connectors.push(DiagramConnector {
                id: BuilderSession::conn_view_id(j),
                from_item: from_id,
                to_item: to_id,
                style: ConnectorStyle::Orthogonal,
                waypoints: Vec::new(),
                start_offset: start_off,
                end_offset: end_off,
                color: None,
                width: 1.2,
                dash: None,
                label: Some(short_join_label(&join.kind)),
                start_label: None,
                end_label: None,
                bold: false,
                italic: false,
                font_size: tokens::font::SIZE_SMALL.value(),
                start_cap: ConnectorCap::None,
                end_cap: ConnectorCap::Arrow,
                locked: false,
                z_index: 0,
            });
        }

        let valid_ids: Vec<u64> = cards.iter().map(|c| c.id()).collect();
        handles.diagram.update(cx, |v, cx| {
            v.items = cards;
            v.connectors = connectors;
            v.selected.retain(|id| valid_ids.contains(id));
            v.row_drag_connect = true;
            cx.notify();
        });
        // Persist current positions back into the session map so card moves survive rebuilds.
    }

    pub(crate) fn handle_builder_canvas_event(
        &mut self,
        ev: &DiagramViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            DiagramViewEvent::ItemsMoved(moved) => {
                if let Some(session) = self.builder.as_mut() {
                    for (id, pt) in moved {
                        if let Some(ix) = BuilderSession::item_index_from_view(*id) {
                            session.set_position(ix, *pt);
                        }
                    }
                }
            }
            DiagramViewEvent::CardRowCheckboxClicked { item_id, row_ix } => {
                self.toggle_builder_row(*item_id, *row_ix, window, cx);
            }
            DiagramViewEvent::CardTitleClicked(id) => {
                if let Some(ix) = BuilderSession::item_index_from_view(*id) {
                    self.begin_builder_alias_edit(ix, window, cx);
                }
            }
            DiagramViewEvent::ItemDoubleClicked(id) => {
                if let Some(ix) = BuilderSession::item_index_from_view(*id) {
                    let is_sub = self.builder.as_ref().is_some_and(|s| {
                        matches!(
                            s.current_layer().items.get(ix),
                            Some(FromItem::Subquery { .. })
                        )
                    });
                    if is_sub {
                        self.cancel_builder_alias(window, cx);
                        if let Some(s) = self.builder.as_mut() {
                            s.enter_subquery(ix);
                        }
                        self.sync_builder_canvas(cx);
                        cx.notify();
                    } else {
                        self.begin_builder_alias_edit(ix, window, cx);
                    }
                }
            }
            DiagramViewEvent::RowDragConnected {
                from_item,
                from_row,
                to_item,
                to_row,
            } => {
                self.connect_builder_rows(*from_item, *from_row, *to_item, *to_row, window, cx);
            }
            DiagramViewEvent::DeleteRequested { .. } => {
                self.remove_selected_builder_cards(window, cx);
            }
            DiagramViewEvent::ContextMenu {
                target,
                world,
                position,
            } => {
                self.open_builder_canvas_menu(*target, *world, *position, window, cx);
            }
            _ => {}
        }
    }

    pub(crate) fn builder_row_column(&self, item_index: usize, row_ix: usize) -> Option<String> {
        if row_ix == 0 {
            return None;
        }
        let (fields, _) = self.builder.as_ref()?.item_columns(item_index);
        fields.get(row_ix - 1).map(|f| f.name.clone())
    }

    pub(crate) fn toggle_builder_row(
        &mut self,
        item_view_id: u64,
        row_ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = BuilderSession::item_index_from_view(item_view_id) else {
            return;
        };
        let (key, change) = {
            let Some(session) = self.builder.as_ref() else {
                return;
            };
            let Some(item) = session.current_layer().items.get(ix) else {
                return;
            };
            let key = item.effective_name();
            if row_ix == 0 {
                let next = !session.current_layer().is_table_star_selected(&key);
                (key, Ok(next))
            } else {
                let Some(col) = self.builder_row_column(ix, row_ix) else {
                    return;
                };
                let next = !session.current_layer().is_column_selected(&key, &col);
                (key, Err((col, next)))
            }
        };
        if let Some(session) = self.builder.as_mut() {
            match change {
                Ok(star_on) => {
                    session.with_current_layer_mut(|layer| layer.toggle_table_star(&key, star_on))
                }
                Err((col, on)) => session
                    .with_current_layer_mut(|layer| layer.toggle_column_selected(&key, &col, on)),
            };
        }
        self.commit_builder_session_change(window, cx);
    }

    pub(crate) fn connect_builder_rows(
        &mut self,
        from_view: u64,
        from_row: usize,
        to_view: u64,
        to_row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(from_ix), Some(to_ix)) = (
            BuilderSession::item_index_from_view(from_view),
            BuilderSession::item_index_from_view(to_view),
        ) else {
            return false;
        };
        let Some(d) = self.dialect(cx) else {
            return false;
        };
        let Some(session) = self.builder.as_ref() else {
            return false;
        };
        let (Some(fk), Some(tk)) = (
            session
                .current_layer()
                .items
                .get(from_ix)
                .map(|i| i.effective_name()),
            session
                .current_layer()
                .items
                .get(to_ix)
                .map(|i| i.effective_name()),
        ) else {
            return false;
        };
        let (Some(fc), Some(tc)) = (
            self.builder_row_column(from_ix, from_row),
            self.builder_row_column(to_ix, to_row),
        ) else {
            return false;
        };
        let ok = self.builder.as_mut().is_some_and(|s| {
            s.with_current_layer_mut(|layer| layer.connect_columns(d.as_ref(), &fk, &fc, &tk, &tc))
        });
        if ok {
            self.commit_builder_session_change(window, cx);
        }
        ok
    }

    pub(crate) fn remove_selected_builder_cards(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let selected: Vec<usize> = self
            .builder_ui
            .as_ref()
            .map(|h| {
                h.diagram
                    .read(cx)
                    .selected
                    .iter()
                    .filter_map(|id| BuilderSession::item_index_from_view(*id))
                    .collect()
            })
            .unwrap_or_default();
        self.remove_builder_items(selected, window, cx)
    }

    pub(crate) fn remove_builder_items(
        &mut self,
        mut indices: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        if indices.is_empty() {
            return 0;
        }
        indices.sort_unstable();
        indices.dedup();
        let count = indices.len();
        if let Some(session) = self.builder.as_mut() {
            let mut removed_cols: Vec<String> = Vec::new();
            for &ix in &indices {
                let (fields, _) = session.item_columns(ix);
                removed_cols.extend(fields.into_iter().map(|f| f.name));
            }
            session.with_current_layer_mut(|layer| {
                for ix in indices.into_iter().rev() {
                    layer.remove_item(ix);
                }
                layer.prune_unqualified_refs(&removed_cols);
            });
            session.clamp_layer_path();
            if let Some(h) = self.builder_ui.as_mut() {
                h.status_message = Some(t!("query.builder_removed_objects").to_string());
                h.alias_edit = None;
                super::builder_criteria::clear_criteria_input_cache(h);
                h.diagram.update(cx, |v, _| v.set_inline_overlay(None));
            }
        }
        self.commit_builder_session_change(window, cx);
        count
    }

    pub(crate) fn begin_builder_alias_edit(
        &mut self,
        item_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.builder.as_ref() else {
            return;
        };
        let Some(item) = session.current_layer().items.get(item_index) else {
            return;
        };
        let key = item.effective_name();
        let current_alias = match item {
            FromItem::Table(t) => t.alias.clone().unwrap_or_default(),
            FromItem::Subquery { alias, .. } => alias.clone(),
            FromItem::Expr { alias, .. } => alias.clone().unwrap_or_default(),
        };
        let view_id = BuilderSession::item_view_id(item_index);
        let card_rect = self
            .builder_ui
            .as_ref()
            .and_then(|h| h.diagram.read(cx).item(view_id))
            .map(|it| it.rect())
            .unwrap_or(Rect::new(
                session.position_for(item_index).x,
                session.position_for(item_index).y,
                tokens::builder::CARD_WIDTH.value(),
                tokens::diagram::NODE_HEADER_HEIGHT.value(),
            ));
        let world_rect = Rect::new(
            card_rect.x + 2.0,
            card_rect.y + 1.0,
            (card_rect.width - 4.0).max(80.0),
            tokens::diagram::NODE_HEADER_HEIGHT.value() - 2.0,
        );
        if let Some(h) = self.builder_ui.as_mut() {
            h.alias_edit = Some(AliasEditState { key, world_rect });
            let input = h.inline_input.clone();
            input.update(cx, |inp, cx| {
                inp.set_value(current_alias, window, cx);
                inp.focus(window, cx);
            });
        }
        self.refresh_builder_alias_overlay(cx);
        cx.notify();
    }

    pub(crate) fn refresh_builder_alias_overlay(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.builder_ui.as_ref() else {
            return;
        };
        let Some(state) = &h.alias_edit else {
            h.diagram.update(cx, |v, cx| {
                v.set_inline_overlay(None);
                cx.notify();
            });
            return;
        };
        let screen = h
            .diagram
            .read(cx)
            .viewport
            .world_rect_to_screen(state.world_rect);
        let p = palette(cx);
        let input = h.inline_input.clone();
        let overlay = div()
            .id("builder-alias-overlay")
            .absolute()
            // raw-px: inline overlay follows world-to-screen transformed card header bounds
            .left(px(screen.x))
            // raw-px: inline overlay follows world-to-screen transformed card header bounds
            .top(px(screen.y))
            // raw-px: inline overlay follows world-to-screen transformed card header bounds
            .w(px(screen.width.max(120.0)))
            .bg(p.control_bg)
            .rounded_sm()
            .shadow_sm()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.cancel_builder_alias(window, cx);
                }
            }))
            .child(Input::new(&input).small())
            .into_any_element();
        h.diagram.update(cx, |v, _| {
            v.set_inline_overlay(Some(overlay));
        });
    }

    pub(crate) fn cancel_builder_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.builder_ui.as_mut()
            && h.alias_edit.take().is_some()
        {
            let diagram = h.diagram.clone();
            diagram.update(cx, |v, cx| {
                v.set_inline_overlay(None);
                cx.notify();
            });
            let fh = diagram.read(cx).focus_handle(cx);
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    pub(crate) fn commit_builder_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.builder_ui.as_mut() else {
            return;
        };
        let Some(state) = h.alias_edit.take() else {
            return;
        };
        let raw = h.inline_input.read(cx).value().to_string();
        let ok = self.builder.as_mut().is_some_and(|s| {
            s.item_index_by_key(&state.key)
                .is_some_and(|ix| s.with_current_layer_mut(|layer| layer.set_item_alias(ix, &raw)))
        });
        if !ok {
            if let Some(h) = self.builder_ui.as_mut() {
                h.status_message = Some(t!("query.builder_alias_conflict").to_string());
                h.alias_edit = Some(AliasEditState {
                    key: state.key,
                    world_rect: state.world_rect,
                });
            }
            cx.notify();
            return;
        }
        self.cancel_builder_alias(window, cx);
        self.commit_builder_session_change(window, cx);
    }

    pub(crate) fn open_builder_canvas_menu(
        &mut self,
        target: Option<u64>,
        world: Point,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(handles) = self.builder_ui.as_ref() else {
            return;
        };
        let fh = handles.diagram.read(cx).focus_handle(cx);
        window.focus(&fh, cx);

        // Join line or label right-clicked.
        if let Some(tid) = target
            && let Some(j) = BuilderSession::join_index_from_view(tid)
        {
            let right_key = self
                .builder
                .as_ref()
                .and_then(|s| s.current_layer().joins.get(j).map(|j| j.right.clone()));
            if let Some(right) = right_key {
                self.show_builder_join_menu(right, position, window, cx);
            }
            return;
        }

        let item_id = target.or_else(|| {
            self.builder_ui
                .as_ref()
                .and_then(|h| h.diagram.read(cx).hit_card_row(world))
                .map(|(id, _)| id)
        });
        let Some(item_index) = item_id.and_then(BuilderSession::item_index_from_view) else {
            return;
        };
        let Some(session) = self.builder.as_ref() else {
            return;
        };
        let Some(item) = session.current_layer().items.get(item_index) else {
            return;
        };
        let key = item.effective_name();
        let key_ss: SharedString = key.clone().into();
        let star_on = session.current_layer().is_table_star_selected(&key);
        let mut menu = NativeMenu::new()
            .menu(
                t!("query.builder_menu_edit_alias").to_string(),
                Box::new(BuilderItemAction {
                    key: key_ss.clone(),
                    verb: "edit-alias".into(),
                }),
            )
            .menu(
                if star_on {
                    t!("query.builder_menu_deselect_all").to_string()
                } else {
                    t!("query.builder_menu_select_all").to_string()
                },
                Box::new(BuilderItemAction {
                    key: key_ss.clone(),
                    verb: if star_on {
                        "star-off".into()
                    } else {
                        "star-on".into()
                    },
                }),
            )
            .menu(
                t!("query.builder_menu_remove").to_string(),
                Box::new(BuilderItemAction {
                    key: key_ss.clone(),
                    verb: "remove".into(),
                }),
            )
            .menu(
                t!("query.builder_menu_locate").to_string(),
                Box::new(BuilderItemAction {
                    key: key_ss.clone(),
                    verb: "locate".into(),
                }),
            );

        if let Some((_, row_ix)) = self
            .builder_ui
            .as_ref()
            .and_then(|h| h.diagram.read(cx).hit_card_row(world))
            .filter(|(id, _)| item_id == Some(*id))
            && let Some(col) = self.builder_row_column(item_index, row_ix)
        {
            menu = menu.separator().submenu(
                t!("query.builder_add_field_to").to_string(),
                NativeMenu::new()
                    .menu(
                        "WHERE",
                        Box::new(BuilderFieldAction {
                            key: key_ss.clone(),
                            column: col.clone().into(),
                            target: "where".into(),
                        }),
                    )
                    .menu(
                        "HAVING",
                        Box::new(BuilderFieldAction {
                            key: key_ss.clone(),
                            column: col.clone().into(),
                            target: "having".into(),
                        }),
                    )
                    .menu(
                        "GROUP BY",
                        Box::new(BuilderFieldAction {
                            key: key_ss.clone(),
                            column: col.clone().into(),
                            target: "group".into(),
                        }),
                    )
                    .menu(
                        "ORDER BY ASC",
                        Box::new(BuilderFieldAction {
                            key: key_ss.clone(),
                            column: col.clone().into(),
                            target: "order-asc".into(),
                        }),
                    )
                    .menu(
                        "ORDER BY DESC",
                        Box::new(BuilderFieldAction {
                            key: key_ss,
                            column: col.into(),
                            target: "order-desc".into(),
                        }),
                    ),
            );
        }
        menu.show(position, window, cx);
    }

    pub(crate) fn show_builder_join_menu(
        &mut self,
        right: String,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r: SharedString = right.clone().into();
        let kinds = [
            (
                t!("query.builder_join_inner").to_string(),
                "kind-inner",
                JoinKind::Inner,
            ),
            (
                t!("query.builder_join_left").to_string(),
                "kind-left",
                JoinKind::Left,
            ),
            (
                t!("query.builder_join_right").to_string(),
                "kind-right",
                JoinKind::Right,
            ),
            (
                t!("query.builder_join_full").to_string(),
                "kind-full",
                JoinKind::Full,
            ),
            (
                t!("query.builder_join_cross").to_string(),
                "kind-cross",
                JoinKind::Cross,
            ),
        ];
        let current = self
            .builder
            .as_ref()
            .and_then(|s| {
                s.current_layer()
                    .joins
                    .iter()
                    .find(|j| j.right.eq_ignore_ascii_case(&right))
            })
            .map(|j| j.kind.clone());
        let mut menu = NativeMenu::new();
        for (label, verb, kind) in kinds {
            let checked = current.as_ref() == Some(&kind);
            menu = menu.menu_with_check(
                label,
                checked,
                Box::new(BuilderJoinAction {
                    right: r.clone(),
                    verb: verb.into(),
                }),
            );
        }
        menu = menu.menu(
            t!("query.builder_custom_operator_menu").to_string(),
            Box::new(BuilderJoinAction {
                right: r.clone(),
                verb: "kind-custom".into(),
            }),
        );
        menu = menu.separator().menu(
            t!("query.builder_menu_remove_join").to_string(),
            Box::new(BuilderJoinAction {
                right: r,
                verb: "remove".into(),
            }),
        );
        menu.show(position, window, cx);
    }

    pub(crate) fn handle_builder_item_action(
        &mut self,
        a: &BuilderItemAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = a.key.to_string();
        if a.verb.as_ref() == "from-add" {
            self.add_builder_object(&key, None, window, cx);
            return;
        }
        let Some(ix) = self
            .builder
            .as_ref()
            .and_then(|s| s.item_index_by_key(&key))
        else {
            return;
        };
        match a.verb.as_ref() {
            "remove" => {
                self.remove_builder_items(vec![ix], window, cx);
            }
            "star-on" | "star-off" => {
                let on = a.verb.as_ref() == "star-on";
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| layer.toggle_table_star(&key, on));
                }
                if let Some(h) = self.builder_ui.as_mut() {
                    super::builder_criteria::clear_criteria_input_cache(h);
                }
                self.commit_builder_session_change(window, cx);
            }
            "locate" => {
                let name = self.builder.as_ref().and_then(|s| {
                    s.current_layer().items.get(ix).map(|item| match item {
                        FromItem::Table(t) => t.name.clone(),
                        _ => item.effective_name(),
                    })
                });
                if let Some(h) = self.builder_ui.as_mut() {
                    h.highlight_object = name;
                }
                cx.notify();
            }
            _ => {}
        }
    }

    pub(crate) fn handle_builder_join_action(
        &mut self,
        a: &BuilderJoinAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let right = a.right.to_string();
        let Some(session) = self.builder.as_mut() else {
            return;
        };
        let verb = a.verb.as_ref();
        if verb == "remove" {
            let n = session.with_current_layer_mut(|layer| {
                let before = layer.joins.len();
                layer
                    .joins
                    .retain(|j| !j.right.eq_ignore_ascii_case(&right));
                before - layer.joins.len()
            });
            if n > 0 {
                if let Some(h) = self.builder_ui.as_mut() {
                    super::builder_criteria::clear_criteria_input_cache(h);
                }
                self.commit_builder_session_change(window, cx);
            }
            return;
        }
        let kind = match verb {
            "kind-inner" => Some(JoinKind::Inner),
            "kind-left" => Some(JoinKind::Left),
            "kind-right" => Some(JoinKind::Right),
            "kind-full" => Some(JoinKind::Full),
            "kind-cross" => Some(JoinKind::Cross),
            "kind-custom" => Some(JoinKind::Custom("NATURAL JOIN".to_string())),
            _ => None,
        };
        if let Some(kind) = kind {
            session.with_current_layer_mut(|layer| {
                if let Some(j) = layer
                    .joins
                    .iter_mut()
                    .find(|j| j.right.eq_ignore_ascii_case(&right))
                {
                    j.kind = kind;
                }
            });
            if let Some(h) = self.builder_ui.as_mut() {
                super::builder_criteria::clear_criteria_input_cache(h);
            }
            self.commit_builder_session_change(window, cx);
        }
    }

    pub(crate) fn handle_builder_field_action(
        &mut self,
        a: &BuilderFieldAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = a.key.to_string();
        let col = a.column.to_string();
        let left = ExprRef::Column {
            table: Some(key.clone()),
            name: col,
        };
        if let Some(session) = self.builder.as_mut() {
            session.with_current_layer_mut(|layer| {
                let (op, val) = match a.target.as_ref() {
                    "where-ne" => (
                        Operator::Ne,
                        crate::builder::ConditionValue::Text(String::new()),
                    ),
                    "where-lt" => (
                        Operator::Lt,
                        crate::builder::ConditionValue::Text(String::new()),
                    ),
                    "where-gt" => (
                        Operator::Gt,
                        crate::builder::ConditionValue::Text(String::new()),
                    ),
                    "where-like" => (
                        Operator::Like,
                        crate::builder::ConditionValue::Text(String::new()),
                    ),
                    "where-in" => (
                        Operator::In,
                        crate::builder::ConditionValue::List(Vec::new()),
                    ),
                    "having" => (
                        Operator::Eq,
                        crate::builder::ConditionValue::Text(String::new()),
                    ),
                    "group" => {
                        if !layer.group_by.contains(&left) {
                            layer.group_by.push(left.clone());
                        }
                        return;
                    }
                    "order-asc" => {
                        layer.order_by.push((left, crate::builder::SortDir::Asc));
                        return;
                    }
                    "order-desc" => {
                        layer.order_by.push((left, crate::builder::SortDir::Desc));
                        return;
                    }
                    _ => (
                        Operator::Eq,
                        crate::builder::ConditionValue::Text(String::new()),
                    ),
                };
                let cond = crate::builder::Condition {
                    not: false,
                    left: left.clone(),
                    op,
                    value: val,
                    connector: crate::builder::Connector::And,
                    open: 0,
                    close: 0,
                };
                if a.target.as_ref() == "having" {
                    layer.having.push(cond);
                } else {
                    layer.where_conditions.push(cond);
                }
            });
        }
        if let Some(h) = self.builder_ui.as_mut() {
            super::builder_criteria::clear_criteria_input_cache(h);
        }
        self.commit_builder_session_change(window, cx);
    }

    pub(crate) fn render_builder_graph_header(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let path = self
            .builder
            .as_ref()
            .map(|b| b.breadcrumb())
            .unwrap_or_else(|| vec![None]);
        let mut bar = h_flex()
            .h(tokens::builder::PANE_HEADER_HEIGHT.rems())
            .px_2()
            .gap_1()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .border_b_1()
            .border_color(p.separator)
            .bg(p.control_bg);

        for (depth, seg) in path.into_iter().enumerate() {
            let label = seg.unwrap_or_else(|| t!("query.builder_root_crumb").to_string());
            bar = bar.child(
                Button::new(SharedString::from(format!("builder-crumb-{depth}")))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .disabled(
                        depth
                            == self
                                .builder
                                .as_ref()
                                .map(|b| b.layer_path.len())
                                .unwrap_or(0),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = this.builder.as_mut() {
                            s.go_to_layer_depth(depth);
                            s.clamp_layer_path();
                            if let Some(h) = this.builder_ui.as_mut() {
                                super::builder_criteria::clear_criteria_input_cache(h);
                            }
                            this.sync_builder_canvas(cx);
                            cx.notify();
                        }
                    })),
            );
        }
        bar = bar.child(div().flex_1());
        let fields_mode = self
            .builder_ui
            .as_ref()
            .map(|h| h.relation_mode == BuilderRelationMode::Fields)
            .unwrap_or(true);
        bar = bar
            .child(
                Button::new("builder-view-fields")
                    .xsmall()
                    .ghost()
                    .label(t!("query.builder_relation_fields").to_string())
                    .when(fields_mode, |b| b.bg(p.chrome_active))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_builder_relation_mode(BuilderRelationMode::Fields, cx)
                    })),
            )
            .child(
                Button::new("builder-view-tables")
                    .xsmall()
                    .ghost()
                    .label(t!("query.builder_relation_tables").to_string())
                    .when(!fields_mode, |b| b.bg(p.chrome_active))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_builder_relation_mode(BuilderRelationMode::Tables, cx)
                    })),
            )
            .child(
                Button::new("builder-auto-layout")
                    .xsmall()
                    .ghost()
                    .icon(lucide("layout-grid"))
                    .tooltip(t!("query.builder_auto_layout").to_string())
                    .on_click(cx.listener(|this, _, _, cx| this.run_builder_auto_layout(cx))),
            );
        bar
    }
}

fn column_row_offset(session: &BuilderSession, item_key: &str, col: &str) -> f32 {
    let Some(ix) = session.item_index_by_key(item_key) else {
        return 0.0;
    };
    let (fields, _) = session.item_columns(ix);
    let Some(pos) = fields.iter().position(|f| f.name == col) else {
        return 0.0;
    };
    let header_h = tokens::diagram::NODE_HEADER_HEIGHT.value();
    let row_h = tokens::diagram::NODE_ROW_HEIGHT.value();
    let row_center = header_h + (pos as f32 + 1.0 + 0.5) * row_h;
    let total_h = card_height(card_rows_count(fields.len()));
    let rel = row_center / total_h - 0.45;
    rel.clamp(-0.3, 0.3)
}
