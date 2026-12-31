//! Preferences > Environment page (F-PREF-009): external editor and CLI tool paths.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, Window, div,
};
use naviduck_app_state::settings::{EnvironmentSettings, Settings};
use naviduck_model::paths::expand_home;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::form_note;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use super::Preferences;

type GetPath = fn(&EnvironmentSettings) -> &Option<String>;
type SetPath = fn(&mut EnvironmentSettings, Option<String>);

#[derive(Clone, Copy)]
enum PickerKind {
    /// Files or macOS `.app` bundles.
    AppOrFile,
    File,
    Directory,
}

struct EnvPathField {
    id: &'static str,
    input: Entity<InputState>,
    picker: PickerKind,
    get: GetPath,
    set: SetPath,
}

pub(super) struct EnvPrefs {
    external_editor: EnvPathField,
    mysqldump: EnvPathField,
    pg_dump: EnvPathField,
    sqlite3_dylib: EnvPathField,
    sqlplus: EnvPathField,
    mongosh: EnvPathField,
    mongodump: EnvPathField,
    mongorestore: EnvPathField,
    mongoimport: EnvPathField,
    mongoexport: EnvPathField,
    oracle_home: EnvPathField,
    tns_admin: EnvPathField,
}

fn path_field(
    id: &'static str,
    picker: PickerKind,
    get: GetPath,
    set: SetPath,
    window: &mut Window,
    cx: &mut Context<Preferences>,
) -> EnvPathField {
    let initial = get(&Settings::global(cx).environment)
        .clone()
        .unwrap_or_default();
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
    cx.subscribe_in(&input, window, move |_, input, e: &InputEvent, _, cx| {
        if !matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) {
            return;
        }
        let raw = input.read(cx).value().trim().to_string();
        let next = (!raw.is_empty()).then_some(raw);
        if *get(&Settings::global(cx).environment) != next {
            Settings::update(cx, |s| set(&mut s.environment, next));
            cx.refresh_windows();
        }
    })
    .detach();
    EnvPathField {
        id,
        input,
        picker,
        get,
        set,
    }
}

impl EnvPrefs {
    pub fn new(window: &mut Window, cx: &mut Context<Preferences>) -> Self {
        Self {
            external_editor: path_field(
                "env-external-editor",
                PickerKind::AppOrFile,
                |e| &e.external_editor,
                |e, v| e.external_editor = v,
                window,
                cx,
            ),
            mysqldump: path_field(
                "env-mysqldump",
                PickerKind::File,
                |e| &e.mysqldump_path,
                |e, v| e.mysqldump_path = v,
                window,
                cx,
            ),
            pg_dump: path_field(
                "env-pg-dump",
                PickerKind::File,
                |e| &e.pg_dump_path,
                |e, v| e.pg_dump_path = v,
                window,
                cx,
            ),
            sqlite3_dylib: path_field(
                "env-sqlite3-dylib",
                PickerKind::File,
                |e| &e.sqlite3_dylib_path,
                |e, v| e.sqlite3_dylib_path = v,
                window,
                cx,
            ),
            sqlplus: path_field(
                "env-sqlplus",
                PickerKind::File,
                |e| &e.sqlplus_path,
                |e, v| e.sqlplus_path = v,
                window,
                cx,
            ),
            mongosh: path_field(
                "env-mongosh",
                PickerKind::File,
                |e| &e.mongosh_path,
                |e, v| e.mongosh_path = v,
                window,
                cx,
            ),
            mongodump: path_field(
                "env-mongodump",
                PickerKind::File,
                |e| &e.mongodump_path,
                |e, v| e.mongodump_path = v,
                window,
                cx,
            ),
            mongorestore: path_field(
                "env-mongorestore",
                PickerKind::File,
                |e| &e.mongorestore_path,
                |e, v| e.mongorestore_path = v,
                window,
                cx,
            ),
            mongoimport: path_field(
                "env-mongoimport",
                PickerKind::File,
                |e| &e.mongoimport_path,
                |e, v| e.mongoimport_path = v,
                window,
                cx,
            ),
            mongoexport: path_field(
                "env-mongoexport",
                PickerKind::File,
                |e| &e.mongoexport_path,
                |e, v| e.mongoexport_path = v,
                window,
                cx,
            ),
            oracle_home: path_field(
                "env-oracle-home",
                PickerKind::Directory,
                |e| &e.oracle_home,
                |e, v| e.oracle_home = v,
                window,
                cx,
            ),
            tns_admin: path_field(
                "env-tns-admin",
                PickerKind::Directory,
                |e| &e.tns_admin,
                |e, v| e.tns_admin = v,
                window,
                cx,
            ),
        }
    }

    fn render_path_row(
        &self,
        label: String,
        field: &EnvPathField,
        disabled: bool,
        cx: &App,
    ) -> impl IntoElement {
        let p = palette(cx);
        let value = (field.get)(&Settings::global(cx).environment).clone();
        let has_value = value.as_deref().is_some_and(|v| !v.trim().is_empty());
        let exists = value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .is_some_and(|v| expand_home(v).exists());
        let input = field.input.clone();
        let input_clear = field.input.clone();
        let picker = field.picker;
        let set = field.set;
        let id = field.id;

        v_flex()
            .id(id)
            .test_support()
            .gap_1()
            .min_w_0()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .child(div().text_color(p.label).child(label))
                    .when(has_value, |row| {
                        row.child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(if exists { p.success } else { p.icon_orange })
                                .child(
                                    if exists {
                                        t!("prefs.env_path_valid")
                                    } else {
                                        t!("prefs.env_path_missing")
                                    }
                                    .to_string(),
                                ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .child(
                        Input::new(&field.input)
                            .flex_1()
                            .min_w_0()
                            .disabled(disabled),
                    )
                    .child(
                        Button::new(format!("{id}-choose"))
                            .small()
                            .label(t!("prefs.choose").to_string())
                            .disabled(disabled)
                            .on_click(move |_, window, cx| {
                                let opts = match picker {
                                    PickerKind::AppOrFile => gpui_kit::PathPromptOptions {
                                        files: true,
                                        directories: true,
                                        multiple: false,
                                        prompt: None,
                                    },
                                    PickerKind::File => gpui_kit::PathPromptOptions {
                                        files: true,
                                        directories: false,
                                        multiple: false,
                                        prompt: None,
                                    },
                                    PickerKind::Directory => gpui_kit::PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: false,
                                        prompt: None,
                                    },
                                };
                                let picked = cx.prompt_for_paths(opts);
                                let input = input.clone();
                                window
                                    .spawn(cx, async move |cx| {
                                        let Ok(Ok(Some(paths))) = picked.await else {
                                            return;
                                        };
                                        let Some(path) = paths.into_iter().next() else {
                                            return;
                                        };
                                        let text = path.display().to_string();
                                        let _ = cx.update(|window, cx| {
                                            input.update(cx, |s, cx| {
                                                s.set_value(text.clone(), window, cx);
                                            });
                                            Settings::update(cx, |s| {
                                                set(&mut s.environment, Some(text));
                                            });
                                            cx.refresh_windows();
                                        });
                                    })
                                    .detach();
                            }),
                    )
                    .when(has_value && !disabled, |row| {
                        row.child(
                            Button::new(format!("{id}-clear"))
                                .ghost()
                                .small()
                                .icon(lucide("x"))
                                .tooltip(t!("prefs.env_clear").to_string())
                                .on_click(move |_, window, cx| {
                                    input_clear.update(cx, |s, cx| {
                                        s.set_value(String::new(), window, cx);
                                    });
                                    Settings::update(cx, |s| set(&mut s.environment, None));
                                    cx.refresh_windows();
                                }),
                        )
                    }),
            )
    }

    pub(super) fn render(&self, cx: &mut Context<Preferences>) -> impl IntoElement {
        let env = Settings::global(cx).environment.clone();
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .min_w_0()
            .child(Preferences::section(
                t!("prefs.env_executables").to_string(),
            ))
            .child(self.render_path_row(
                t!("prefs.env_external_editor").to_string(),
                &self.external_editor,
                false,
                cx,
            ))
            .child(form_note(
                t!("prefs.env_external_editor_hint").to_string(),
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_mysqldump").to_string(),
                &self.mysqldump,
                false,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_pg_dump").to_string(),
                &self.pg_dump,
                false,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_sqlite3_dylib").to_string(),
                &self.sqlite3_dylib,
                false,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_sqlplus").to_string(),
                &self.sqlplus,
                false,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_mongosh").to_string(),
                &self.mongosh,
                false,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_mongodump").to_string(),
                &self.mongodump,
                false,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_mongorestore").to_string(),
                &self.mongorestore,
                false,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_mongoimport").to_string(),
                &self.mongoimport,
                false,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_mongoexport").to_string(),
                &self.mongoexport,
                false,
                cx,
            ))
            .child(Preferences::section(t!("prefs.env_oci").to_string()))
            .child(
                Checkbox::new("env-use-bundled-oci")
                    .label(t!("prefs.env_use_bundled_oci").to_string())
                    .checked(env.use_bundled_oci)
                    .on_click(|v: &bool, _, cx| {
                        let v = *v;
                        Settings::update(cx, |s| s.environment.use_bundled_oci = v);
                        cx.refresh_windows();
                    }),
            )
            .child(self.render_path_row(
                t!("prefs.env_oracle_home").to_string(),
                &self.oracle_home,
                env.use_bundled_oci,
                cx,
            ))
            .child(self.render_path_row(
                t!("prefs.env_tns_admin").to_string(),
                &self.tns_admin,
                env.use_bundled_oci,
                cx,
            ))
    }
}
