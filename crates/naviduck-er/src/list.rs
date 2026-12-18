//! Model workspaces list panel (`F-MDL-001`, 70-models-er.md §4).

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    BasePanel, Panel, PanelEvent, PanelId, PanelInfo, TabGroup, panel_handle, register_panel,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, WeakEntity, Window, div,
};
use naviduck_app_state::actions::{NewModelWorkspace, OpenExternalModel};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tabs, tokens};
use rust_i18n::t;

use crate::actions::{ModelListRevision, notify_model_list_changed};
use crate::dialogs::ask_name;
use crate::document::store::{
    WorkspaceEntry, delete_internal_workspace, format_modified_ms, list_internal_workspaces,
    rename_internal_workspace,
};

pub const MODEL_LIST_PANEL: &str = "ModelListPanel";

/// Dispatched by the list panel when opening a workspace file in the object pane.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = er, no_json)]
pub struct OpenWorkspaceFile {
    pub path: PathBuf,
}

struct SharedList(WeakEntity<ModelListPanel>);
impl Global for SharedList {}

pub(crate) fn init(cx: &mut App) {
    register_panel(cx, MODEL_LIST_PANEL, |_, window, cx| {
        panel_handle(ModelListPanel::shared(window, cx))
    });
}

pub struct ModelListPanel {
    focus_handle: FocusHandle,
    entries: Vec<WorkspaceEntry>,
    selected: Option<PathBuf>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for ModelListPanel {}

impl Focusable for ModelListPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for ModelListPanel {
    fn panel_name(&self) -> &'static str {
        MODEL_LIST_PANEL
    }
    fn dump(&self, _cx: &App) -> PanelStateCompat {
        gpui_kit::component::dock::PanelState {
            panel_name: MODEL_LIST_PANEL.into(),
            children: Vec::new(),
            info: PanelInfo::panel(serde_json::Value::Null),
        }
    }
    fn on_added_to(&mut self, group: WeakEntity<TabGroup>, _: &mut Window, cx: &mut Context<Self>) {
        tabs::added(PanelId::from(cx.entity_id()), group, cx);
    }
    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        let id = PanelId::from(cx.entity_id());
        tabs::set_active(id, active, cx);
        tabs::set_surface(
            id,
            active,
            tabs::MenuSurface::Other,
            tabs::TableMenu::default(),
            cx,
        );
    }
    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let _ = tabs::removed(PanelId::from(cx.entity_id()), cx);
    }
}

type PanelStateCompat = gpui_kit::component::dock::PanelState;

impl Panel for ModelListPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tabs::title(
            PanelId::from(cx.entity_id()),
            Some(lucide("workflow")),
            t!("er.list.tab_title").to_string(),
            None,
            false,
        )
    }
}

impl ModelListPanel {
    pub fn shared(_: &mut Window, cx: &mut App) -> Entity<Self> {
        if let Some(panel) = cx.try_global::<SharedList>().and_then(|s| s.0.upgrade()) {
            panel.update(cx, |this, cx| this.reload(cx));
            return panel;
        }
        let panel = cx.new(|cx| {
            let sub = cx.observe_global::<ModelListRevision>(|this: &mut Self, cx| {
                this.reload(cx);
            });
            Self {
                focus_handle: cx.focus_handle().tab_stop(true),
                entries: list_internal_workspaces(),
                selected: None,
                _subs: vec![sub],
            }
        });
        cx.set_global(SharedList(panel.downgrade()));
        panel
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.entries = list_internal_workspaces();
        if let Some(sel) = &self.selected
            && !self.entries.iter().any(|e| &e.path == sel)
        {
            self.selected = None;
        }
        cx.notify();
    }

    fn selected_entry(&self) -> Option<&WorkspaceEntry> {
        let sel = self.selected.as_ref()?;
        self.entries.iter().find(|e| &e.path == sel)
    }

    fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        let path = entry.path.clone();
        let existing: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.path != path)
            .map(|e| e.name.clone())
            .collect();
        ask_name(
            t!("er.list.rename_title").to_string(),
            t!("er.workspace.prop_name").to_string(),
            entry.name.clone(),
            move |name| {
                if name.is_empty() {
                    return Err(t!("er.workspace.name_required").to_string());
                }
                if existing.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    return Err(t!("er.workspace.workspace_name_duplicate").to_string());
                }
                Ok(())
            },
            move |next_name, window, cx| match rename_internal_workspace(&path, &next_name) {
                Ok(_) => notify_model_list_changed(cx),
                Err(err) => {
                    window.push_notification(
                        t!(
                            "er.workspace.save_failed",
                            path = path.display().to_string(),
                            error = err.to_string()
                        )
                        .to_string(),
                        cx,
                    );
                }
            },
            window,
            cx,
        );
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        let path = entry.path.clone();
        let name = entry.name.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let path = path.clone();
            alert
                .title(t!("er.list.delete_title").to_string())
                .description(t!("er.list.delete_body", name = name.clone()).to_string())
                .ok_text(t!("er.workspace.delete_btn").to_string())
                .cancel_text(t!("er.workspace.cancel").to_string())
                .on_ok(move |_, _, cx| {
                    if delete_internal_workspace(&path).is_ok() {
                        notify_model_list_changed(cx);
                    }
                    true
                })
        });
    }

    fn reveal_selected(&self, cx: &mut App) {
        if let Some(entry) = self.selected_entry() {
            cx.reveal_path(&entry.path);
        }
    }
}

impl Render for ModelListPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let has_sel = self.selected_entry().is_some();

        v_flex()
            .id("model-list-panel")
            .size_full()
            .bg(p.control_bg)
            .track_focus(&self.focus_handle)
            .child(
                h_flex()
                    .h(tokens::model::WORKSPACE_TOPBAR_HEIGHT.rems())
                    .px_3()
                    .gap_2()
                    .items_center()
                    .bg(p.window_bg)
                    .border_b_1()
                    .border_color(p.separator)
                    .child(
                        Button::new("model-list-new")
                            .small()
                            .icon(lucide("plus"))
                            .label(t!("er.list.new_workspace").to_string())
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(NewModelWorkspace), cx);
                            }),
                    )
                    .child(
                        Button::new("model-list-open-external")
                            .ghost()
                            .small()
                            .icon(lucide("folder-open"))
                            .label(t!("er.list.open_external").to_string())
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(OpenExternalModel), cx);
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("model-list-rename")
                            .ghost()
                            .small()
                            .disabled(!has_sel)
                            .icon(lucide("pencil"))
                            .label(t!("er.list.rename").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.rename_selected(window, cx);
                            })),
                    )
                    .child(
                        Button::new("model-list-reveal")
                            .ghost()
                            .small()
                            .disabled(!has_sel)
                            .icon(lucide("folder"))
                            .label(t!("er.list.reveal").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reveal_selected(cx);
                            })),
                    )
                    .child(
                        Button::new("model-list-delete")
                            .ghost()
                            .small()
                            .disabled(!has_sel)
                            .icon(lucide("trash"))
                            .label(t!("er.list.delete").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.delete_selected(window, cx);
                            })),
                    ),
            )
            .when(self.entries.is_empty(), |col| {
                col.child(
                    v_flex()
                        .id("model-list-empty")
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .p_6()
                        .child(
                            lucide("workflow")
                                .size(tokens::toolbar::ITEM_ICON.rems())
                                .text_color(p.label_tertiary),
                        )
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_BODY.rems())
                                .text_color(p.label)
                                .child(t!("er.list.empty_title").to_string()),
                        )
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("er.list.empty_hint").to_string()),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("model-list-empty-new")
                                        .primary()
                                        .small()
                                        .label(t!("er.list.new_workspace").to_string())
                                        .on_click(|_, window, cx| {
                                            window.dispatch_action(Box::new(NewModelWorkspace), cx);
                                        }),
                                )
                                .child(
                                    Button::new("model-list-empty-open")
                                        .outline()
                                        .small()
                                        .label(t!("er.list.open_external").to_string())
                                        .on_click(|_, window, cx| {
                                            window.dispatch_action(Box::new(OpenExternalModel), cx);
                                        }),
                                ),
                        ),
                )
            })
            .when(!self.entries.is_empty(), |col| {
                col.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .child(
                            h_flex()
                                .h(tokens::model::WORKSPACE_LIST_HEADER_HEIGHT.rems())
                                .px_3()
                                .items_center()
                                .border_b_1()
                                .border_color(p.separator)
                                .bg(p.window_bg)
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(t!("er.list.col_name").to_string()),
                                )
                                .child(
                                    div()
                                        .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                        .child(t!("er.list.col_modified").to_string()),
                                ),
                        )
                        .child(v_flex().flex_1().min_h_0().overflow_y_scrollbar().children(
                            self.entries.iter().enumerate().map(|(ix, entry)| {
                                let selected = self.selected.as_ref() == Some(&entry.path);
                                let path = entry.path.clone();
                                let path_open = entry.path.clone();
                                h_flex()
                                    .id(SharedString::from(format!("model-list-row-{ix}")))
                                    .h(tokens::model::WORKSPACE_LIST_ROW_HEIGHT.rems())
                                    .px_3()
                                    .gap_2()
                                    .items_center()
                                    .bg(if selected {
                                        p.row_selected
                                    } else if ix % 2 == 1 {
                                        p.row_alt
                                    } else {
                                        p.control_bg
                                    })
                                    .border_b_1()
                                    .border_color(p.separator)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, ev: &MouseDownEvent, window, cx| {
                                                this.selected = Some(path.clone());
                                                if ev.click_count >= 2 {
                                                    window.dispatch_action(
                                                        Box::new(OpenWorkspaceFile {
                                                            path: path_open.clone(),
                                                        }),
                                                        cx,
                                                    );
                                                }
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(
                                        lucide("workflow")
                                            .size(tokens::navigator::ROW_ICON.rems())
                                            .text_color(p.icon_blue),
                                    )
                                    .child(
                                        truncated(
                                            SharedString::from(format!("model-list-name-{ix}")),
                                            entry.name.clone(),
                                        )
                                        .flex_1()
                                        .text_size(tokens::font::SIZE_BODY.rems())
                                        .text_color(p.label),
                                    )
                                    .child(
                                        div()
                                            .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .child(format_modified_ms(entry.modified_ms)),
                                    )
                            }),
                        )),
                )
            })
    }
}
