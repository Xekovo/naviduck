//! Modal dialogs for creating models, naming items, and configuring auto-layout
//! (`ModelLevelSelectScreen` 659×483, `ModelAutoLayoutPanel` 500×220, 70-models-er.md §4, §6).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue, ValueMapping};
use gpui_kit::component::{Disableable as _, IndexPath, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};
use naviduck_db::driver::Family;
use naviduck_session::DriverRegistry;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, confirm_with, heading};
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::AutoLayoutOptions;
use rust_i18n::t;

use crate::document::model::{Model, ModelingMethod, PhysicalSpec};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectedLevel {
    Physical,
    Logical,
    Conceptual,
}

#[derive(Clone)]
pub(crate) struct DriverChoice {
    pub id: String,
    pub name: SharedString,
    pub versions: Vec<String>,
}

pub(crate) fn versions_for_driver(driver_id: &str) -> Vec<String> {
    match driver_id {
        "mysql" => vec!["8.4".into(), "8.0".into(), "5.7".into()],
        "mariadb" => vec!["11.4".into(), "10.11".into()],
        "postgres" => vec!["17".into(), "16".into(), "15".into(), "14".into()],
        "sqlite" => vec!["3".into()],
        "mssql" => vec!["2022".into(), "2019".into()],
        "dameng" => vec!["8".into()],
        "oracle" => vec!["23".into(), "19".into()],
        _ => vec!["1.0".into()],
    }
}

pub(crate) fn relational_drivers(cx: &App) -> Vec<DriverChoice> {
    DriverRegistry::all(cx)
        .into_iter()
        .filter(|d| d.info().family == Family::Relational)
        .map(|d| {
            let info = d.info();
            let versions = versions_for_driver(&info.id);
            DriverChoice {
                id: info.id.clone(),
                name: info.name.clone().into(),
                versions,
            }
        })
        .collect()
}

type ModelCreatedCb = Rc<dyn Fn(Model, &mut Window, &mut App)>;
type NameCheckFn = Rc<dyn Fn(&str) -> Result<(), String>>;
type NameOkCb = Rc<dyn Fn(String, &mut Window, &mut App)>;
type LayoutApplyCb = Rc<dyn Fn(AutoLayoutOptions, &mut Window, &mut App)>;

pub struct NewModelDialog {
    name_input: Entity<InputState>,
    level: SelectedLevel,
    method: ModelingMethod,
    drivers: Vec<DriverChoice>,
    selected_driver: usize,
    method_select: Entity<SelectState<Vec<SharedString>>>,
    driver_select: Entity<SelectState<Vec<SharedString>>>,
    version_select: Entity<SelectState<Vec<SharedString>>>,
    error: Option<String>,
    validate_name: Rc<dyn Fn(&str) -> bool>,
    on_create: ModelCreatedCb,
    _subs: Vec<Subscription>,
}

impl NewModelDialog {
    pub fn open(
        default_name: String,
        validate_name: impl Fn(&str) -> bool + 'static,
        on_create: impl Fn(Model, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let drivers = relational_drivers(cx);
        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(default_name));
        let method_labels: Vec<SharedString> = vec![
            t!("er.new_model.method_relational").to_string().into(),
            t!("er.new_model.method_dimensional").to_string().into(),
            t!("er.new_model.method_data_vault").to_string().into(),
        ];
        let method_select = cx.new(|cx| {
            SelectState::new(method_labels, Some(IndexPath::default().row(0)), window, cx)
        });
        let driver_labels: Vec<SharedString> = drivers.iter().map(|d| d.name.clone()).collect();
        let initial_driver = (!driver_labels.is_empty()).then_some(IndexPath::default().row(0));
        let driver_select =
            cx.new(|cx| SelectState::new(driver_labels, initial_driver, window, cx));
        let initial_versions: Vec<SharedString> = drivers
            .first()
            .map(|d| d.versions.iter().cloned().map(SharedString::from).collect())
            .unwrap_or_default();
        let initial_ver = (!initial_versions.is_empty()).then_some(IndexPath::default().row(0));
        let version_select =
            cx.new(|cx| SelectState::new(initial_versions, initial_ver, window, cx));

        let focus = name_input.clone();
        let view = cx.new(|cx| {
            let sub_method = cx.subscribe(&method_select, |this: &mut Self, state, ev, cx| {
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
            });
            let sub_driver = cx.subscribe_in(
                &driver_select,
                window,
                |this: &mut Self, state, ev, window, cx| {
                    if let SelectEvent::Confirm(_) = ev
                        && let Some(ix) = state.read(cx).selected_index(cx)
                        && ix.row < this.drivers.len()
                    {
                        this.selected_driver = ix.row;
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
            );
            Self {
                name_input,
                level: SelectedLevel::Physical,
                method: ModelingMethod::Relational,
                drivers,
                selected_driver: 0,
                method_select,
                driver_select,
                version_select,
                error: None,
                validate_name: Rc::new(validate_name),
                on_create: Rc::new(on_create),
                _subs: vec![sub_method, sub_driver],
            }
        });

        let view_for_dialog = view.clone();
        window.open_dialog(cx, move |dialog, window, _| {
            confirm_with(
                dialog
                    .w(tokens::model::NEW_MODEL_WIDTH.to_pixels(window.rem_size()))
                    .title(t!("er.new_model.title").to_string()),
                &view_for_dialog,
                Self::confirm,
            )
            .child(view_for_dialog.clone())
        });
        window.defer(cx, move |window, cx| {
            focus.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            });
        });
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.error = Some(t!("er.workspace.name_required").to_string());
            cx.notify();
            return;
        }
        if !(self.validate_name)(&name) {
            self.error = Some(t!("er.workspace.name_duplicate").to_string());
            cx.notify();
            return;
        }
        let model = match self.level {
            SelectedLevel::Conceptual => Model::new_conceptual(name),
            SelectedLevel::Logical => Model::new_logical(name),
            SelectedLevel::Physical => {
                let Some(driver) = self.drivers.get(self.selected_driver) else {
                    self.error = Some(t!("er.new_model.database_required").to_string());
                    cx.notify();
                    return;
                };
                let version = self
                    .version_select
                    .read(cx)
                    .selected_value()
                    .map(|v| v.to_string())
                    .or_else(|| driver.versions.first().cloned())
                    .unwrap_or_default();
                let default_schema = DriverRegistry::dialect(cx, &driver.id)
                    .and_then(|d| d.default_schema().map(str::to_string));
                Model::new_physical(
                    name,
                    PhysicalSpec {
                        method: self.method,
                        target_driver: driver.id.clone(),
                        target_version: version,
                    },
                    default_schema.as_deref(),
                )
            }
        };
        let cb = self.on_create.clone();
        window.close_dialog(cx);
        cb(model, window, cx);
    }
}

impl Render for NewModelDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let cards = [
            (
                "new-model-type-physical",
                SelectedLevel::Physical,
                "database",
                t!("er.new_model.physical").to_string(),
                t!("er.new_model.physical_desc").to_string(),
            ),
            (
                "new-model-type-logical",
                SelectedLevel::Logical,
                "git-branch",
                t!("er.new_model.logical").to_string(),
                t!("er.new_model.logical_desc").to_string(),
            ),
            (
                "new-model-type-conceptual",
                SelectedLevel::Conceptual,
                "boxes",
                t!("er.new_model.conceptual").to_string(),
                t!("er.new_model.conceptual_desc").to_string(),
            ),
        ];

        let physical_ready = self.level != SelectedLevel::Physical || !self.drivers.is_empty();

        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .w_full()
            .min_w_0()
            .child(
                FormRow::new(
                    t!("er.new_model.name").to_string(),
                    Input::new(&self.name_input)
                        .id("new-model-name")
                        .w_full()
                        .min_w_0(),
                )
                .hug_label(),
            )
            .child(heading(t!("er.new_model.type").to_string()))
            .child(
                h_flex()
                    .gap_3()
                    .items_stretch()
                    .children(cards.into_iter().map(|(id, kind, icon, title, desc)| {
                        let active = self.level == kind;
                        v_flex()
                            .id(id)
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .p_3()
                            .gap_1()
                            .rounded_md()
                            .border_1()
                            .border_color(if active { p.accent } else { p.separator })
                            .bg(if active { p.row_selected } else { p.control_bg })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.level = kind;
                                this.error = None;
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        lucide(icon)
                                            .size(tokens::navigator::ROW_ICON.rems())
                                            .text_color(if active { p.accent } else { p.label }),
                                    )
                                    .child(
                                        div()
                                            .text_size(tokens::font::SIZE_BODY.rems())
                                            .text_color(p.label)
                                            .child(title),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(desc),
                            )
                    })),
            )
            .when(self.level == SelectedLevel::Physical, |col| {
                col.child(
                    v_flex()
                        .gap(tokens::form::ROW_GAP.rems())
                        .pt_2()
                        .border_t_1()
                        .border_color(p.separator)
                        .child(
                            FormRow::new(
                                t!("er.new_model.method").to_string(),
                                Select::new(&self.method_select).w_full().min_w_0(),
                            )
                            .hug_label(),
                        )
                        .child(
                            FormRow::new(
                                t!("er.new_model.database").to_string(),
                                Select::new(&self.driver_select).w_full().min_w_0(),
                            )
                            .hug_label(),
                        )
                        .child(
                            FormRow::new(
                                t!("er.new_model.version").to_string(),
                                Select::new(&self.version_select).w_full().min_w_0(),
                            )
                            .hug_label(),
                        ),
                )
            })
            .when_some(self.error.as_ref(), |col, err| {
                col.child(
                    div()
                        .id("new-model-error")
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.danger)
                        .child(err.clone()),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("new-model-cancel")
                            .label(t!("er.workspace.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("new-model-ok")
                            .primary()
                            .disabled(!physical_ready)
                            .label(t!("er.workspace.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            )
    }
}

struct NamePromptDialog {
    label: String,
    input: Entity<InputState>,
    error: Option<String>,
    validate: NameCheckFn,
    on_ok: NameOkCb,
}

impl NamePromptDialog {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.input.read(cx).value().trim().to_string();
        if let Err(msg) = (self.validate)(&name) {
            self.error = Some(msg);
            cx.notify();
            return;
        }
        let cb = self.on_ok.clone();
        window.close_dialog(cx);
        cb(name, window, cx);
    }
}

impl Render for NamePromptDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .w_full()
            .min_w_0()
            .child(
                FormRow::new(
                    self.label.clone(),
                    Input::new(&self.input)
                        .id("er-name-prompt-input")
                        .w_full()
                        .min_w_0(),
                )
                .hug_label(),
            )
            .when_some(self.error.as_ref(), |col, err| {
                col.child(
                    div()
                        .id("er-name-prompt-error")
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.danger)
                        .child(err.clone()),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("er-name-prompt-cancel")
                            .label(t!("er.workspace.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("er-name-prompt-ok")
                            .primary()
                            .label(t!("er.workspace.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}

/// Opens a compact name prompt dialog (used for New Diagram, New Data Dictionary,
/// Rename Workspace, New Database, and New Schema).
pub fn ask_name(
    title: String,
    label: String,
    initial: String,
    validate: impl Fn(&str) -> Result<(), String> + 'static,
    on_ok: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
    let focus = input.clone();
    let view = cx.new(|_| NamePromptDialog {
        label,
        input,
        error: None,
        validate: Rc::new(validate),
        on_ok: Rc::new(on_ok),
    });
    let view_ref = view.clone();
    window.open_dialog(cx, move |dialog, window, _| {
        confirm_with(
            dialog
                .w(tokens::dialog::SMALL_WIDTH.to_pixels(window.rem_size()))
                .title(title.clone()),
            &view_ref,
            NamePromptDialog::submit,
        )
        .child(view_ref.clone())
    });
    window.defer(cx, move |window, cx| {
        focus.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
    });
}

/// Auto-layout options dialog (`ModelAutoLayoutPanel`, 500×220pt, 70-models-er.md §6).
pub struct AutoLayoutDialog {
    quality_slider: Entity<SliderState>,
    distance_slider: Entity<SliderState>,
    options: AutoLayoutOptions,
    on_apply: LayoutApplyCb,
    _subs: Vec<Subscription>,
}

impl AutoLayoutDialog {
    pub fn open(
        current: AutoLayoutOptions,
        on_apply: impl Fn(AutoLayoutOptions, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let quality_slider = cx.new(|_| {
            SliderState::new()
                .min(1.0)
                .max(5.0)
                .step(1.0)
                .mapping(ValueMapping::Linear)
                .default_value(SliderValue::Single(f32::from(current.quality)))
        });
        let distance_slider = cx.new(|_| {
            SliderState::new()
                .min(1.0)
                .max(7.0)
                .step(1.0)
                .mapping(ValueMapping::Linear)
                .default_value(SliderValue::Single(f32::from(current.distance)))
        });
        let view = cx.new(|cx| {
            let sub_q = cx.subscribe(&quality_slider, |this: &mut Self, _, ev, cx| {
                let (SliderEvent::Change(val) | SliderEvent::Release(val)) = ev;
                this.options.quality = (val.start().round() as u8).clamp(1, 5);
                cx.notify();
            });
            let sub_d = cx.subscribe(&distance_slider, |this: &mut Self, _, ev, cx| {
                let (SliderEvent::Change(val) | SliderEvent::Release(val)) = ev;
                this.options.distance = (val.start().round() as u8).clamp(1, 7);
                cx.notify();
            });
            Self {
                quality_slider,
                distance_slider,
                options: current,
                on_apply: Rc::new(on_apply),
                _subs: vec![sub_q, sub_d],
            }
        });
        let view_ref = view.clone();
        window.open_dialog(cx, move |dialog, window, _| {
            confirm_with(
                dialog
                    .w(tokens::model::AUTO_LAYOUT_WIDTH.to_pixels(window.rem_size()))
                    .title(t!("er.diagram.auto_layout_title").to_string()),
                &view_ref,
                Self::confirm,
            )
            .child(view_ref.clone())
        });
    }

    fn reset_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.options = AutoLayoutOptions::default();
        self.quality_slider.update(cx, |s, cx| {
            s.set_value(
                SliderValue::Single(f32::from(self.options.quality)),
                window,
                cx,
            );
        });
        self.distance_slider.update(cx, |s, cx| {
            s.set_value(
                SliderValue::Single(f32::from(self.options.distance)),
                window,
                cx,
            );
        });
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opts = self.options;
        let cb = self.on_apply.clone();
        window.close_dialog(cx);
        cb(opts, window, cx);
    }
}

impl Render for AutoLayoutDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .w_full()
            .min_w_0()
            .child(
                FormRow::new(
                    format!(
                        "{} ({})",
                        t!("er.diagram.layout_quality"),
                        self.options.quality
                    ),
                    Slider::new(&self.quality_slider).w_full(),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    format!(
                        "{} ({})",
                        t!("er.diagram.object_distance"),
                        self.options.distance
                    ),
                    Slider::new(&self.distance_slider).w_full(),
                )
                .hug_label(),
            )
            .child(
                Checkbox::new("auto-layout-dimension")
                    .checked(self.options.auto_dimension)
                    .label(t!("er.diagram.auto_dimension").to_string())
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.options.auto_dimension = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("auto-layout-size-fit")
                    .checked(self.options.auto_size_to_fit)
                    .label(t!("er.diagram.auto_size_tables").to_string())
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.options.auto_size_to_fit = *checked;
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .justify_between()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.separator)
                    .child(
                        Button::new("auto-layout-default")
                            .outline()
                            .label(t!("er.workspace.default_btn").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_defaults(window, cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("auto-layout-cancel")
                                    .label(t!("er.workspace.cancel").to_string())
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("auto-layout-ok")
                                    .primary()
                                    .label(t!("er.workspace.ok").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm(window, cx);
                                    })),
                            ),
                    ),
            )
    }
}
