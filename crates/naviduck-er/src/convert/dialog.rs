//! Model Conversion dialog (`ModelConvertGeneralModule` 1020×615pt, 70-models-er.md §5.3).

use std::rc::Rc;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div,
};
use naviduck_model::object::ObjectKind;
use naviduck_session::DriverRegistry;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::dialogs::{DriverChoice, relational_drivers};
use crate::document::model::{ModelKind, ModelingMethod, PhysicalSpec};
use crate::workspace::{
    ModelWorkspacePanel, WorkspaceItemRef, active_workspace_panel, open_workspace_panels,
};

use super::{ConvertNotice, ConvertNoticeKind, convert_model};

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetLevel {
    Conceptual,
    Logical,
    Physical,
}

#[derive(Clone)]
struct WorkspaceChoice {
    panel: Entity<ModelWorkspacePanel>,
    name: String,
}

fn clamped_convert_width(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let max_w = window.viewport_size().width - tokens::transfer::WIZARD_MARGIN.to_pixels(rem);
    tokens::model::CONVERT_WIDTH
        .to_pixels(rem)
        .min(max_w.max(tokens::form::FIELD_WIDTH.to_pixels(rem)))
}

fn clamped_convert_body_height(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let chrome = tokens::model::WIZARD_FOOTER_HEIGHT.to_pixels(rem)
        + tokens::transfer::WIZARD_MARGIN.to_pixels(rem) * 2.5;
    let max_h = (window.viewport_size().height - chrome)
        .max(tokens::transfer::PREVIEW_HEIGHT.to_pixels(rem));
    tokens::model::CONVERT_BODY_HEIGHT.to_pixels(rem).min(max_h)
}

/// Opens the Model Conversion dialog (`1020×615pt`) for the active model workspace.
pub fn open_convert_model_dialog(
    source_panel: Option<Entity<ModelWorkspacePanel>>,
    source_model_id: Option<Uuid>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(panel) = source_panel.or_else(|| active_workspace_panel(cx)) else {
        window.push_notification(t!("er.convert.err_no_workspace").to_string(), cx);
        return;
    };
    if panel.read(cx).store().read(cx).doc.models.is_empty() {
        window.push_notification(t!("er.convert.err_no_models").to_string(), cx);
        return;
    }
    let view = cx.new(|cx| ModelConvertDialog::new(panel, source_model_id, window, cx));
    let watch = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let done = watch.read(cx).done_notices.is_some();
        dialog
            .w(clamped_convert_width(window))
            .title(t!("er.convert.title").to_string())
            .close_button(true)
            .keyboard(true)
            .child(view.clone())
            .when(done, |d| d)
    });
}

struct ModelConvertDialog {
    source_panel: Entity<ModelWorkspacePanel>,
    source_models: Vec<(Uuid, String)>,
    selected_source_idx: usize,
    source_model_select: Entity<SelectState<Vec<SharedString>>>,

    target_workspaces: Vec<WorkspaceChoice>,
    selected_target_ws_idx: usize,
    target_ws_select: Entity<SelectState<Vec<SharedString>>>,
    target_name_input: Entity<InputState>,

    level: TargetLevel,
    method: ModelingMethod,
    drivers: Vec<DriverChoice>,
    selected_driver_idx: usize,
    method_select: Entity<SelectState<Vec<SharedString>>>,
    driver_select: Entity<SelectState<Vec<SharedString>>>,
    version_select: Entity<SelectState<Vec<SharedString>>>,
    convert_diagrams: bool,

    error: Option<String>,
    done_notices: Option<(String, Vec<ConvertNotice>)>,
    _subs: Vec<Subscription>,
}

impl ModelConvertDialog {
    fn new(
        source_panel: Entity<ModelWorkspacePanel>,
        source_model_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source_models: Vec<(Uuid, String)> = source_panel
            .read(cx)
            .store()
            .read(cx)
            .doc
            .models
            .iter()
            .map(|m| (m.id, m.name.clone()))
            .collect();
        let selected_source_idx = source_model_id
            .and_then(|id| source_models.iter().position(|(mid, _)| *mid == id))
            .unwrap_or(0);
        let source_labels: Vec<SharedString> = source_models
            .iter()
            .map(|(_, n)| n.clone().into())
            .collect();
        let source_model_select = cx.new(|cx| {
            SelectState::new(
                source_labels,
                Some(IndexPath::default().row(selected_source_idx)),
                window,
                cx,
            )
        });

        let mut target_workspaces: Vec<WorkspaceChoice> = open_workspace_panels(cx)
            .into_iter()
            .map(|panel| {
                let name = panel.read(cx).store().read(cx).doc.name.clone();
                WorkspaceChoice { panel, name }
            })
            .collect();
        if target_workspaces.is_empty() {
            let name = source_panel.read(cx).store().read(cx).doc.name.clone();
            target_workspaces.push(WorkspaceChoice {
                panel: source_panel.clone(),
                name,
            });
        }
        let selected_target_ws_idx = target_workspaces
            .iter()
            .position(|w| w.panel.entity_id() == source_panel.entity_id())
            .unwrap_or(0);
        let ws_labels: Vec<SharedString> = target_workspaces
            .iter()
            .map(|w| w.name.clone().into())
            .collect();
        let target_ws_select = cx.new(|cx| {
            SelectState::new(
                ws_labels,
                Some(IndexPath::default().row(selected_target_ws_idx)),
                window,
                cx,
            )
        });

        let default_target_name = Self::suggest_name(
            source_models
                .get(selected_source_idx)
                .map(|(_, n)| n.as_str())
                .unwrap_or("Model"),
            &target_workspaces[selected_target_ws_idx],
            cx,
        );
        let target_name_input =
            cx.new(|cx| InputState::new(window, cx).default_value(default_target_name));

        let drivers = relational_drivers(cx);
        let method_labels: Vec<SharedString> = vec![
            t!("er.new_model.method_relational").to_string().into(),
            t!("er.new_model.method_dimensional").to_string().into(),
            t!("er.new_model.method_data_vault").to_string().into(),
        ];
        let method_select = cx.new(|cx| {
            SelectState::new(method_labels, Some(IndexPath::default().row(0)), window, cx)
        });
        let driver_labels: Vec<SharedString> = drivers.iter().map(|d| d.name.clone()).collect();
        let driver_select = cx.new(|cx| {
            SelectState::new(
                driver_labels,
                (!drivers.is_empty()).then_some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });
        let initial_versions: Vec<SharedString> = drivers
            .first()
            .map(|d| d.versions.iter().cloned().map(SharedString::from).collect())
            .unwrap_or_default();
        let version_select = cx.new(|cx| {
            SelectState::new(
                initial_versions.clone(),
                (!initial_versions.is_empty()).then_some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &source_model_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.source_models.len()
                {
                    this.selected_source_idx = ix.row;
                    let suggested = Self::suggest_name(
                        &this.source_models[ix.row].1,
                        &this.target_workspaces[this.selected_target_ws_idx],
                        cx,
                    );
                    this.target_name_input.update(cx, |inp, cx| {
                        inp.set_value(suggested, window, cx);
                    });
                    this.error = None;
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &target_ws_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.target_workspaces.len()
                {
                    this.selected_target_ws_idx = ix.row;
                    let suggested = Self::suggest_name(
                        &this.source_models[this.selected_source_idx].1,
                        &this.target_workspaces[ix.row],
                        cx,
                    );
                    this.target_name_input.update(cx, |inp, cx| {
                        inp.set_value(suggested, window, cx);
                    });
                    this.error = None;
                    cx.notify();
                }
            },
        ));
        subs.push(
            cx.subscribe(&method_select, |this: &mut Self, state, ev, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                {
                    this.method = match ix.row {
                        1 => ModelingMethod::Dimensional,
                        2 => ModelingMethod::DataVault,
                        _ => ModelingMethod::Relational,
                    };
                    cx.notify();
                }
            }),
        );
        subs.push(cx.subscribe_in(
            &driver_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.drivers.len()
                {
                    this.selected_driver_idx = ix.row;
                    let versions: Vec<SharedString> = this.drivers[ix.row]
                        .versions
                        .iter()
                        .cloned()
                        .map(SharedString::from)
                        .collect();
                    let sel = (!versions.is_empty()).then_some(IndexPath::default().row(0));
                    this.version_select.update(cx, |vs, cx| {
                        vs.set_items(versions, window, cx);
                        vs.set_selected_index(sel, window, cx);
                    });
                    cx.notify();
                }
            },
        ));

        Self {
            source_panel,
            source_models,
            selected_source_idx,
            source_model_select,
            target_workspaces,
            selected_target_ws_idx,
            target_ws_select,
            target_name_input,
            level: TargetLevel::Physical,
            method: ModelingMethod::Relational,
            drivers,
            selected_driver_idx: 0,
            method_select,
            driver_select,
            version_select,
            convert_diagrams: true,
            error: None,
            done_notices: None,
            _subs: subs,
        }
    }

    fn suggest_name(base: &str, target: &WorkspaceChoice, cx: &App) -> String {
        let doc = &target.panel.read(cx).store().read(cx).doc;
        doc.next_model_name(&format!("{base} Converted"))
    }

    fn build_target_kind(&self, cx: &App) -> Result<ModelKind, String> {
        match self.level {
            TargetLevel::Conceptual => Ok(ModelKind::Conceptual),
            TargetLevel::Logical => Ok(ModelKind::Logical),
            TargetLevel::Physical => {
                let Some(driver) = self.drivers.get(self.selected_driver_idx) else {
                    return Err(t!("er.new_model.database_required").to_string());
                };
                let version = self
                    .version_select
                    .read(cx)
                    .selected_value()
                    .map(|v| v.to_string())
                    .or_else(|| driver.versions.first().cloned())
                    .unwrap_or_default();
                Ok(ModelKind::Physical(PhysicalSpec {
                    method: self.method,
                    target_driver: driver.id.clone(),
                    target_version: version,
                }))
            }
        }
    }

    fn convert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target_name = self.target_name_input.read(cx).value().trim().to_string();
        if target_name.is_empty() {
            self.error = Some(t!("er.workspace.name_required").to_string());
            cx.notify();
            return;
        }
        let target_ws_choice = &self.target_workspaces[self.selected_target_ws_idx];
        let target_doc = target_ws_choice.panel.read(cx).store().read(cx).doc.clone();
        if !target_doc.model_name_available(&target_name, None) {
            self.error = Some(t!("er.workspace.name_duplicate").to_string());
            cx.notify();
            return;
        }
        let target_kind = match self.build_target_kind(cx) {
            Ok(k) => k,
            Err(err) => {
                self.error = Some(err);
                cx.notify();
                return;
            }
        };

        let source_doc = self.source_panel.read(cx).store().read(cx).doc.clone();
        let Some((src_id, _)) = self.source_models.get(self.selected_source_idx) else {
            return;
        };
        let Some(src_model) = source_doc.model(*src_id).cloned() else {
            return;
        };

        let source_dialect = src_model
            .kind
            .target_driver()
            .and_then(|id| DriverRegistry::dialect(cx, id));
        let target_dialect = target_kind
            .target_driver()
            .and_then(|id| DriverRegistry::dialect(cx, id));

        let result = convert_model(
            &source_doc,
            &target_doc,
            &src_model,
            target_name.clone(),
            target_kind,
            source_dialect.as_deref(),
            target_dialect.as_deref(),
            self.convert_diagrams,
        );

        let new_model_id = result.model.id;
        let first_diagram_id = result.diagrams.first().map(|d| d.id);
        let notices = result.notices;

        let target_panel = target_ws_choice.panel.clone();
        let store = target_panel.read(cx).store().clone();
        store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                doc.models.push(result.model);
                doc.diagrams.extend(result.diagrams);
                true
            });
        });

        let open_item = Rc::new(move |window: &mut Window, cx: &mut App| {
            target_panel.update(cx, |panel, cx| {
                panel.open_item(WorkspaceItemRef::Model(new_model_id), window, cx);
                if let Some(did) = first_diagram_id {
                    panel.open_item(WorkspaceItemRef::Diagram(did), window, cx);
                    panel.open_item(WorkspaceItemRef::Model(new_model_id), window, cx);
                }
            });
        });
        open_item(window, cx);

        if notices.is_empty() {
            window.close_dialog(cx);
            window.push_notification(
                t!("er.convert.done_toast", name = target_name).to_string(),
                cx,
            );
        } else {
            self.error = None;
            self.done_notices = Some((target_name, notices));
            cx.notify();
        }
    }

    fn info_summary(&self, cx: &App) -> Vec<String> {
        let source_doc = &self.source_panel.read(cx).store().read(cx).doc;
        let Some((src_id, _)) = self.source_models.get(self.selected_source_idx) else {
            return Vec::new();
        };
        let Some(src) = source_doc.model(*src_id) else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        let kind_label = match &src.kind {
            ModelKind::Conceptual => t!("er.new_model.conceptual").to_string(),
            ModelKind::Logical => t!("er.new_model.logical").to_string(),
            ModelKind::Physical(spec) => {
                format!("{} ({})", t!("er.new_model.physical"), spec.target_driver)
            }
        };
        lines.push(t!("er.convert.info_source_kind", kind = kind_label).to_string());

        let (tbls, views, routines) = src
            .databases
            .iter()
            .flat_map(|db| &db.schemas)
            .fold((0usize, 0usize, 0usize), |(t, v, r), s| {
                (t + s.tables.len(), v + s.views.len(), r + s.routines.len())
            });
        if src.kind.is_physical() {
            lines.push(
                t!(
                    "er.convert.info_physical_counts",
                    tables = tbls,
                    views = views,
                    routines = routines
                )
                .to_string(),
            );
            if self.level != TargetLevel::Physical {
                if views > 0 {
                    lines.push(t!("er.convert.info_views_to_entities", count = views).to_string());
                }
                if routines > 0 {
                    lines
                        .push(t!("er.convert.info_routines_removed", count = routines).to_string());
                }
            } else {
                let target_supports_routines = self
                    .drivers
                    .get(self.selected_driver_idx)
                    .and_then(|d| DriverRegistry::dialect(cx, &d.id))
                    .is_none_or(|d| d.object_kinds().contains(&ObjectKind::Function));
                if !target_supports_routines && routines > 0 {
                    lines
                        .push(t!("er.convert.info_routines_removed", count = routines).to_string());
                }
                if views + routines > 0 {
                    lines.push(t!("er.convert.info_sql_verbatim").to_string());
                }
            }
        } else {
            lines.push(
                t!(
                    "er.convert.info_entity_counts",
                    entities = src.entities.len(),
                    rels = src.relationships.len()
                )
                .to_string(),
            );
        }
        lines
    }

    fn notice_text(notice: &ConvertNotice) -> String {
        let reason = match notice.kind {
            ConvertNoticeKind::ViewConvertedToEntity => t!("er.convert.notice_view_entity"),
            ConvertNoticeKind::RoutineRemovedNonPhysical => {
                t!("er.convert.notice_routine_non_physical")
            }
            ConvertNoticeKind::RoutineRemovedUnsupportedSource => {
                t!("er.convert.notice_routine_source")
            }
            ConvertNoticeKind::RoutineRemovedUnsupportedTarget => {
                t!("er.convert.notice_routine_target")
            }
        };
        format!("• {} — {}", notice.name, reason)
    }
}

impl Render for ModelConvertDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body_h = clamped_convert_body_height(window);
        let info_lines = self.info_summary(cx);

        if let Some((created_name, notices)) = &self.done_notices {
            return v_flex()
                .w_full()
                .gap_3()
                .child(Alert::info(
                    "convert-done-banner",
                    t!("er.convert.done_with_notices", name = created_name).to_string(),
                ))
                .child(
                    v_flex()
                        .h(body_h)
                        .p_3()
                        .gap_1()
                        .rounded_md()
                        .border_1()
                        .border_color(p.separator)
                        .bg(p.control_bg)
                        .overflow_y_scrollbar()
                        .children(notices.iter().map(|n| {
                            div()
                                .text_size(tokens::font::SIZE_BODY.rems())
                                .text_color(p.label)
                                .child(Self::notice_text(n))
                        })),
                )
                .child(
                    h_flex().justify_end().child(
                        Button::new("convert-close")
                            .primary()
                            .label(t!("er.reverse.close").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
                .into_any_element();
        }

        let level_cards = [
            (
                "convert-level-conceptual",
                TargetLevel::Conceptual,
                "boxes",
                t!("er.new_model.conceptual").to_string(),
            ),
            (
                "convert-level-logical",
                TargetLevel::Logical,
                "git-branch",
                t!("er.new_model.logical").to_string(),
            ),
            (
                "convert-level-physical",
                TargetLevel::Physical,
                "database",
                t!("er.new_model.physical").to_string(),
            ),
        ];

        let src_ws_name = self.source_panel.read(cx).store().read(cx).doc.name.clone();

        v_flex()
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .h(body_h)
                    .gap_4()
                    .items_stretch()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_3()
                            .p_3()
                            .rounded_md()
                            .border_1()
                            .border_color(p.separator)
                            .bg(p.control_bg)
                            .overflow_y_scrollbar()
                            .child(heading(t!("er.convert.source_section").to_string()))
                            .child(
                                FormRow::new(
                                    t!("er.convert.source_workspace").to_string(),
                                    div()
                                        .min_w_0()
                                        .text_size(tokens::font::SIZE_BODY.rems())
                                        .text_color(p.label)
                                        .child(truncated("convert-src-ws", src_ws_name)),
                                )
                                .hug_label(),
                            )
                            .child(
                                FormRow::new(
                                    t!("er.convert.source_model").to_string(),
                                    Select::new(&self.source_model_select).small().w_full(),
                                )
                                .hug_label(),
                            )
                            .child(heading(t!("er.convert.information").to_string()))
                            .child(
                                v_flex()
                                    .p_2()
                                    .gap_1()
                                    .rounded_sm()
                                    .bg(p.fill_tertiary)
                                    .children(info_lines.into_iter().map(|line| {
                                        div()
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary)
                                            .child(line)
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_3()
                            .p_3()
                            .rounded_md()
                            .border_1()
                            .border_color(p.separator)
                            .bg(p.control_bg)
                            .overflow_y_scrollbar()
                            .child(heading(t!("er.convert.target_section").to_string()))
                            .child(
                                FormRow::new(
                                    t!("er.convert.target_workspace").to_string(),
                                    Select::new(&self.target_ws_select).small().w_full(),
                                )
                                .hug_label(),
                            )
                            .child(
                                FormRow::new(
                                    t!("er.convert.target_name").to_string(),
                                    Input::new(&self.target_name_input).small().w_full(),
                                )
                                .hug_label(),
                            )
                            .child(heading(t!("er.convert.options").to_string()))
                            .child(h_flex().gap_2().children(level_cards.into_iter().map(
                                |(id, lvl, icon, label)| {
                                    let active = self.level == lvl;
                                    h_flex()
                                        .id(id)
                                        .test_support()
                                        .flex_1()
                                        .p_2()
                                        .gap_1()
                                        .items_center()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(if active { p.accent } else { p.separator })
                                        .bg(if active { p.selection } else { p.window_bg })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.level = lvl;
                                            cx.notify();
                                        }))
                                        .child(lucide(icon).text_color(if active {
                                            p.selection_text
                                        } else {
                                            p.icon_blue
                                        }))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_size(tokens::font::SIZE_BODY.rems())
                                                .text_color(if active {
                                                    p.selection_text
                                                } else {
                                                    p.label
                                                })
                                                .child(truncated(
                                                    ("convert-lvl-lbl", lvl as usize),
                                                    label,
                                                )),
                                        )
                                },
                            )))
                            .when(self.level == TargetLevel::Physical, |col| {
                                col.child(
                                    FormRow::new(
                                        t!("er.new_model.method").to_string(),
                                        Select::new(&self.method_select).small().w_full(),
                                    )
                                    .hug_label(),
                                )
                                .child(
                                    FormRow::new(
                                        t!("er.new_model.database").to_string(),
                                        Select::new(&self.driver_select).small().w_full(),
                                    )
                                    .hug_label(),
                                )
                                .child(
                                    FormRow::new(
                                        t!("er.new_model.version").to_string(),
                                        Select::new(&self.version_select).small().w_full(),
                                    )
                                    .hug_label(),
                                )
                            })
                            .child(
                                Checkbox::new("convert-diagrams")
                                    .label(t!("er.convert.convert_diagrams").to_string())
                                    .checked(self.convert_diagrams)
                                    .on_click(cx.listener(|this, v, _, cx| {
                                        this.convert_diagrams = *v;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when_some(self.error.as_ref(), |col, err| {
                col.child(Alert::error("convert-error", err.clone()))
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("convert-cancel")
                            .outline()
                            .label(t!("er.workspace.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("convert-run")
                            .primary()
                            .disabled(
                                self.level == TargetLevel::Physical && self.drivers.is_empty(),
                            )
                            .label(t!("er.convert.convert_btn").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.convert(window, cx))),
                    ),
            )
            .into_any_element()
    }
}
