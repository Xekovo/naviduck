//! "Select Model" modal dialog (`PreferencesAIModuleModelChooserWindowController`, 480x360).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div,
};
use naviduck_model::ai::AiProviderKind;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{confirm_with, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::client;

pub type ModelChosen = Rc<dyn Fn(String, &mut Window, &mut App)>;

pub struct SelectModelDialog {
    loading: bool,
    error: Option<String>,
    models: Vec<String>,
    selected: Option<String>,
    search: Entity<InputState>,
    on_select: ModelChosen,
}

pub fn open_model_chooser(
    provider: AiProviderKind,
    raw_host: String,
    api_key: Option<String>,
    current_model: String,
    on_select: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let cb: ModelChosen = Rc::new(on_select);
    let view = cx.new(|cx| {
        SelectModelDialog::new(provider, raw_host, api_key, current_model, cb, window, cx)
    });
    window.open_dialog(cx, move |dialog, window, _| {
        confirm_with(dialog, &view, SelectModelDialog::confirm)
            .w(tokens::ai::MODEL_CHOOSER_WIDTH.to_pixels(window.rem_size()))
            .close_button(false)
            .child(view.clone())
    });
}

impl SelectModelDialog {
    fn new(
        provider: AiProviderKind,
        raw_host: String,
        api_key: Option<String>,
        current_model: String,
        on_select: ModelChosen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("ai.model_chooser.search_placeholder").to_string())
        });
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();

        let selected = (!current_model.trim().is_empty()).then(|| current_model.trim().to_string());
        let job = naviduck_db::runtime::spawn(async move {
            client::fetch_models(provider, &raw_host, api_key.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let result = match job.await {
                Ok(res) => res,
                Err(err) => Err(client::AiClientError::Network(err.to_string())),
            };
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(models) => {
                        this.error = None;
                        this.models = models;
                        if this
                            .selected
                            .as_ref()
                            .is_none_or(|s| !this.models.iter().any(|m| m == s))
                        {
                            this.selected = this.models.first().cloned();
                        }
                    }
                    Err(err) => {
                        this.error = Some(err.localized_message());
                    }
                }
                cx.notify();
            });
        })
        .detach();

        Self {
            loading: true,
            error: None,
            models: Vec::new(),
            selected,
            search,
            on_select,
        }
    }

    fn filtered_models(&self, cx: &App) -> Vec<String> {
        let q = self.search.read(cx).value().trim().to_ascii_lowercase();
        self.models
            .iter()
            .filter(|m| q.is_empty() || m.to_ascii_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.selected.clone() else {
            return;
        };
        let cb = self.on_select.clone();
        window.close_dialog(cx);
        cb(model, window, cx);
    }
}

impl Render for SelectModelDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let filtered = self.filtered_models(cx);
        let list_body = if self.loading {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(p.label_secondary)
                .child(t!("ai.model_chooser.loading").to_string())
                .into_any_element()
        } else if let Some(err) = &self.error {
            h_flex()
                .size_full()
                .p_3()
                .gap_2()
                .items_start()
                .text_color(p.danger)
                .child(lucide("triangle-alert").size(tokens::navigator::ROW_ICON.rems()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(t!("ai.model_chooser.fetch_failed", reason = err).to_string()),
                )
                .into_any_element()
        } else if filtered.is_empty() {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(p.label_secondary)
                .child(t!("ai.model_chooser.empty").to_string())
                .into_any_element()
        } else {
            v_flex()
                .id("ai-model-list")
                .size_full()
                .overflow_y_scroll()
                .py_1()
                .children(filtered.into_iter().enumerate().map(|(ix, model)| {
                    let active = self.selected.as_deref() == Some(model.as_str());
                    let model_for_click = model.clone();
                    div()
                        .id(("ai-model-row", ix))
                        .test_support()
                        .h(tokens::ai::MANAGE_ROW_HEIGHT.rems())
                        .px_2()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .when(active, |d| d.bg(p.selection).text_color(p.selection_text))
                        .child(truncated(("ai-model-name", ix), model).flex_1())
                        .on_click(
                            cx.listener(move |this, e: &gpui_kit::ClickEvent, window, cx| {
                                this.selected = Some(model_for_click.clone());
                                if e.click_count() == 2 {
                                    this.confirm(window, cx);
                                } else {
                                    cx.notify();
                                }
                            }),
                        )
                }))
                .into_any_element()
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(heading(t!("ai.model_chooser.title").to_string()))
            .child(
                div()
                    .w_full()
                    .h(tokens::ai::MODEL_CHOOSER_LIST_HEIGHT.rems())
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .overflow_hidden()
                    .child(list_body),
            )
            .child(
                Input::new(&self.search)
                    .id("ai-model-search")
                    .h(tokens::form::ROW_HEIGHT.rems())
                    .w_full(),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("ai-model-cancel")
                            .label(t!("ai.prefs.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("ai-model-ok")
                            .primary()
                            .disabled(self.selected.is_none() || self.loading)
                            .label(t!("ai.prefs.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            )
    }
}
