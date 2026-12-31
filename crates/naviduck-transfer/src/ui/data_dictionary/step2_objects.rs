//! Data Dictionary Step 2: Object Selection & Reordering
//! (`DataDictionaryObjectSelectionModule`, 81-data-dictionary.md §5.2).

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, actions, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::object::Scope;
use naviduck_session::sessions::Sessions;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::dictionary::{
    DictionaryObjectItem, DictionaryObjectKind, DictionaryScopeItem, MoveDir,
    load_scope_candidates, reconcile_objects_with_scopes, reorder_selected_objects,
};

actions!(
    dd_step2,
    [MoveUp, MoveDown, MoveTop, MoveBottom, RemoveItem]
);

#[derive(Clone, Debug)]
pub(crate) struct CandidateGroup {
    pub label: String,
    pub items: Vec<DictionaryObjectItem>,
}

pub(crate) struct Step2ObjectsState {
    pub focus_handle: FocusHandle,
    pub groups: Vec<CandidateGroup>,
    pub selected_objects: Vec<DictionaryObjectItem>,
    pub active_left_key: Option<String>,
    pub selected_right_indices: Vec<usize>,
    pub loading: bool,
    pub load_error: Option<String>,
    pub scope_updated_notice: bool,
    load_gen: u64,
    search_input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl Step2ObjectsState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("transfer.dd.s2_search_placeholder").to_string())
        });
        let subs = vec![cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })];
        Self {
            focus_handle: cx.focus_handle(),
            groups: Vec::new(),
            selected_objects: Vec::new(),
            active_left_key: None,
            selected_right_indices: Vec::new(),
            loading: false,
            load_error: None,
            scope_updated_notice: false,
            load_gen: 0,
            search_input,
            _subs: subs,
        }
    }

    pub fn valid_count(&self) -> usize {
        self.selected_objects
            .iter()
            .filter(|o| !o.missing && !o.conn_missing)
            .count()
    }

    pub fn has_invalid(&self) -> bool {
        self.selected_objects
            .iter()
            .any(|o| o.missing || o.conn_missing)
    }

    pub fn load_for_scopes(
        &mut self,
        scopes: Vec<DictionaryScopeItem>,
        preserve_existing: bool,
        seed_defaults_if_empty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_gen += 1;
        let req_gen = self.load_gen;
        self.loading = true;
        self.load_error = None;
        if preserve_existing {
            let dropped = reconcile_objects_with_scopes(&mut self.selected_objects, &scopes);
            self.scope_updated_notice = dropped > 0;
            self.selected_right_indices
                .retain(|&i| i < self.selected_objects.len());
        } else {
            self.scope_updated_notice = false;
        }

        // Collect concrete scopes and session tasks per connection.
        struct ScopeJob {
            conn_id: String,
            conn_name: String,
            scope: DictionaryScopeItem,
            dialect: Arc<dyn naviduck_sql::dialect::Dialect>,
            task: tokio::task::JoinHandle<naviduck_db::DbResult<Box<dyn naviduck_db::Session>>>,
        }

        let mut jobs = Vec::new();
        {
            let sessions = Sessions::global(cx).read(cx);
            let store = ConnectionStore::global(cx).read(cx);
            for sc in scopes {
                let Some(dialect) = sessions.dialect(&sc.connection_id) else {
                    continue;
                };
                let conn_name = store
                    .get(&sc.connection_id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| sc.connection_name.clone());
                let Some(task) = sessions.new_session(
                    &sc.connection_id,
                    (!sc.database.is_empty()).then_some(sc.database.as_str()),
                ) else {
                    continue;
                };
                jobs.push(ScopeJob {
                    conn_id: sc.connection_id.clone(),
                    conn_name,
                    scope: sc,
                    dialect,
                    task,
                });
            }
        }

        cx.spawn_in(window, async move |this, cx| {
            let result: Result<Vec<CandidateGroup>, String> =
                naviduck_db::runtime::spawn(async move {
                    let mut groups = Vec::new();
                    for job in jobs {
                        match job.task.await {
                            Ok(Ok(mut sess)) => {
                                if let Some(rel) = sess.relational() {
                                    let dbs: Vec<String> = if job.scope.database.is_empty() {
                                        rel.list_databases()
                                            .await
                                            .unwrap_or_default()
                                            .into_iter()
                                            .filter(|d| !job.dialect.is_system_database(d))
                                            .collect()
                                    } else {
                                        vec![job.scope.database.clone()]
                                    };

                                    for db in dbs {
                                        let _ = naviduck_session::sessions::prepare_database(
                                            rel,
                                            job.dialect.as_ref(),
                                            &db,
                                        )
                                        .await;
                                        let target_schemas: Vec<Option<String>> =
                                            if let Some(sc) = &job.scope.schema {
                                                vec![Some(sc.clone())]
                                            } else if job.dialect.features().has_schemas {
                                                let list = rel
                                                    .list_schemas()
                                                    .await
                                                    .unwrap_or_default()
                                                    .into_iter()
                                                    .filter(|s| !job.dialect.is_system_schema(s))
                                                    .map(Some)
                                                    .collect::<Vec<_>>();
                                                if list.is_empty() {
                                                    vec![
                                                        job.dialect
                                                            .default_schema()
                                                            .map(ToOwned::to_owned),
                                                    ]
                                                } else {
                                                    list
                                                }
                                            } else {
                                                vec![None]
                                            };

                                        for sc in target_schemas {
                                            let qscope = Scope::new(
                                                job.conn_id.clone(),
                                                db.clone(),
                                                sc.clone(),
                                            );
                                            let label = match &sc {
                                                Some(s) if !s.is_empty() => {
                                                    format!("{} / {db}.{s}", job.conn_name)
                                                }
                                                _ => format!("{} / {db}", job.conn_name),
                                            };
                                            match load_scope_candidates(
                                                rel,
                                                job.dialect.as_ref(),
                                                &job.conn_id,
                                                &job.conn_name,
                                                &qscope,
                                            )
                                            .await
                                            {
                                                Ok(items) => {
                                                    groups.push(CandidateGroup { label, items });
                                                }
                                                Err(err) => {
                                                    let _ = sess.close().await;
                                                    return Err(err.to_string());
                                                }
                                            }
                                        }
                                    }
                                }
                                let _ = sess.close().await;
                            }
                            Ok(Err(e)) => return Err(e.to_string()),
                            Err(e) => return Err(e.to_string()),
                        }
                    }
                    Ok(groups)
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));

            let _ = this.update_in(cx, |this, _, cx| {
                if this.load_gen != req_gen {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(groups) => {
                        this.groups = groups;
                        this.sync_after_candidates_loaded(seed_defaults_if_empty);
                    }
                    Err(err) => {
                        this.load_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_after_candidates_loaded(&mut self, seed_defaults_if_empty: bool) {
        let mut live_by_key = std::collections::HashMap::new();
        for g in &self.groups {
            for item in &g.items {
                live_by_key.insert(item.identity_key(), item);
            }
        }

        if seed_defaults_if_empty && self.selected_objects.is_empty() {
            for g in &self.groups {
                for item in &g.items {
                    if matches!(
                        item.kind,
                        DictionaryObjectKind::Table
                            | DictionaryObjectKind::View
                            | DictionaryObjectKind::MaterializedView
                    ) {
                        self.selected_objects.push(item.clone());
                    }
                }
            }
            return;
        }

        // Update comments / missing status on existing right-pane selections
        for obj in &mut self.selected_objects {
            if obj.conn_missing {
                continue;
            }
            if let Some(live) = live_by_key.get(&obj.identity_key()) {
                obj.missing = false;
                obj.comment = live.comment.clone();
            } else if !self.groups.is_empty() {
                obj.missing = true;
            }
        }
    }

    fn selected_keys(&self) -> HashSet<String> {
        self.selected_objects
            .iter()
            .map(DictionaryObjectItem::identity_key)
            .collect()
    }

    fn toggle_candidate(&mut self, item: DictionaryObjectItem, cx: &mut Context<Self>) {
        let key = item.identity_key();
        if let Some(pos) = self
            .selected_objects
            .iter()
            .position(|o| o.identity_key() == key)
        {
            self.selected_objects.remove(pos);
            self.selected_right_indices.retain(|&i| i != pos);
            for idx in &mut self.selected_right_indices {
                if *idx > pos {
                    *idx -= 1;
                }
            }
        } else {
            self.selected_objects.push(item);
        }
        cx.notify();
    }

    fn add_candidate(&mut self, item: DictionaryObjectItem, cx: &mut Context<Self>) {
        let key = item.identity_key();
        if !self
            .selected_objects
            .iter()
            .any(|o| o.identity_key() == key)
        {
            self.selected_objects.push(item);
            cx.notify();
        }
    }

    fn visible_candidates(&self, cx: &App) -> Vec<(String, Vec<DictionaryObjectItem>)> {
        let q = self
            .search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        self.groups
            .iter()
            .filter_map(|g| {
                let items: Vec<DictionaryObjectItem> = g
                    .items
                    .iter()
                    .filter(|item| {
                        q.is_empty()
                            || item.name.to_ascii_lowercase().contains(&q)
                            || item.comment.to_ascii_lowercase().contains(&q)
                            || g.label.to_ascii_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect();
                (!items.is_empty()).then_some((g.label.clone(), items))
            })
            .collect()
    }

    pub fn select_all_visible(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_candidates(cx);
        let mut existing = self.selected_keys();
        for (_, items) in visible {
            for item in items {
                let key = item.identity_key();
                if existing.insert(key) {
                    self.selected_objects.push(item);
                }
            }
        }
        cx.notify();
    }

    pub fn deselect_all_visible(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_candidates(cx);
        let visible_keys: HashSet<String> = visible
            .into_iter()
            .flat_map(|(_, items)| items.into_iter().map(|i| i.identity_key()))
            .collect();
        self.selected_objects
            .retain(|o| !visible_keys.contains(&o.identity_key()));
        self.selected_right_indices.clear();
        cx.notify();
    }

    pub fn move_selection(&mut self, dir: MoveDir, cx: &mut Context<Self>) {
        let next = reorder_selected_objects(
            &mut self.selected_objects,
            &self.selected_right_indices,
            dir,
        );
        self.selected_right_indices = next;
        cx.notify();
    }

    pub fn remove_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected_right_indices.is_empty() {
            return;
        }
        let remove_set: HashSet<usize> = self.selected_right_indices.iter().copied().collect();
        let mut idx = 0usize;
        self.selected_objects.retain(|_| {
            let keep = !remove_set.contains(&idx);
            idx += 1;
            keep
        });
        self.selected_right_indices.clear();
        cx.notify();
    }

    pub fn clear_all(&mut self, cx: &mut Context<Self>) {
        self.selected_objects.clear();
        self.selected_right_indices.clear();
        cx.notify();
    }

    pub fn remove_invalid(&mut self, cx: &mut Context<Self>) {
        self.selected_objects
            .retain(|o| !o.missing && !o.conn_missing);
        self.selected_right_indices.clear();
        cx.notify();
    }

    fn on_right_key_down(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let secondary = ev.keystroke.modifiers.secondary(cx);
        if secondary && ev.keystroke.key == "up" {
            self.move_selection(MoveDir::Up, cx);
            cx.stop_propagation();
        } else if secondary && ev.keystroke.key == "down" {
            self.move_selection(MoveDir::Down, cx);
            cx.stop_propagation();
        }
    }

    pub fn kind_label(kind: DictionaryObjectKind) -> String {
        match kind {
            DictionaryObjectKind::Table => t!("transfer.dd.kind_table").to_string(),
            DictionaryObjectKind::View => t!("transfer.dd.kind_view").to_string(),
            DictionaryObjectKind::MaterializedView => t!("transfer.dd.kind_mview").to_string(),
            DictionaryObjectKind::Function => t!("transfer.dd.kind_function").to_string(),
            DictionaryObjectKind::Procedure => t!("transfer.dd.kind_procedure").to_string(),
        }
    }

    fn kind_icon(kind: DictionaryObjectKind) -> &'static str {
        match kind {
            DictionaryObjectKind::Table => "table",
            DictionaryObjectKind::View | DictionaryObjectKind::MaterializedView => "eye",
            DictionaryObjectKind::Function | DictionaryObjectKind::Procedure => "square-function",
        }
    }

    pub fn render_step(
        &self,
        scopes: &[DictionaryScopeItem],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let visible_groups = self.visible_candidates(cx);
        let selected_keys = self.selected_keys();
        let active_left = self.active_left_key.clone();
        let scopes_for_refresh = scopes.to_vec();

        let mut left_rows: Vec<gpui_kit::AnyElement> = Vec::new();
        for (g_ix, (g_label, items)) in visible_groups.iter().enumerate() {
            left_rows.push(
                div()
                    .id(("dd-s2-grp", g_ix))
                    .w_full()
                    .px_2()
                    .py_1()
                    .bg(p.fill_tertiary)
                    .border_b_1()
                    .border_color(p.separator)
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.label_secondary)
                    .child(truncated(("dd-s2-grp-lbl", g_ix), g_label.clone()))
                    .into_any_element(),
            );
            for (i_ix, item) in items.iter().enumerate() {
                let uid = g_ix * 100_000 + i_ix;
                let key = item.identity_key();
                let checked = selected_keys.contains(&key);
                let is_active = active_left.as_deref() == Some(key.as_str());
                let item_toggle = item.clone();
                let item_click = item.clone();
                let item_dbl = item.clone();
                let key_for_click = key.clone();

                left_rows.push(
                    h_flex()
                        .id(("dd-s2-cand", uid))
                        .test_support()
                        .w_full()
                        .h(tokens::list::ROW_HEIGHT.rems())
                        .px_2()
                        .gap_1p5()
                        .items_center()
                        .cursor_pointer()
                        .bg(if is_active {
                            p.row_selected
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .hover(|s| if is_active { s } else { s.bg(p.fill_tertiary) })
                        .child(
                            Checkbox::new(("dd-s2-cand-chk", uid))
                                .checked(checked)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_candidate(item_toggle.clone(), cx);
                                })),
                        )
                        .child(lucide(Self::kind_icon(item.kind)).xsmall())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(tokens::font::SIZE_BODY.rems())
                                .text_color(p.label)
                                .child(truncated(("dd-s2-cand-name", uid), item.name.clone())),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_tertiary)
                                .child(Self::kind_label(item.kind)),
                        )
                        .on_click(cx.listener(move |this, ev: &gpui_kit::ClickEvent, _, cx| {
                            this.active_left_key = Some(key_for_click.clone());
                            if ev.click_count() >= 2 {
                                this.add_candidate(item_dbl.clone(), cx);
                            } else {
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
                let _ = item_click;
            }
        }

        let active_left_item = self.active_left_key.as_ref().and_then(|k| {
            self.groups
                .iter()
                .flat_map(|g| g.items.iter())
                .find(|i| &i.identity_key() == k)
                .cloned()
        });
        let valid_count = self.valid_count();
        let has_invalid = self.has_invalid();
        let right_sel_nonempty = !self.selected_right_indices.is_empty();

        v_flex()
            .size_full()
            .p(tokens::form::MARGIN.rems())
            .gap(tokens::form::ROW_GAP.rems())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_right_key_down))
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.move_selection(MoveDir::Up, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.move_selection(MoveDir::Down, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveTop, _, cx| {
                this.move_selection(MoveDir::Top, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveBottom, _, cx| {
                this.move_selection(MoveDir::Bottom, cx);
            }))
            .on_action(cx.listener(|this, _: &RemoveItem, _, cx| {
                this.remove_selected(cx);
            }))
            .when(self.scope_updated_notice, |col| {
                col.child(Alert::info(
                    "dd-s2-scope-notice",
                    t!("transfer.dd.s2_scope_updated").to_string(),
                ))
            })
            .when_some(self.load_error.clone(), |col, err| {
                col.child(Alert::error("dd-s2-load-err", err))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .gap(tokens::form::MARGIN.rems())
                    .child(
                        // Left: Candidates (50%)
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .gap(tokens::form::LABEL_GAP.rems())
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(tokens::font::SIZE_BODY.rems())
                                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                    .text_color(p.label)
                                                    .child(
                                                        t!("transfer.dd.s2_candidates_title")
                                                            .to_string(),
                                                    ),
                                            )
                                            .when(self.loading, |r| {
                                                r.child(Spinner::new().xsmall()).child(form_note(
                                                    t!("transfer.dd.s2_loading").to_string(),
                                                    cx,
                                                ))
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                Button::new("dd-s2-refresh")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(lucide("refresh-cw"))
                                                    .tooltip(t!("transfer.dd.s2_refresh").to_string())
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.load_for_scopes(
                                                                scopes_for_refresh.clone(),
                                                                true,
                                                                false,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("dd-s2-add-selected")
                                                    .xsmall()
                                                    .outline()
                                                    .disabled(active_left_item.is_none())
                                                    .label(
                                                        t!("transfer.dd.s2_add_selected")
                                                            .to_string(),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            if let Some(item) =
                                                                active_left_item.clone()
                                                            {
                                                                this.add_candidate(item, cx);
                                                            }
                                                        },
                                                    )),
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
                                        div()
                                            .id("dd-s2-left-list")
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_y_scrollbar()
                                            .children(left_rows),
                                    )
                                    // Bottom 32pt bar: Select All + Deselect All + divider + 22pt Search
                                    .child(
                                        h_flex()
                                            .h(tokens::dictionary::OBJECT_SEARCH_BAR_HEIGHT.rems())
                                            .flex_shrink_0()
                                            .w_full()
                                            .px_2()
                                            .gap_1p5()
                                            .items_center()
                                            .border_t_1()
                                            .border_color(p.separator)
                                            .bg(p.fill_tertiary)
                                            .child(
                                                Button::new("dd-s2-select-all")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(lucide("square-check"))
                                                    .tooltip(
                                                        t!("transfer.dd.s2_select_all").to_string(),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.select_all_visible(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("dd-s2-deselect-all")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(lucide("square"))
                                                    .tooltip(
                                                        t!("transfer.dd.s2_deselect_all")
                                                            .to_string(),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.deselect_all_visible(cx);
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .w(tokens::pane::DIVIDER.rems())
                                                    .h(tokens::form::LABEL_HEIGHT.rems())
                                                    .bg(p.separator),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(tokens::dictionary::SEARCH_INPUT_HEIGHT
                                                        .rems())
                                                    .child(
                                                        Input::new(&self.search_input)
                                                            .xsmall()
                                                            .prefix(lucide("search").xsmall())
                                                            .cleanable(true)
                                                            .w_full(),
                                                    ),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        // Right: Ordered Selected Objects (50%)
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .gap(tokens::form::LABEL_GAP.rems())
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(tokens::font::SIZE_BODY.rems())
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(p.label)
                                            .child(truncated(
                                                "dd-s2-right-title",
                                                t!(
                                                    "transfer.dd.s2_count",
                                                    count = self.selected_objects.len()
                                                )
                                                .to_string(),
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .gap_1()
                                            .child(
                                                Button::new("dd-s2-up")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(lucide("arrow-up"))
                                                    .tooltip(t!("transfer.dd.s2_move_up").to_string())
                                                    .disabled(!right_sel_nonempty)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.move_selection(MoveDir::Up, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("dd-s2-down")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(lucide("arrow-down"))
                                                    .tooltip(
                                                        t!("transfer.dd.s2_move_down").to_string(),
                                                    )
                                                    .disabled(!right_sel_nonempty)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.move_selection(MoveDir::Down, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("dd-s2-remove")
                                                    .xsmall()
                                                    .outline()
                                                    .disabled(!right_sel_nonempty)
                                                    .label(t!("transfer.dd.s1_remove").to_string())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.remove_selected(cx);
                                                    })),
                                            )
                                            .when(has_invalid, |r| {
                                                r.child(
                                                    Button::new("dd-s2-remove-invalid")
                                                        .xsmall()
                                                        .danger()
                                                        .label(
                                                            t!("transfer.dd.s2_remove_invalid")
                                                                .to_string(),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.remove_invalid(cx);
                                                        })),
                                                )
                                            })
                                            .child(
                                                Button::new("dd-s2-clear")
                                                    .xsmall()
                                                    .ghost()
                                                    .disabled(self.selected_objects.is_empty())
                                                    .label(t!("transfer.dd.s2_clear").to_string())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.clear_all(cx);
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
                                                    .w(tokens::Pt(28.).rems())
                                                    .child(t!("transfer.dd.s2_col_order").to_string()),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(t!("transfer.dd.s2_col_name").to_string()),
                                            )
                                            .child(
                                                div()
                                                    .w(tokens::Pt(68.).rems())
                                                    .child(t!("transfer.dd.s2_col_type").to_string()),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    t!("transfer.dd.s2_col_scope").to_string(),
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("dd-s2-right-list")
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_y_scrollbar()
                                            .when(valid_count == 0, |col| {
                                                col.child(div().p_2().child(form_note(
                                                    t!("transfer.dd.s2_need_one").to_string(),
                                                    cx,
                                                )))
                                            })
                                            .children(self.selected_objects.iter().enumerate().map(
                                                |(idx, obj)| {
                                                    let is_sel =
                                                        self.selected_right_indices.contains(&idx);
                                                    let is_invalid =
                                                        obj.missing || obj.conn_missing;
                                                    let mut name_text = obj.name.clone();
                                                    if obj.conn_missing {
                                                        name_text.push(' ');
                                                        name_text.push_str(
                                                            &t!("transfer.dd.s2_conn_missing_tag"),
                                                        );
                                                    } else if obj.missing {
                                                        name_text.push(' ');
                                                        name_text.push_str(
                                                            &t!("transfer.dd.s2_missing_tag"),
                                                        );
                                                    }
                                                    let scope_disp = obj.scope_display();
                                                    let row_focus = self.focus_handle.clone();

                                                    h_flex()
                                                        .id(("dd-s2-sel", idx))
                                                        .test_support()
                                                        .w_full()
                                                        .h(tokens::list::ROW_HEIGHT.rems())
                                                        .px_2()
                                                        .gap_2()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .bg(if is_sel {
                                                            p.row_selected
                                                        } else {
                                                            gpui_kit::transparent_black()
                                                        })
                                                        .hover(|s| {
                                                            if is_sel {
                                                                s
                                                            } else {
                                                                s.bg(p.fill_tertiary)
                                                            }
                                                        })
                                                        .text_size(tokens::font::SIZE_BODY.rems())
                                                        .text_color(if is_invalid {
                                                            p.danger
                                                        } else {
                                                            p.label
                                                        })
                                                        .child(
                                                            div()
                                                                .w(tokens::Pt(28.).rems())
                                                                .text_size(
                                                                    tokens::font::SIZE_SMALL.rems(),
                                                                )
                                                                .text_color(p.label_tertiary)
                                                                .child(format!("{}.", idx + 1)),
                                                        )
                                                        .child(
                                                            h_flex()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .gap_1()
                                                                .items_center()
                                                                .child(
                                                                    lucide(Self::kind_icon(
                                                                        obj.kind,
                                                                    ))
                                                                    .xsmall(),
                                                                )
                                                                .child(
                                                                    div().flex_1().min_w_0().child(
                                                                        truncated(
                                                                            ("dd-s2-sel-n", idx),
                                                                            name_text,
                                                                        ),
                                                                    ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(tokens::Pt(68.).rems())
                                                                .text_size(
                                                                    tokens::font::SIZE_SMALL.rems(),
                                                                )
                                                                .text_color(p.label_secondary)
                                                                .child(Self::kind_label(obj.kind)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(
                                                                    tokens::font::SIZE_SMALL.rems(),
                                                                )
                                                                .text_color(p.label_secondary)
                                                                .child(truncated(
                                                                    ("dd-s2-sel-sc", idx),
                                                                    scope_disp,
                                                                )),
                                                        )
                                                        .on_mouse_down(
                                                            MouseButton::Right,
                                                            cx.listener(
                                                                move |this,
                                                                      ev: &MouseDownEvent,
                                                                      window,
                                                                      cx| {
                                                                    cx.stop_propagation();
                                                                    if !this
                                                                        .selected_right_indices
                                                                        .contains(&idx)
                                                                    {
                                                                        this.selected_right_indices =
                                                                            vec![idx];
                                                                    }
                                                                    window.focus(&row_focus, cx);
                                                                    let menu = NativeMenu::new()
                                                                        .menu(
                                                                            t!("transfer.dd.s2_move_up")
                                                                                .to_string(),
                                                                            Box::new(MoveUp),
                                                                        )
                                                                        .menu(
                                                                            t!("transfer.dd.s2_move_down")
                                                                                .to_string(),
                                                                            Box::new(MoveDown),
                                                                        )
                                                                        .menu(
                                                                            t!("transfer.dd.s2_move_top")
                                                                                .to_string(),
                                                                            Box::new(MoveTop),
                                                                        )
                                                                        .menu(
                                                                            t!("transfer.dd.s2_move_bottom")
                                                                                .to_string(),
                                                                            Box::new(MoveBottom),
                                                                        )
                                                                        .separator()
                                                                        .menu(
                                                                            t!("transfer.dd.s1_remove")
                                                                                .to_string(),
                                                                            Box::new(RemoveItem),
                                                                        );
                                                                    menu.show(
                                                                        ev.position,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this,
                                                                  ev: &gpui_kit::ClickEvent,
                                                                  window,
                                                                  cx| {
                                                                window
                                                                    .focus(&this.focus_handle, cx);
                                                                if ev.modifiers().secondary(cx) {
                                                                    if let Some(pos) = this
                                                                        .selected_right_indices
                                                                        .iter()
                                                                        .position(|&i| i == idx)
                                                                    {
                                                                        this.selected_right_indices
                                                                            .remove(pos);
                                                                    } else {
                                                                        this.selected_right_indices
                                                                            .push(idx);
                                                                    }
                                                                } else {
                                                                    this.selected_right_indices =
                                                                        vec![idx];
                                                                }
                                                                cx.notify();
                                                            },
                                                        ))
                                                },
                                            )),
                                    ),
                            ),
                    ),
            )
    }
}
