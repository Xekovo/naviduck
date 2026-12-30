//! Shared M8 bottom Deployment Script & Message Log panel (`SynchronizationDeploymentScriptModule`,
//! `80-data-transfer-sync.md` §4.1 / §6.6–§6.7).

use std::sync::Arc;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div,
};
use naviduck_app_state::actions::OpenQueryDraft;
use naviduck_model::object::Scope;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::pipeline::deploy::{DeployStatement, compose_script_text};
use crate::ui::script_edit_dialog::open_script_edit_dialog;
use crate::ui::xfer_window::dispatch_in_main_window;

const MAX_LOG_LINES: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeployTab {
    Script = 0,
    Log = 1,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeployPanelStats {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub elapsed_ms: u64,
}

type ReorderStatementsCb = Arc<dyn Fn(&mut Vec<DeployStatement>) + Send + Sync>;
type StatementsChangedCb = Arc<dyn Fn(Vec<DeployStatement>, &mut App)>;
type WindowActionCb = Arc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct DeployPanel {
    active_tab: DeployTab,
    statements: Vec<DeployStatement>,
    logs: Vec<String>,
    logs_truncated: bool,
    stats: Option<DeployPanelStats>,
    truncation_banner: Option<String>,
    query_scope: Option<Scope>,
    busy: bool,
    script_editor: Entity<EditorState>,
    on_reorder: Option<ReorderStatementsCb>,
    on_change: Option<StatementsChangedCb>,
    on_options: Option<WindowActionCb>,
    on_copy_override: Option<WindowActionCb>,
    on_open_query_override: Option<WindowActionCb>,
}

#[allow(dead_code)]
impl DeployPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let script_editor = cx.new(|cx| EditorState::new(window, cx).language("sql"));
        script_editor.update(cx, |s, cx| s.set_readonly(true, cx));
        Self {
            active_tab: DeployTab::Script,
            statements: Vec::new(),
            logs: Vec::new(),
            logs_truncated: false,
            stats: None,
            truncation_banner: None,
            query_scope: None,
            busy: false,
            script_editor,
            on_reorder: None,
            on_change: None,
            on_options: None,
            on_copy_override: None,
            on_open_query_override: None,
        }
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    pub fn set_active_tab(&mut self, tab: DeployTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        cx.notify();
    }

    pub fn set_query_scope(&mut self, scope: Option<Scope>) {
        self.query_scope = scope;
    }

    pub fn set_truncation_banner(&mut self, banner: Option<String>, cx: &mut Context<Self>) {
        self.truncation_banner = banner;
        cx.notify();
    }

    pub fn set_stats(&mut self, stats: Option<DeployPanelStats>, cx: &mut Context<Self>) {
        self.stats = stats;
        cx.notify();
    }

    pub fn set_callbacks(
        &mut self,
        on_reorder: Option<ReorderStatementsCb>,
        on_change: Option<StatementsChangedCb>,
    ) {
        self.on_reorder = on_reorder;
        self.on_change = on_change;
    }

    pub fn set_extra_actions(
        &mut self,
        on_options: Option<WindowActionCb>,
        on_copy_override: Option<WindowActionCb>,
        on_open_query_override: Option<WindowActionCb>,
    ) {
        self.on_options = on_options;
        self.on_copy_override = on_copy_override;
        self.on_open_query_override = on_open_query_override;
    }

    pub fn set_statements(
        &mut self,
        statements: Vec<DeployStatement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.statements = statements;
        let text = compose_script_text(&self.statements);
        self.script_editor
            .update(cx, |s, cx| s.set_value(text, window, cx));
        cx.notify();
    }

    pub fn statements(&self) -> &[DeployStatement] {
        &self.statements
    }

    pub fn clear_logs(&mut self, cx: &mut Context<Self>) {
        self.logs.clear();
        self.logs_truncated = false;
        cx.notify();
    }

    pub fn push_log(&mut self, line: impl Into<String>, cx: &mut Context<Self>) {
        if self.logs.len() >= MAX_LOG_LINES {
            let overflow = self.logs.len() - MAX_LOG_LINES + 1;
            self.logs.drain(0..overflow);
            self.logs_truncated = true;
        }
        self.logs.push(line.into());
        cx.notify();
    }
}

impl Render for DeployPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let script_empty = self.statements.is_empty();
        let tab_idx = self.active_tab as usize;

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .border_1()
            .border_color(p.separator)
            .rounded_sm()
            .child(
                h_flex()
                    .h(tokens::transfer::DEPLOY_PANEL_BAR_HEIGHT.rems())
                    .flex_shrink_0()
                    .w_full()
                    .px(tokens::form::ROW_GAP.rems())
                    .border_b_1()
                    .border_color(p.separator)
                    .items_center()
                    .justify_between()
                    .child(
                        TabBar::new("xfer-deploy-tabs")
                            .segmented()
                            .small()
                            .selected_index(tab_idx)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.active_tab = if *ix == 1 {
                                    DeployTab::Log
                                } else {
                                    DeployTab::Script
                                };
                                cx.notify();
                            }))
                            .child(
                                Tab::new().label(t!("transfer.xfer.deploy.tab_script").to_string()),
                            )
                            .child(
                                Tab::new().label(t!("transfer.xfer.deploy.tab_log").to_string()),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .when_some(self.on_options.clone(), |row, cb| {
                                row.child(
                                    Button::new("xfer-deploy-options")
                                        .small()
                                        .ghost()
                                        .icon(lucide("sliders-horizontal"))
                                        .disabled(self.busy)
                                        .label(t!("transfer.xfer.deploy.options").to_string())
                                        .on_click(move |_, window, cx| cb(window, cx)),
                                )
                            })
                            .when_some(self.on_reorder.clone(), |row, reorder| {
                                row.child(
                                    Button::new("xfer-deploy-reorder")
                                        .small()
                                        .ghost()
                                        .icon(lucide("arrow-up-down"))
                                        .disabled(script_empty || self.busy)
                                        .tooltip(t!("transfer.xfer.deploy.reorder").to_string())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let mut next = this.statements.clone();
                                            reorder(&mut next);
                                            this.set_statements(next.clone(), window, cx);
                                            if let Some(cb) = &this.on_change {
                                                cb(next, cx);
                                            }
                                        })),
                                )
                            })
                            .child(
                                Button::new("xfer-deploy-edit")
                                    .small()
                                    .ghost()
                                    .icon(lucide("file-code"))
                                    .disabled(script_empty || self.busy)
                                    .label(t!("transfer.xfer.deploy.reorder").to_string())
                                    .tooltip(t!("transfer.xfer.deploy.edit").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let panel = cx.entity().clone();
                                        let current = this.statements.clone();
                                        open_script_edit_dialog(
                                            current,
                                            window,
                                            cx,
                                            move |updated, window, cx| {
                                                panel.update(cx, |p, cx| {
                                                    p.set_statements(updated.clone(), window, cx);
                                                    if let Some(cb) = &p.on_change {
                                                        cb(updated, cx);
                                                    }
                                                });
                                            },
                                        );
                                    })),
                            )
                            .child(
                                Button::new("xfer-deploy-copy")
                                    .small()
                                    .ghost()
                                    .icon(lucide("copy"))
                                    .disabled(script_empty)
                                    .tooltip(t!("transfer.xfer.deploy.copy_script").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(cb) = &this.on_copy_override {
                                            cb(window, cx);
                                            return;
                                        }
                                        let sql = compose_script_text(&this.statements);
                                        cx.write_to_clipboard(ClipboardItem::new_string(sql));
                                        window.push_notification(
                                            gpui_kit::component::notification::Notification::info(
                                                t!("transfer.xfer.common.copied").to_string(),
                                            ),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("xfer-deploy-open-query")
                                    .small()
                                    .ghost()
                                    .icon(lucide("external-link"))
                                    .disabled(script_empty || self.query_scope.is_none())
                                    .tooltip(t!("transfer.xfer.deploy.open_query").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(cb) = &this.on_open_query_override {
                                            cb(window, cx);
                                            return;
                                        }
                                        let Some(scope) = this.query_scope.as_ref() else {
                                            return;
                                        };
                                        let sql = compose_script_text(&this.statements);
                                        dispatch_in_main_window(
                                            Box::new(OpenQueryDraft {
                                                connection: scope.connection.clone().into(),
                                                database: scope.database.clone().into(),
                                                schema: scope.schema.clone().map(Into::into),
                                                sql: sql.into(),
                                            }),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(match self.active_tab {
                DeployTab::Script => v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when_some(self.truncation_banner.clone(), |col, banner| {
                        col.child(
                            div()
                                .p(tokens::form::ROW_GAP.rems())
                                .child(Alert::warning("xfer-deploy-truncated-banner", banner)),
                        )
                    })
                    .when(script_empty, |col| {
                        col.child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("transfer.xfer.deploy.empty_script").to_string()),
                        )
                    })
                    .when(!script_empty, |col| {
                        col.child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .child(Editor::new(&self.script_editor).size_full()),
                        )
                    })
                    .into_any_element(),
                DeployTab::Log => v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when_some(self.stats, |col, st| {
                        let elapsed_s = st.elapsed_ms as f64 / 1000.0;
                        col.child(
                            h_flex()
                                .w_full()
                                .gap(tokens::form::MARGIN.rems())
                                .px(tokens::form::ROW_GAP.rems())
                                .py(tokens::form::LABEL_GAP.rems())
                                .border_b_1()
                                .border_color(p.separator)
                                .bg(p.fill_tertiary)
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .child(stat_pair(
                                    t!("transfer.xfer.deploy.stat_total").to_string(),
                                    st.total.to_string(),
                                    cx,
                                ))
                                .child(stat_pair(
                                    t!("transfer.xfer.deploy.stat_succeeded").to_string(),
                                    st.succeeded.to_string(),
                                    cx,
                                ))
                                .child(stat_pair(
                                    t!("transfer.xfer.deploy.stat_failed").to_string(),
                                    st.failed.to_string(),
                                    cx,
                                ))
                                .child(stat_pair(
                                    t!("transfer.xfer.deploy.stat_time").to_string(),
                                    format!("{elapsed_s:.2}s"),
                                    cx,
                                )),
                        )
                    })
                    .child(
                        div()
                            .id("xfer-deploy-log-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .p(tokens::form::ROW_GAP.rems())
                            .gap_1()
                            .overflow_y_scrollbar()
                            .when(self.logs_truncated, |col| {
                                col.child(
                                    div()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(p.label_secondary)
                                        .child(
                                            t!("transfer.xfer.deploy.logs_truncated").to_string(),
                                        ),
                                )
                            })
                            .children(self.logs.iter().enumerate().map(|(i, line)| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(
                                        if line.contains("ERROR") || line.contains("FATAL") {
                                            p.danger
                                        } else {
                                            p.label_secondary
                                        },
                                    )
                                    .child(truncated(
                                        ("xfer-deploy-log", i),
                                        SharedString::from(line.clone()),
                                    ))
                            })),
                    )
                    .into_any_element(),
            })
    }
}

fn stat_pair(label: String, val: String, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    h_flex()
        .gap_1()
        .child(div().text_color(p.label_secondary).child(label))
        .child(
            div()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(p.label)
                .child(val),
        )
}
