//! Data Dictionary Step 1: Database / Schema Scope Selection
//! (`DataDictionaryServerSelectionModule`, 81-data-dictionary.md §5.1).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, img,
};
use naviduck_app_state::actions::OpenConnectionId;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::Family;
use naviduck_model::object::Scope;
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::{Sessions, SessionsEvent};
use naviduck_ui::assets::{embedded_image, lucide};
use naviduck_ui::skin::{form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::dictionary::{DictionaryScopeItem, ScopeAddOutcome, add_scope_selection};
use crate::ui::xfer_window::dispatch_in_main_window;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ScopeTreeNode {
    Connection {
        connection_id: String,
    },
    Database {
        connection_id: String,
        database: String,
    },
    Schema {
        connection_id: String,
        database: String,
        schema: String,
    },
}

pub(crate) struct Step1ScopesState {
    pub selected_scopes: Vec<DictionaryScopeItem>,
    pub active_right_index: Option<usize>,
    pub scopes_dirty: bool,
    pub selected_tree_node: Option<ScopeTreeNode>,
    expanded_conns: HashSet<String>,
    expanded_dbs: HashSet<(String, String)>,
    loading_conns: HashSet<String>,
    loading_dbs: HashSet<(String, String)>,
    databases_by_conn: HashMap<String, Vec<String>>,
    schemas_by_db: HashMap<(String, String), Vec<String>>,
    pending_open_conns: HashSet<String>,
    _subs: Vec<Subscription>,
}

impl Step1ScopesState {
    pub fn new(prefill_scope: Option<Scope>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut selected_scopes = Vec::new();
        if let Some(scope) = prefill_scope
            && let Some(conn) = ConnectionStore::global(cx).read(cx).get(&scope.connection)
        {
            let is_rel = DriverRegistry::get(cx, &conn.driver)
                .is_some_and(|d| d.info().family == Family::Relational);
            if is_rel {
                selected_scopes.push(DictionaryScopeItem {
                    connection_id: conn.id.clone(),
                    connection_name: conn.name.clone(),
                    database: scope.database,
                    schema: scope.schema,
                });
            }
        }

        let subs = vec![
            cx.subscribe_in(
                &Sessions::global(cx),
                window,
                |this, _, ev: &SessionsEvent, window, cx| {
                    this.on_session_event(ev, window, cx);
                },
            ),
            cx.observe(&ConnectionStore::global(cx), |_, _, cx| cx.notify()),
        ];

        Self {
            selected_scopes,
            active_right_index: None,
            scopes_dirty: true,
            selected_tree_node: None,
            expanded_conns: HashSet::new(),
            expanded_dbs: HashSet::new(),
            loading_conns: HashSet::new(),
            loading_dbs: HashSet::new(),
            databases_by_conn: HashMap::new(),
            schemas_by_db: HashMap::new(),
            pending_open_conns: HashSet::new(),
            _subs: subs,
        }
    }

    pub fn set_scopes(&mut self, scopes: Vec<DictionaryScopeItem>, cx: &mut Context<Self>) {
        self.selected_scopes = scopes;
        self.active_right_index = (!self.selected_scopes.is_empty()).then_some(0);
        self.scopes_dirty = true;
        cx.notify();
    }

    fn on_session_event(
        &mut self,
        ev: &SessionsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            SessionsEvent::Opened(cid) => {
                if self.pending_open_conns.remove(cid) || self.expanded_conns.contains(cid) {
                    self.load_databases(cid.clone(), window, cx);
                }
                cx.notify();
            }
            SessionsEvent::Closed(cid) | SessionsEvent::Reopening(cid) => {
                self.databases_by_conn.remove(cid);
                self.schemas_by_db.retain(|(c, _), _| c != cid);
                self.loading_conns.remove(cid);
                self.loading_dbs.retain(|(c, _)| c != cid);
                cx.notify();
            }
            _ => {}
        }
    }

    fn toggle_conn(&mut self, cid: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.expanded_conns.insert(cid.clone()) {
            self.expanded_conns.remove(&cid);
            cx.notify();
            return;
        }
        let state = Sessions::global(cx).read(cx).state(&cid);
        if state.is_open() {
            if !self.databases_by_conn.contains_key(&cid) {
                self.load_databases(cid, window, cx);
            }
        } else {
            self.pending_open_conns.insert(cid.clone());
            dispatch_in_main_window(Box::new(OpenConnectionId { id: cid.into() }), cx);
        }
        cx.notify();
    }

    fn toggle_db(&mut self, cid: String, db: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = (cid.clone(), db.clone());
        if !self.expanded_dbs.insert(key.clone()) {
            self.expanded_dbs.remove(&key);
            cx.notify();
            return;
        }
        if !self.schemas_by_db.contains_key(&key) {
            self.load_schemas(cid, db, window, cx);
        }
        cx.notify();
    }

    fn load_databases(&mut self, cid: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialect) = Sessions::global(cx).read(cx).dialect(&cid) else {
            return;
        };
        let Some(task) = Sessions::global(cx).read(cx).new_session(&cid, None) else {
            return;
        };
        self.loading_conns.insert(cid.clone());
        let dialect_bg = Arc::clone(&dialect);
        let cid_bg = cid.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res: Result<Vec<String>, String> = naviduck_db::runtime::spawn(async move {
                match task.await {
                    Ok(Ok(mut sess)) => {
                        let dbs = if let Some(rel) = sess.relational() {
                            rel.list_databases()
                                .await
                                .map(|v| {
                                    v.into_iter()
                                        .filter(|d| !dialect_bg.is_system_database(d))
                                        .collect()
                                })
                                .map_err(|e| e.to_string())
                        } else {
                            Ok(Vec::new())
                        };
                        let _ = sess.close().await;
                        dbs
                    }
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(e) => Err(e.to_string()),
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update_in(cx, |this, _, cx| {
                this.loading_conns.remove(&cid_bg);
                if let Ok(dbs) = res {
                    this.databases_by_conn.insert(cid_bg, dbs);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_schemas(
        &mut self,
        cid: String,
        db: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = Sessions::global(cx).read(cx).dialect(&cid) else {
            return;
        };
        if !dialect.features().has_schemas {
            self.schemas_by_db.insert((cid, db), Vec::new());
            return;
        }
        let Some(task) = Sessions::global(cx).read(cx).new_session(&cid, Some(&db)) else {
            return;
        };
        let key = (cid.clone(), db.clone());
        self.loading_dbs.insert(key.clone());
        let dialect_bg = Arc::clone(&dialect);
        cx.spawn_in(window, async move |this, cx| {
            let res: Result<Vec<String>, String> = naviduck_db::runtime::spawn(async move {
                match task.await {
                    Ok(Ok(mut sess)) => {
                        let out = if let Some(rel) = sess.relational() {
                            let _ = naviduck_session::sessions::prepare_database(
                                rel,
                                dialect_bg.as_ref(),
                                &db,
                            )
                            .await;
                            rel.list_schemas()
                                .await
                                .map(|v| {
                                    v.into_iter()
                                        .filter(|s| !dialect_bg.is_system_schema(s))
                                        .collect()
                                })
                                .map_err(|e| e.to_string())
                        } else {
                            Ok(Vec::new())
                        };
                        let _ = sess.close().await;
                        out
                    }
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(e) => Err(e.to_string()),
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update_in(cx, |this, _, cx| {
                this.loading_dbs.remove(&key);
                if let Ok(schemas) = res {
                    this.schemas_by_db.insert(key, schemas);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn add_node(&mut self, node: &ScopeTreeNode, window: &mut Window, cx: &mut Context<Self>) {
        let store = ConnectionStore::global(cx).read(cx);
        let item = match node {
            ScopeTreeNode::Connection { connection_id } => {
                let conn_name = store
                    .get(connection_id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| connection_id.clone());
                DictionaryScopeItem {
                    connection_id: connection_id.clone(),
                    connection_name: conn_name,
                    database: String::new(),
                    schema: None,
                }
            }
            ScopeTreeNode::Database {
                connection_id,
                database,
            } => {
                let conn_name = store
                    .get(connection_id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| connection_id.clone());
                DictionaryScopeItem {
                    connection_id: connection_id.clone(),
                    connection_name: conn_name,
                    database: database.clone(),
                    schema: None,
                }
            }
            ScopeTreeNode::Schema {
                connection_id,
                database,
                schema,
            } => {
                let conn_name = store
                    .get(connection_id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| connection_id.clone());
                DictionaryScopeItem {
                    connection_id: connection_id.clone(),
                    connection_name: conn_name,
                    database: database.clone(),
                    schema: Some(schema.clone()),
                }
            }
        };
        let _ = store;

        match add_scope_selection(&mut self.selected_scopes, item) {
            ScopeAddOutcome::Added => {
                self.scopes_dirty = true;
                self.active_right_index = Some(self.selected_scopes.len() - 1);
            }
            ScopeAddOutcome::Duplicate => {
                window.push_notification(
                    Notification::info(t!("transfer.dd.s1_toast_dup").to_string()),
                    cx,
                );
            }
            ScopeAddOutcome::CoveredByParent => {
                window.push_notification(
                    Notification::info(t!("transfer.dd.s1_toast_covered").to_string()),
                    cx,
                );
            }
            ScopeAddOutcome::MergedChildren(count) => {
                self.scopes_dirty = true;
                self.active_right_index = Some(self.selected_scopes.len() - 1);
                window.push_notification(
                    Notification::info(
                        t!("transfer.dd.s1_toast_merged", count = count).to_string(),
                    ),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub fn select_all_databases(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let relational_conns: Vec<(String, String, Option<String>)> = {
            let store = ConnectionStore::global(cx).read(cx);
            store
                .connections()
                .iter()
                .filter(|c| {
                    DriverRegistry::get(cx, &c.driver)
                        .is_some_and(|d| d.info().family == Family::Relational)
                })
                .map(|c| (c.id.clone(), c.name.clone(), c.general.database.clone()))
                .collect()
        };

        let mut added_any = false;
        let mut to_load = Vec::new();
        for (cid, cname, default_db) in relational_conns {
            if let Some(dbs) = self.databases_by_conn.get(&cid).cloned() {
                for db in dbs {
                    let item = DictionaryScopeItem {
                        connection_id: cid.clone(),
                        connection_name: cname.clone(),
                        database: db,
                        schema: None,
                    };
                    if matches!(
                        add_scope_selection(&mut self.selected_scopes, item),
                        ScopeAddOutcome::Added | ScopeAddOutcome::MergedChildren(_)
                    ) {
                        added_any = true;
                    }
                }
            } else if Sessions::global(cx).read(cx).state(&cid).is_open() {
                if let Some(db) = default_db.filter(|d| !d.is_empty()) {
                    let item = DictionaryScopeItem {
                        connection_id: cid.clone(),
                        connection_name: cname.clone(),
                        database: db,
                        schema: None,
                    };
                    if matches!(
                        add_scope_selection(&mut self.selected_scopes, item),
                        ScopeAddOutcome::Added | ScopeAddOutcome::MergedChildren(_)
                    ) {
                        added_any = true;
                    }
                }
                to_load.push(cid);
            }
        }
        for cid in to_load {
            self.load_databases(cid, window, cx);
        }
        if added_any {
            self.scopes_dirty = true;
            self.active_right_index = (!self.selected_scopes.is_empty()).then_some(0);
        }
        cx.notify();
    }

    pub fn move_selected_scope(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(idx) = self.active_right_index else {
            return;
        };
        if up && idx > 0 {
            self.selected_scopes.swap(idx, idx - 1);
            self.active_right_index = Some(idx - 1);
            self.scopes_dirty = true;
        } else if !up && idx + 1 < self.selected_scopes.len() {
            self.selected_scopes.swap(idx, idx + 1);
            self.active_right_index = Some(idx + 1);
            self.scopes_dirty = true;
        }
        cx.notify();
    }

    pub fn remove_selected_scope(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.active_right_index else {
            return;
        };
        if idx < self.selected_scopes.len() {
            self.selected_scopes.remove(idx);
            self.scopes_dirty = true;
            self.active_right_index = if self.selected_scopes.is_empty() {
                None
            } else {
                Some(idx.min(self.selected_scopes.len() - 1))
            };
        }
        cx.notify();
    }

    pub fn remove_all_scopes(&mut self, cx: &mut Context<Self>) {
        if !self.selected_scopes.is_empty() {
            self.selected_scopes.clear();
            self.active_right_index = None;
            self.scopes_dirty = true;
            cx.notify();
        }
    }

    pub fn render_step(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let store = ConnectionStore::global(cx).read(cx);
        let sessions = Sessions::global(cx).read(cx);
        let rel_conns: Vec<(String, String, String, Option<String>)> = store
            .connections()
            .iter()
            .filter_map(|c| {
                let drv = DriverRegistry::get(cx, &c.driver)?;
                let info = drv.info();
                (info.family == Family::Relational).then(|| {
                    (
                        c.id.clone(),
                        c.name.clone(),
                        info.icon.to_string(),
                        c.general.database.clone(),
                    )
                })
            })
            .collect();

        let mut tree_rows: Vec<gpui_kit::AnyElement> = Vec::new();
        for (conn_idx, (cid, cname, icon, default_db)) in rel_conns.iter().enumerate() {
            let state = sessions.state(cid);
            let is_open = state.is_open();
            let expanded = self.expanded_conns.contains(cid);
            let loading = self.loading_conns.contains(cid);
            let conn_node = ScopeTreeNode::Connection {
                connection_id: cid.clone(),
            };
            let is_sel = self.selected_tree_node.as_ref() == Some(&conn_node);
            let cid_exp = cid.clone();
            let cid_click = cid.clone();
            let node_dbl = conn_node.clone();

            tree_rows.push(
                h_flex()
                    .id(("dd-s1-conn", conn_idx))
                    .test_support()
                    .w_full()
                    .h(tokens::list::ROW_HEIGHT.rems())
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .cursor_pointer()
                    .rounded_sm()
                    .bg(if is_sel {
                        p.row_selected
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| if is_sel { s } else { s.bg(p.fill_tertiary) })
                    .child(
                        div()
                            .id(("dd-s1-conn-exp", conn_idx))
                            .test_support()
                            .p_0p5()
                            .child(
                                lucide(if expanded {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                })
                                .xsmall(),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.toggle_conn(cid_exp.clone(), window, cx);
                            })),
                    )
                    .child(
                        img(embedded_image(icon.clone())).size(tokens::navigator::ROW_ICON.rems()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .text_color(p.label)
                            .child(truncated(("dd-s1-conn-lbl", conn_idx), cname.clone())),
                    )
                    .when(loading, |r| r.child(Spinner::new().xsmall()))
                    .when(!is_open, |r| {
                        r.child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_tertiary)
                                .child(t!("transfer.dd.s1_closed_badge").to_string()),
                        )
                    })
                    .on_click(
                        cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                            this.selected_tree_node = Some(ScopeTreeNode::Connection {
                                connection_id: cid_click.clone(),
                            });
                            if ev.click_count() >= 2 {
                                this.add_node(&node_dbl, window, cx);
                            } else {
                                cx.notify();
                            }
                        }),
                    )
                    .into_any_element(),
            );

            if expanded && is_open {
                let dialect = sessions.dialect(cid);
                let has_schemas = dialect.as_ref().is_some_and(|d| d.features().has_schemas);
                let dbs = self.databases_by_conn.get(cid).cloned().unwrap_or_else(|| {
                    default_db
                        .as_ref()
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .into_iter()
                        .collect()
                });
                for (db_idx, db) in dbs.into_iter().enumerate() {
                    let db_key = (cid.clone(), db.clone());
                    let db_expanded = self.expanded_dbs.contains(&db_key);
                    let db_loading = self.loading_dbs.contains(&db_key);
                    let db_node = ScopeTreeNode::Database {
                        connection_id: cid.clone(),
                        database: db.clone(),
                    };
                    let db_sel = self.selected_tree_node.as_ref() == Some(&db_node);
                    let cid_db_exp = cid.clone();
                    let db_exp = db.clone();
                    let db_node_click = db_node.clone();
                    let db_node_dbl = db_node.clone();

                    tree_rows.push(
                        h_flex()
                            .id(("dd-s1-db", conn_idx * 1000 + db_idx))
                            .test_support()
                            .w_full()
                            .h(tokens::list::ROW_HEIGHT.rems())
                            .pl(tokens::transfer::TREE_SUB_INDENT.rems())
                            .pr_2()
                            .gap_1p5()
                            .items_center()
                            .cursor_pointer()
                            .rounded_sm()
                            .bg(if db_sel {
                                p.row_selected
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| if db_sel { s } else { s.bg(p.fill_tertiary) })
                            .when(has_schemas, |row| {
                                row.child(
                                    div()
                                        .id(("dd-s1-db-exp", conn_idx * 1000 + db_idx))
                                        .p_0p5()
                                        .child(
                                            lucide(if db_expanded {
                                                "chevron-down"
                                            } else {
                                                "chevron-right"
                                            })
                                            .xsmall(),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.toggle_db(
                                                cid_db_exp.clone(),
                                                db_exp.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .child(lucide("database").xsmall())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_BODY.rems())
                                    .text_color(p.label)
                                    .child(truncated(
                                        ("dd-s1-db-lbl", conn_idx * 1000 + db_idx),
                                        db.clone(),
                                    )),
                            )
                            .when(db_loading, |r| r.child(Spinner::new().xsmall()))
                            .on_click(cx.listener(
                                move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                    this.selected_tree_node = Some(db_node_click.clone());
                                    if ev.click_count() >= 2 {
                                        this.add_node(&db_node_dbl, window, cx);
                                    } else {
                                        cx.notify();
                                    }
                                },
                            ))
                            .into_any_element(),
                    );

                    if has_schemas && db_expanded {
                        let schemas = self.schemas_by_db.get(&db_key).cloned().unwrap_or_default();
                        for (sc_idx, sc) in schemas.into_iter().enumerate() {
                            let sc_node = ScopeTreeNode::Schema {
                                connection_id: cid.clone(),
                                database: db.clone(),
                                schema: sc.clone(),
                            };
                            let sc_sel = self.selected_tree_node.as_ref() == Some(&sc_node);
                            let sc_click = sc_node.clone();
                            let sc_dbl = sc_node.clone();
                            let uid = conn_idx * 100_000 + db_idx * 1000 + sc_idx;
                            tree_rows.push(
                                h_flex()
                                    .id(("dd-s1-sc", uid))
                                    .test_support()
                                    .w_full()
                                    .h(tokens::list::ROW_HEIGHT.rems())
                                    .pl(tokens::Pt(tokens::transfer::TREE_SUB_INDENT.value() * 2.)
                                        .rems())
                                    .pr_2()
                                    .gap_1p5()
                                    .items_center()
                                    .cursor_pointer()
                                    .rounded_sm()
                                    .bg(if sc_sel {
                                        p.row_selected
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| if sc_sel { s } else { s.bg(p.fill_tertiary) })
                                    .child(lucide("layers").xsmall())
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(tokens::font::SIZE_BODY.rems())
                                            .text_color(p.label)
                                            .child(truncated(("dd-s1-sc-lbl", uid), sc.clone())),
                                    )
                                    .on_click(cx.listener(
                                        move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                            this.selected_tree_node = Some(sc_click.clone());
                                            if ev.click_count() >= 2 {
                                                this.add_node(&sc_dbl, window, cx);
                                            } else {
                                                cx.notify();
                                            }
                                        },
                                    ))
                                    .into_any_element(),
                            );
                        }
                    }
                }
            }
        }

        let has_tree_sel = self.selected_tree_node.is_some();
        let has_right_sel = self.active_right_index.is_some();
        let right_idx = self.active_right_index.unwrap_or(0);
        let right_len = self.selected_scopes.len();

        h_flex()
            .size_full()
            .items_stretch()
            .p(tokens::form::MARGIN.rems())
            .gap(tokens::form::MARGIN.rems())
            .child(
                // Left column (46%)
                v_flex()
                    .flex_basis(gpui_kit::relative(0.46))
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(t!("transfer.dd.s1_left_title").to_string()),
                    )
                    .child(
                        div()
                            .id("dd-s1-left-tree")
                            .flex_1()
                            .min_h_0()
                            .border_1()
                            .border_color(p.separator)
                            .rounded_sm()
                            .bg(p.control_bg)
                            .p_1()
                            .overflow_y_scrollbar()
                            .when(tree_rows.is_empty(), |col| {
                                col.child(div().p_3().child(form_note(
                                    t!("transfer.dd.s1_no_relational").to_string(),
                                    cx,
                                )))
                            })
                            .children(tree_rows),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new("dd-s1-select-all-dbs")
                                    .small()
                                    .outline()
                                    .label(t!("transfer.dd.s1_select_all_dbs").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.select_all_databases(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("dd-s1-add")
                                    .small()
                                    .disabled(!has_tree_sel)
                                    .label(t!("transfer.dd.s1_add").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(node) = this.selected_tree_node.clone() {
                                            this.add_node(&node, window, cx);
                                        }
                                    })),
                            ),
                    ),
            )
            .child(
                // Right column (54%)
                v_flex()
                    .flex_basis(gpui_kit::relative(0.54))
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_BODY.rems())
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.label)
                                    .child(t!("transfer.dd.s1_right_title").to_string()),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("dd-s1-up")
                                            .xsmall()
                                            .ghost()
                                            .icon(lucide("arrow-up"))
                                            .disabled(!has_right_sel || right_idx == 0)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.move_selected_scope(true, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("dd-s1-down")
                                            .xsmall()
                                            .ghost()
                                            .icon(lucide("arrow-down"))
                                            .disabled(!has_right_sel || right_idx + 1 >= right_len)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.move_selected_scope(false, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("dd-s1-remove")
                                            .xsmall()
                                            .outline()
                                            .disabled(!has_right_sel)
                                            .label(t!("transfer.dd.s1_remove").to_string())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.remove_selected_scope(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("dd-s1-remove-all")
                                            .xsmall()
                                            .ghost()
                                            .disabled(self.selected_scopes.is_empty())
                                            .label(t!("transfer.dd.s1_remove_all").to_string())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.remove_all_scopes(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .border_1()
                            .border_color(p.separator)
                            .rounded_sm()
                            .bg(p.control_bg)
                            .child(
                                h_flex()
                                    .w_full()
                                    .h(tokens::list::HEADER_HEIGHT.rems())
                                    .px_2()
                                    .gap_2()
                                    .items_center()
                                    .border_b_1()
                                    .border_color(p.separator)
                                    .bg(p.fill_tertiary)
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.label_secondary)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(t!("transfer.dd.s1_col_server").to_string()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(t!("transfer.dd.s1_col_db").to_string()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(t!("transfer.dd.s1_col_schema").to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("dd-s1-right-list")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scrollbar()
                                    .when(self.selected_scopes.is_empty(), |col| {
                                        col.child(div().p_3().child(form_note(
                                            t!("transfer.dd.s1_empty_hint").to_string(),
                                            cx,
                                        )))
                                    })
                                    .children(self.selected_scopes.iter().enumerate().map(
                                        |(idx, item)| {
                                            let active = self.active_right_index == Some(idx);
                                            let db_disp = if item.database.is_empty() {
                                                t!("transfer.dd.s1_all_dbs").to_string()
                                            } else {
                                                item.database.clone()
                                            };
                                            let sc_disp = item
                                                .schema
                                                .clone()
                                                .unwrap_or_else(|| "—".to_string());
                                            h_flex()
                                                .id(("dd-s1-sel-row", idx))
                                                .test_support()
                                                .w_full()
                                                .h(tokens::list::ROW_HEIGHT.rems())
                                                .px_2()
                                                .gap_2()
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if active {
                                                    p.row_selected
                                                } else {
                                                    gpui_kit::transparent_black()
                                                })
                                                .hover(|s| {
                                                    if active { s } else { s.bg(p.fill_tertiary) }
                                                })
                                                .text_size(tokens::font::SIZE_BODY.rems())
                                                .text_color(p.label)
                                                .child(div().flex_1().min_w_0().child(truncated(
                                                    ("dd-s1-sel-srv", idx),
                                                    item.connection_name.clone(),
                                                )))
                                                .child(div().flex_1().min_w_0().child(truncated(
                                                    ("dd-s1-sel-db", idx),
                                                    db_disp,
                                                )))
                                                .child(div().flex_1().min_w_0().child(truncated(
                                                    ("dd-s1-sel-sc", idx),
                                                    sc_disp,
                                                )))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.active_right_index = Some(idx);
                                                    cx.notify();
                                                }))
                                        },
                                    )),
                            ),
                    ),
            )
    }
}
