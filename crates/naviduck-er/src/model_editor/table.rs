//! Physical model table editor (Fields, Indexes, Foreign Keys, Checks) backed by
//! `naviduck_schema::table_design`.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};
use naviduck_schema::table_design::{
    ColumnProperty, DesignColumn, DesignEntry, EntryKind, column_properties, edit_column,
    parse_entry,
};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::FormRow;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::document::model::{ModelingMethod, TableRole};
use crate::workspace_store::WorkspaceStore;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TablePage {
    Fields,
    Indexes,
    ForeignKeys,
    Checks,
}

fn is_simple_identifier(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
}

pub(super) struct TableEditor {
    store: Entity<WorkspaceStore>,
    model_id: Uuid,
    table_id: Uuid,
    dialect: Option<Arc<dyn Dialect>>,
    page: TablePage,
    name_input: Entity<InputState>,
    comment_input: Entity<InputState>,
    role_select: Option<Entity<SelectState<Vec<SharedString>>>>,
    roles_available: Vec<TableRole>,
    selected_col: Option<usize>,
    col_name: Entity<InputState>,
    col_type: Entity<InputState>,
    col_length: Entity<InputState>,
    col_scale: Entity<InputState>,
    col_comment: Entity<InputState>,
    selected_entry: Option<usize>,
    entry_name: Entity<InputState>,
    entry_fields: Entity<InputState>,
    entry_ref_table: Entity<InputState>,
    entry_ref_fields: Entity<InputState>,
    entry_expr: Entity<InputState>,
    syncing: bool,
    _subs: Vec<Subscription>,
}

impl TableEditor {
    pub fn new(
        store: Entity<WorkspaceStore>,
        model_id: Uuid,
        table_id: Uuid,
        dialect: Option<Arc<dyn Dialect>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tbl_name, tbl_comment, tbl_role, method, has_col) = {
            let st = store.read(cx);
            let m = st.doc.model(model_id);
            let method = m
                .and_then(|m| m.kind.method())
                .unwrap_or(ModelingMethod::Relational);
            let tbl = m.and_then(|m| m.find_table(table_id)).map(|(_, _, t)| t);
            (
                tbl.map(|t| t.design.name.clone()).unwrap_or_default(),
                tbl.map(|t| t.design.comment.clone()).unwrap_or_default(),
                tbl.map(|t| t.role).unwrap_or(TableRole::Normal),
                method,
                tbl.is_some_and(|t| !t.design.columns.is_empty()),
            )
        };

        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(tbl_name));
        let comment_input = cx.new(|cx| InputState::new(window, cx).default_value(tbl_comment));
        let roles_available = if method == ModelingMethod::Relational {
            Vec::new()
        } else {
            TableRole::for_method(method).to_vec()
        };
        let role_select =
            if !roles_available.is_empty() {
                let labels: Vec<SharedString> = roles_available
                    .iter()
                    .map(|r| super::role_label(*r).into())
                    .collect();
                let ix = roles_available
                    .iter()
                    .position(|&r| r == tbl_role)
                    .unwrap_or(0);
                Some(cx.new(|cx| {
                    SelectState::new(labels, Some(IndexPath::default().row(ix)), window, cx)
                }))
            } else {
                None
            };

        let col_name = cx.new(|cx| InputState::new(window, cx));
        let col_type = cx.new(|cx| InputState::new(window, cx));
        let col_length = cx.new(|cx| InputState::new(window, cx));
        let col_scale = cx.new(|cx| InputState::new(window, cx));
        let col_comment = cx.new(|cx| InputState::new(window, cx));

        let entry_name = cx.new(|cx| InputState::new(window, cx));
        let entry_fields = cx.new(|cx| InputState::new(window, cx));
        let entry_ref_table = cx.new(|cx| InputState::new(window, cx));
        let entry_ref_fields = cx.new(|cx| InputState::new(window, cx));
        let entry_expr = cx.new(|cx| InputState::new(window, cx));

        let mut subs = Vec::new();
        subs.push(cx.subscribe(
            &name_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if this.syncing || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let val = input.read(cx).value().to_string();
                this.mutate_table(cx, |tbl| {
                    if tbl.design.name != val {
                        tbl.design.name = val;
                        true
                    } else {
                        false
                    }
                });
            },
        ));
        subs.push(cx.subscribe(
            &comment_input,
            |this: &mut Self, input, ev: &InputEvent, cx| {
                if this.syncing || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let val = input.read(cx).value().to_string();
                this.mutate_table(cx, |tbl| {
                    if tbl.design.comment != val {
                        tbl.design.comment = val;
                        true
                    } else {
                        false
                    }
                });
            },
        ));
        if let Some(sel) = &role_select {
            subs.push(
                cx.subscribe(sel, |this: &mut Self, state, ev: &SelectEvent<_>, cx| {
                    if let SelectEvent::Confirm(_) = ev
                        && let Some(ix) = state.read(cx).selected_index(cx)
                        && let Some(&role) = this.roles_available.get(ix.row)
                    {
                        this.mutate_table(cx, |tbl| {
                            if tbl.role != role {
                                tbl.role = role;
                                true
                            } else {
                                false
                            }
                        });
                    }
                }),
            );
        }

        for (prop, field) in [
            (None, &col_name),
            (Some(ColumnProperty::Type), &col_type),
            (Some(ColumnProperty::Length), &col_length),
            (Some(ColumnProperty::Scale), &col_scale),
            (Some(ColumnProperty::Comment), &col_comment),
        ] {
            subs.push(
                cx.subscribe(field, move |this: &mut Self, input, ev: &InputEvent, cx| {
                    if this.syncing || !matches!(ev, InputEvent::Change) {
                        return;
                    }
                    let Some(col_ix) = this.selected_col else {
                        return;
                    };
                    let val = input.read(cx).value().to_string();
                    let dialect = this.dialect.clone();
                    this.mutate_table(cx, |tbl| {
                        let Some(col) = tbl.design.columns.get_mut(col_ix) else {
                            return false;
                        };
                        match prop {
                            None => {
                                if col.name != val {
                                    col.name = val;
                                    true
                                } else {
                                    false
                                }
                            }
                            Some(ColumnProperty::Comment) => {
                                if col.comment != val {
                                    col.comment = val;
                                    true
                                } else {
                                    false
                                }
                            }
                            Some(p) => {
                                if let Some(d) = dialect.as_deref()
                                    && let Ok(next_def) = edit_column(&col.definition, p, &val, d)
                                {
                                    col.definition = next_def;
                                    return true;
                                }
                                false
                            }
                        }
                    });
                }),
            );
        }

        for field in [
            &entry_name,
            &entry_fields,
            &entry_ref_table,
            &entry_ref_fields,
            &entry_expr,
        ] {
            subs.push(
                cx.subscribe(field, |this: &mut Self, _, ev: &InputEvent, cx| {
                    if !this.syncing && matches!(ev, InputEvent::Change) {
                        this.commit_selected_entry(cx);
                    }
                }),
            );
        }

        let mut editor = Self {
            store,
            model_id,
            table_id,
            dialect,
            page: TablePage::Fields,
            name_input,
            comment_input,
            role_select,
            roles_available,
            selected_col: has_col.then_some(0),
            col_name,
            col_type,
            col_length,
            col_scale,
            col_comment,
            selected_entry: None,
            entry_name,
            entry_fields,
            entry_ref_table,
            entry_ref_fields,
            entry_expr,
            syncing: false,
            _subs: subs,
        };
        editor.sync_column_inputs(window, cx);
        editor
    }

    fn mutate_table(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::document::model::ModelTable) -> bool,
    ) {
        let mid = self.model_id;
        let tid = self.table_id;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                doc.model_mut(mid)
                    .and_then(|m| m.find_table_mut(tid))
                    .is_some_and(f)
            });
        });
    }

    fn sync_column_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        let col = self.selected_col.and_then(|ix| {
            self.store
                .read(cx)
                .doc
                .model(self.model_id)
                .and_then(|m| m.find_table(self.table_id))
                .and_then(|(_, _, t)| t.design.columns.get(ix))
                .cloned()
        });
        let (name, ty, len, scale, comment) = if let Some(c) = col {
            let props = self
                .dialect
                .as_deref()
                .map(|d| column_properties(&c.definition, d))
                .unwrap_or_default();
            (
                c.name,
                if props.data_type.is_empty() {
                    c.definition
                } else {
                    props.data_type
                },
                props.length,
                props.scale,
                c.comment,
            )
        } else {
            (
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            )
        };
        self.col_name
            .update(cx, |s, cx| s.set_value(name, window, cx));
        self.col_type
            .update(cx, |s, cx| s.set_value(ty, window, cx));
        self.col_length
            .update(cx, |s, cx| s.set_value(len, window, cx));
        self.col_scale
            .update(cx, |s, cx| s.set_value(scale, window, cx));
        self.col_comment
            .update(cx, |s, cx| s.set_value(comment, window, cx));
        self.syncing = false;
    }

    fn add_field(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let default_ty = self
            .dialect
            .as_deref()
            .map(|d| d.added_column_type())
            .unwrap_or("VARCHAR(255)")
            .to_string();
        let mut new_ix = 0;
        self.mutate_table(cx, |tbl| {
            let next_id = tbl.design.columns.iter().map(|c| c.id).max().unwrap_or(0) + 1;
            let mut n = tbl.design.columns.len() + 1;
            let mut name = format!("col_{n}");
            while tbl
                .design
                .columns
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(&name))
            {
                n += 1;
                name = format!("col_{n}");
            }
            let col = DesignColumn::new(next_id, name, default_ty);
            let pos = at
                .unwrap_or(tbl.design.columns.len())
                .min(tbl.design.columns.len());
            tbl.design.columns.insert(pos, col);
            new_ix = pos;
            true
        });
        self.selected_col = Some(new_ix);
        self.sync_column_inputs(window, cx);
        cx.notify();
    }

    fn delete_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_col else {
            return;
        };
        let mut next_len = 0;
        self.mutate_table(cx, |tbl| {
            if ix >= tbl.design.columns.len() {
                return false;
            }
            tbl.design.columns.remove(ix);
            next_len = tbl.design.columns.len();
            true
        });
        self.selected_col = if next_len == 0 {
            None
        } else {
            Some(ix.min(next_len - 1))
        };
        self.sync_column_inputs(window, cx);
        cx.notify();
    }

    fn move_field(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_col else {
            return;
        };
        let mut moved_to = None;
        self.mutate_table(cx, |tbl| {
            let target = ix as isize + delta;
            if target < 0 || target as usize >= tbl.design.columns.len() {
                return false;
            }
            tbl.design.columns.swap(ix, target as usize);
            moved_to = Some(target as usize);
            true
        });
        if let Some(next) = moved_to {
            self.selected_col = Some(next);
            self.sync_column_inputs(window, cx);
            cx.notify();
        }
    }

    fn toggle_column_pk(&mut self, col_ix: usize, cx: &mut Context<Self>) {
        let dialect = self.dialect.clone();
        self.mutate_table(cx, |tbl| {
            let Some(col) = tbl.design.columns.get(col_ix) else {
                return false;
            };
            let col_name = col.name.clone();
            let mut pk_cols: Vec<String> = Vec::new();
            let mut pk_pos = None;
            if let Some(d) = dialect.as_deref() {
                for (i, c) in tbl.design.constraints.iter().enumerate() {
                    if let Some(entry) = parse_entry(c, d)
                        && entry.kind == EntryKind::Primary
                    {
                        pk_pos = Some(i);
                        pk_cols = entry
                            .fields
                            .split(',')
                            .map(|s| s.trim().trim_matches('"').trim_matches('`').to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        break;
                    }
                }
            }
            if let Some(pos) = pk_cols
                .iter()
                .position(|c| c.eq_ignore_ascii_case(&col_name))
            {
                pk_cols.remove(pos);
            } else {
                pk_cols.push(col_name);
            }
            let clause =
                (!pk_cols.is_empty()).then(|| format!("PRIMARY KEY ({})", pk_cols.join(", ")));
            match (pk_pos, clause) {
                (Some(i), Some(c)) => tbl.design.constraints[i] = c,
                (Some(i), None) => {
                    tbl.design.constraints.remove(i);
                }
                (None, Some(c)) => tbl.design.constraints.insert(0, c),
                (None, None) => {}
            }
            true
        });
        cx.notify();
    }

    fn is_column_pk(&self, col_name: &str, constraints: &[String]) -> bool {
        let Some(d) = self.dialect.as_deref() else {
            return false;
        };
        constraints.iter().any(|c| {
            parse_entry(c, d).is_some_and(|e| {
                e.kind == EntryKind::Primary
                    && e.fields.split(',').any(|f| {
                        f.trim()
                            .trim_matches('"')
                            .trim_matches('`')
                            .eq_ignore_ascii_case(col_name)
                    })
            })
        })
    }

    fn entries_for_page(&self, cx: &App) -> Vec<(bool, usize, String, Option<DesignEntry>)> {
        let Some(d) = self.dialect.as_deref() else {
            return Vec::new();
        };
        let st = self.store.read(cx);
        let Some((_, _, tbl)) = st
            .doc
            .model(self.model_id)
            .and_then(|m| m.find_table(self.table_id))
        else {
            return Vec::new();
        };
        tbl.design
            .constraints
            .iter()
            .enumerate()
            .map(|(ix, s)| (false, ix, s.clone(), parse_entry(s, d)))
            .chain(
                tbl.design
                    .indexes
                    .iter()
                    .enumerate()
                    .map(|(ix, s)| (true, ix, s.clone(), parse_entry(s, d))),
            )
            .filter(|(_, _, _, e)| match self.page {
                TablePage::Indexes => e
                    .as_ref()
                    .is_some_and(|e| matches!(e.kind, EntryKind::Index | EntryKind::Unique)),
                TablePage::ForeignKeys => {
                    e.as_ref().is_some_and(|e| e.kind == EntryKind::ForeignKey)
                }
                TablePage::Checks => e.as_ref().is_some_and(|e| e.kind == EntryKind::Check),
                TablePage::Fields => false,
            })
            .collect()
    }

    fn sync_entry_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        let entries = self.entries_for_page(cx);
        let entry = self
            .selected_entry
            .and_then(|ix| entries.get(ix))
            .and_then(|(_, _, _, e)| e.as_ref());
        let (name, fields, ref_tbl, ref_flds, expr) = match entry {
            Some(e) => (
                e.name.clone(),
                e.fields.clone(),
                e.reference_table.clone(),
                e.reference_fields.clone(),
                e.expression.clone(),
            ),
            None => Default::default(),
        };
        self.entry_name
            .update(cx, |s, cx| s.set_value(name, window, cx));
        self.entry_fields
            .update(cx, |s, cx| s.set_value(fields, window, cx));
        self.entry_ref_table
            .update(cx, |s, cx| s.set_value(ref_tbl, window, cx));
        self.entry_ref_fields
            .update(cx, |s, cx| s.set_value(ref_flds, window, cx));
        self.entry_expr
            .update(cx, |s, cx| s.set_value(expr, window, cx));
        self.syncing = false;
    }

    fn add_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.dialect.clone() else {
            return;
        };
        let page = self.page;
        let (first_col, table_name, other_tbl) = {
            let st = self.store.read(cx);
            let m = st.doc.model(self.model_id);
            let tbl = m
                .and_then(|m| m.find_table(self.table_id))
                .map(|(_, _, t)| t);
            let first_col = tbl
                .and_then(|t| t.design.columns.first())
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "id".into());
            let table_name = tbl.map(|t| t.design.name.clone()).unwrap_or_default();
            let other_tbl = m
                .and_then(|m| {
                    m.databases
                        .iter()
                        .flat_map(|db| db.schemas.iter())
                        .flat_map(|sc| sc.tables.iter())
                        .find(|t| t.id != self.table_id)
                })
                .map(|t| t.design.name.clone())
                .unwrap_or_else(|| table_name.clone());
            (first_col, table_name, other_tbl)
        };
        let scope = naviduck_model::object::Scope::new("", "", None);
        let mut entry = match page {
            TablePage::Indexes => DesignEntry::new(EntryKind::Index),
            TablePage::ForeignKeys => DesignEntry::new(EntryKind::ForeignKey),
            TablePage::Checks => DesignEntry::new(EntryKind::Check),
            TablePage::Fields => return,
        };
        match page {
            TablePage::Indexes => {
                entry.name = format!("idx_{table_name}_{first_col}");
                entry.fields = first_col;
            }
            TablePage::ForeignKeys => {
                entry.name = format!("fk_{table_name}_{first_col}");
                entry.fields = first_col.clone();
                entry.reference_table = other_tbl;
                entry.reference_fields = first_col;
            }
            TablePage::Checks => {
                entry.name = format!("chk_{table_name}");
                entry.expression = format!("{first_col} IS NOT NULL");
            }
            TablePage::Fields => {}
        }
        let standalone = d.features().standalone_indexes && page == TablePage::Indexes;
        if let Ok(sql) = entry.sql(d.as_ref(), &scope, &table_name, standalone) {
            self.mutate_table(cx, |tbl| {
                if standalone {
                    tbl.design.indexes.push(sql);
                } else {
                    tbl.design.constraints.push(sql);
                }
                true
            });
            let count = self.entries_for_page(cx).len();
            self.selected_entry = count.checked_sub(1);
            self.sync_entry_inputs(window, cx);
            cx.notify();
        }
    }

    fn delete_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selected_entry else {
            return;
        };
        let entries = self.entries_for_page(cx);
        let Some(&(is_index, raw_ix, _, _)) = entries.get(sel) else {
            return;
        };
        self.mutate_table(cx, |tbl| {
            if is_index && raw_ix < tbl.design.indexes.len() {
                tbl.design.indexes.remove(raw_ix);
                true
            } else if !is_index && raw_ix < tbl.design.constraints.len() {
                tbl.design.constraints.remove(raw_ix);
                true
            } else {
                false
            }
        });
        let count = self.entries_for_page(cx).len();
        self.selected_entry = if count == 0 {
            None
        } else {
            Some(sel.min(count - 1))
        };
        self.sync_entry_inputs(window, cx);
        cx.notify();
    }

    fn commit_selected_entry(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.dialect.clone() else {
            return;
        };
        let Some(sel) = self.selected_entry else {
            return;
        };
        let entries = self.entries_for_page(cx);
        let Some((is_index, raw_ix, _, Some(mut entry))) = entries.get(sel).cloned() else {
            return;
        };
        entry.name = self.entry_name.read(cx).value().trim().to_string();
        entry.fields = self.entry_fields.read(cx).value().trim().to_string();
        entry.reference_table = self.entry_ref_table.read(cx).value().trim().to_string();
        entry.reference_fields = self.entry_ref_fields.read(cx).value().trim().to_string();
        entry.expression = self.entry_expr.read(cx).value().trim().to_string();
        let table_name = self.name_input.read(cx).value().trim().to_string();
        let scope = naviduck_model::object::Scope::new("", "", None);
        if let Ok(sql) = entry.sql(d.as_ref(), &scope, &table_name, is_index) {
            self.mutate_table(cx, |tbl| {
                if is_index && raw_ix < tbl.design.indexes.len() {
                    tbl.design.indexes[raw_ix] = sql;
                    true
                } else if !is_index && raw_ix < tbl.design.constraints.len() {
                    tbl.design.constraints[raw_ix] = sql;
                    true
                } else {
                    false
                }
            });
        }
    }
}

impl Render for TableEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let tbl = self
            .store
            .read(cx)
            .doc
            .model(self.model_id)
            .and_then(|m| m.find_table(self.table_id))
            .map(|(_, _, t)| t.clone());
        let Some(tbl) = tbl else {
            return div().into_any_element();
        };
        let ident_warning = !tbl.design.name.is_empty() && !is_simple_identifier(&tbl.design.name);
        let entries = self.entries_for_page(cx);

        v_flex()
            .size_full()
            .p_3()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("er.model.table_name").to_string(),
                                Input::new(&self.name_input).small().w_full().min_w_0(),
                            )
                            .hug_label(),
                        ),
                    )
                    .when_some(self.role_select.as_ref(), |row, sel| {
                        row.child(
                            div().w(tokens::form::POPUP_WIDTH_SHORT.rems()).child(
                                FormRow::new(
                                    t!("er.model.table_role").to_string(),
                                    Select::new(sel).small().w_full(),
                                )
                                .hug_label(),
                            ),
                        )
                    }),
            )
            .when(ident_warning, |col| {
                col.child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.icon_orange)
                        .child(lucide("triangle-alert").size(tokens::font::SIZE_SMALL.rems()))
                        .child(t!("er.model.identifier_warning").to_string()),
                )
            })
            .child(
                FormRow::new(
                    t!("er.model.table_comment").to_string(),
                    Input::new(&self.comment_input).small().w_full().min_w_0(),
                )
                .hug_label(),
            )
            .child(
                TabBar::new("er-table-pages")
                    .small()
                    .selected_index(match self.page {
                        TablePage::Fields => 0,
                        TablePage::Indexes => 1,
                        TablePage::ForeignKeys => 2,
                        TablePage::Checks => 3,
                    })
                    .on_click(cx.listener(|this, ix: &usize, window, cx| {
                        this.page = match ix {
                            1 => TablePage::Indexes,
                            2 => TablePage::ForeignKeys,
                            3 => TablePage::Checks,
                            _ => TablePage::Fields,
                        };
                        this.selected_entry = None;
                        this.sync_entry_inputs(window, cx);
                        cx.notify();
                    }))
                    .child(Tab::new().label(t!("er.model.fields").to_string()))
                    .child(Tab::new().label(t!("er.model.indexes").to_string()))
                    .child(Tab::new().label(t!("er.model.foreign_keys").to_string()))
                    .child(Tab::new().label(t!("er.model.checks").to_string())),
            )
            .when(self.page == TablePage::Fields, |col| {
                let has_sel = self.selected_col.is_some();
                col.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    Button::new("er-tbl-add-field")
                                        .small()
                                        .icon(lucide("plus"))
                                        .label(t!("er.model.add_field").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_field(None, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("er-tbl-insert-field")
                                        .ghost()
                                        .small()
                                        .disabled(!has_sel)
                                        .label(t!("er.model.insert_field").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_field(this.selected_col, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("er-tbl-del-field")
                                        .ghost()
                                        .small()
                                        .disabled(!has_sel)
                                        .icon(lucide("trash"))
                                        .label(t!("er.model.delete_field").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.delete_field(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("er-tbl-up-field")
                                        .ghost()
                                        .small()
                                        .disabled(!has_sel)
                                        .icon(lucide("arrow-up"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.move_field(-1, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("er-tbl-down-field")
                                        .ghost()
                                        .small()
                                        .disabled(!has_sel)
                                        .icon(lucide("arrow-down"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.move_field(1, window, cx);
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
                                            div().w(tokens::designer::FLAG_WIDTH.rems()).child(
                                                t!("er.model.col_field_not_null").to_string(),
                                            ),
                                        )
                                        .child(
                                            div()
                                                .w(tokens::designer::FLAG_WIDTH.rems())
                                                .child(t!("er.model.col_field_pk").to_string()),
                                        )
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                t!("er.model.col_field_comment").to_string(),
                                            ),
                                        ),
                                )
                                .children(tbl.design.columns.iter().enumerate().map(|(ix, c)| {
                                    let is_sel = self.selected_col == Some(ix);
                                    let props = self
                                        .dialect
                                        .as_deref()
                                        .map(|d| column_properties(&c.definition, d))
                                        .unwrap_or_default();
                                    let is_pk = self.is_column_pk(&c.name, &tbl.design.constraints);
                                    h_flex()
                                        .id(SharedString::from(format!("er-tbl-col-{ix}")))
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
                                            this.selected_col = Some(ix);
                                            this.sync_column_inputs(window, cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .w(tokens::designer::NAME_WIDTH.rems())
                                                .child(c.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .w(tokens::designer::TYPE_WIDTH.rems())
                                                .child(c.definition.clone()),
                                        )
                                        .child(
                                            div().w(tokens::designer::FLAG_WIDTH.rems()).child(
                                                Checkbox::new(SharedString::from(format!(
                                                    "er-col-nn-{ix}"
                                                )))
                                                .checked(props.not_null)
                                                .on_click(cx.listener(
                                                    move |this, checked: &bool, _, cx| {
                                                        let val = if *checked { "1" } else { "0" };
                                                        let d = this.dialect.clone();
                                                        this.mutate_table(cx, |tbl| {
                                                            if let (Some(col), Some(d)) = (
                                                                tbl.design.columns.get_mut(ix),
                                                                d.as_deref(),
                                                            ) && let Ok(next) = edit_column(
                                                                &col.definition,
                                                                ColumnProperty::NotNull,
                                                                val,
                                                                d,
                                                            ) {
                                                                col.definition = next;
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
                                                Checkbox::new(SharedString::from(format!(
                                                    "er-col-pk-{ix}"
                                                )))
                                                .checked(is_pk)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_column_pk(ix, cx);
                                                })),
                                            ),
                                        )
                                        .child(div().flex_1().min_w_0().child(c.comment.clone()))
                                })),
                        )
                        .when(has_sel, |col| {
                            col.child(
                                v_flex()
                                    .p_2()
                                    .gap_2()
                                    .border_1()
                                    .border_color(p.separator)
                                    .rounded_sm()
                                    .bg(p.window_bg)
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    FormRow::new(
                                                        t!("er.model.col_field_name").to_string(),
                                                        Input::new(&self.col_name)
                                                            .small()
                                                            .w_full()
                                                            .min_w_0(),
                                                    )
                                                    .hug_label(),
                                                ),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    FormRow::new(
                                                        t!("er.model.col_field_type").to_string(),
                                                        Input::new(&self.col_type)
                                                            .small()
                                                            .w_full()
                                                            .min_w_0(),
                                                    )
                                                    .hug_label(),
                                                ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .w(tokens::designer::ARG_WIDTH.rems() * 2.0)
                                                    .child(
                                                        FormRow::new(
                                                            t!("er.model.col_field_length")
                                                                .to_string(),
                                                            Input::new(&self.col_length)
                                                                .small()
                                                                .w_full(),
                                                        )
                                                        .hug_label(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w(tokens::designer::ARG_WIDTH.rems() * 2.0)
                                                    .child(
                                                        FormRow::new(
                                                            t!("er.model.col_field_scale")
                                                                .to_string(),
                                                            Input::new(&self.col_scale)
                                                                .small()
                                                                .w_full(),
                                                        )
                                                        .hug_label(),
                                                    ),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    FormRow::new(
                                                        t!("er.model.col_field_comment")
                                                            .to_string(),
                                                        Input::new(&self.col_comment)
                                                            .small()
                                                            .w_full()
                                                            .min_w_0(),
                                                    )
                                                    .hug_label(),
                                                ),
                                            ),
                                    ),
                            )
                        }),
                )
            })
            .when(self.page != TablePage::Fields, |col| {
                let has_entry = self.selected_entry.is_some();
                col.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    Button::new("er-tbl-add-entry")
                                        .small()
                                        .icon(lucide("plus"))
                                        .label(match self.page {
                                            TablePage::Indexes => {
                                                t!("er.model.add_index").to_string()
                                            }
                                            TablePage::ForeignKeys => {
                                                t!("er.model.add_fk").to_string()
                                            }
                                            _ => t!("er.model.add_check").to_string(),
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_entry(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("er-tbl-del-entry")
                                        .ghost()
                                        .small()
                                        .disabled(!has_entry)
                                        .icon(lucide("trash"))
                                        .label(t!("er.model.delete_object").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.delete_entry(window, cx);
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
                                .children(entries.iter().enumerate().map(
                                    |(ix, (_, _, sql, _))| {
                                        let is_sel = self.selected_entry == Some(ix);
                                        h_flex()
                                            .id(SharedString::from(format!("er-tbl-entry-{ix}")))
                                            .h(tokens::designer::ROW_HEIGHT.rems())
                                            .px_2()
                                            .items_center()
                                            .bg(if is_sel { p.row_selected } else { p.control_bg })
                                            .border_b_1()
                                            .border_color(p.separator)
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.selected_entry = Some(ix);
                                                this.sync_entry_inputs(window, cx);
                                                cx.notify();
                                            }))
                                            .child(sql.clone())
                                    },
                                )),
                        )
                        .when(has_entry, |col| {
                            col.child(
                                v_flex()
                                    .p_2()
                                    .gap_2()
                                    .border_1()
                                    .border_color(p.separator)
                                    .rounded_sm()
                                    .bg(p.window_bg)
                                    .child(
                                        FormRow::new(
                                            t!("er.workspace.prop_name").to_string(),
                                            Input::new(&self.entry_name).small().w_full().min_w_0(),
                                        )
                                        .hug_label(),
                                    )
                                    .when(self.page != TablePage::Checks, |f| {
                                        f.child(
                                            FormRow::new(
                                                t!("er.model.fk_fields").to_string(),
                                                Input::new(&self.entry_fields)
                                                    .small()
                                                    .w_full()
                                                    .min_w_0(),
                                            )
                                            .hug_label(),
                                        )
                                    })
                                    .when(self.page == TablePage::ForeignKeys, |f| {
                                        f.child(
                                            FormRow::new(
                                                t!("er.model.fk_ref_table").to_string(),
                                                Input::new(&self.entry_ref_table)
                                                    .small()
                                                    .w_full()
                                                    .min_w_0(),
                                            )
                                            .hug_label(),
                                        )
                                        .child(
                                            FormRow::new(
                                                t!("er.model.fk_ref_fields").to_string(),
                                                Input::new(&self.entry_ref_fields)
                                                    .small()
                                                    .w_full()
                                                    .min_w_0(),
                                            )
                                            .hug_label(),
                                        )
                                    })
                                    .when(self.page == TablePage::Checks, |f| {
                                        f.child(
                                            FormRow::new(
                                                t!("er.model.expression").to_string(),
                                                Input::new(&self.entry_expr)
                                                    .small()
                                                    .w_full()
                                                    .min_w_0(),
                                            )
                                            .hug_label(),
                                        )
                                    }),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}
