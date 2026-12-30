//! Structure Synchronization Step 2: Comparison Result Tree (`Source Object` / `Operation` /
//! `Target Object`), Grouping Switch (`Operation` / `ObjectType`), Read-Only `sub_items`,
//! `DDL Comparison` Side-by-Side Diff, and `Deployment Script` Preview (`80-data-transfer-sync.md` §7.4).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, actions, div,
};
use naviduck_app_state::actions::OpenQueryDraft;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{StructureCompareOptions, StructureDeployOptions};
use naviduck_schema::schema_diff::{SchemaDiffItem, SchemaDiffOp, SchemaItemKind, SchemaSubOp};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::data_sync::MAX_QUERY_EDITOR_STMTS;
use crate::pipeline::deploy::{DeployStatement, compose_script_text};
use crate::pipeline::structure_sync::{StructureDeployPlan, build_structure_deploy_plan};
use crate::ui::ddl_diff_view::render_ddl_diff_view;
use crate::ui::script_edit_dialog::open_script_edit_dialog;
use crate::ui::structure_sync::options_dialogs::open_structure_deploy_options_dialog;
use crate::ui::xfer_window::dispatch_in_main_window;

actions!(
    ss_step2,
    [SelectAllObjects, DeselectAllObjects, SelectModifiedAndNew]
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupByMode {
    Operation = 0,
    ObjectType = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step2LowerTab {
    DdlComparison = 0,
    DeploymentScript = 1,
}

type OnDeployOptsChanged = Arc<dyn Fn(StructureDeployOptions, &mut App)>;

pub(crate) struct Step2CompareState {
    pub focus_handle: FocusHandle,
    pub items: Vec<SchemaDiffItem>,
    pub group_by: GroupByMode,
    pub lower_tab: Step2LowerTab,
    pub active_item_key: Option<String>,
    pub collapsed_groups: HashSet<String>,
    pub expanded_items: HashSet<String>,
    pub deploy_plan: Option<StructureDeployPlan>,
    pub target_scope: Option<Scope>,
    pub target_dialect: Option<Arc<dyn Dialect>>,
    pub target_driver: String,
    pub target_version: String,
    pub compare_options: StructureCompareOptions,
    pub deploy_options: StructureDeployOptions,
    pub on_deploy_opts_changed: Option<OnDeployOptsChanged>,
    script_editor: Entity<EditorState>,
}

impl Step2CompareState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let script_editor = cx.new(|cx| EditorState::new(window, cx).language("sql"));
        script_editor.update(cx, |s, cx| s.set_readonly(true, cx));
        Self {
            focus_handle: cx.focus_handle(),
            items: Vec::new(),
            group_by: GroupByMode::Operation,
            lower_tab: Step2LowerTab::DdlComparison,
            active_item_key: None,
            collapsed_groups: HashSet::from([group_op_key(SchemaDiffOp::Same)]),
            expanded_items: HashSet::new(),
            deploy_plan: None,
            target_scope: None,
            target_dialect: None,
            target_driver: String::new(),
            target_version: String::new(),
            compare_options: StructureCompareOptions::default(),
            deploy_options: StructureDeployOptions::default(),
            on_deploy_opts_changed: None,
            script_editor,
        }
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.items.clear();
        self.active_item_key = None;
        self.expanded_items.clear();
        self.deploy_plan = None;
        self.script_editor
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_results(
        &mut self,
        items: Vec<SchemaDiffItem>,
        target_scope: Scope,
        target_dialect: Arc<dyn Dialect>,
        target_driver: String,
        target_version: String,
        compare_options: StructureCompareOptions,
        deploy_options: StructureDeployOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.items = items;
        self.target_scope = Some(target_scope);
        self.target_dialect = Some(target_dialect);
        self.target_driver = target_driver;
        self.target_version = target_version;
        self.compare_options = compare_options;
        self.deploy_options = deploy_options;
        self.collapsed_groups = HashSet::from([group_op_key(SchemaDiffOp::Same)]);
        self.expanded_items.clear();
        self.active_item_key = self
            .items
            .iter()
            .find(|it| it.op != SchemaDiffOp::Same)
            .or_else(|| self.items.first())
            .map(|it| it.key.clone());
        self.rebuild_plan(window, cx);
    }

    pub fn set_group_by(&mut self, mode: GroupByMode, cx: &mut Context<Self>) {
        self.group_by = mode;
        if mode == GroupByMode::Operation {
            self.collapsed_groups
                .insert(group_op_key(SchemaDiffOp::Same));
        } else {
            self.collapsed_groups.clear();
        }
        cx.notify();
    }

    pub fn set_item_selected(
        &mut self,
        key: &str,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.items.iter_mut().find(|it| it.key == key) else {
            return;
        };
        if !item.selectable || item.op == SchemaDiffOp::Same {
            return;
        }
        item.selected = selected;
        let was_customized = self
            .deploy_plan
            .as_ref()
            .is_some_and(|p| p.script_customized);
        self.rebuild_plan(window, cx);
        if was_customized {
            window.push_notification(
                gpui_kit::component::notification::Notification::info(
                    t!("transfer.xfer.ss.script_reset_on_selection").to_string(),
                ),
                cx,
            );
        }
    }

    pub fn select_all_selectable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for item in &mut self.items {
            if item.selectable && item.op != SchemaDiffOp::Same {
                item.selected = true;
            }
        }
        self.rebuild_plan(window, cx);
    }

    pub fn deselect_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for item in &mut self.items {
            item.selected = false;
        }
        self.rebuild_plan(window, cx);
    }

    pub fn select_modified_and_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for item in &mut self.items {
            item.selected =
                item.selectable && matches!(item.op, SchemaDiffOp::Create | SchemaDiffOp::Modify);
        }
        self.rebuild_plan(window, cx);
    }

    pub fn apply_edited_statements(
        &mut self,
        statements: Vec<DeployStatement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(plan) = self.deploy_plan.as_mut() {
            plan.statements = statements;
            plan.script_customized = true;
            let text = compose_script_text(&plan.statements);
            self.script_editor
                .update(cx, |s, cx| s.set_value(text, window, cx));
        }
        cx.notify();
    }

    pub fn has_any_selected(&self) -> bool {
        self.items
            .iter()
            .any(|it| it.selected && it.selectable && it.op != SchemaDiffOp::Same)
    }

    fn rebuild_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(scope), Some(dialect)) = (self.target_scope.clone(), self.target_dialect.clone())
        else {
            self.deploy_plan = None;
            return;
        };
        let plan = build_structure_deploy_plan(
            &self.items,
            dialect,
            scope,
            self.target_driver.clone(),
            self.target_version.clone(),
            self.compare_options.clone(),
        );
        let text = compose_script_text(&plan.statements);
        self.script_editor
            .update(cx, |s, cx| s.set_value(text, window, cx));
        self.deploy_plan = Some(plan);
        cx.notify();
    }

    fn grouped_indices(&self) -> Vec<(String, String, Vec<usize>)> {
        match self.group_by {
            GroupByMode::Operation => {
                let order = [
                    SchemaDiffOp::Create,
                    SchemaDiffOp::Modify,
                    SchemaDiffOp::Delete,
                    SchemaDiffOp::Same,
                ];
                order
                    .into_iter()
                    .filter_map(|op| {
                        let mut idxs: Vec<usize> = self
                            .items
                            .iter()
                            .enumerate()
                            .filter_map(|(i, it)| (it.op == op).then_some(i))
                            .collect();
                        if idxs.is_empty() {
                            return None;
                        }
                        idxs.sort_by(|&a, &b| {
                            self.items[a]
                                .kind
                                .group_order()
                                .cmp(&self.items[b].kind.group_order())
                                .then_with(|| self.items[a].name.cmp(&self.items[b].name))
                        });
                        Some((group_op_key(op), op_group_title(op), idxs))
                    })
                    .collect()
            }
            GroupByMode::ObjectType => {
                let mut by_kind: BTreeMap<usize, (SchemaItemKind, Vec<usize>)> = BTreeMap::new();
                for (i, it) in self.items.iter().enumerate() {
                    by_kind
                        .entry(it.kind.group_order())
                        .or_insert_with(|| (it.kind, Vec::new()))
                        .1
                        .push(i);
                }
                by_kind
                    .into_values()
                    .map(|(kind, mut idxs)| {
                        idxs.sort_by(|&a, &b| self.items[a].name.cmp(&self.items[b].name));
                        (
                            format!("kind:{}", kind.key_prefix()),
                            kind_label(kind),
                            idxs,
                        )
                    })
                    .collect()
            }
        }
    }

    fn show_tree_context_menu(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Right {
            return;
        }
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        let menu = NativeMenu::new()
            .menu(
                t!("transfer.xfer.deploy.select_all").to_string(),
                Box::new(SelectAllObjects),
            )
            .menu(
                t!("transfer.xfer.deploy.deselect_all").to_string(),
                Box::new(DeselectAllObjects),
            )
            .menu(
                t!("transfer.xfer.ss.menu_select_changes").to_string(),
                Box::new(SelectModifiedAndNew),
            );
        menu.show(event.position, window, cx);
    }
}

impl Render for Step2CompareState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let groups = self.grouped_indices();
        let active_item = self
            .active_item_key
            .as_deref()
            .and_then(|k| self.items.iter().find(|it| it.key == k));
        let script_empty = self
            .deploy_plan
            .as_ref()
            .is_none_or(|pl| pl.statements.is_empty());
        let selected_count = self
            .items
            .iter()
            .filter(|it| it.selected && it.selectable && it.op != SchemaDiffOp::Same)
            .count();

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectAllObjects, window, cx| {
                this.select_all_selectable(window, cx);
            }))
            .on_action(cx.listener(|this, _: &DeselectAllObjects, window, cx| {
                this.deselect_all(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectModifiedAndNew, window, cx| {
                this.select_modified_and_new(window, cx);
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .bg(p.window_bg)
                    .capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        this.show_tree_context_menu(ev, window, cx);
                    }))
                    .child(
                        h_flex()
                            .h(tokens::list::HEADER_HEIGHT.rems())
                            .flex_shrink_0()
                            .w_full()
                            .px(tokens::form::ROW_GAP.rems())
                            .gap(tokens::form::ROW_GAP.rems())
                            .items_center()
                            .bg(p.fill_tertiary)
                            .border_b_1()
                            .border_color(p.separator)
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(p.label_secondary)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(truncated(
                                        "ss-tree-hdr-src",
                                        t!("transfer.xfer.ss.col_source_object").to_string(),
                                    )),
                            )
                            .child(
                                div()
                                    .w(tokens::form::LABEL_COLUMN.rems() * 0.9)
                                    .flex_shrink_0()
                                    .text_center()
                                    .child(t!("transfer.xfer.ss.col_operation").to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(truncated(
                                        "ss-tree-hdr-dst",
                                        t!("transfer.xfer.ss.col_target_object").to_string(),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("ss-tree-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scrollbar()
                            .children(groups.into_iter().flat_map(|(gkey, gtitle, idxs)| {
                                let collapsed = self.collapsed_groups.contains(&gkey);
                                let count = idxs.len();
                                let gkey_toggle = gkey.clone();
                                let mut rows = Vec::new();
                                rows.push(
                                    h_flex()
                                        .id(SharedString::from(format!("ss-grp-{gkey}")))
                                        .h(tokens::list::ROW_HEIGHT.rems())
                                        .w_full()
                                        .px(tokens::form::ROW_GAP.rems())
                                        .gap(tokens::form::LABEL_GAP.rems())
                                        .items_center()
                                        .bg(p.fill_tertiary)
                                        .border_b_1()
                                        .border_color(p.separator)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.collapsed_groups.remove(&gkey_toggle) {
                                                this.collapsed_groups.insert(gkey_toggle.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide(if collapsed {
                                                "chevron-right"
                                            } else {
                                                "chevron-down"
                                            })
                                            .xsmall(),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                .text_color(p.label)
                                                .child(truncated(
                                                    SharedString::from(format!("ss-grp-lbl-{gkey}")),
                                                    format!("{gtitle} ({count})"),
                                                )),
                                        )
                                        .test_support()
                                        .into_any_element(),
                                );

                                if !collapsed {
                                    for idx in idxs {
                                        let item = &self.items[idx];
                                        let item_key = item.key.clone();
                                        let is_active =
                                            self.active_item_key.as_deref() == Some(&item_key);
                                        let is_expanded = self.expanded_items.contains(&item_key);
                                        let has_subs = !item.sub_items.is_empty();
                                        let row_bg = if is_active {
                                            p.row_selected
                                        } else {
                                            p.window_bg
                                        };
                                        let (left_text, right_text) = match item.op {
                                            SchemaDiffOp::Create => {
                                                (item.name.clone(), "-".to_string())
                                            }
                                            SchemaDiffOp::Delete => {
                                                ("-".to_string(), item.name.clone())
                                            }
                                            SchemaDiffOp::Modify | SchemaDiffOp::Same => {
                                                (item.name.clone(), item.name.clone())
                                            }
                                        };
                                        let op_color = match item.op {
                                            SchemaDiffOp::Create => p.success,
                                            SchemaDiffOp::Modify => p.icon_orange,
                                            SchemaDiffOp::Delete => p.danger,
                                            SchemaDiffOp::Same => p.label_secondary,
                                        };
                                        let key_for_chk = item_key.clone();
                                        let key_for_sel = item_key.clone();
                                        let key_for_exp = item_key.clone();

                                        rows.push(
                                            h_flex()
                                                .id(SharedString::from(format!("ss-row-{}", item_key)))
                                                .h(tokens::list::ROW_HEIGHT.rems())
                                                .w_full()
                                                .px(tokens::form::ROW_GAP.rems())
                                                .gap(tokens::form::ROW_GAP.rems())
                                                .items_center()
                                                .bg(row_bg)
                                                .border_b_1()
                                                .border_color(p.separator)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.active_item_key = Some(key_for_sel.clone());
                                                    cx.notify();
                                                }))
                                                .child(
                                                    h_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap_1()
                                                        .items_center()
                                                        .child(
                                                            Checkbox::new(SharedString::from(format!(
                                                                "ss-chk-{}",
                                                                item_key
                                                            )))
                                                            .checked(item.selected)
                                                            .disabled(
                                                                !item.selectable
                                                                    || item.op == SchemaDiffOp::Same,
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, v: &bool, window, cx| {
                                                                    this.set_item_selected(
                                                                        &key_for_chk,
                                                                        *v,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                        .when(has_subs, |r| {
                                                            r.child(
                                                                Button::new(SharedString::from(format!(
                                                                    "ss-exp-{}",
                                                                    item_key
                                                                )))
                                                                .xsmall()
                                                                .ghost()
                                                                .icon(lucide(if is_expanded {
                                                                    "chevron-down"
                                                                } else {
                                                                    "chevron-right"
                                                                }))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        if !this
                                                                            .expanded_items
                                                                            .remove(&key_for_exp)
                                                                        {
                                                                            this.expanded_items.insert(
                                                                                key_for_exp.clone(),
                                                                            );
                                                                        }
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                            )
                                                        })
                                                        .child(lucide(kind_icon(item.kind)).xsmall())
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                                .text_color(if item.op == SchemaDiffOp::Delete {
                                                                    p.label_secondary
                                                                } else {
                                                                    p.label
                                                                })
                                                                .child(truncated(
                                                                    SharedString::from(format!(
                                                                        "ss-l-{}",
                                                                        item_key
                                                                    )),
                                                                    left_text,
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .w(tokens::form::LABEL_COLUMN.rems() * 0.9)
                                                        .flex_shrink_0()
                                                        .justify_center()
                                                        .items_center()
                                                        .gap_1()
                                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                                        .text_color(op_color)
                                                        .when(item.parse_error.is_some(), |r| {
                                                            r.child(lucide("triangle-alert").xsmall())
                                                        })
                                                        .child(op_short_label(item.op)),
                                                )
                                                .child(
                                                    h_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap_1()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                                .text_color(if item.op == SchemaDiffOp::Create {
                                                                    p.label_secondary
                                                                } else {
                                                                    p.label
                                                                })
                                                                .child(truncated(
                                                                    SharedString::from(format!(
                                                                        "ss-r-{}",
                                                                        item_key
                                                                    )),
                                                                    right_text,
                                                                )),
                                                        )
                                                        .when_some(
                                                            item.parse_error
                                                                .clone()
                                                                .or_else(|| item.warning.clone()),
                                                            |r, msg| {
                                                                r.child(
                                                                    div()
                                                                        .text_size(
                                                                            tokens::font::SIZE_SMALL
                                                                                .rems(),
                                                                        )
                                                                        .text_color(p.danger)
                                                                        .child(truncated(
                                                                            SharedString::from(
                                                                                format!(
                                                                                    "ss-err-{}",
                                                                                    item_key
                                                                                ),
                                                                            ),
                                                                            msg,
                                                                        )),
                                                                )
                                                            },
                                                        ),
                                                )
                                                .test_support()
                                                .into_any_element(),
                                        );

                                        if is_expanded {
                                            for (s_ix, sub) in item.sub_items.iter().enumerate() {
                                                let sub_op_txt = match sub.op {
                                                    SchemaSubOp::Added => {
                                                        t!("transfer.xfer.ss.sub_added").to_string()
                                                    }
                                                    SchemaSubOp::Removed => {
                                                        t!("transfer.xfer.ss.sub_removed").to_string()
                                                    }
                                                    SchemaSubOp::Changed => {
                                                        t!("transfer.xfer.ss.sub_changed").to_string()
                                                    }
                                                };
                                                let sub_color = match sub.op {
                                                    SchemaSubOp::Added => p.success,
                                                    SchemaSubOp::Removed => p.danger,
                                                    SchemaSubOp::Changed => p.icon_orange,
                                                };
                                                rows.push(
                                                    h_flex()
                                                        .id(SharedString::from(format!(
                                                            "ss-sub-{}-{}",
                                                            item_key, s_ix
                                                        )))
                                                        .h(tokens::list::ROW_HEIGHT.rems())
                                                        .w_full()
                                                        .pl(tokens::transfer::TREE_SUB_INDENT.rems()
                                                            * 2.0)
                                                        .pr(tokens::form::ROW_GAP.rems())
                                                        .gap(tokens::form::ROW_GAP.rems())
                                                        .items_center()
                                                        .bg(p.fill_tertiary)
                                                        .border_b_1()
                                                        .border_color(p.separator)
                                                        .tooltip(|window, cx| {
                                                            gpui_kit::component::tooltip::Tooltip::new(
                                                                t!("transfer.xfer.ss.sub_unit_tip")
                                                                    .to_string(),
                                                            )
                                                            .build(window, cx)
                                                        })
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(
                                                                    tokens::font::SIZE_SMALL.rems(),
                                                                )
                                                                .text_color(p.label)
                                                                .child(truncated(
                                                                    SharedString::from(format!(
                                                                        "ss-sub-lbl-{}-{}",
                                                                        item_key, s_ix
                                                                    )),
                                                                    sub.label.clone(),
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(tokens::form::LABEL_COLUMN.rems()
                                                                    * 0.9)
                                                                .flex_shrink_0()
                                                                .text_center()
                                                                .text_size(
                                                                    tokens::font::SIZE_SMALL.rems(),
                                                                )
                                                                .text_color(sub_color)
                                                                .child(sub_op_txt),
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
                                                                    SharedString::from(format!(
                                                                        "ss-sub-det-{}-{}",
                                                                        item_key, s_ix
                                                                    )),
                                                                    format!(
                                                                        "{} → {}",
                                                                        sub.target_detail,
                                                                        sub.source_detail
                                                                    ),
                                                                )),
                                                        )
                                                        .into_any_element(),
                                                );
                                            }
                                        }
                                    }
                                }
                                rows
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(tokens::form::LABEL_GAP.rems())
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .justify_between()
                            .items_center()
                            .gap(tokens::form::ROW_GAP.rems())
                            .child(
                                h_flex()
                                    .gap(tokens::form::ROW_GAP.rems())
                                    .items_center()
                                    .child(
                                        TabBar::new("ss-lower-tabs")
                                            .segmented()
                                            .small()
                                            .selected_index(self.lower_tab as usize)
                                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                this.lower_tab = if *ix == 1 {
                                                    Step2LowerTab::DeploymentScript
                                                } else {
                                                    Step2LowerTab::DdlComparison
                                                };
                                                cx.notify();
                                            }))
                                            .child(
                                                Tab::new().label(
                                                    t!("transfer.xfer.ss.tab_ddl_comparison")
                                                        .to_string(),
                                                ),
                                            )
                                            .child(
                                                Tab::new().label(
                                                    t!("transfer.xfer.deploy.tab_script")
                                                        .to_string(),
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .child(
                                                t!(
                                                    "transfer.xfer.ss.selected_count",
                                                    count = selected_count
                                                )
                                                .to_string(),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("ss-step2-deploy-options")
                                            .small()
                                            .ghost()
                                            .icon(lucide("sliders-horizontal"))
                                            .label(t!("transfer.xfer.deploy.options").to_string())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let opts = this.deploy_options.clone();
                                                let entity = cx.entity().clone();
                                                open_structure_deploy_options_dialog(
                                                    opts,
                                                    window,
                                                    cx,
                                                    move |next, _, cx| {
                                                        entity.update(cx, |s2, cx| {
                                                            s2.deploy_options = next.clone();
                                                            if let Some(cb) =
                                                                &s2.on_deploy_opts_changed
                                                            {
                                                                cb(next, cx);
                                                            }
                                                            cx.notify();
                                                        });
                                                    },
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("ss-step2-reorder")
                                            .small()
                                            .ghost()
                                            .icon(lucide("file-code"))
                                            .disabled(script_empty)
                                            .label(t!("transfer.xfer.deploy.reorder").to_string())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let Some(plan) = this.deploy_plan.as_ref() else {
                                                    return;
                                                };
                                                let current = plan.statements.clone();
                                                let entity = cx.entity().clone();
                                                open_script_edit_dialog(
                                                    current,
                                                    window,
                                                    cx,
                                                    move |updated, window, cx| {
                                                        entity.update(cx, |s2, cx| {
                                                            s2.apply_edited_statements(
                                                                updated, window, cx,
                                                            );
                                                        });
                                                    },
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("ss-step2-copy")
                                            .small()
                                            .ghost()
                                            .icon(lucide("copy"))
                                            .disabled(script_empty)
                                            .tooltip(
                                                t!("transfer.xfer.deploy.copy_script").to_string(),
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let Some(plan) = this.deploy_plan.as_ref() else {
                                                    return;
                                                };
                                                let (sql, truncated) =
                                                    plan.compose_clipboard_capped();
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    sql,
                                                ));
                                                let msg = if truncated {
                                                    t!("transfer.xfer.deploy.clipboard_truncated")
                                                        .to_string()
                                                } else {
                                                    t!("transfer.xfer.common.copied").to_string()
                                                };
                                                window.push_notification(
                                                    gpui_kit::component::notification::Notification::info(msg),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("ss-step2-open-query")
                                            .small()
                                            .ghost()
                                            .icon(lucide("external-link"))
                                            .disabled(script_empty || self.target_scope.is_none())
                                            .tooltip(
                                                t!("transfer.xfer.deploy.open_query").to_string(),
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let Some(plan) = this.deploy_plan.as_ref() else {
                                                    return;
                                                };
                                                let scope = plan.target_scope.clone();
                                                let (sql, truncated) =
                                                    plan.compose_query_editor_capped();
                                                dispatch_in_main_window(
                                                    Box::new(OpenQueryDraft {
                                                        connection: scope.connection.into(),
                                                        database: scope.database.into(),
                                                        schema: scope.schema.map(Into::into),
                                                        sql: sql.into(),
                                                    }),
                                                    cx,
                                                );
                                                if truncated {
                                                    window.push_notification(
                                                        gpui_kit::component::notification::Notification::warning(
                                                            t!(
                                                                "transfer.xfer.deploy.query_editor_truncated",
                                                                limit = MAX_QUERY_EDITOR_STMTS
                                                            )
                                                            .to_string(),
                                                        ),
                                                        cx,
                                                    );
                                                }
                                            })),
                                    ),
                            ),
                    )
                    .child(match self.lower_tab {
                        Step2LowerTab::DdlComparison => {
                            let (obj_name, src_ddl, dst_ddl) = match active_item {
                                Some(it) => (
                                    it.name.as_str(),
                                    it.source_ddl.as_str(),
                                    it.target_ddl.as_str(),
                                ),
                                None => ("", "", ""),
                            };
                            render_ddl_diff_view(obj_name, src_ddl, dst_ddl, cx)
                                .into_any_element()
                        }
                        Step2LowerTab::DeploymentScript => div()
                            .flex_1()
                            .min_h(tokens::transfer::DDL_DIFF_HEIGHT.rems())
                            .min_h_0()
                            .w_full()
                            .border_1()
                            .border_color(p.separator)
                            .rounded_sm()
                            .bg(p.window_bg)
                            .child(if script_empty {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("transfer.xfer.ss.empty_deploy_selection").to_string())
                                    .into_any_element()
                            } else {
                                Editor::new(&self.script_editor)
                                    .size_full()
                                    .into_any_element()
                            })
                            .into_any_element(),
                    }),
            )
            .when_some(
                (!self.has_any_selected() && !self.items.is_empty()).then_some(()),
                |col, ()| {
                    col.child(
                        div()
                            .flex_shrink_0()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(t!("transfer.xfer.ss.empty_deploy_selection").to_string()),
                    )
                },
            )
    }
}

fn group_op_key(op: SchemaDiffOp) -> String {
    match op {
        SchemaDiffOp::Create => "op:create".into(),
        SchemaDiffOp::Modify => "op:modify".into(),
        SchemaDiffOp::Delete => "op:delete".into(),
        SchemaDiffOp::Same => "op:same".into(),
    }
}

fn op_group_title(op: SchemaDiffOp) -> String {
    match op {
        SchemaDiffOp::Create => t!("transfer.xfer.ss.op_create").to_string(),
        SchemaDiffOp::Modify => t!("transfer.xfer.ss.op_modify").to_string(),
        SchemaDiffOp::Delete => t!("transfer.xfer.ss.op_delete").to_string(),
        SchemaDiffOp::Same => t!("transfer.xfer.ss.op_same").to_string(),
    }
}

fn op_short_label(op: SchemaDiffOp) -> String {
    op_group_title(op)
}

fn kind_label(kind: SchemaItemKind) -> String {
    match kind {
        SchemaItemKind::Table => t!("transfer.xfer.ss.kind_table").to_string(),
        SchemaItemKind::View => t!("transfer.xfer.ss.kind_view").to_string(),
        SchemaItemKind::Function => t!("transfer.xfer.ss.kind_function").to_string(),
        SchemaItemKind::Procedure => t!("transfer.xfer.ss.kind_procedure").to_string(),
        SchemaItemKind::Sequence => t!("transfer.xfer.ss.kind_sequence").to_string(),
        SchemaItemKind::Event => t!("transfer.xfer.ss.kind_event").to_string(),
        SchemaItemKind::Trigger => t!("transfer.xfer.ss.kind_trigger").to_string(),
        SchemaItemKind::Index => t!("transfer.xfer.ss.kind_index").to_string(),
    }
}

fn kind_icon(kind: SchemaItemKind) -> &'static str {
    match kind {
        SchemaItemKind::Table => "table",
        SchemaItemKind::View => "eye",
        SchemaItemKind::Function | SchemaItemKind::Procedure => "square-function",
        SchemaItemKind::Sequence => "list-ordered",
        SchemaItemKind::Event => "zap",
        SchemaItemKind::Trigger => "zap",
        SchemaItemKind::Index => "key-round",
    }
}
