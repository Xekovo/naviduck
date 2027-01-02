//! Preferences window (10-shell.md §10): general, tabs, records, editor, code completion, auto
//! recovery and advanced pages.

mod env;
mod query;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, WindowBounds, WindowOptions, div,
};
use naviduck_app_state::settings::{Appearance, Language, RowShade, Settings, ThemeFamily};
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::object::ObjectRef;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, confirm_with, form_note, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

enum PreferencesWindow {
    Opening(Page),
    Open(AnyWindowHandle, Entity<Preferences>),
}
impl Global for PreferencesWindow {}

/// Opens the preferences (a single window) on the General page.
pub fn open(cx: &mut App) {
    open_page(Page::General, cx);
}

/// Opens the preferences window directly on the Plugins page.
pub fn open_plugins(cx: &mut App) {
    open_page(Page::Plugins, cx);
}

/// Opens the preferences window directly on the AI page.
pub fn open_ai(cx: &mut App) {
    open_page(Page::Ai, cx);
}

fn open_page(page: Page, cx: &mut App) {
    match cx.try_global::<PreferencesWindow>() {
        Some(PreferencesWindow::Opening(_)) => {
            cx.set_global(PreferencesWindow::Opening(page));
            return;
        }
        Some(PreferencesWindow::Open(handle, entity)) => {
            let handle = *handle;
            let entity = entity.clone();
            if cx.windows().contains(&handle) {
                entity.update(cx, |prefs, cx| {
                    prefs.page = page;
                    cx.notify();
                });
                if handle
                    .update(cx, |_, window, _| window.activate_window())
                    .is_err()
                {
                    // A shortcut dispatched from this window temporarily borrows its slot.
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, _| window.activate_window());
                    });
                }
                return;
            }
        }
        None => {}
    }
    let bounds = WindowBounds::Windowed(gpui_kit::Bounds::centered(
        None,
        tokens::preferences_window_size(),
        cx,
    ));
    let options = WindowOptions {
        window_bounds: Some(bounds),
        ..TitleBar::window_options()
    };
    cx.set_global(PreferencesWindow::Opening(page));
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| Preferences::new(page, window, cx))
    });
    cx.spawn(async move |cx| {
        let result = opening.await;
        cx.update(|cx| match result {
            Ok((handle, entity)) => {
                if let Some(PreferencesWindow::Opening(latest)) =
                    cx.try_global::<PreferencesWindow>()
                    && *latest != page
                {
                    let latest = *latest;
                    entity.update(cx, |prefs, cx| {
                        prefs.page = latest;
                        cx.notify();
                    });
                }
                cx.set_global(PreferencesWindow::Open(handle, entity));
            }
            Err(_) => {
                cx.remove_global::<PreferencesWindow>();
            }
        });
    })
    .detach();
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    General,
    Tabs,
    Records,
    Editor,
    CodeCompletion,
    AutoRecovery,
    Plugins,
    Ai,
    Environment,
    Advanced,
}

impl Page {
    fn slug(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Tabs => "tabs",
            Self::Records => "records",
            Self::Editor => "editor",
            Self::CodeCompletion => "code-completion",
            Self::AutoRecovery => "auto-recovery",
            Self::Plugins => "plugins",
            Self::Ai => "ai",
            Self::Environment => "environment",
            Self::Advanced => "advanced",
        }
    }
}

/// One row of the theme menu. The title is translated when drawn, so a language change updates it.
#[derive(Clone)]
struct ThemeOption {
    family: ThemeFamily,
}

impl SearchableListItem for ThemeOption {
    type Value = ThemeFamily;

    fn title(&self) -> SharedString {
        match self.family {
            ThemeFamily::Naviduck => "Naviduck".into(),
            ThemeFamily::Default => t!("prefs.theme_default").into(),
        }
    }

    fn value(&self) -> &Self::Value {
        &self.family
    }
}

struct Preferences {
    page: Page,
    theme: Entity<SelectState<Vec<ThemeOption>>>,
    records_per_page: Entity<InputState>,
    grid_font_pt: Entity<InputState>,
    query: query::QueryPrefs,
    env: env::EnvPrefs,
    plugins: Entity<naviduck_plugin::PluginsPage>,
    ai: Entity<naviduck_ai::AiPreferencesPage>,
}

impl Preferences {
    fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&ConnectionStore::global(cx), |_, _, cx| cx.notify())
            .detach();
        let families = [ThemeFamily::Naviduck, ThemeFamily::Default];
        let selected = families
            .iter()
            .position(|family| *family == Settings::global(cx).theme)
            .unwrap_or(0);
        let theme = cx.new(|cx| {
            SelectState::new(
                families
                    .into_iter()
                    .map(|family| ThemeOption { family })
                    .collect(),
                Some(IndexPath::default().row(selected)),
                window,
                cx,
            )
        });
        cx.subscribe_in(
            &theme,
            window,
            |_, _, event: &SelectEvent<Vec<ThemeOption>>, window, cx| {
                let SelectEvent::Confirm(Some(family)) = event else {
                    return;
                };
                let family = *family;
                if Settings::global(cx).theme == family {
                    return;
                }
                Settings::update(cx, |s| s.theme = family);
                crate::apply_theme(Some(window), cx);
            },
        )
        .detach();
        // Both fields apply on Return or when they lose focus, not per keystroke: typing "100"
        // would otherwise save the "10" on the way. A bad value goes back to the saved one.
        let per_page = Settings::global(cx).records_per_page.to_string();
        let records_per_page = cx.new(|cx| InputState::new(window, cx).default_value(per_page));
        cx.subscribe_in(
            &records_per_page,
            window,
            |_, input, e: &InputEvent, window, cx| {
                if !matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                match input.read(cx).value().trim().parse::<u64>() {
                    Ok(n) if n > 0 => Settings::update(cx, |s| s.records_per_page = n),
                    _ => {
                        let saved = Settings::global(cx).records_per_page.to_string();
                        input.update(cx, |s, cx| s.set_value(saved, window, cx));
                    }
                }
            },
        )
        .detach();
        let font = Settings::global(cx).grid_font_pt.to_string();
        let grid_font_pt = cx.new(|cx| InputState::new(window, cx).default_value(font));
        cx.subscribe_in(
            &grid_font_pt,
            window,
            |_, input, e: &InputEvent, window, cx| {
                if !matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                match input.read(cx).value().trim().parse::<f32>() {
                    Ok(n) if Settings::GRID_FONT_PT.contains(&n) => {
                        Settings::update(cx, |s| s.grid_font_pt = n);
                        cx.refresh_windows();
                    }
                    _ => {
                        let saved = Settings::global(cx).grid_font_pt.to_string();
                        input.update(cx, |s, cx| s.set_value(saved, window, cx));
                    }
                }
            },
        )
        .detach();
        let query = query::QueryPrefs::new(window, cx);
        let env = env::EnvPrefs::new(window, cx);
        let plugins = cx.new(naviduck_plugin::PluginsPage::new);
        let ai = cx.new(|cx| naviduck_ai::AiPreferencesPage::new(window, cx));
        Self {
            page,
            theme,
            records_per_page,
            grid_font_pt,
            query,
            env,
            plugins,
            ai,
        }
    }

    /// A Navicat-style section label ("Main Window:").
    fn section(title: impl Into<SharedString>) -> impl IntoElement {
        heading(SharedString::from(format!("{}:", title.into())))
    }

    /// One setting on a line: the label, then the control. Appearance and language
    /// are popups in Navicat; a horizontal radio group is the same row without a
    /// menu that would keep stale labels after a language change.
    fn setting_row(label: impl Into<SharedString>, control: impl IntoElement) -> impl IntoElement {
        h_flex()
            .gap_3()
            .items_center()
            .min_w_0()
            .child(label.into())
            .child(control)
    }

    /// Tabs (F-PREF-003): where editors open, and the startup screen.
    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::global(cx).clone();
        let p = palette(cx);
        let startup: Vec<ObjectRef> = s
            .startup_tabs
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect();
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(Self::section(t!("prefs.open_tabs").to_string()))
            .child(
                Checkbox::new("open-in-new-window")
                    .label(t!("prefs.open_in_new_window").to_string())
                    .checked(s.open_in_new_window)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.open_in_new_window = v);
                        cx.refresh_windows();
                    }),
            )
            .child(Self::section(t!("prefs.startup_screen").to_string()))
            .child(form_note(t!("prefs.startup_hint").to_string(), cx))
            .children(startup.into_iter().enumerate().map(|(ix, o)| {
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        truncated(("startup-tab", ix), o.name.clone())
                            .flex_1()
                            .text_color(p.label),
                    )
                    .child(
                        Button::new(("startup-remove", ix))
                            .ghost()
                            .xsmall()
                            .icon(lucide("minus"))
                            .on_click(move |_, _, cx| {
                                Settings::update(cx, |s| {
                                    if ix < s.startup_tabs.len() {
                                        s.startup_tabs.remove(ix);
                                    }
                                });
                                cx.refresh_windows();
                            }),
                    )
            }))
    }

    /// Records (F-PREF-005): "Limit records [n] records per page" on one line.
    fn render_records(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::global(cx).clone();
        let shades = [RowShade::None, RowShade::Alternate, RowShade::EveryThird];
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(Self::section(t!("prefs.records").to_string()))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Checkbox::new("limit-records")
                            .label(t!("prefs.limit_records").to_string())
                            .checked(s.limit_records)
                            .on_click(|v: &bool, _, cx| {
                                let v = *v;
                                Settings::update(cx, |s| s.limit_records = v);
                                cx.refresh_windows();
                            }),
                    )
                    .child(
                        Input::new(&self.records_per_page)
                            .w(tokens::form::FIELD_WIDTH_SHORT.rems())
                            .disabled(!s.limit_records),
                    )
                    .child(t!("prefs.records_per_page").to_string()),
            )
            .child(
                Checkbox::new("auto-begin-transaction")
                    .label(t!("prefs.auto_begin_transaction").to_string())
                    .checked(s.auto_begin_transaction)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.auto_begin_transaction = v);
                        cx.refresh_windows();
                    }),
            )
            .child(
                Checkbox::new("sync-record")
                    .label(t!("prefs.sync_record").to_string())
                    .checked(s.sync_record)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.sync_record = v);
                    }),
            )
            .child(Self::section(t!("prefs.grid").to_string()))
            .child(
                Checkbox::new("click-to-edit")
                    .label(t!("prefs.click_to_edit").to_string())
                    .checked(s.click_to_edit)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.click_to_edit = v);
                    }),
            )
            .child(
                Checkbox::new("use-default-grid-font")
                    .label(t!("prefs.use_default_font").to_string())
                    .checked(s.use_default_grid_font)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.use_default_grid_font = v);
                        cx.refresh_windows();
                    }),
            )
            .child(Self::setting_row(
                format!("{}:", t!("prefs.font_size")),
                Input::new(&self.grid_font_pt)
                    .w(tokens::form::FIELD_WIDTH_SHORT.rems())
                    .disabled(s.use_default_grid_font),
            ))
            .child(Self::setting_row(
                format!("{}:", t!("prefs.row_shading")),
                RadioGroup::horizontal("row-shade")
                    .selected_index(shades.iter().position(|a| *a == s.row_shade))
                    .child(Radio::new("shade-none").label(t!("prefs.shade_none").to_string()))
                    .child(
                        Radio::new("shade-alternate")
                            .label(t!("prefs.shade_alternate").to_string()),
                    )
                    .child(
                        Radio::new("shade-every-third")
                            .label(t!("prefs.shade_every_third").to_string()),
                    )
                    .on_click(move |ix: &usize, _, cx| {
                        let shade = shades[*ix];
                        Settings::update(cx, |s| s.row_shade = shade);
                        cx.refresh_windows();
                    }),
            ))
    }

    fn render_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = Settings::global(cx).clone();
        let appearances = [Appearance::System, Appearance::Light, Appearance::Dark];
        let languages = [Language::System, Language::ZhCn, Language::En];
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(Self::setting_row(
                format!("{}:", t!("prefs.theme")),
                Select::new(&self.theme)
                    .id("theme")
                    .w(tokens::form::POPUP_WIDTH_SHORT.rems()),
            ))
            .child(Self::setting_row(
                format!("{}:", t!("prefs.appearance")),
                RadioGroup::horizontal("appearance")
                    .selected_index(appearances.iter().position(|a| *a == s.appearance))
                    .child(Radio::new("system").label(t!("prefs.appearance_system").to_string()))
                    .child(Radio::new("light").label(t!("prefs.appearance_light").to_string()))
                    .child(Radio::new("dark").label(t!("prefs.appearance_dark").to_string()))
                    .on_click(move |ix: &usize, window, cx| {
                        let appearance = appearances[*ix];
                        Settings::update(cx, |s| s.appearance = appearance);
                        crate::apply_theme(Some(window), cx);
                    }),
            ))
            .child(Self::setting_row(
                format!("{}:", t!("prefs.language")),
                RadioGroup::horizontal("language")
                    .selected_index(languages.iter().position(|l| *l == s.language))
                    .child(Radio::new("lang-system").label(t!("prefs.language_system").to_string()))
                    .child(Radio::new("lang-zh").label("简体中文"))
                    .child(Radio::new("lang-en").label("English"))
                    .on_click(move |ix: &usize, _, cx| {
                        let language = languages[*ix];
                        Settings::update(cx, |s| s.language = language);
                        gpui_kit::component::set_locale(language.locale());
                        crate::menus::set_menus(cx);
                        cx.refresh_windows();
                    }),
            ))
            .child(Self::section(t!("prefs.main_window").to_string()))
            .child(
                Checkbox::new("show-schema-objects")
                    .label(t!("prefs.show_schema_objects").to_string())
                    .checked(s.show_schema_objects)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.show_schema_objects = v);
                        cx.refresh_windows();
                    }),
            )
            .child(
                Checkbox::new("show-table-children")
                    .label(t!("prefs.show_table_children").to_string())
                    .checked(s.show_table_children)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.show_table_children = v);
                        cx.refresh_windows();
                    }),
            )
            .child(
                Checkbox::new("show-system-objects")
                    .label(t!("prefs.show_system_objects").to_string())
                    .checked(s.show_system_objects)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.show_system_objects = v);
                        crate::menus::set_menus(cx);
                        naviduck_navigator::ObjectsPanel::drop_hidden_selections(cx);
                        naviduck_navigator::ObjectsPanel::refresh_count(cx);
                        cx.refresh_windows();
                    }),
            )
            .child(
                Checkbox::new("auto-connect")
                    .label(t!("prefs.auto_connect").to_string())
                    .checked(s.auto_connect_on_startup)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.auto_connect_on_startup = v);
                        cx.refresh_windows();
                    }),
            )
            .child(Self::section(t!("menu.check_updates").to_string()))
            .child(
                Checkbox::new("auto-update-check")
                    .label(t!("prefs.auto_update_check").to_string())
                    .checked(s.auto_update_check)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.auto_update_check = v);
                    }),
            )
            .child(
                Checkbox::new("update-prerelease")
                    .label(t!("prefs.update_prerelease").to_string())
                    .checked(s.include_prerelease(crate::update::is_nightly_build()))
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.update_prerelease = Some(v));
                    }),
            )
            .child(form_note(
                t!("prefs.update_prerelease_desc").to_string(),
                cx,
            ))
    }

    fn render_advanced(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let dir = naviduck_model::paths::config_dir().display().to_string();
        let is_master = ConnectionStore::global(cx).read(cx).is_master();
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(Self::section(t!("prefs.settings_location").to_string()))
            .child(
                truncated("settings-location", dir)
                    .w_full()
                    .text_color(p.label_secondary),
            )
            .child(
                Button::new("reveal")
                    .label(t!("prefs.reveal").to_string())
                    .on_click(|_, _, cx| {
                        cx.reveal_path(&naviduck_model::paths::config_dir());
                    }),
            )
            .child(Self::section(t!("prefs.master_password").to_string()))
            .child(div().text_color(p.label_secondary).child(if is_master {
                t!("prefs.master_enabled").to_string()
            } else {
                t!("prefs.master_disabled").to_string()
            }))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("master-set")
                            .label(
                                if is_master {
                                    t!("prefs.master_change")
                                } else {
                                    t!("prefs.master_set")
                                }
                                .to_string(),
                            )
                            .on_click(|_, window, cx| open_master_dialog(window, cx)),
                    )
                    .when(is_master, |r| {
                        r.child(
                            Button::new("master-clear")
                                .label(t!("prefs.master_clear").to_string())
                                .on_click(|_, window, cx| {
                                    clear_master_password(window, cx);
                                }),
                        )
                    }),
            )
    }
}

impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let pages = [
            (Page::General, t!("prefs.general")),
            (Page::Tabs, t!("prefs.tabs")),
            (Page::Records, t!("prefs.records")),
            (Page::Editor, t!("prefs.editor")),
            (Page::CodeCompletion, t!("prefs.code_completion_page")),
            (Page::AutoRecovery, t!("prefs.auto_recovery")),
            (Page::Plugins, t!("prefs.plugins")),
            (Page::Ai, t!("prefs.ai")),
            (Page::Environment, t!("prefs.environment")),
            (Page::Advanced, t!("prefs.advanced")),
        ];
        let page = self.page;
        let content = match page {
            Page::General => self.render_general(cx).into_any_element(),
            Page::Tabs => self.render_tabs(cx).into_any_element(),
            Page::Records => self.render_records(cx).into_any_element(),
            Page::Editor => self.render_editor(window, cx).into_any_element(),
            Page::CodeCompletion => self.render_completion(cx).into_any_element(),
            Page::AutoRecovery => self.render_recovery(cx).into_any_element(),
            Page::Plugins => self.plugins.clone().into_any_element(),
            Page::Ai => self.ai.clone().into_any_element(),
            Page::Environment => self.env.render(cx).into_any_element(),
            Page::Advanced => v_flex()
                .gap(tokens::form::ROW_GAP.rems())
                .child(self.render_advanced(cx))
                .child(self.render_logs(cx))
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .bg(p.window_bg)
            .text_color(p.label)
            .child(
                TitleBar::new().child(
                    div()
                        .flex_1()
                        .flex()
                        .justify_center()
                        .child(t!("prefs.title").to_string()),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        v_flex()
                            .w(tokens::preferences::NAV_WIDTH.rems())
                            .flex_none()
                            .py_2()
                            .border_r_1()
                            .border_color(p.separator)
                            .children(pages.into_iter().map(|(pg, label)| {
                                div()
                                    .id(SharedString::from(format!("prefs-page-{}", pg.slug())))
                                    .test_support()
                                    .mx_2()
                                    .px_3()
                                    .h(tokens::list::ROW_HEIGHT.rems())
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .when(pg == page, |d| {
                                        d.bg(p.selection).text_color(p.selection_text)
                                    })
                                    .child(label.to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.page = pg;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        v_flex()
                            .id("prefs-page")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p(tokens::form::MARGIN.rems())
                            .child(div().min_w_0().w_full().child(content)),
                    ),
            )
    }
}

/// Sets or changes the master password: the new password is entered twice.
pub fn open_master_dialog(window: &mut Window, cx: &mut App) {
    let first = cx.new(|cx| InputState::new(window, cx).masked(true));
    let second = cx.new(|cx| InputState::new(window, cx).masked(true));
    let view = cx.new(|_| MasterDialog {
        first: first.clone(),
        second,
        error: None,
    });
    window.open_dialog(cx, move |dialog, window, _| {
        confirm_with(dialog, &view, MasterDialog::confirm)
            .w(tokens::dialog::SMALL_WIDTH.to_pixels(window.rem_size()))
            .close_button(false)
            .child(view.clone())
    });
    window.defer(cx, move |window, cx| {
        first.update(cx, |state, cx| state.focus(window, cx));
    });
}

struct MasterDialog {
    first: Entity<InputState>,
    second: Entity<InputState>,
    error: Option<SharedString>,
}

impl MasterDialog {
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let a = self.first.read(cx).value().to_string();
        let b = self.second.read(cx).value().to_string();
        if a.is_empty() || a != b {
            self.error = Some(t!("prefs.master_mismatch").to_string().into());
            cx.notify();
            return;
        }
        let password = a.clone();
        let dialog = cx.entity().downgrade();
        let report = dialog.clone();
        let apply = move |password: String, window: &mut Window, cx: &mut App| {
            match naviduck_app_state::ai_bridge::set_master_password_all(Some(&password), cx) {
                Ok(dropped) => {
                    window.close_dialog(cx);
                    notify_dropped(&dropped, window, cx);
                }
                Err(e) => {
                    let _ = report.update(cx, |dialog, cx| {
                        dialog.error = Some(e.localized_message().into());
                        cx.notify();
                    });
                }
            }
        };
        if ConnectionStore::global(cx).read(cx).is_locked() {
            naviduck_connection::request_unlock(window, cx, move |ok, window, cx| {
                if ok {
                    apply(password, window, cx);
                } else {
                    let _ = dialog.update(cx, |dialog, cx| {
                        dialog.error = Some(
                            naviduck_app_state::store::StoreError::Locked
                                .localized_message()
                                .into(),
                        );
                        cx.notify();
                    });
                }
            });
            return;
        }
        apply(password, window, cx);
    }
}

fn clear_master_password(window: &mut Window, cx: &mut App) {
    let clear = |window: &mut Window, cx: &mut App| {
        match naviduck_app_state::ai_bridge::set_master_password_all(None, cx) {
            Ok(dropped) => notify_dropped(&dropped, window, cx),
            Err(e) => window.push_notification(e.localized_message(), cx),
        }
    };
    if ConnectionStore::global(cx).read(cx).is_locked() {
        naviduck_connection::request_unlock(window, cx, move |ok, window, cx| {
            if ok {
                clear(window, cx);
            } else {
                window.push_notification(
                    naviduck_app_state::store::StoreError::Locked.localized_message(),
                    cx,
                );
            }
        });
    } else {
        clear(window, cx);
    }
}

/// Saved passwords no key can open any more were dropped while re-encrypting; say whose.
fn notify_dropped(connections: &[String], window: &mut Window, cx: &mut App) {
    if connections.is_empty() {
        return;
    }
    let names = connections.join(", ");
    window.push_notification(t!("prefs.master_dropped", names = names).to_string(), cx);
}

impl Render for MasterDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(heading(t!("prefs.master_password").to_string()))
            .child(
                FormRow::new(
                    t!("prefs.master_new").to_string(),
                    Input::new(&self.first).w_full().min_w_0(),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("prefs.master_confirm").to_string(),
                    Input::new(&self.second).w_full().min_w_0(),
                )
                .hug_label(),
            )
            .when_some(self.error.clone(), |v, e| {
                v.child(FormRow::bare(div().text_color(p.danger).child(e)).hug_label())
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel")
                            .label(t!("prefs.cancel").to_string())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("ok")
                            .primary()
                            .label(t!("prefs.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            )
    }
}
