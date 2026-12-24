//! Query builder criteria tabs: state, actions, input cache and FROM/SELECT tabs
//! (71-query-builder.md §4). Edits write to the shared model and then editor SQL.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div,
};
use naviduck_model::object::Scope;
use naviduck_session::sessions::Sessions;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use super::{QueryEditor, builder_canvas};
use crate::builder::{
    Aggregate, ConditionValue, ExprRef, FromItem, Operator, SelectItem, SelectQuery,
    parse_limit_inputs, parse_simple_expr_ref,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuilderTab {
    From,
    Select,
    Where,
    Group,
    Having,
    Order,
    Limit,
}

#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = query, no_json)]
pub(crate) struct BuilderCriteriaMenuAction {
    /// `select-agg`, `cond-op`, `cond-field`, `from-replace` or `expr-add`.
    pub kind: SharedString,
    /// Row index, `{tab}:{row}`, or item effective-name key (per kind).
    pub index: SharedString,
    pub value: SharedString,
}

pub(crate) struct TableReplacement {
    pub layer_path: Vec<usize>,
    pub item_key: String,
    pub new_name: String,
    pub schema: Option<String>,
    pub has_schemas: bool,
    pub valid_cols: Vec<String>,
}

pub(crate) fn clear_criteria_input_cache(handles: &mut builder_canvas::BuilderUiHandles) {
    handles.inputs.clear();
    handles.input_subs.clear();
}

impl QueryEditor {
    pub(crate) fn active_criteria_list_tag(&self) -> &'static str {
        match self
            .builder_ui
            .as_ref()
            .map(|h| h.active_tab)
            .unwrap_or(BuilderTab::From)
        {
            BuilderTab::From => "from",
            BuilderTab::Select => "select",
            BuilderTab::Where => "where",
            BuilderTab::Group => "group",
            BuilderTab::Having => "having",
            BuilderTab::Order => "order",
            BuilderTab::Limit => "limit",
        }
    }

    pub(crate) fn set_builder_tab(&mut self, tab: BuilderTab, cx: &mut Context<Self>) {
        if let Some(h) = self.builder_ui.as_mut()
            && h.active_tab != tab
        {
            h.active_tab = tab;
            clear_criteria_input_cache(h);
        }
        cx.notify();
    }

    pub(crate) fn clear_builder_criteria_cache(&mut self) {
        if let Some(h) = self.builder_ui.as_mut() {
            clear_criteria_input_cache(h);
            h.limit_invalid = false;
        }
    }

    pub(crate) fn criteria_input(
        &mut self,
        slot: &str,
        initial: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = self
            .builder_ui
            .as_ref()
            .and_then(|h| h.inputs.get(slot))
            .cloned()
        {
            return existing;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder.to_string())
                .default_value(initial.to_string())
        });
        let slot_owned = slot.to_string();
        let sub: Subscription = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.handle_criteria_input_change(&slot_owned, window, cx);
                }
            },
        );
        if let Some(h) = self.builder_ui.as_mut() {
            h.inputs.insert(slot.to_string(), input.clone());
            h.input_subs.push(sub);
        }
        input
    }

    fn finish_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_builder_session_change(window, cx);
    }

    pub(crate) fn finish_structural_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.builder_ui.as_mut() {
            clear_criteria_input_cache(h);
        }
        self.commit_builder_session_change(window, cx);
    }

    pub(crate) fn read_criteria_slot(&self, slot: &str, cx: &App) -> String {
        self.builder_ui
            .as_ref()
            .and_then(|h| h.inputs.get(slot))
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub(crate) fn handle_criteria_input_change(
        &mut self,
        slot: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parts: Vec<&str> = slot.split(':').collect();
        match parts.first().copied().unwrap_or("") {
            "limit_val" | "limit_offset" => {
                let l_text = self.read_criteria_slot("limit_val", cx);
                let o_text = self.read_criteria_slot("limit_offset", cx);
                let (limit, invalid) = parse_limit_inputs(&l_text, &o_text);
                if let Some(h) = self.builder_ui.as_mut() {
                    h.limit_invalid = invalid;
                }
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| layer.limit = limit);
                }
                self.finish_text_edit(window, cx);
            }
            "from_alias" => {
                let Some(Ok(ix)) = parts.get(1).map(|s| s.parse::<usize>()) else {
                    return;
                };
                let text = self.read_criteria_slot(slot, cx);
                if let Some(s) = self.builder.as_mut()
                    && s.with_current_layer_mut(|layer| layer.set_item_alias(ix, &text))
                {
                    self.finish_text_edit(window, cx);
                } else {
                    cx.notify();
                }
            }
            "expr_sql" => {
                let Some(Ok(ix)) = parts.get(1).map(|s| s.parse::<usize>()) else {
                    return;
                };
                let text = self.read_criteria_slot(slot, cx);
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| {
                        if let Some(FromItem::Expr { sql, .. }) = layer.items.get_mut(ix) {
                            *sql = text;
                        }
                    });
                    self.finish_text_edit(window, cx);
                }
            }
            "sel_alias" => {
                let Some(Ok(ix)) = parts.get(1).map(|s| s.parse::<usize>()) else {
                    return;
                };
                let text = self.read_criteria_slot(slot, cx);
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| {
                        if let Some(item) = layer.select.get_mut(ix) {
                            let t = text.trim();
                            item.alias = if t.is_empty() {
                                None
                            } else {
                                Some(t.to_string())
                            };
                        }
                    });
                    self.finish_text_edit(window, cx);
                }
            }
            "from_jkind" => {
                let Some(Ok(jix)) = parts.get(1).map(|s| s.parse::<usize>()) else {
                    return;
                };
                let text = self.read_criteria_slot(slot, cx);
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| {
                        if let Some(j) = layer.joins.get_mut(jix) {
                            j.kind = crate::builder::JoinKind::Custom(text);
                        }
                    });
                    self.finish_text_edit(window, cx);
                }
            }
            tag @ ("cond_lval" | "cond_val" | "cond_in" | "cond_cop" | "cond_b1" | "cond_b2") => {
                let Some(tab_name) = parts.get(1).copied() else {
                    return;
                };
                let Some(Ok(ix)) = parts.get(2).map(|s| s.parse::<usize>()) else {
                    return;
                };
                let text = self.read_criteria_slot(slot, cx);
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| {
                        let list = if tab_name == "having" {
                            &mut layer.having
                        } else {
                            &mut layer.where_conditions
                        };
                        let Some(cond) = list.get_mut(ix) else {
                            return;
                        };
                        match tag {
                            "cond_lval" => cond.left = parse_simple_expr_ref(&text),
                            "cond_val" => cond.value = ConditionValue::Text(text),
                            "cond_cop" => cond.op = Operator::Custom(text),
                            "cond_in" => {
                                let items = text
                                    .split(',')
                                    .map(str::trim)
                                    .filter(|x| !x.is_empty())
                                    .map(str::to_string)
                                    .collect::<Vec<_>>();
                                cond.value = ConditionValue::List(items);
                            }
                            "cond_b1" => {
                                let b = match &cond.value {
                                    ConditionValue::Range(_, b) => b.clone(),
                                    _ => String::new(),
                                };
                                cond.value = ConditionValue::Range(text, b);
                            }
                            "cond_b2" => {
                                let a = match &cond.value {
                                    ConditionValue::Range(a, _) => a.clone(),
                                    _ => String::new(),
                                };
                                cond.value = ConditionValue::Range(a, text);
                            }
                            _ => {}
                        }
                    });
                    self.finish_text_edit(window, cx);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn handle_builder_criteria_menu_action(
        &mut self,
        a: &BuilderCriteriaMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match a.kind.as_ref() {
            "select-agg" => {
                let Ok(ix) = a.index.parse::<usize>() else {
                    return;
                };
                let agg = if a.value.as_ref() == "none" {
                    None
                } else {
                    Aggregate::from_keyword(&a.value.to_ascii_uppercase())
                };
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| {
                        if let Some(item) = layer.select.get_mut(ix) {
                            item.aggregate = agg;
                        }
                    });
                    self.finish_structural_edit(window, cx);
                }
            }
            "cond-op" => {
                let Some((tab_name, row_str)) = a.index.split_once(':') else {
                    return;
                };
                let Ok(ix) = row_str.parse::<usize>() else {
                    return;
                };
                let op = match a.value.as_ref() {
                    "eq" => crate::builder::Operator::Eq,
                    "ne" => crate::builder::Operator::Ne,
                    "lt" => crate::builder::Operator::Lt,
                    "le" => crate::builder::Operator::Le,
                    "gt" => crate::builder::Operator::Gt,
                    "ge" => crate::builder::Operator::Ge,
                    "like" => crate::builder::Operator::Like,
                    "not-like" => crate::builder::Operator::NotLike,
                    "in" => crate::builder::Operator::In,
                    "not-in" => crate::builder::Operator::NotIn,
                    "between" => crate::builder::Operator::Between,
                    "is-null" => crate::builder::Operator::IsNull,
                    "is-not-null" => crate::builder::Operator::IsNotNull,
                    _ => crate::builder::Operator::Custom(String::new()),
                };
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| {
                        let list = if tab_name == "having" {
                            &mut layer.having
                        } else {
                            &mut layer.where_conditions
                        };
                        if let Some(cond) = list.get_mut(ix) {
                            cond.set_operator(op);
                        }
                    });
                    self.finish_structural_edit(window, cx);
                }
            }
            "cond-field" => {
                let Some((tab_name, row_str)) = a.index.split_once(':') else {
                    return;
                };
                let Ok(ix) = row_str.parse::<usize>() else {
                    return;
                };
                let expr = parse_simple_expr_ref(&a.value);
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| {
                        let list = if tab_name == "having" {
                            &mut layer.having
                        } else {
                            &mut layer.where_conditions
                        };
                        if let Some(cond) = list.get_mut(ix) {
                            cond.left = expr;
                        }
                    });
                    self.finish_structural_edit(window, cx);
                }
            }
            "from-replace" => {
                self.replace_builder_table(a.index.as_ref(), a.value.as_ref(), window, cx);
            }
            "expr-add" => {
                let expr = parse_simple_expr_ref(&a.value);
                if let Some(s) = self.builder.as_mut() {
                    s.with_current_layer_mut(|layer| {
                        if a.index.as_ref() == "order" {
                            layer.order_by.push((expr, crate::builder::SortDir::Asc));
                        } else {
                            layer.group_by.push(expr);
                        }
                    });
                    self.finish_structural_edit(window, cx);
                }
            }
            _ => {}
        }
    }

    fn replace_builder_table(
        &mut self,
        key: &str,
        new_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.builder.as_ref() else {
            return;
        };
        let Some(ix) = session.item_index_by_key(key) else {
            return;
        };
        let FromItem::Table(old_t) = &session.current_layer().items[ix] else {
            return;
        };
        let base = TableReplacement {
            layer_path: session.layer_path.clone(),
            item_key: session.current_layer().items[ix].effective_name(),
            new_name: new_name.to_string(),
            schema: old_t.schema.clone(),
            has_schemas: self.dialect(cx).is_some_and(|d| d.features().has_schemas),
            valid_cols: Vec::new(),
        };
        if let Some(detail) = session
            .object_detail(base.schema.as_deref(), &base.new_name)
            .filter(|m| m.detail_loaded)
        {
            let mut spec = base;
            spec.valid_cols = detail.columns.iter().map(|c| c.name.clone()).collect();
            self.apply_table_replacement(spec, window, cx);
            return;
        }
        let conn_id = self.target.connection.clone().unwrap_or_default();
        let db = self.target.database.clone().unwrap_or_default();
        let scope_conn = conn_id.clone();
        let scope_db = db.clone();
        let scope_schema = base.schema.clone().or_else(|| self.target.schema.clone());
        let task_table = base.new_name.clone();
        let Some(job) = Sessions::global(cx)
            .read(cx)
            .run_rel(&conn_id, Some(&db), move |r| {
                let scope = Scope::new(scope_conn.clone(), scope_db.clone(), scope_schema);
                Box::pin(async move {
                    let cols = r.table_columns(&scope, &task_table).await?;
                    Ok::<Vec<String>, naviduck_db::DbError>(
                        cols.into_iter().map(|c| c.name).collect(),
                    )
                })
            })
        else {
            return;
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Ok(cols)) = result {
                    let mut spec = base;
                    spec.valid_cols = cols;
                    this.apply_table_replacement(spec, window, cx);
                }
            });
        });
        if let Some(h) = self.builder_ui.as_mut() {
            h.tasks.push(task);
        }
    }

    fn apply_table_replacement(
        &mut self,
        spec: TableReplacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new_t = crate::builder::TableRef {
            database: None,
            schema: if spec.has_schemas {
                spec.schema.clone().or_else(|| self.target.schema.clone())
            } else {
                None
            },
            name: spec.new_name.clone(),
            alias: None,
        };
        let mut found = false;
        let mut dropped = 0usize;
        if let Some(session) = self.builder.as_mut() {
            let outcome = session.with_layer_mut_at(&spec.layer_path, |layer| {
                let pos = layer
                    .items
                    .iter()
                    .position(|i| i.effective_name().eq_ignore_ascii_case(&spec.item_key));
                match pos {
                    Some(pos) => Some(layer.replace_table(pos, new_t, &spec.valid_cols)),
                    None => None,
                }
            });
            if let Some(Some(n)) = outcome {
                found = true;
                dropped = n;
            }
        }
        if found {
            if dropped > 0
                && let Some(h) = self.builder_ui.as_mut()
            {
                h.status_message = Some(format!(
                    "{} ({dropped})",
                    t!("query.builder_fields_dropped_prefix")
                ));
            }
            self.finish_structural_edit(window, cx);
        }
    }

    pub(crate) fn begin_builder_subquery_sql_edit(
        &mut self,
        item_key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sql = self.dialect(cx).and_then(|d| {
            let s = self.builder.as_ref()?;
            s.current_layer().items.iter().find_map(|item| match item {
                FromItem::Subquery { query, alias } if alias.eq_ignore_ascii_case(item_key) => {
                    Some(query.root.raw_sql(d.as_ref()))
                }
                _ => None,
            })
        });
        let Some(sql) = sql else {
            return;
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("query.builder_subquery_sql_placeholder").to_string())
                .default_value(sql)
        });
        if let Some(h) = self.builder_ui.as_mut() {
            h.subquery_editor = Some((item_key.to_string(), input, None));
        }
        self.clear_builder_criteria_cache();
        cx.notify();
    }

    pub(crate) fn apply_builder_subquery_sql_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.dialect(cx) else {
            return;
        };
        let Some((key, input, _)) = self
            .builder_ui
            .as_ref()
            .and_then(|h| h.subquery_editor.clone())
        else {
            return;
        };
        let text = input.read(cx).value().to_string();
        match SelectQuery::parse(&text, d.as_ref()) {
            Ok(parsed) => {
                if let Some(s) = self.builder.as_mut()
                    && let Some(ix) = s.item_index_by_key(&key)
                {
                    s.with_current_layer_mut(|layer| {
                        if let Some(FromItem::Subquery { query, .. }) = layer.items.get_mut(ix) {
                            **query = parsed;
                        }
                    });
                }
                if let Some(h) = self.builder_ui.as_mut() {
                    h.subquery_editor = None;
                }
                self.finish_structural_edit(window, cx);
            }
            Err(e) => {
                if let Some(h) = self.builder_ui.as_mut()
                    && let Some(entry) = h.subquery_editor.as_mut()
                {
                    entry.2 = Some(e.to_string());
                }
                cx.notify();
            }
        }
    }

    pub(crate) fn available_field_refs(&self) -> Vec<(String, String)> {
        // Returns (display label, "table.col" value string) for field picker menus.
        let Some(session) = self.builder.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (ix, item) in session.current_layer().items.iter().enumerate() {
            let key = item.effective_name();
            let (fields, _) = session.item_columns(ix);
            for f in fields {
                out.push((format!("{key}.{}", f.name), format!("{key}.{}", f.name)));
            }
        }
        out
    }

    pub(crate) fn render_builder_criteria_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = palette(cx);
        let supports_limit = self.dialect(cx).is_some_and(|d| d.supports_limit_offset());
        let active = self
            .builder_ui
            .as_ref()
            .map(|h| h.active_tab)
            .unwrap_or(BuilderTab::From);

        let tab_defs = [
            (
                BuilderTab::From,
                t!("query.builder_tab_from").to_string(),
                true,
                "builder-tab-from",
            ),
            (
                BuilderTab::Select,
                t!("query.builder_tab_select").to_string(),
                true,
                "builder-tab-select",
            ),
            (
                BuilderTab::Where,
                t!("query.builder_tab_where").to_string(),
                true,
                "builder-tab-where",
            ),
            (
                BuilderTab::Group,
                t!("query.builder_tab_group").to_string(),
                true,
                "builder-tab-group",
            ),
            (
                BuilderTab::Having,
                t!("query.builder_tab_having").to_string(),
                true,
                "builder-tab-having",
            ),
            (
                BuilderTab::Order,
                t!("query.builder_tab_order").to_string(),
                true,
                "builder-tab-order",
            ),
            (
                BuilderTab::Limit,
                t!("query.builder_tab_limit").to_string(),
                supports_limit,
                "builder-tab-limit",
            ),
        ];
        let mut tabs_row = h_flex()
            .h(tokens::builder::TAB_HEIGHT.rems())
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .px_1()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(p.separator);
        for (tab, label, enabled, id) in tab_defs {
            let is_active = active == tab;
            tabs_row = tabs_row.child(
                Button::new(id)
                    .xsmall()
                    .ghost()
                    .flex_none()
                    .disabled(!enabled)
                    .when(is_active, |b| b.bg(p.chrome_active))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_builder_tab(tab, cx))),
            );
        }

        let mut pane = v_flex()
            .size_full()
            .min_w_0()
            .bg(p.control_bg)
            .child(tabs_row);
        if !supports_limit {
            pane = pane.child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(p.label_secondary)
                    .child(t!("query.builder_limit_unsupported").to_string()),
            );
        }

        let body = match active {
            BuilderTab::From => self.render_criteria_from_tab(window, cx),
            BuilderTab::Select => self.render_criteria_select_tab(window, cx),
            BuilderTab::Where => self.render_criteria_condition_tab(false, window, cx),
            BuilderTab::Having => self.render_criteria_condition_tab(true, window, cx),
            BuilderTab::Group => self.render_criteria_group_tab(window, cx),
            BuilderTab::Order => self.render_criteria_order_tab(window, cx),
            BuilderTab::Limit => self.render_criteria_limit_tab(window, cx),
        };
        pane.child(body).into_any_element()
    }

    fn render_criteria_from_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = palette(cx);
        let objects_for_menu = self
            .builder
            .as_ref()
            .map(|s| s.objects.iter().map(|o| o.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default();

        let mut toolbar = h_flex()
            .h(tokens::builder::TAB_HEIGHT.rems())
            .px_1()
            .gap_1()
            .items_center()
            .min_w_0()
            .overflow_hidden();
        toolbar = toolbar
            .child(
                Button::new("builder-from-insert-table")
                    .xsmall()
                    .ghost()
                    .label(t!("query.builder_insert_table").to_string())
                    .on_click({
                        let names = objects_for_menu.clone();
                        cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                            if names.is_empty() {
                                return;
                            }
                            let mut menu = NativeMenu::new();
                            for name in &names {
                                menu = menu.menu(
                                    name.clone(),
                                    Box::new(builder_canvas::BuilderItemAction {
                                        key: name.clone().into(),
                                        verb: "from-add".into(),
                                    }),
                                );
                            }
                            this.focus_for_menu(window, cx);
                            menu.show(ev.position(), window, cx);
                        })
                    }),
            )
            .child(
                Button::new("builder-from-insert-expr")
                    .xsmall()
                    .ghost()
                    .label(t!("query.builder_insert_expr").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(s) = this.builder.as_mut() {
                            s.with_current_layer_mut(|layer| {
                                layer.items.push(FromItem::Expr {
                                    sql: "1".into(),
                                    alias: None,
                                });
                            });
                        }
                        this.finish_structural_edit(window, cx);
                    })),
            )
            .child(
                Button::new("builder-from-insert-subquery")
                    .xsmall()
                    .ghost()
                    .label(t!("query.builder_insert_subquery").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(s) = this.builder.as_mut() {
                            let first_table =
                                s.current_layer().items.iter().find_map(|item| match item {
                                    FromItem::Table(t) => {
                                        let mut t = t.clone();
                                        t.alias = None;
                                        Some(t)
                                    }
                                    _ => None,
                                });
                            let inner = SelectQuery {
                                root: crate::builder::Layer {
                                    items: first_table.into_iter().map(FromItem::Table).collect(),
                                    select: vec![SelectItem::all_columns(None)],
                                    ..crate::builder::Layer::default()
                                },
                            };
                            s.with_current_layer_mut(|layer| {
                                let alias = layer.unique_alias("sub");
                                layer.items.push(FromItem::Subquery {
                                    query: Box::new(inner),
                                    alias,
                                });
                            });
                        }
                        this.finish_structural_edit(window, cx);
                    })),
            );

        let items_snapshot: Vec<(usize, FromItem, String)> = self
            .builder
            .as_ref()
            .map(|s| {
                s.current_layer()
                    .items
                    .iter()
                    .enumerate()
                    .map(|(ix, item)| (ix, item.clone(), item.effective_name()))
                    .collect()
            })
            .unwrap_or_default();
        let joins_snapshot = self
            .builder
            .as_ref()
            .map(|s| s.current_layer().joins.clone())
            .unwrap_or_default();
        let d = self.dialect(cx);
        let sub_editor = self
            .builder_ui
            .as_ref()
            .and_then(|h| h.subquery_editor.clone());

        let mut list = v_flex()
            .id(SharedString::from(format!(
                "builder-crit-list-{}",
                self.active_criteria_list_tag()
            )))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_1()
            .gap_1();
        for (ix, item, key) in items_snapshot {
            let key_ss: SharedString = key.clone().into();
            let mut row = v_flex().w_full().min_w_0().gap_1();
            // Join line belonging to this item as right side.
            for (j_ix, join) in joins_snapshot.iter().enumerate() {
                if join.right.eq_ignore_ascii_case(&key) {
                    let summary = match (&join.condition, &d) {
                        (Some(crate::builder::JoinCondition::On(conds)), Some(d)) => conds
                            .first()
                            .and_then(|c| c.complete_sql(d.as_ref()))
                            .unwrap_or_default(),
                        (Some(crate::builder::JoinCondition::Using(cols)), _) => {
                            format!("USING ({})", cols.join(", "))
                        }
                        _ => String::new(),
                    };
                    row =
                        row.child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "builder-from-joinkind-{ix}"
                                    )))
                                    .xsmall()
                                    .flex_none()
                                    .label(join.kind.sql())
                                    .on_click({
                                        let right = join.right.clone();
                                        cx.listener(
                                            move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                                this.show_builder_join_menu(
                                                    right.clone(),
                                                    ev.position(),
                                                    window,
                                                    cx,
                                                );
                                            },
                                        )
                                    }),
                                )
                                .when(
                                    matches!(join.kind, crate::builder::JoinKind::Custom(_)),
                                    |r| {
                                        let init = match &join.kind {
                                            crate::builder::JoinKind::Custom(s) => s.clone(),
                                            _ => String::new(),
                                        };
                                        let inp = self.criteria_input(
                                            &format!("from_jkind:{j_ix}"),
                                            &init,
                                            &t!("query.builder_custom_operator_placeholder"),
                                            window,
                                            cx,
                                        );
                                        r.child(
                                            div()
                                                .w(tokens::query::PICKER_WIDTH.rems())
                                                .flex_none()
                                                .child(Input::new(&inp).small().bordered(false)),
                                        )
                                    },
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "builder-from-onusing-{ix}"
                                    )))
                                    .xsmall()
                                    .ghost()
                                    .flex_none()
                                    .label("ON/USING")
                                    .on_click({
                                        let right = join.right.clone();
                                        cx.listener(move |this, _, window, cx| {
                                            if let Some(d) = this.dialect(cx)
                                                && let Some(s) = this.builder.as_mut()
                                            {
                                                s.with_current_layer_mut(|layer| {
                                                    layer.toggle_join_on_using(d.as_ref(), &right)
                                                });
                                            }
                                            this.finish_structural_edit(window, cx);
                                        })
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(truncated(("builder-from-on-sum", j_ix), summary)),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "builder-from-deljoin-{ix}"
                                    )))
                                    .xsmall()
                                    .ghost()
                                    .flex_none()
                                    .icon(lucide("x"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(s) = this.builder.as_mut() {
                                            s.with_current_layer_mut(|layer| {
                                                layer.remove_join(j_ix)
                                            });
                                        }
                                        this.finish_structural_edit(window, cx);
                                    })),
                                ),
                        );
                }
            }

            let mut main = h_flex().w_full().min_w_0().items_center().gap_1();
            match &item {
                FromItem::Table(t) => {
                    let table_name = t.name.clone();
                    main = main.child(
                        Button::new(SharedString::from(format!("builder-from-name-{ix}")))
                            .xsmall()
                            .flex_none()
                            .label(table_name)
                            .on_click({
                                let names = objects_for_menu.clone();
                                cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                    if names.is_empty() {
                                        return;
                                    }
                                    let mut menu = NativeMenu::new();
                                    for name in &names {
                                        menu = menu.menu(
                                            name.clone(),
                                            Box::new(BuilderCriteriaMenuAction {
                                                kind: "from-replace".into(),
                                                index: key_ss.clone(),
                                                value: name.clone().into(),
                                            }),
                                        );
                                    }
                                    this.focus_for_menu(window, cx);
                                    menu.show(ev.position(), window, cx);
                                })
                            }),
                    );
                    let alias_init = t.alias.clone().unwrap_or_default();
                    let alias_input = self.criteria_input(
                        &format!("from_alias:{ix}"),
                        &alias_init,
                        &t!("query.builder_alias_column_placeholder"),
                        window,
                        cx,
                    );
                    main = main.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&alias_input).small().bordered(false)),
                    );
                    main = main.child(
                        Button::new(SharedString::from(format!("builder-from-tosub-{ix}")))
                            .xsmall()
                            .ghost()
                            .flex_none()
                            .label(t!("query.builder_to_subquery").to_string())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(s) = this.builder.as_mut() {
                                    s.with_current_layer_mut(|layer| {
                                        layer.convert_to_subquery(ix);
                                    });
                                }
                                this.finish_structural_edit(window, cx);
                            })),
                    );
                }
                FromItem::Expr { sql, alias } => {
                    let expr_input =
                        self.criteria_input(&format!("expr_sql:{ix}"), sql, "SQL", window, cx);
                    main = main.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&expr_input).small().bordered(false)),
                    );
                    let alias_input = self.criteria_input(
                        &format!("from_alias:{ix}"),
                        alias.as_deref().unwrap_or(""),
                        &t!("query.builder_alias_column_placeholder"),
                        window,
                        cx,
                    );
                    main = main.child(
                        div()
                            .w(tokens::query::PICKER_WIDTH.rems())
                            .flex_none()
                            .child(Input::new(&alias_input).small().bordered(false)),
                    );
                }
                FromItem::Subquery { alias, .. } => {
                    let alias_input = self.criteria_input(
                        &format!("from_alias:{ix}"),
                        alias,
                        &t!("query.builder_alias_column_placeholder"),
                        window,
                        cx,
                    );
                    main = main
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&alias_input).small().bordered(false)),
                        )
                        .child(
                            Button::new(SharedString::from(format!("builder-from-enter-{ix}")))
                                .xsmall()
                                .ghost()
                                .flex_none()
                                .label(t!("query.builder_enter_layer").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(s) = this.builder.as_mut() {
                                        s.enter_subquery(ix);
                                    }
                                    if let Some(h) = this.builder_ui.as_mut() {
                                        super::builder_criteria::clear_criteria_input_cache(h);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("builder-from-editsql-{ix}")))
                                .xsmall()
                                .ghost()
                                .flex_none()
                                .label(t!("query.builder_edit_subquery").to_string())
                                .on_click({
                                    let k = key.clone();
                                    cx.listener(move |this, _, window, cx| {
                                        this.begin_builder_subquery_sql_edit(&k, window, cx);
                                    })
                                }),
                        );
                }
            }
            main = main.child(
                Button::new(SharedString::from(format!("builder-from-del-{ix}")))
                    .xsmall()
                    .ghost()
                    .flex_none()
                    .icon(lucide("x"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.remove_builder_items(vec![ix], window, cx);
                        this.clear_builder_criteria_cache();
                    })),
            );
            row = row.child(main);

            if let Some((sub_key, input, err)) = sub_editor.as_ref()
                && sub_key.eq_ignore_ascii_case(&key)
            {
                let mut sub_row = h_flex().w_full().min_w_0().items_center().gap_1().child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(input).small().bordered(false)),
                );
                if let Some(msg) = err {
                    sub_row =
                        sub_row.child(div().text_xs().text_color(p.danger).child(msg.clone()));
                }
                sub_row = sub_row.child(
                    Button::new("builder-subquery-apply")
                        .xsmall()
                        .flex_none()
                        .label(t!("query.builder_subquery_apply").to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_builder_subquery_sql_edit(window, cx)
                        })),
                );
                row = row.child(sub_row);
            }

            list = list.child(row);
        }
        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(toolbar)
            .child(list)
            .into_any_element()
    }

    fn render_criteria_select_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = palette(cx);
        let distinct = self
            .builder
            .as_ref()
            .is_some_and(|s| s.current_layer().distinct);
        let items: Vec<(String, crate::builder::SelectItem)> = self
            .builder
            .as_ref()
            .map(|s| {
                let d = self.dialect(cx);
                s.current_layer()
                    .select
                    .iter()
                    .map(|it| {
                        let label = d
                            .as_ref()
                            .map(|d| it.expr.sql(d.as_ref()))
                            .unwrap_or_else(|| format!("{:?}", it.expr));
                        (label, it.clone())
                    })
                    .collect()
            })
            .unwrap_or_default();

        let this_entity = cx.entity();
        let toolbar = h_flex()
            .h(tokens::builder::TAB_HEIGHT.rems())
            .px_1()
            .gap_2()
            .items_center()
            .min_w_0()
            .overflow_hidden()
            .child(
                Checkbox::new("builder-select-distinct")
                    .label(t!("query.builder_distinct").to_string())
                    .checked(distinct)
                    .on_click(move |_, window, cx| {
                        this_entity.update(cx, |this, cx| {
                            if let Some(s) = this.builder.as_mut() {
                                s.with_current_layer_mut(|layer| layer.distinct = !layer.distinct);
                            }
                            this.finish_structural_edit(window, cx);
                        });
                    }),
            )
            .child(
                Button::new("builder-select-star")
                    .xsmall()
                    .ghost()
                    .label("*")
                    .tooltip(t!("query.builder_add_all_columns_tip").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(s) = this.builder.as_mut() {
                            s.with_current_layer_mut(|layer| {
                                if !layer.select.iter().any(|it| matches!(it.expr, ExprRef::AllColumns(None))) {
                                    layer.select.push(SelectItem::all_columns(None));
                                }
                            });
                        }
                        this.finish_structural_edit(window, cx);
                    })),
            )
            .child(
                Button::new("builder-select-all-fields")
                    .xsmall()
                    .ghost()
                    .label(t!("query.builder_select_all_fields").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(s) = this.builder.as_mut() {
                            s.with_current_layer_mut(|layer| {
                                let keys: Vec<String> = layer.items.iter().map(|i| i.effective_name()).collect();
                                for k in keys {
                                    if !layer.select.iter().any(|it| matches!(&it.expr, ExprRef::AllColumns(Some(t)) if t == &k)) {
                                        layer.select.push(SelectItem::all_columns(Some(k.as_str())));
                                    }
                                }
                            });
                        }
                        this.finish_structural_edit(window, cx);
                    })),
            );

        let mut list = v_flex()
            .id(SharedString::from(format!(
                "builder-crit-list-{}",
                self.active_criteria_list_tag()
            )))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_1()
            .gap_1();
        for (ix, (label, item)) in items.into_iter().enumerate() {
            let agg_label = item
                .aggregate
                .map(|a| a.keyword().to_string())
                .unwrap_or_else(|| t!("query.builder_agg_none").to_string());
            let is_star = matches!(item.expr, ExprRef::AllColumns(_));
            let alias_init = item.alias.clone().unwrap_or_default();
            let alias_input = self.criteria_input(
                &format!("sel_alias:{ix}"),
                &alias_init,
                &t!("query.builder_alias_column_placeholder"),
                window,
                cx,
            );

            let row = h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_1()
                .child(
                    Button::new(SharedString::from(format!("builder-sel-agg-{ix}")))
                        .xsmall()
                        .ghost()
                        .flex_none()
                        .label(agg_label)
                        .on_click(cx.listener(
                            move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                let mut menu = NativeMenu::new().menu(
                                    t!("query.builder_agg_none").to_string(),
                                    Box::new(BuilderCriteriaMenuAction {
                                        kind: "select-agg".into(),
                                        index: ix.to_string().into(),
                                        value: "none".into(),
                                    }),
                                );
                                for agg in Aggregate::ALL {
                                    if is_star && agg != Aggregate::Count {
                                        continue;
                                    }
                                    menu = menu.menu(
                                        agg.keyword(),
                                        Box::new(BuilderCriteriaMenuAction {
                                            kind: "select-agg".into(),
                                            index: ix.to_string().into(),
                                            value: agg.keyword().to_ascii_lowercase().into(),
                                        }),
                                    );
                                }
                                this.focus_for_menu(window, cx);
                                menu.show(ev.position(), window, cx);
                            },
                        )),
                )
                .child(
                    div()
                        .w(tokens::query::PICKER_WIDTH.rems())
                        .flex_none()
                        .child(Input::new(&alias_input).small().bordered(false)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.label)
                        .child(truncated(("builder-sel-label", ix), label)),
                )
                .child(small_icon_button(
                    format!("builder-sel-up-{ix}").into(),
                    "arrow-up",
                    move |this, window, cx| {
                        this.move_criteria_row(CriteriaRowKind::Select, ix, -1, window, cx)
                    },
                    cx,
                ))
                .child(small_icon_button(
                    format!("builder-sel-down-{ix}").into(),
                    "arrow-down",
                    move |this, window, cx| {
                        this.move_criteria_row(CriteriaRowKind::Select, ix, 1, window, cx)
                    },
                    cx,
                ))
                .child(small_icon_button(
                    format!("builder-sel-del-{ix}").into(),
                    "x",
                    move |this, window, cx| {
                        this.remove_criteria_row(CriteriaRowKind::Select, ix, window, cx)
                    },
                    cx,
                ));
            list = list.child(row);
        }
        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(toolbar)
            .child(list)
            .into_any_element()
    }

    pub(crate) fn move_criteria_row(
        &mut self,
        kind: CriteriaRowKind,
        ix: usize,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = self.builder.as_mut() {
            s.with_current_layer_mut(|layer| match kind {
                CriteriaRowKind::Select => {
                    crate::builder::move_in_list(&mut layer.select, ix, delta);
                }
                CriteriaRowKind::Group => {
                    crate::builder::move_in_list(&mut layer.group_by, ix, delta);
                }
                CriteriaRowKind::Order => {
                    crate::builder::move_in_list(&mut layer.order_by, ix, delta);
                }
                CriteriaRowKind::Where => {
                    crate::builder::move_in_list(&mut layer.where_conditions, ix, delta);
                }
                CriteriaRowKind::Having => {
                    crate::builder::move_in_list(&mut layer.having, ix, delta);
                }
            });
            s.with_current_layer_mut(|layer| layer.rebalance_conditions_parens());
        }
        self.finish_structural_edit(window, cx);
    }

    pub(crate) fn remove_criteria_row(
        &mut self,
        kind: CriteriaRowKind,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = self.builder.as_mut() {
            s.with_current_layer_mut(|layer| match kind {
                CriteriaRowKind::Select => {
                    if ix < layer.select.len() {
                        layer.select.remove(ix);
                    }
                }
                CriteriaRowKind::Group => {
                    if ix < layer.group_by.len() {
                        layer.group_by.remove(ix);
                    }
                }
                CriteriaRowKind::Order => {
                    if ix < layer.order_by.len() {
                        layer.order_by.remove(ix);
                    }
                }
                CriteriaRowKind::Where => {
                    if ix < layer.where_conditions.len() {
                        layer.where_conditions.remove(ix);
                    }
                }
                CriteriaRowKind::Having => {
                    if ix < layer.having.len() {
                        layer.having.remove(ix);
                    }
                }
            });
        }
        if let Some(s) = self.builder.as_mut() {
            s.with_current_layer_mut(|layer| layer.rebalance_conditions_parens());
        }
        self.finish_structural_edit(window, cx);
    }
}

pub(crate) fn small_icon_button(
    id: SharedString,
    icon: &'static str,
    listener: impl Fn(&mut QueryEditor, &mut Window, &mut Context<QueryEditor>) + 'static,
    cx: &mut Context<QueryEditor>,
) -> Button {
    Button::new(id)
        .xsmall()
        .ghost()
        .flex_none()
        .icon(lucide(icon))
        .on_click(cx.listener(move |this, _, window, cx| listener(this, window, cx)))
}

pub(crate) fn small_text_button(
    id: impl Into<gpui_kit::ElementId>,
    label: impl Into<SharedString>,
    listener: impl Fn(&mut QueryEditor, &mut Window, &mut Context<QueryEditor>) + 'static,
    cx: &mut Context<QueryEditor>,
) -> Button {
    Button::new(id)
        .xsmall()
        .ghost()
        .flex_none()
        .label(label)
        .on_click(cx.listener(move |this, _, window, cx| listener(this, window, cx)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CriteriaRowKind {
    Select,
    Group,
    Order,
    Where,
    Having,
}
