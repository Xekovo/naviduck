//! Resolves secret fields before opening a connection: unlock the master password
//! first when one is set, and ask for any password that was not saved (F-CONN-020).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div,
};
use naviduck_app_state::store::{ConnectionStore, StoreError};
use naviduck_db::Secrets;
use naviduck_model::connection::{Connection, SecretField};
use naviduck_ui::skin::{FormRow, confirm_with, heading};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

type Then = Rc<RefCell<Option<Box<dyn FnOnce(Secrets, &mut Window, &mut App)>>>>;

/// After this many failed unlocks in one run, stop asking (spec §7).
const MAX_UNLOCK_FAILURES: u8 = 3;

pub fn resolve(
    id: String,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(Secrets, &mut Window, &mut App) + 'static,
) {
    let then: Then = Rc::new(RefCell::new(Some(Box::new(then))));
    resolve_inner(id, then, window, cx);
}

fn resolve_inner(id: String, then: Then, window: &mut Window, cx: &mut App) {
    let store = ConnectionStore::global(cx);
    let Some(conn) = store.read(cx).get(&id).cloned() else {
        return;
    };

    let supports_network = naviduck_session::DriverRegistry::supports_network(cx, &conn);
    let plugin_driver = naviduck_session::DriverRegistry::is_plugin_driver(cx, &conn.driver);
    let prompts_password = if plugin_driver {
        naviduck_session::DriverRegistry::shows_general_field(cx, &conn.driver, "password")
    } else {
        supports_network
    };
    let mut secrets = Secrets::default();
    let mut missing = Vec::new();
    for field in needed_fields(&conn, supports_network, prompts_password) {
        let saved = saved_flag(&conn, field, supports_network, plugin_driver);
        let value = if saved {
            match store.update(cx, |s, _| s.reveal(&id, field)) {
                Ok(v) => v,
                Err(StoreError::Locked) => {
                    if store.read(cx).unlock_failures < MAX_UNLOCK_FAILURES {
                        let id = id.clone();
                        let then = then.clone();
                        request_unlock(window, cx, move |_ok, window, cx| {
                            resolve_inner(id, then, window, cx);
                        });
                        return;
                    }
                    missing.push(field);
                    continue;
                }
                Err(e) => {
                    tracing::warn!("saved secret cannot be decrypted; asking for it: {e}");
                    missing.push(field);
                    continue;
                }
            }
        } else {
            missing.push(field);
            continue;
        };
        set(&mut secrets, field, value);
    }

    if missing.is_empty() {
        if let Some(f) = then.borrow_mut().take() {
            f(secrets, window, cx);
        }
        return;
    }
    let view = cx.new(|cx| AskPassword::new(conn, missing, secrets, then, window, cx));
    let first = view.read(cx).inputs.first().map(|(_, input)| input.clone());
    window.open_dialog(cx, move |dialog, window, _| {
        confirm_with(dialog, &view, AskPassword::confirm)
            .w(tokens::dialog::SMALL_WIDTH.to_pixels(window.rem_size()))
            .close_button(false)
            .child(view.clone())
    });
    if let Some(input) = first {
        window.defer(cx, move |window, cx| {
            input.update(cx, |state, cx| state.focus(window, cx));
        });
    }
}

fn needed_fields(
    conn: &Connection,
    supports_network: bool,
    prompts_password: bool,
) -> Vec<SecretField> {
    let mut fields = Vec::new();
    // SQLite only needs a password for an encrypted database. M1 does not support
    // that, so the field is read only when one was saved. Plugin file drivers that
    // declare a password field must prompt like network drivers.
    if prompts_password || conn.general.password.is_some() {
        fields.push(SecretField::Password);
    }
    if conn.ssh.enabled && supports_network {
        if conn.ssh.auth.uses_password() {
            fields.push(SecretField::SshPassword);
        }
        if conn.ssh.auth.uses_key() {
            fields.push(SecretField::SshPassphrase);
        }
    }
    fields
}

fn saved_flag(
    conn: &Connection,
    field: SecretField,
    supports_network: bool,
    plugin_driver: bool,
) -> bool {
    match field {
        SecretField::Password => {
            conn.general.save_password || (!supports_network && !plugin_driver)
        }
        SecretField::SshPassword => conn.ssh.save_password,
        SecretField::SshPassphrase => conn.ssh.save_passphrase,
    }
}

fn set(secrets: &mut Secrets, field: SecretField, value: Option<String>) {
    match field {
        SecretField::Password => secrets.password = value,
        SecretField::SshPassword => secrets.ssh_password = value,
        SecretField::SshPassphrase => secrets.ssh_passphrase = value,
    }
}

struct AskPassword {
    conn: Connection,
    inputs: Vec<(SecretField, Entity<InputState>)>,
    secrets: Secrets,
    save: bool,
    then: Then,
}

impl AskPassword {
    fn new(
        conn: Connection,
        missing: Vec<SecretField>,
        secrets: Secrets,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let inputs: Vec<_> = missing
            .into_iter()
            .map(|f| (f, cx.new(|cx| InputState::new(window, cx).masked(true))))
            .collect();
        Self {
            conn,
            inputs,
            secrets,
            save: false,
            then,
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut secrets = std::mem::take(&mut self.secrets);
        let mut to_save = Vec::new();
        for (field, input) in &self.inputs {
            let value = input.read(cx).value().to_string();
            to_save.push((*field, Some(value.clone())));
            set(&mut secrets, *field, Some(value).filter(|v| !v.is_empty()));
        }
        if self.save {
            let mut conn = self.conn.clone();
            for (field, _) in &self.inputs {
                match field {
                    SecretField::Password => conn.general.save_password = true,
                    SecretField::SshPassword => conn.ssh.save_password = true,
                    SecretField::SshPassphrase => conn.ssh.save_passphrase = true,
                }
            }
            let store = ConnectionStore::global(cx);
            if let Err(e) = store.update(cx, |s, cx| s.upsert(conn, &to_save, cx)) {
                window.push_notification(
                    t!("conn.password_not_saved", detail = e.localized_message()).to_string(),
                    cx,
                );
            }
        }
        window.close_dialog(cx);
        let then = self.then.borrow_mut().take();
        if let Some(f) = then {
            f(secrets, window, cx);
        }
    }
}

impl Render for AskPassword {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = t!("conn.ask_password_title", name = self.conn.name).to_string();
        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(heading(title))
            .children(
                self.inputs.iter().map(|(f, input)| {
                    FormRow::new(crate::secret_label(*f), field(input)).hug_label()
                }),
            )
            .child(
                FormRow::bare(
                    Checkbox::new("save")
                        .label(t!("conn.save_password").to_string())
                        .checked(self.save)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.save = *checked;
                            cx.notify();
                        })),
                )
                .hug_label(),
            )
            .child(footer(
                t!("conn.ok").to_string(),
                cx.listener(|this, _, window, cx| this.confirm(window, cx)),
            ))
    }
}

/// Dialog footer: Cancel and the primary button, aligned to the right.
pub(crate) fn footer(
    ok: String,
    on_ok: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    naviduck_ui::skin::dialog_footer(t!("conn.cancel").to_string(), ok, on_ok)
}

type UnlockThen = Rc<RefCell<Option<Box<dyn FnOnce(bool, &mut Window, &mut App)>>>>;

/// Runs `then` when a secret can be read. An unlocked store, or a machine key, calls `then(true)`
/// immediately. Cancel drops the callback. Three wrong passwords call `then(false)`.
pub fn request_unlock(
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(bool, &mut Window, &mut App) + 'static,
) {
    let store = ConnectionStore::global(cx);
    if !store.read(cx).is_locked() {
        then(true, window, cx);
        return;
    }
    if store.read(cx).unlock_failures >= MAX_UNLOCK_FAILURES {
        then(false, window, cx);
        return;
    }
    let then: UnlockThen = Rc::new(RefCell::new(Some(Box::new(then))));
    open_unlock(then, window, cx);
}

struct Unlock {
    input: Entity<InputState>,
    error: Option<SharedString>,
    then: UnlockThen,
}

fn open_unlock(then: UnlockThen, window: &mut Window, cx: &mut App) {
    let input = cx.new(|cx| InputState::new(window, cx).masked(true));
    let view = cx.new(|_| Unlock {
        input: input.clone(),
        error: None,
        then,
    });
    window.open_dialog(cx, move |dialog, window, _| {
        confirm_with(dialog, &view, Unlock::confirm)
            .w(tokens::dialog::SMALL_WIDTH.to_pixels(window.rem_size()))
            .close_button(false)
            .child(view.clone())
    });
    // `open_dialog` focuses the dialog itself, so a focus call before that does not stick.
    window.defer(cx, move |window, cx| {
        input.update(cx, |state, cx| state.focus(window, cx));
    });
}

/// A field that fills the dialog instead of the connection form's fixed 300pt width.
fn field(input: &Entity<InputState>) -> impl IntoElement {
    Input::new(input).w_full().min_w_0()
}

fn finish(unlock: &mut Unlock, ok: bool, window: &mut Window, cx: &mut Context<Unlock>) {
    let then = unlock.then.clone();
    window.close_dialog(cx);
    if let Some(done) = then.borrow_mut().take() {
        done(ok, window, cx);
    }
}

impl Unlock {
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.input.read(cx).value().to_string();
        let store = ConnectionStore::global(cx);
        match store.update(cx, |s, _| s.unlock(&password)) {
            Ok(()) => finish(self, true, window, cx),
            Err(_) => {
                if store.read(cx).unlock_failures >= MAX_UNLOCK_FAILURES {
                    finish(self, false, window, cx);
                    return;
                }
                self.error = Some(t!("conn.unlock_failed").to_string().into());
                self.input.update(cx, |s, cx| s.set_value("", window, cx));
                cx.notify();
            }
        }
    }
}

impl Render for Unlock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .child(heading(t!("conn.unlock_title").to_string()))
            .child(
                div()
                    .text_color(p.label_secondary)
                    .child(t!("conn.unlock_prompt").to_string()),
            )
            .child(
                FormRow::new(t!("conn.master_password").to_string(), field(&self.input))
                    .hug_label(),
            )
            .when_some(self.error.clone(), |this, e| {
                this.child(FormRow::bare(div().text_color(p.danger).child(e)).hug_label())
            })
            .child(footer(
                t!("conn.unlock").to_string(),
                cx.listener(|this, _, window, cx| this.confirm(window, cx)),
            ))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{Bounds, Role, TestAppContext, WindowBounds, WindowOptions, px, size};
    use naviduck_app_state::store::{ConnectionsFile, StoreEvent};
    use naviduck_model::crypto::{self, CryptoMode, Key};

    use super::*;

    fn block_writes(path: &std::path::Path, block: bool) -> bool {
        if !block {
            restore_writes(path);
            return true;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = path.parent().unwrap();
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();
            let probe = dir.join(format!(".naviduck-write-probe-{}", std::process::id()));
            let blocked = std::fs::File::create(&probe).is_err();
            let _ = std::fs::remove_file(&probe);
            if !blocked {
                restore_writes(path);
            }
            blocked
        }
        #[cfg(not(unix))]
        {
            let mut permissions = std::fs::metadata(path).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(path, permissions).unwrap();
            let blocked = std::fs::OpenOptions::new().write(true).open(path).is_err();
            if !blocked {
                restore_writes(path);
            }
            blocked
        }
    }

    #[allow(clippy::permissions_set_readonly_false)] // test helper; Windows needs the attribute cleared
    fn restore_writes(path: &std::path::Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = path.parent().unwrap();
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        #[cfg(not(unix))]
        {
            let Ok(mut permissions) = std::fs::metadata(path).map(|m| m.permissions()) else {
                return;
            };
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(path, permissions);
        }
    }
    struct Host;

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[gpui_kit::test]
    fn failed_password_save_still_uses_credentials_once(cx: &mut TestAppContext) {
        let _guard = env_lock();
        let home = std::env::temp_dir().join(format!(
            "naviduck-password-save-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: no other test in this binary reads the environment.
        unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };
        cx.update(|cx| {
            gpui_kit::init(cx);
            naviduck_ui::theme::init(cx);
            cx.set_reduce_motion(true);
        });
        for locked in [false, true] {
            let mut connection = Connection::new("mysql");
            connection.name = "Unsaved password fixture".into();
            connection.general.save_password = false;
            let id = connection.id.clone();
            let file = ConnectionsFile {
                crypto: if locked {
                    crypto::new_master("fixture-master").unwrap().0
                } else {
                    CryptoMode::Machine
                },
                connections: vec![connection],
                ..Default::default()
            };
            let path = home.join("connections.json");
            let disk = serde_json::to_vec(&file).unwrap();
            std::fs::write(&path, &disk).unwrap();
            if !locked && !block_writes(&path, true) {
                return;
            }
            cx.update(|cx| {
                naviduck_app_state::init(cx);
                if !locked {
                    ConnectionStore::global(cx).update(cx, |store, _| store.set_key(Key::random()));
                }
            });
            let (handle, _) = cx.update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            // raw-px: headless test window size
                            size(px(800.), px(600.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    |_, cx| cx.new(|_| Host),
                )
                .unwrap()
            });
            let changes = Rc::new(Cell::new(0));
            let changed = changes.clone();
            let _subscription = cx.update(|cx| {
                cx.subscribe(&ConnectionStore::global(cx), move |_, _: &StoreEvent, _| {
                    changed.set(changed.get() + 1);
                })
            });
            let calls = Rc::new(Cell::new(0));
            let called = calls.clone();
            cx.update_window(handle, |_, window, cx| {
                resolve(id.clone(), window, cx, move |secrets, _, _| {
                    called.set(called.get() + 1);
                    assert!(secrets.password.as_deref() == Some("fixture-session-password"));
                });
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert!(window.has_active_dialog(cx));
                let inputs = window.find_all_by_role(Role::PasswordInput);
                assert_eq!(inputs.len(), 1);
                let input_id = inputs[0].path().last().unwrap().clone();
                window.input("fixture-session-password", cx);
                window.click("save", cx);
                assert_eq!(window.find("save").checked(), Some(true));
                if locked {
                    window.click(input_id, cx);
                    window.press("enter", cx);
                } else {
                    window.click("ok", cx);
                }
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert!(!window.has_active_dialog(cx));
                assert_eq!(window.notifications(cx).len(), 1);
                assert!(window.try_find("save").is_none());
                window.press("enter", cx);
            })
            .unwrap();
            cx.run_until_parked();
            assert_eq!(
                calls.get(),
                1,
                "one connection attempt, including after another Enter"
            );
            assert_eq!(changes.get(), 0);
            cx.update(|cx| {
                let store = ConnectionStore::global(cx);
                assert!(store.read(cx).file() == &file);
                assert_eq!(store.read(cx).is_locked(), locked);
            });
            assert!(std::fs::read(&path).unwrap() == disk);
            if !locked {
                block_writes(&path, false);
            }
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A locked store asks for the master password before a save, not only when opening a connection.
    #[gpui_kit::test]
    fn a_locked_save_asks_for_the_master_password(cx: &mut TestAppContext) {
        let _guard = env_lock();
        let home =
            std::env::temp_dir().join(format!("naviduck-unlock-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };
        let file = ConnectionsFile {
            crypto: crypto::new_master("fixture-master").unwrap().0,
            ..Default::default()
        };
        std::fs::write(
            home.join("connections.json"),
            serde_json::to_vec(&file).unwrap(),
        )
        .unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            naviduck_ui::theme::init(cx);
            cx.set_reduce_motion(true);
            naviduck_app_state::init(cx);
            assert!(ConnectionStore::global(cx).read(cx).is_locked());
        });
        let (handle, _) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(800.), px(600.)), // raw-px: headless test window size
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| Host),
            )
            .unwrap()
        });
        let saved = Rc::new(Cell::new(false));
        let flag = saved.clone();
        cx.update_window(handle, |_, window, cx| {
            request_unlock(window, cx, move |ok, _, cx| {
                assert!(ok);
                let mut conn = naviduck_model::connection::Connection::new("sqlite");
                conn.name = "saved".into();
                conn.general.save_password = true;
                ConnectionStore::global(cx)
                    .update(cx, |store, cx| {
                        store.upsert(
                            conn,
                            &[(
                                naviduck_model::connection::SecretField::Password,
                                Some("pw".into()),
                            )],
                            cx,
                        )
                    })
                    .unwrap();
                flag.set(true);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.has_active_dialog(cx));
            window.input("fixture-master", cx);
            window.click("ok", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(saved.get(), "unlock lets the save run");
        cx.update(|cx| assert!(!ConnectionStore::global(cx).read(cx).is_locked()));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn file_plugin_password_prompts_and_sqlite_keeps_its_legacy_rule() {
        let mut file_driver = Connection::new("com.example.file");
        file_driver.general.save_password = false;
        file_driver.general.password = None;
        assert!(needed_fields(&file_driver, false, true).contains(&SecretField::Password));
        assert!(!saved_flag(
            &file_driver,
            SecretField::Password,
            false,
            true
        ));
        assert!(needed_fields(&file_driver, false, false).is_empty());

        let sqlite = Connection::new("sqlite");
        assert!(needed_fields(&sqlite, false, false).is_empty());
        assert!(saved_flag(&sqlite, SecretField::Password, false, false));
    }
}
