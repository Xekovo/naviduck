//! Preferences > AI page (`PreferencesAIModule`, `110-ai-assistant.md` §3).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue, ValueMapping};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};
use naviduck_app_state::ai_bridge::{AiStore, request_unlock};
use naviduck_app_state::settings::{AiEnterAction, AskAiLanguage, Settings};
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::ai::{AiAssistantProfile, AiProviderKind};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, confirm_with, form_note, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::client;
use crate::model_chooser::open_model_chooser;

#[derive(Clone)]
struct ProviderItem {
    provider: AiProviderKind,
}

impl SearchableListItem for ProviderItem {
    type Value = AiProviderKind;

    fn title(&self) -> SharedString {
        self.provider.display_name().into()
    }

    fn value(&self) -> &Self::Value {
        &self.provider
    }
}

#[derive(Clone)]
struct LanguageItem {
    lang: AskAiLanguage,
}

impl SearchableListItem for LanguageItem {
    type Value = AskAiLanguage;

    fn title(&self) -> SharedString {
        ask_language_label(self.lang).into()
    }

    fn value(&self) -> &Self::Value {
        &self.lang
    }
}

fn ask_language_label(lang: AskAiLanguage) -> String {
    match lang {
        AskAiLanguage::FollowApp => t!("ai.prefs.lang_follow_app").to_string(),
        AskAiLanguage::ZhCn => t!("ai.prefs.lang_zh_cn").to_string(),
        AskAiLanguage::ZhTw => t!("ai.prefs.lang_zh_tw").to_string(),
        AskAiLanguage::En => t!("ai.prefs.lang_en").to_string(),
        AskAiLanguage::Ja => t!("ai.prefs.lang_ja").to_string(),
        AskAiLanguage::Ko => t!("ai.prefs.lang_ko").to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TestStatus {
    Idle,
    Testing,
    Ok(String),
    Failed(String),
}

pub struct AiPreferencesPage {
    selected_id: Option<String>,
    name: Entity<InputState>,
    provider: Entity<SelectState<Vec<ProviderItem>>>,
    api_host: Entity<InputState>,
    api_key: Entity<InputState>,
    api_key_locked: bool,
    api_key_dirty: bool,
    model: Entity<InputState>,
    max_tokens: Entity<InputState>,
    temp_slider: Entity<SliderState>,
    instructions: Entity<EditorState>,
    context_limit: Entity<InputState>,
    ask_language: Entity<SelectState<Vec<LanguageItem>>>,
    syncing_form: bool,
    test_status: TestStatus,
    _subs: Vec<Subscription>,
}

impl AiPreferencesPage {
    pub fn test_status_summary(&self) -> Option<(&'static str, &str)> {
        match &self.test_status {
            TestStatus::Idle => None,
            TestStatus::Testing => Some(("testing", "")),
            TestStatus::Ok(msg) => Some(("ok", msg.as_str())),
            TestStatus::Failed(msg) => Some(("failed", msg.as_str())),
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let providers: Vec<ProviderItem> = AiProviderKind::ALL
            .iter()
            .copied()
            .map(|provider| ProviderItem { provider })
            .collect();
        let provider =
            cx.new(|cx| SelectState::new(providers, Some(IndexPath::default().row(0)), window, cx));
        let api_host = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("ai.prefs.api_host_placeholder").to_string())
        });
        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t!("ai.prefs.api_key_placeholder").to_string())
        });
        let model = cx.new(|cx| InputState::new(window, cx));
        let max_tokens = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("ai.prefs.max_tokens_placeholder").to_string())
        });
        let temp_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(2.0)
                .step(0.1)
                .mapping(ValueMapping::Linear)
                .default_value(SliderValue::Single(0.7))
        });
        let instructions = cx.new(|cx| EditorState::new(window, cx).line_number(false));

        let ctx_val = Settings::global(cx).ai.context_window_limit.to_string();
        let context_limit = cx.new(|cx| InputState::new(window, cx).default_value(ctx_val));

        let langs: Vec<LanguageItem> = AskAiLanguage::ALL
            .iter()
            .copied()
            .map(|lang| LanguageItem { lang })
            .collect();
        let lang_idx = AskAiLanguage::ALL
            .iter()
            .position(|l| *l == Settings::global(cx).ai.ask_ai_language)
            .unwrap_or(0);
        let ask_language = cx.new(|cx| {
            SelectState::new(langs, Some(IndexPath::default().row(lang_idx)), window, cx)
        });

        let mut subs = Vec::new();
        subs.push(
            cx.observe_in(&AiStore::global(cx), window, |this, _, window, cx| {
                this.ensure_selection(window, cx);
                cx.notify();
            }),
        );
        subs.push(cx.observe_in(
            &ConnectionStore::global(cx),
            window,
            |this, _, window, cx| {
                if this.api_key_locked && !ConnectionStore::global(cx).read(cx).is_locked() {
                    let id = this.selected_id.clone();
                    this.load_selected_into_form(id, window, cx);
                }
                cx.notify();
            },
        ));

        for field in [&name, &api_host, &model] {
            subs.push(
                cx.subscribe_in(field, window, |this, _, e: &InputEvent, window, cx| {
                    if this.syncing_form {
                        return;
                    }
                    if matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.save_selected_profile(None, window, cx);
                    }
                }),
            );
        }
        subs.push(cx.subscribe_in(
            &instructions,
            window,
            |this, _, e: &InputEvent, window, cx| {
                if this.syncing_form {
                    return;
                }
                if matches!(e, InputEvent::Blur) {
                    this.save_selected_profile(None, window, cx);
                }
            },
        ));

        subs.push(
            cx.subscribe_in(&api_key, window, |this, _, e: &InputEvent, window, cx| {
                if this.syncing_form {
                    return;
                }
                match e {
                    InputEvent::Change => {
                        this.api_key_dirty = true;
                    }
                    InputEvent::Blur | InputEvent::PressEnter { .. } if this.api_key_dirty => {
                        this.commit_api_key(window, cx);
                    }
                    _ => {}
                }
            }),
        );

        subs.push(cx.subscribe_in(
            &max_tokens,
            window,
            |this, input, e: &InputEvent, window, cx| {
                if this.syncing_form {
                    return;
                }
                if !matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let raw = input.read(cx).value().trim().to_string();
                if raw.is_empty() || raw.parse::<u32>().is_ok_and(|n| n > 0) {
                    this.save_selected_profile(None, window, cx);
                } else {
                    let saved = this
                        .selected_profile(cx)
                        .and_then(|p| p.max_tokens)
                        .map(|n| n.to_string())
                        .unwrap_or_default();
                    this.syncing_form = true;
                    input.update(cx, |s, cx| s.set_value(saved, window, cx));
                    this.syncing_form = false;
                }
            },
        ));

        subs.push(cx.subscribe_in(
            &provider,
            window,
            |this, _, event: &SelectEvent<Vec<ProviderItem>>, window, cx| {
                if this.syncing_form {
                    return;
                }
                let SelectEvent::Confirm(Some(new_provider)) = event else {
                    return;
                };
                this.change_provider(*new_provider, window, cx);
            },
        ));

        subs.push(cx.subscribe_in(
            &temp_slider,
            window,
            |this, _, event: &SliderEvent, window, cx| {
                if this.syncing_form {
                    return;
                }
                if matches!(event, SliderEvent::Change(_) | SliderEvent::Release(_)) {
                    this.save_selected_profile(None, window, cx);
                }
            },
        ));

        subs.push(cx.subscribe_in(
            &context_limit,
            window,
            |this, input, e: &InputEvent, window, cx| {
                if this.syncing_form
                    || !matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. })
                {
                    return;
                }
                match input.read(cx).value().trim().parse::<u32>() {
                    Ok(n) if n >= 512 => {
                        Settings::update(cx, |s| s.ai.context_window_limit = n);
                    }
                    _ => {
                        let saved = Settings::global(cx).ai.context_window_limit.to_string();
                        this.syncing_form = true;
                        input.update(cx, |s, cx| s.set_value(saved, window, cx));
                        this.syncing_form = false;
                    }
                }
            },
        ));

        subs.push(cx.subscribe_in(
            &ask_language,
            window,
            |_, _, event: &SelectEvent<Vec<LanguageItem>>, _, cx| {
                if let SelectEvent::Confirm(Some(lang)) = event {
                    let lang = *lang;
                    Settings::update(cx, |s| s.ai.ask_ai_language = lang);
                }
            },
        ));

        let initial_id = Settings::global(cx)
            .ai
            .active_assistant_id
            .clone()
            .filter(|id| AiStore::global(cx).read(cx).get(id).is_some())
            .or_else(|| {
                AiStore::global(cx)
                    .read(cx)
                    .assistants()
                    .first()
                    .map(|a| a.id.clone())
            });

        let mut page = Self {
            selected_id: None,
            name,
            provider,
            api_host,
            api_key,
            api_key_locked: false,
            api_key_dirty: false,
            model,
            max_tokens,
            temp_slider,
            instructions,
            context_limit,
            ask_language,
            syncing_form: false,
            test_status: TestStatus::Idle,
            _subs: subs,
        };
        page.load_selected_into_form(initial_id, window, cx);
        page
    }

    fn selected_profile(&self, cx: &App) -> Option<AiAssistantProfile> {
        let id = self.selected_id.as_deref()?;
        AiStore::global(cx).read(cx).get(id).cloned()
    }

    fn ensure_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = &self.selected_id
            && AiStore::global(cx).read(cx).get(id).is_some()
        {
            return;
        }
        let next = AiStore::global(cx)
            .read(cx)
            .assistants()
            .first()
            .map(|a| a.id.clone());
        self.load_selected_into_form(next, window, cx);
    }

    fn load_selected_into_form(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_id = id.clone();
        self.test_status = TestStatus::Idle;
        self.api_key_dirty = false;
        self.api_key_locked = false;
        self.syncing_form = true;

        if let Some(profile) = id
            .as_deref()
            .and_then(|id| AiStore::global(cx).read(cx).get(id).cloned())
        {
            self.name
                .update(cx, |s, cx| s.set_value(profile.name.clone(), window, cx));
            let prov_idx = AiProviderKind::ALL
                .iter()
                .position(|p| *p == profile.provider)
                .unwrap_or(0);
            self.provider.update(cx, |s, cx| {
                s.set_selected_index(Some(IndexPath::default().row(prov_idx)), window, cx);
            });
            self.api_host.update(cx, |s, cx| {
                s.set_value(profile.api_host.clone(), window, cx)
            });
            self.model
                .update(cx, |s, cx| s.set_value(profile.model.clone(), window, cx));
            let max_str = profile
                .max_tokens
                .map(|n| n.to_string())
                .unwrap_or_default();
            self.max_tokens
                .update(cx, |s, cx| s.set_value(max_str, window, cx));
            self.temp_slider.update(cx, |s, cx| {
                s.set_value(
                    SliderValue::Single(profile.temperature.clamp(0.0, 2.0)),
                    window,
                    cx,
                );
            });
            self.instructions.update(cx, |s, cx| {
                s.set_value(profile.instructions.clone(), window, cx)
            });

            let conn_store = ConnectionStore::global(cx);
            let profile_id = profile.id.clone();
            let revealed = conn_store.update(cx, |conn, cx| {
                AiStore::global(cx)
                    .read(cx)
                    .reveal_api_key(&profile_id, conn)
            });
            match revealed {
                Ok(Some(plain)) => {
                    self.api_key
                        .update(cx, |s, cx| s.set_value(plain, window, cx));
                }
                Ok(None) => {
                    self.api_key
                        .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                }
                Err(naviduck_app_state::store::StoreError::Locked) => {
                    self.api_key_locked = true;
                    self.api_key
                        .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                }
                Err(err) => {
                    self.test_status = TestStatus::Failed(err.localized_message());
                    self.api_key
                        .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                }
            }
        } else {
            self.name
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            self.api_host
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            self.api_key
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            self.model
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            self.max_tokens
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            self.instructions
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }

        self.syncing_form = false;
        cx.notify();
    }

    pub fn add_assistant(
        &mut self,
        provider: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base_name = provider.display_name();
        let existing_count = AiStore::global(cx)
            .read(cx)
            .assistants()
            .iter()
            .filter(|a| a.provider == provider)
            .count();
        let name = if existing_count == 0 {
            base_name.to_string()
        } else {
            format!("{base_name} {}", existing_count + 1)
        };
        let profile = AiAssistantProfile::new_for_provider(provider, name);
        let id = profile.id.clone();
        if let Err(err) =
            AiStore::global(cx).update(cx, |s, cx| s.upsert_assistant(profile, None, cx))
        {
            window.push_notification(err.localized_message(), cx);
            return;
        }
        if Settings::global(cx).ai.active_assistant_id.is_none() {
            Settings::update(cx, |s| s.ai.active_assistant_id = Some(id.clone()));
        }
        self.load_selected_into_form(Some(id), window, cx);
    }

    fn change_provider(
        &mut self,
        new_provider: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut profile) = self.selected_profile(cx) else {
            return;
        };
        let old_provider = profile.provider;
        if old_provider == new_provider {
            return;
        }
        let old_default_model = old_provider
            .suggested_models()
            .first()
            .copied()
            .unwrap_or("");
        let cur_model = self.model.read(cx).value().trim().to_string();
        let next_model = if cur_model.is_empty() || cur_model == old_default_model {
            new_provider
                .suggested_models()
                .first()
                .copied()
                .unwrap_or("")
                .to_string()
        } else {
            cur_model
        };
        let cur_name = self.name.read(cx).value().trim().to_string();
        let next_name = if cur_name.is_empty() || cur_name == old_provider.display_name() {
            new_provider.display_name().to_string()
        } else {
            cur_name
        };

        profile.provider = new_provider;
        profile.name = next_name.clone();
        profile.model = next_model.clone();
        profile.api_host = self.api_host.read(cx).value().trim().to_string();
        profile.instructions = self.instructions.read(cx).value().to_string();
        profile.temperature = self.temp_slider.read(cx).value().start().clamp(0.0, 2.0);
        profile.max_tokens = self
            .max_tokens
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0);

        self.syncing_form = true;
        self.name
            .update(cx, |s, cx| s.set_value(next_name, window, cx));
        self.model
            .update(cx, |s, cx| s.set_value(next_model, window, cx));
        self.syncing_form = false;

        if let Err(err) =
            AiStore::global(cx).update(cx, |s, cx| s.upsert_assistant(profile, None, cx))
        {
            window.push_notification(err.localized_message(), cx);
        }
    }

    fn save_selected_profile(
        &mut self,
        use_temperature_override: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut profile) = self.selected_profile(cx) else {
            return;
        };
        let entered_name = self.name.read(cx).value().trim().to_string();
        profile.name = if entered_name.is_empty() {
            profile.provider.display_name().to_string()
        } else {
            entered_name
        };
        profile.api_host = self.api_host.read(cx).value().trim().to_string();
        profile.model = self.model.read(cx).value().trim().to_string();
        profile.max_tokens = self
            .max_tokens
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0);
        if let Some(flag) = use_temperature_override {
            profile.use_temperature = flag;
        }
        profile.temperature = (self.temp_slider.read(cx).value().start() * 10.0).round() / 10.0;
        profile.instructions = self.instructions.read(cx).value().to_string();

        if let Err(err) =
            AiStore::global(cx).update(cx, |s, cx| s.upsert_assistant(profile, None, cx))
        {
            window.push_notification(err.localized_message(), cx);
        }
        cx.notify();
    }

    fn commit_api_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile(cx) else {
            return;
        };
        let plain = self.api_key.read(cx).value().trim().to_string();
        let update = if plain.is_empty() {
            Some(None)
        } else {
            Some(Some(plain.clone()))
        };
        if !plain.is_empty() && ConnectionStore::global(cx).read(cx).is_locked() {
            let weak = cx.entity().downgrade();
            request_unlock(window, cx, move |ok, window, cx| {
                if ok {
                    let _ = weak.update(cx, |this, cx| {
                        this.commit_api_key(window, cx);
                    });
                }
            });
            return;
        }
        match AiStore::global(cx).update(cx, |s, cx| s.upsert_assistant(profile, update, cx)) {
            Ok(()) => {
                self.api_key_dirty = false;
                self.api_key_locked = false;
            }
            Err(err) => {
                window.push_notification(err.localized_message(), cx);
            }
        }
    }

    fn confirm_remove_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile(cx) else {
            return;
        };
        let name = if profile.name.trim().is_empty() {
            profile.provider.display_name().to_string()
        } else {
            profile.name.clone()
        };
        let id = profile.id.clone();
        let page = cx.entity().downgrade();
        let dlg = cx.new(|_| RemoveAssistantDialog { id, name, page });
        window.open_dialog(cx, move |dialog, window, _| {
            confirm_with(dialog, &dlg, RemoveAssistantDialog::confirm)
                .w(tokens::dialog::SMALL_WIDTH.to_pixels(window.rem_size()))
                .close_button(false)
                .child(dlg.clone())
        });
    }

    fn resolved_api_key(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<String>, ()> {
        let val = self.api_key.read(cx).value().trim().to_string();
        if !val.is_empty() {
            return Ok(Some(val));
        }
        let Some(profile) = self.selected_profile(cx) else {
            return Ok(None);
        };
        if profile.api_key.is_none() {
            return Ok(None);
        }
        let conn_store = ConnectionStore::global(cx);
        let profile_id = profile.id.clone();
        let res = conn_store.update(cx, |conn, cx| {
            AiStore::global(cx)
                .read(cx)
                .reveal_api_key(&profile_id, conn)
        });
        match res {
            Ok(key) => Ok(key),
            Err(naviduck_app_state::store::StoreError::Locked) => {
                let weak = cx.entity().downgrade();
                request_unlock(window, cx, move |ok, window, cx| {
                    if ok {
                        let _ = weak.update(cx, |this, cx| {
                            let id = this.selected_id.clone();
                            this.load_selected_into_form(id, window, cx);
                        });
                    }
                });
                Err(())
            }
            Err(err) => {
                self.test_status = TestStatus::Failed(err.localized_message());
                cx.notify();
                Err(())
            }
        }
    }

    fn open_select_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile(cx) else {
            return;
        };
        let Ok(api_key) = self.resolved_api_key(window, cx) else {
            return;
        };
        let raw_host = self.api_host.read(cx).value().trim().to_string();
        let current_model = self.model.read(cx).value().trim().to_string();
        let weak = cx.entity().downgrade();
        open_model_chooser(
            profile.provider,
            raw_host,
            api_key,
            current_model,
            move |chosen, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.syncing_form = true;
                    this.model
                        .update(cx, |s, cx| s.set_value(chosen, window, cx));
                    this.syncing_form = false;
                    this.save_selected_profile(None, window, cx);
                });
            },
            window,
            cx,
        );
    }

    fn run_test_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile(cx) else {
            return;
        };
        let Ok(api_key) = self.resolved_api_key(window, cx) else {
            return;
        };
        let provider = profile.provider;
        let raw_host = self.api_host.read(cx).value().trim().to_string();
        let model = self.model.read(cx).value().trim().to_string();
        self.test_status = TestStatus::Testing;
        cx.notify();

        let model_for_task = model.clone();
        let job = naviduck_db::runtime::spawn(async move {
            client::test_connection(provider, &raw_host, api_key.as_deref(), &model_for_task).await
        });
        cx.spawn(async move |this, cx| {
            let result = match job.await {
                Ok(res) => res,
                Err(err) => Err(client::AiClientError::Network(err.to_string())),
            };
            let _ = this.update(cx, |this, cx| {
                this.test_status = match result {
                    Ok(out) => {
                        let msg = match (out.models_count, out.model_listed) {
                            (Some(_), Some(false)) => t!(
                                "ai.prefs.test_ok_model_missing",
                                ms = out.elapsed_ms,
                                model = model
                            )
                            .to_string(),
                            (Some(count), _) => t!(
                                "ai.prefs.test_ok_with_models",
                                ms = out.elapsed_ms,
                                count = count
                            )
                            .to_string(),
                            (None, _) => t!("ai.prefs.test_ok", ms = out.elapsed_ms).to_string(),
                        };
                        TestStatus::Ok(msg)
                    }
                    Err(err) => TestStatus::Failed(err.localized_message()),
                };
                cx.notify();
            });
        })
        .detach();
    }
}

struct RemoveAssistantDialog {
    id: String,
    name: String,
    page: gpui_kit::WeakEntity<AiPreferencesPage>,
}

impl RemoveAssistantDialog {
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(err) = AiStore::global(cx).update(cx, |s, cx| s.remove_assistant(&self.id, cx)) {
            window.push_notification(err.localized_message(), cx);
            return;
        }
        if Settings::global(cx).ai.active_assistant_id.as_deref() == Some(&self.id) {
            let next = AiStore::global(cx)
                .read(cx)
                .assistants()
                .first()
                .map(|a| a.id.clone());
            Settings::update(cx, |s| s.ai.active_assistant_id = next);
        }
        let page = self.page.clone();
        window.close_dialog(cx);
        let _ = page.update(cx, |this, cx| {
            this.selected_id = None;
            this.ensure_selection(window, cx);
        });
    }
}

impl Render for RemoveAssistantDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(heading(t!("ai.prefs.remove_assistant").to_string()))
            .child(
                div()
                    .text_color(palette(cx).label)
                    .child(t!("ai.prefs.remove_confirm", name = self.name).to_string()),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("ai-remove-cancel")
                            .label(t!("ai.prefs.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("ai-remove-ok")
                            .primary()
                            .label(t!("ai.prefs.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            )
    }
}

impl Render for AiPreferencesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let ai_prefs = Settings::global(cx).ai.clone();
        let assistants: Vec<AiAssistantProfile> =
            AiStore::global(cx).read(cx).assistants().to_vec();
        let selected = self.selected_profile(cx);
        let enter_actions = [AiEnterAction::SendMessage, AiEnterAction::NewLine];
        let enter_idx = enter_actions
            .iter()
            .position(|a| *a == ai_prefs.enter_action);

        let lang_idx = AskAiLanguage::ALL
            .iter()
            .position(|l| *l == ai_prefs.ask_ai_language)
            .unwrap_or(0);
        if self.ask_language.read(cx).selected_index(cx).map(|i| i.row) != Some(lang_idx) {
            // Keep language dropdown synced on language switch; SelectState translates titles dynamically.
        }

        let temp_display = format!("{:.1}", self.temp_slider.read(cx).value().start());

        let detail_pane = if let Some(profile) = selected {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(tokens::form::ROW_GAP.rems())
                .child(
                    FormRow::new(
                        t!("ai.prefs.name").to_string(),
                        Input::new(&self.name).id("ai-name").w_full().min_w_0(),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("ai.prefs.provider").to_string(),
                        Select::new(&self.provider).id("ai-provider").w_full(),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("ai.prefs.api_host").to_string(),
                        Input::new(&self.api_host).id("ai-host").w_full().min_w_0(),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("ai.prefs.api_key").to_string(),
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .child(
                                Input::new(&self.api_key)
                                    .id("ai-api-key")
                                    .w_full()
                                    .min_w_0(),
                            )
                            .when(self.api_key_locked, |col| {
                                col.child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .text_color(p.icon_orange)
                                                .child(t!("ai.prefs.api_key_locked").to_string()),
                                        )
                                        .child(
                                            Button::new("ai-unlock-key")
                                                .xsmall()
                                                .label(t!("ai.prefs.unlock_button").to_string())
                                                .on_click(cx.listener(|_, _, window, cx| {
                                                    let weak = cx.entity().downgrade();
                                                    request_unlock(
                                                        window,
                                                        cx,
                                                        move |ok, window, cx| {
                                                            if ok {
                                                                let _ = weak.update(cx, |this, cx| {
                                                                let id = this.selected_id.clone();
                                                                this.load_selected_into_form(
                                                                    id, window, cx,
                                                                );
                                                            });
                                                            }
                                                        },
                                                    );
                                                })),
                                        ),
                                )
                            }),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("ai.prefs.model").to_string(),
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .child(Input::new(&self.model).id("ai-model").flex_1().min_w_0())
                            .child(
                                Button::new("ai-select-model")
                                    .small()
                                    .icon(lucide("ellipsis"))
                                    .tooltip(t!("ai.prefs.select_model_tooltip").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_select_model(window, cx);
                                    })),
                            ),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("ai.prefs.max_tokens").to_string(),
                        Input::new(&self.max_tokens)
                            .id("ai-max-tokens")
                            .w(tokens::ai::PREFS_MAX_TOKENS_WIDTH.rems()),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("ai.prefs.temperature").to_string(),
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                Checkbox::new("ai-use-temperature")
                                    .checked(profile.use_temperature)
                                    .on_click(cx.listener(|this, v: &bool, window, cx| {
                                        this.save_selected_profile(Some(*v), window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .when(!profile.use_temperature, |d| d.opacity(0.45))
                                    .child(Slider::new(&self.temp_slider)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(if profile.use_temperature {
                                        p.label
                                    } else {
                                        p.label_secondary
                                    })
                                    .child(temp_display),
                            ),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("ai.prefs.instructions").to_string(),
                        div()
                            .w_full()
                            .h(tokens::ai::PREFS_INSTRUCTIONS_HEIGHT.rems())
                            .child(Editor::new(&self.instructions).size_full()),
                    )
                    .hug_label(),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Button::new("ai-test-connection")
                                .small()
                                .disabled(self.test_status == TestStatus::Testing)
                                .label(t!("ai.prefs.test_connection").to_string())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.run_test_connection(window, cx);
                                })),
                        )
                        .child(match &self.test_status {
                            TestStatus::Idle => div().into_any_element(),
                            TestStatus::Testing => div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("ai.prefs.testing_connection").to_string())
                                .into_any_element(),
                            TestStatus::Ok(msg) => h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .items_center()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.success)
                                .child(
                                    lucide("circle-check").size(tokens::navigator::ROW_ICON.rems()),
                                )
                                .child(truncated("ai-test-status", msg.clone()).flex_1())
                                .into_any_element(),
                            TestStatus::Failed(msg) => h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .items_center()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.danger)
                                .child(
                                    lucide("triangle-alert")
                                        .size(tokens::navigator::ROW_ICON.rems()),
                                )
                                .child(truncated("ai-test-status", msg.clone()).flex_1())
                                .into_any_element(),
                        }),
                )
                .into_any_element()
        } else {
            v_flex()
                .flex_1()
                .min_w_0()
                .min_h(tokens::ai::PREFS_LIST_MIN_HEIGHT.rems())
                .items_center()
                .justify_center()
                .p_4()
                .child(form_note(t!("ai.prefs.empty_hint").to_string(), cx))
                .into_any_element()
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("ai-show-features")
                    .label(t!("ai.prefs.show_ai_features").to_string())
                    .checked(ai_prefs.show_ai_features)
                    .on_click(|v: &bool, _, cx| {
                        let on = *v;
                        Settings::update(cx, |s| s.ai.show_ai_features = on);
                        cx.refresh_windows();
                    }),
            )
            .child(
                Checkbox::new("ai-enable-assistant")
                    .label(t!("ai.prefs.enable_ai_assistant").to_string())
                    .checked(ai_prefs.enable_ai_assistant)
                    .on_click(|v: &bool, _, cx| {
                        let on = *v;
                        Settings::update(cx, |s| s.ai.enable_ai_assistant = on);
                        cx.refresh_windows();
                    }),
            )
            .child(heading(format!("{}:", t!("ai.prefs.section_assistant"))))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .items_start()
                    .child(
                        v_flex()
                            .w(tokens::ai::PREFS_LIST_WIDTH.rems())
                            .flex_none()
                            .min_h(tokens::ai::PREFS_LIST_MIN_HEIGHT.rems())
                            .rounded_md()
                            .border_1()
                            .border_color(p.separator)
                            .bg(p.control_bg)
                            .overflow_hidden()
                            .child(
                                v_flex()
                                    .id("ai-assistant-list")
                                    .flex_1()
                                    .min_h(tokens::ai::PREFS_LIST_MIN_HEIGHT.rems())
                                    .overflow_y_scroll()
                                    .py_1()
                                    .children(assistants.into_iter().enumerate().map(|(ix, a)| {
                                        let active = self.selected_id.as_deref() == Some(&a.id);
                                        let title = if a.name.trim().is_empty() {
                                            a.provider.display_name().to_string()
                                        } else {
                                            a.name.clone()
                                        };
                                        let row_id = a.id.clone();
                                        v_flex()
                                            .id(("ai-assistant-row", ix))
                                            .test_support()
                                            .px_2()
                                            .py_1()
                                            .cursor_pointer()
                                            .when(active, |d| {
                                                d.bg(p.selection).text_color(p.selection_text)
                                            })
                                            .child(truncated(("ai-assistant-name", ix), title))
                                            .child(
                                                truncated(
                                                    ("ai-assistant-prov", ix),
                                                    a.provider.display_name(),
                                                )
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .text_color(if active {
                                                    p.selection_text
                                                } else {
                                                    p.label_secondary
                                                }),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.load_selected_into_form(
                                                    Some(row_id.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                    })),
                            )
                            .child(
                                h_flex()
                                    .h(tokens::form::ROW_HEIGHT.rems())
                                    .px_1()
                                    .gap_1()
                                    .border_t_1()
                                    .border_color(p.separator)
                                    .child(
                                        Button::new("ai-add-assistant")
                                            .ghost()
                                            .xsmall()
                                            .icon(lucide("plus"))
                                            .tooltip(t!("ai.prefs.add_assistant").to_string())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_assistant(
                                                    AiProviderKind::OpenAi,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("ai-remove-assistant")
                                            .ghost()
                                            .xsmall()
                                            .disabled(self.selected_id.is_none())
                                            .icon(lucide("minus"))
                                            .tooltip(t!("ai.prefs.remove_assistant").to_string())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_remove_selected(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(detail_pane),
            )
            .child(heading(format!("{}:", t!("ai.prefs.section_ui"))))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .min_w_0()
                    .child(t!("ai.prefs.enter_action").to_string())
                    .child(
                        RadioGroup::horizontal("ai-enter-action")
                            .selected_index(enter_idx)
                            .child(
                                Radio::new("ai-enter-send")
                                    .label(t!("ai.prefs.enter_send").to_string()),
                            )
                            .child(
                                Radio::new("ai-enter-newline")
                                    .label(t!("ai.prefs.enter_newline").to_string()),
                            )
                            .on_click(move |ix: &usize, _, cx| {
                                let act = enter_actions[*ix];
                                Settings::update(cx, |s| s.ai.enter_action = act);
                            }),
                    ),
            )
            .child(
                Checkbox::new("ai-enable-compare")
                    .label(t!("ai.prefs.enable_compare").to_string())
                    .checked(ai_prefs.enable_compare)
                    .on_click(|v: &bool, _, cx| {
                        let on = *v;
                        Settings::update(cx, |s| s.ai.enable_compare = on);
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .min_w_0()
                    .child(t!("ai.prefs.context_limit").to_string())
                    .child(
                        Input::new(&self.context_limit)
                            .id("ai-context-limit")
                            .w(tokens::ai::PREFS_MAX_TOKENS_WIDTH.rems()),
                    ),
            )
            .child(
                Checkbox::new("ai-auto-compact")
                    .label(t!("ai.prefs.auto_compact").to_string())
                    .checked(ai_prefs.auto_compact_enabled)
                    .on_click(|v: &bool, _, cx| {
                        let on = *v;
                        Settings::update(cx, |s| s.ai.auto_compact_enabled = on);
                    }),
            )
            .child(heading(format!("{}:", t!("ai.prefs.section_ask"))))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .min_w_0()
                    .child(t!("ai.prefs.language").to_string())
                    .child(
                        div()
                            .w(tokens::form::FIELD_WIDTH.rems())
                            .child(Select::new(&self.ask_language).id("ai-ask-language")),
                    ),
            )
    }
}

/// Registers an assistant directly in tests or callers without needing a window click.
#[doc(hidden)]
pub fn add_test_assistant(
    page: &Entity<AiPreferencesPage>,
    provider: AiProviderKind,
    window: &mut Window,
    cx: &mut App,
) {
    page.update(cx, |this, cx| this.add_assistant(provider, window, cx));
}
