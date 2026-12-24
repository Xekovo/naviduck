//! Query builder object pane: catalog loading, search, add/drag and retry states (71 §3, §5).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::Family;
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::Sessions;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::Point;
use rust_i18n::t;

use super::QueryEditor;
use crate::builder::{
    FieldInfo, FkInfo, ObjectMeta, TableRef, filter_object_indices, mark_fk_flags,
};

#[derive(Clone)]
pub(crate) struct BuilderObjectDrag {
    pub name: String,
}

impl QueryEditor {
    pub(crate) fn builder_relational_target(&self, cx: &App) -> bool {
        if self.dialect(cx).is_none()
            || self.target.connection.is_none()
            || self.target.database.is_none()
        {
            return false;
        }
        let Some(conn) = self
            .target
            .connection
            .as_ref()
            .and_then(|id| ConnectionStore::global(cx).read(cx).get(id))
        else {
            return false;
        };
        DriverRegistry::get(cx, &conn.driver).is_none_or(|d| d.info().family == Family::Relational)
    }

    fn builder_scope(&self, table_schema: Option<String>) -> Option<Scope> {
        let conn = self.target.connection.clone()?;
        let db = self.target.database.clone()?;
        Some(Scope::new(
            conn,
            db,
            table_schema.or_else(|| self.target.schema.clone()),
        ))
    }

    pub(crate) fn reload_builder_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let relational = self.builder_relational_target(cx);
        let scope = self.builder_scope(None);
        let Some(session) = self.builder.as_mut() else {
            return;
        };
        session.invalidate_catalog();
        session.objects.clear();
        session.catalog_loaded = false;
        session.load_error = None;
        if !relational || scope.is_none() {
            session.loading = false;
            if let Some(h) = self.builder_ui.as_mut() {
                h.tasks.clear();
            }
            cx.notify();
            return;
        }
        let scope = scope.unwrap();
        let generation = session.generation;
        session.loading = true;

        let conn_id = self.target.connection.clone().unwrap_or_default();
        let db = self.target.database.clone().unwrap_or_default();
        let schema_for_rows = self.target.schema.clone();
        let db_for_rows = db.clone();
        let job = Sessions::global(cx)
            .read(cx)
            .run_rel(&conn_id, Some(&db), move |r| {
                let scope = scope.clone();
                let schema_for_rows = schema_for_rows.clone();
                let db_for_rows = db_for_rows.clone();
                Box::pin(async move {
                    let kinds = r.object_kinds();
                    let mut out = Vec::new();
                    if kinds.contains(&ObjectKind::Table) {
                        for o in r.list_objects(&scope, ObjectKind::Table).await? {
                            if !r.dialect().is_system_object(&o.name) {
                                out.push(ObjectMeta::stub(
                                    o.name,
                                    false,
                                    schema_for_rows.clone(),
                                    Some(db_for_rows.clone()),
                                ));
                            }
                        }
                    }
                    if kinds.contains(&ObjectKind::View) {
                        for o in r.list_objects(&scope, ObjectKind::View).await? {
                            if !r.dialect().is_system_object(&o.name) {
                                out.push(ObjectMeta::stub(
                                    o.name,
                                    true,
                                    schema_for_rows.clone(),
                                    Some(db_for_rows.clone()),
                                ));
                            }
                        }
                    }
                    out.sort_by(|a, b| a.name.cmp(&b.name));
                    Ok::<Vec<ObjectMeta>, naviduck_db::DbError>(out)
                })
            });
        let Some(job) = job else {
            if let Some(s) = self.builder.as_mut() {
                s.loading = false;
            }
            cx.notify();
            return;
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            let outcome = match job.await {
                Ok(Ok(list)) => Ok(list),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(session) = this.builder.as_mut() {
                    if session.generation != generation {
                        return;
                    }
                    session.loading = false;
                    match outcome {
                        Ok(list) => {
                            session.objects = list;
                            session.catalog_loaded = true;
                            session.load_error = None;
                            this.ensure_builder_item_details(window, Vec::new(), true, cx);
                            this.sync_builder_canvas(cx);
                        }
                        Err(msg) => {
                            session.load_error = Some(msg);
                        }
                    }
                    cx.notify();
                }
            });
        });
        if let Some(h) = self.builder_ui.as_mut() {
            h.tasks.push(task);
        }
        cx.notify();
    }

    pub(crate) fn ensure_builder_item_details(
        &mut self,
        window: &mut Window,
        auto_fk_keys: Vec<String>,
        force_details: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.builder.as_ref() else {
            return;
        };
        let mut needed: Vec<(String, Option<String>, bool)> = Vec::new();
        for item in &session.current_layer().items {
            let crate::builder::FromItem::Table(t) = item else {
                continue;
            };
            let cached = !force_details
                && session
                    .object_detail(t.schema.as_deref(), &t.name)
                    .is_some_and(|m| m.detail_loaded);
            if !cached
                && !needed
                    .iter()
                    .any(|(n, s, _)| n == &t.name && s == &t.schema)
            {
                let is_view = session
                    .objects
                    .iter()
                    .find(|o| o.name == t.name)
                    .map(|o| o.is_view)
                    .unwrap_or(false);
                needed.push((t.name.clone(), t.schema.clone(), is_view));
            }
        }
        if needed.is_empty() && auto_fk_keys.is_empty() {
            self.sync_builder_canvas(cx);
            return;
        }
        let conn_id = self.target.connection.clone().unwrap_or_default();
        let db = self.target.database.clone().unwrap_or_default();
        let default_schema = self.target.schema.clone();
        let scope_conn = conn_id.clone();
        let scope_db = db.clone();
        let Some(job) = Sessions::global(cx)
            .read(cx)
            .run_rel(&conn_id, Some(&db), move |r| {
                Box::pin(async move {
                    let mut out = Vec::new();
                    for (name, table_schema, is_view) in needed {
                        let scope = Scope::new(
                            scope_conn.clone(),
                            scope_db.clone(),
                            table_schema.clone().or_else(|| default_schema.clone()),
                        );
                        let Ok(cols) = r.table_columns(&scope, &name).await else {
                            // One dropped/unreadable table must not abort refreshing the rest.
                            continue;
                        };
                        let fks = r.foreign_keys(&scope, &name).await.unwrap_or_default();
                        let fks_meta: Vec<FkInfo> = fks
                            .into_iter()
                            .map(|fk| FkInfo {
                                column: fk.column,
                                ref_schema: if fk.schema.is_empty() {
                                    None
                                } else {
                                    Some(fk.schema)
                                },
                                ref_table: fk.table,
                                ref_column: fk.referenced,
                            })
                            .collect();
                        let mut fields: Vec<FieldInfo> = cols
                            .into_iter()
                            .map(|c| FieldInfo {
                                name: c.name,
                                type_name: c.type_name,
                                primary_key: c.primary_key,
                                is_index: false,
                                is_fk: false,
                            })
                            .collect();
                        mark_fk_flags(&mut fields, &fks_meta);
                        out.push(ObjectMeta {
                            name,
                            is_view,
                            schema: table_schema,
                            database: None,
                            columns: fields,
                            foreign_keys: fks_meta,
                            detail_loaded: true,
                        });
                    }
                    Ok::<Vec<ObjectMeta>, naviduck_db::DbError>(out)
                })
            })
        else {
            return;
        };
        let generation = self.builder.as_ref().map(|s| s.generation).unwrap_or(0);
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(d) = this.dialect(cx) else {
                    return;
                };
                let mut applied_auto_fk = 0usize;
                if let Some(session) = this.builder.as_mut() {
                    if session.generation != generation {
                        return;
                    }
                    match result {
                        Ok(Ok(list)) => {
                            for meta in list {
                                session.store_object_detail(meta);
                            }
                            for key in &auto_fk_keys {
                                if let Some(ix) = session.item_index_by_key(key) {
                                    applied_auto_fk +=
                                        session.apply_auto_fk_for_item(d.as_ref(), ix);
                                }
                            }
                        }
                        Ok(Err(e)) => {
                            if let Some(h) = this.builder_ui.as_mut() {
                                h.status_message = Some(e.to_string());
                            }
                        }
                        Err(_) => {}
                    }
                }
                let _ = applied_auto_fk;
                this.commit_builder_session_change(window, cx);
                cx.notify();
            });
        });
        if let Some(h) = self.builder_ui.as_mut() {
            h.tasks.push(task);
        }
    }

    pub fn builder_catalog_loaded(&self) -> bool {
        self.builder
            .as_ref()
            .is_some_and(|s| s.catalog_loaded && !s.loading)
    }

    pub fn add_builder_object(
        &mut self,
        name: &str,
        drop_pos: Option<Point>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.builder.is_none() {
            return false;
        }
        let has_schemas = self.dialect(cx).is_some_and(|d| d.features().has_schemas);
        let schema = if has_schemas {
            self.target.schema.clone()
        } else {
            None
        };
        let table_ref = TableRef {
            database: None,
            schema,
            name: name.to_string(),
            alias: None,
        };
        let Some(session) = self.builder.as_mut() else {
            return false;
        };
        let (index, key) = session.with_current_layer_mut(|layer| layer.add_table(table_ref));
        if let Some(pos) = drop_pos {
            session.set_position(index, pos);
        }
        self.ensure_builder_item_details(window, vec![key], false, cx);
        self.sync_builder_canvas(cx);
        cx.notify();
        true
    }

    pub(crate) fn render_builder_object_pane(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let search = self.builder_ui.as_ref().map(|h| h.search_input.clone());
        let filter_text = search
            .as_ref()
            .map(|s| s.read(cx).value().to_string())
            .unwrap_or_default();

        let mut pane = v_flex().size_full().min_w_0().bg(p.control_bg);
        pane = pane.child(
            h_flex()
                .h(tokens::builder::PANE_HEADER_HEIGHT.rems())
                .px_2()
                .gap_1()
                .items_center()
                .border_b_1()
                .border_color(p.separator)
                .child(div().flex_1().min_w_0().child(truncated(
                    "builder-objects-title",
                    t!("query.builder_objects_title").to_string(),
                )))
                .child(
                    Button::new("builder-objects-refresh")
                        .xsmall()
                        .ghost()
                        .icon(lucide("refresh-cw"))
                        .tooltip(t!("query.builder_refresh").to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reload_builder_catalog(window, cx)
                        })),
                ),
        );

        if let Some(input) = search {
            pane = pane.child(
                div()
                    .w_full()
                    .px_1()
                    .py_1()
                    .border_b_1()
                    .border_color(p.separator)
                    .child(Input::new(&input).small()),
            );
        }

        if !self.builder_relational_target(cx) {
            return pane
                .child(self.builder_info_row(t!("query.builder_select_target").to_string(), cx));
        }
        let Some(session) = self.builder.as_ref() else {
            return pane;
        };
        if session.loading && session.objects.is_empty() {
            return pane.child(self.builder_info_row(t!("query.builder_loading").to_string(), cx));
        }
        if let Some(err) = &session.load_error {
            let msg = err.clone();
            pane = pane.child(
                self.builder_info_row(format!("{}: {}", t!("query.builder_load_failed"), msg), cx),
            );
            pane = pane.child(
                div().px_2().pb_2().child(
                    Button::new("builder-objects-retry")
                        .small()
                        .label(t!("query.builder_retry").to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reload_builder_catalog(window, cx)
                        })),
                ),
            );
            return pane;
        }

        let indices = filter_object_indices(&session.objects, &filter_text);
        if indices.is_empty() {
            return pane
                .child(self.builder_info_row(t!("query.builder_no_objects").to_string(), cx));
        }

        let highlight = self
            .builder_ui
            .as_ref()
            .and_then(|h| h.highlight_object.clone());
        let mut list = v_flex()
            .id("builder-object-list")
            .flex_1()
            .overflow_y_scroll()
            .py_1();
        for orig_ix in indices {
            let Some(obj) = session.objects.get(orig_ix) else {
                continue;
            };
            let name = obj.name.clone();
            let click_name = name.clone();
            let is_view = obj.is_view;
            let icon_name = if is_view { "eye" } else { "table" };
            let mut icon = lucide(icon_name).size(tokens::navigator::ROW_ICON.rems());
            if let Some(color) = tokens::icon_color(icon_name, cx) {
                icon = icon.text_color(color);
            }
            let highlighted = highlight.as_deref() == Some(name.as_str());
            list = list.child(
                h_flex()
                    .id(("builder-object", orig_ix))
                    .h(tokens::navigator::ROW_HEIGHT.rems())
                    .px_2()
                    .gap_1()
                    .items_center()
                    .min_w_0()
                    .when(highlighted, |d| d.bg(p.row_selected))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        if ev.click_count() == 2 {
                            this.add_builder_object(&click_name, None, window, cx);
                        }
                    }))
                    .on_drag(BuilderObjectDrag { name: name.clone() }, |d, _, _, cx| {
                        cx.new(|_| super::builder_canvas::BuilderDragLabel(d.name.clone().into()))
                    })
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(truncated(("builder-object-name", orig_ix), name.clone())),
                    ),
            );
        }
        pane.child(list)
    }

    fn builder_info_row(&self, text: String, cx: &App) -> impl IntoElement {
        div()
            .w_full()
            .p_2()
            .min_w_0()
            .text_sm()
            .text_color(palette(cx).label_secondary)
            .child(truncated("builder-object-info", text))
    }
}
