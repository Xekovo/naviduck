//! naviduck app shell: initializes every layer, the menu bar and the main window (10-shell.md §1).

// The Action derive macro emits `gpui::` paths
extern crate gpui_kit as gpui;

rust_i18n::i18n!("locales", fallback = "en");

pub mod actions;
pub mod cli;
mod command_palette;
mod editors;
pub mod main_window;
mod menu_catalog;
mod menus;
mod opening;
mod popout;
pub mod preferences;
#[cfg(target_os = "macos")]
mod print_macos;
pub mod state;
mod update;

use gpui_kit::component::{TitleBar, WindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Global, WindowBounds, WindowOptions,
};
use naviduck_app_state::settings::Settings;
use naviduck_ui::{NaviduckAssets, tokens};
use rust_i18n::t;

use actions::*;
use main_window::MainWindow;
use naviduck_model::migration::{FailureKind, MigrationFailure, MigrationReport};
use state::AppState;

const REPO: &str = "https://github.com/ekovovo/naviduck";

#[derive(Clone, Default)]
struct StartupMigration(MigrationReport);

impl Global for StartupMigration {}

fn log_migration_report(report: &MigrationReport) {
    if !report.migrated.is_empty() {
        let paths: Vec<String> = report
            .migrated
            .iter()
            .map(|m| {
                let from = m
                    .from_version
                    .map(|v| format!("v{v}"))
                    .unwrap_or_else(|| "legacy".to_string());
                format!("{} ({from} -> v{})", m.path.display(), m.to_version)
            })
            .collect();
        tracing::info!(
            migrated = ?paths,
            backup_dir = ?report.backup_dir,
            "migrated configuration files"
        );
    }
    for failure in &report.failures {
        tracing::error!(
            path = %failure.path.display(),
            kind = ?failure.kind,
            detail = %failure.detail,
            "configuration migration failed; original file preserved"
        );
    }
}

fn format_failure_reason(failure: &MigrationFailure) -> String {
    match &failure.kind {
        FailureKind::Io => t!("migration.reason_io", detail = failure.detail).to_string(),
        FailureKind::InvalidJson => t!("migration.reason_invalid_json").to_string(),
        FailureKind::InvalidVersion => t!("migration.reason_invalid_version").to_string(),
        FailureKind::FutureVersion { found, supported } => t!(
            "migration.reason_future_version",
            found = found,
            supported = supported
        )
        .to_string(),
        FailureKind::UnexpectedFormat => t!("migration.reason_unexpected_format").to_string(),
        FailureKind::BackupFailed => {
            t!("migration.reason_backup_failed", detail = failure.detail).to_string()
        }
        FailureKind::StepFailed => {
            t!("migration.reason_step_failed", detail = failure.detail).to_string()
        }
        FailureKind::WriteFailed => {
            t!("migration.reason_write_failed", detail = failure.detail).to_string()
        }
    }
}

pub fn startup_migration_report(cx: &App) -> Option<&MigrationReport> {
    cx.try_global::<StartupMigration>().map(|s| &s.0)
}

/// Shows an error alert if any configuration file failed to migrate at startup.
pub fn present_migration_failures(window: &mut gpui_kit::Window, cx: &mut App) {
    let Some(report) = startup_migration_report(cx).cloned() else {
        return;
    };
    if !report.has_failures() {
        return;
    }
    let files = report
        .failures
        .iter()
        .map(|f| format!("• {}: {}", f.path.display(), format_failure_reason(f)))
        .collect::<Vec<_>>()
        .join("\n");
    let backup_note = match &report.backup_dir {
        Some(dir) => t!(
            "migration.backup_location",
            path = dir.display().to_string()
        )
        .to_string(),
        None => t!("migration.backup_none").to_string(),
    };
    let description = t!(
        "migration.failed_body",
        files = files,
        backup_note = backup_note
    )
    .to_string();
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title(t!("migration.failed_title").to_string())
            .description(description.clone())
            .ok_text(t!("dialog.ok").to_string())
    });
}

/// The app log goes to the log folder from the preferences; "diagnostic log" records debug
/// messages too (F-PREF-010). A changed folder applies at the next start.
fn init_logging() -> (Settings, tracing_appender::non_blocking::WorkerGuard) {
    let settings = Settings::load();
    let dir = settings.log_dir();
    naviduck_db::log::set_dir(dir.clone());
    let level = if settings.diagnostic_log {
        "debug"
    } else {
        "info"
    };
    let appender = tracing_appender::rolling::daily(dir, "naviduck.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("NAVIDUCK_LOG")
                .unwrap_or_else(|_| level.into()),
        )
        .with_writer(writer)
        .with_ansi(false)
        .init();
    (settings, guard)
}

pub fn run() {
    let migration =
        naviduck_model::migration::migrate_config_dir(&naviduck_model::paths::config_dir());
    let (settings, _log_guard) = init_logging();
    log_migration_report(&migration);
    update::arm_smoke_watchdog();
    let app = gpui_kit::application().with_assets(NaviduckAssets);
    // `on_reopen` borrows the app; `run` takes it. The borrow ends on this line.
    app.on_reopen(present_main_window);
    app.run(move |cx| {
        init_with_settings_and_migration(cx, settings, migration);
        cx.set_app_identity("com.ekovovo.naviduck", "Naviduck");
        set_dock_icon();
        register_app_menus(cx);
        register_app_actions(cx);

        let state = cx.global::<AppState>().clone();
        open_main_window(state, true, cx);
        cx.on_app_quit(|cx| {
            naviduck_plugin::shutdown_all(cx);
            naviduck_query::flush_on_quit(cx);
            naviduck_er::flush_on_quit(cx);
            save_foreground_main(cx);
            async {}
        })
        .detach();
        cx.activate(true);
    });
}

/// Initializes every layer (no platform UI such as the menu bar, so headless rendering uses it too).
pub fn init(cx: &mut App) {
    let migration =
        naviduck_model::migration::migrate_config_dir(&naviduck_model::paths::config_dir());
    init_with_settings_and_migration(cx, Settings::load(), migration);
}

/// Like [`init`], with settings already read by the caller.
pub fn init_with_settings(cx: &mut App, settings: Settings) {
    init_with_settings_and_migration(cx, settings, MigrationReport::default());
}

fn init_with_settings_and_migration(cx: &mut App, settings: Settings, migration: MigrationReport) {
    use gpui_kit::component as gpui_component;
    rust_i18n::extend!(gpui_component);
    gpui_kit::init(cx);
    naviduck_app_state::init_with_settings(cx, settings);
    gpui_kit::component::set_locale(Settings::global(cx).language.locale());
    naviduck_ui::theme::init(cx);
    naviduck_ui::tabs::init(cx);
    naviduck_session::init(cx);
    naviduck_connection::init(cx);
    naviduck_navigator::init(cx);
    naviduck_grid::init(cx);
    naviduck_query::init(cx);
    naviduck_designer::init(cx);
    naviduck_transfer::init(cx);
    naviduck_transfer::register_main_window_forwarder(
        |action, cx| {
            let target = cx
                .try_global::<ForegroundMain>()
                .map(|m| m.window)
                .filter(|h| cx.windows().contains(h))
                .or_else(|| front_window(cx));
            let Some(window) = target else {
                return;
            };
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    window.dispatch_action(action, cx);
                });
            });
        },
        cx,
    );
    naviduck_automation::init(cx);
    naviduck_automation::register_main_window_forwarder(
        |action, cx| {
            let target = cx
                .try_global::<ForegroundMain>()
                .map(|m| m.window)
                .filter(|h| cx.windows().contains(h))
                .or_else(|| front_window(cx));
            let Some(window) = target else {
                return;
            };
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    window.dispatch_action(action, cx);
                });
            });
        },
        cx,
    );
    naviduck_er::init(cx);
    naviduck_ai::init(cx);
    naviduck_app_state::ai_bridge::register_unlock_requester(
        cx,
        std::rc::Rc::new(|window, cx, done| {
            naviduck_connection::request_unlock(window, cx, done);
        }),
    );
    #[cfg(target_os = "macos")]
    naviduck_er::actions::register_diagram_print_hook(
        std::sync::Arc::new(print_macos::print_pdf_file),
        cx,
    );
    menu_catalog::init(cx);
    naviduck_plugin::init(cx);
    register_host_ui_hooks(cx);
    let mut state = AppState::load();
    state.migration_blocked = migration.has_failure_for(std::path::Path::new("state.json"));
    cx.set_global(StartupMigration(migration));
    cx.set_global(state);
}

/// The theme family and appearance from the settings, then the user's syntax colors.
pub fn apply_theme(window: Option<&mut gpui_kit::Window>, cx: &mut App) {
    use gpui_kit::component::ActiveTheme as _;
    use naviduck_app_state::settings::ThemeFamily as Saved;
    use naviduck_ui::theme::ThemeFamily as Active;
    let s = Settings::global(cx).clone();
    let family = match s.theme {
        Saved::Naviduck => Active::Naviduck,
        Saved::Default => Active::Default,
    };
    naviduck_ui::theme::apply_family(family, cx);
    naviduck_ui::theme::apply_appearance(s.appearance.is_dark(), window, cx);
    if family == Active::Default {
        naviduck_ui::theme::pin_layout_font(cx);
    }
    let colors = if cx.theme().is_dark() {
        &s.syntax_colors.dark
    } else {
        &s.syntax_colors.light
    };
    naviduck_ui::theme::apply_syntax_colors(colors, cx);
}

pub fn main_window_options(state: &AppState, cx: &mut App) -> WindowOptions {
    let bounds = state.window.map(|f| f.to_bounds()).unwrap_or_else(|| {
        WindowBounds::Windowed(Bounds::centered(None, tokens::default_window_size(), cx))
    });
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(tokens::min_window_size()),
        ..TitleBar::window_options()
    }
}

/// The main window last opened. Quit saves this one, including after a Dock reopen
/// replaced the window created at startup.
struct ForegroundMain {
    window: AnyWindowHandle,
    view: gpui_kit::WeakEntity<MainWindow>,
}

impl Global for ForegroundMain {}

struct OpeningMainWindow;
impl Global for OpeningMainWindow {}

fn open_main_window(state: AppState, startup: bool, cx: &mut App) {
    if cx.has_global::<OpeningMainWindow>() {
        return;
    }
    cx.set_global(OpeningMainWindow);
    let options = main_window_options(&state, cx);
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        apply_theme(Some(window), cx);
        update::arm_smoke_window(window);
        let view = cx.new(|cx| MainWindow::new(state, window, cx));
        if startup {
            if !update::is_smoke_test() {
                update::startup_check(window, cx);
            }
            if Settings::global(cx).auto_connect_on_startup {
                naviduck_connection::auto_connect(window, cx);
            }
            view.update(cx, |v, cx| v.open_startup_tabs(window, cx));
        }
        view
    });
    cx.spawn(async move |cx| {
        let result = opening.await;
        cx.update(|cx| {
            cx.remove_global::<OpeningMainWindow>();
            let Ok((window, view)) = result else {
                tracing::error!("cannot open the main window");
                if startup {
                    cx.quit();
                }
                return;
            };
            cx.set_global(ForegroundMain {
                window,
                view: view.downgrade(),
            });
            if startup {
                // The recovery and migration dialogs need the window root, which exists only after open_window returns.
                let _ = window.update(cx, |_, window, cx| {
                    view.update(cx, |v, cx| v.check_recovery(window, cx));
                    present_migration_failures(window, cx);
                });
            }
        });
    })
    .detach();
}

fn save_foreground_main(cx: &mut App) {
    let Some(main) = cx.try_global::<ForegroundMain>() else {
        return;
    };
    let window = main.window;
    let Some(view) = main.view.upgrade() else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        view.update(cx, |v, cx| v.save_state(window, cx))
    });
}

/// Brings the main window forward. A window that is still open, including a
/// minimized one, is activated. With none left, opens one from the saved state
/// and skips startup work (update check, auto-connect, startup tabs, recovery).
/// The Dock icon and Window > Show Main Window both call this.
pub fn present_main_window(cx: &mut App) {
    // A closed main window can still have a tracked handle, so ask the open
    // windows whether it is still there.
    if let Some(window) = cx.try_global::<ForegroundMain>().map(|main| main.window)
        && cx.windows().contains(&window)
    {
        // Menu commands run inside the key window's update, where that same
        // window's slot is empty and updating it again fails. Activate after
        // the slot is back instead of opening a second main window.
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_err()
        {
            cx.defer(move |cx| {
                if let Err(err) = window.update(cx, |_, window, _| window.activate_window()) {
                    tracing::warn!(%err, "cannot activate the main window");
                }
            });
        }
        cx.activate(true);
        return;
    }
    let state = cx.global::<AppState>().clone();
    open_main_window(state, false, cx);
    cx.activate(true);
}

/// The key window, else the frontmost, else any window GPUI still has open.
fn front_window(cx: &App) -> Option<gpui_kit::AnyWindowHandle> {
    cx.active_window()
        .or_else(|| cx.window_stack().and_then(|stack| stack.into_iter().next()))
        .or_else(|| cx.windows().into_iter().next())
}

/// Menu actions are dispatched inside `window.update`. Updating that same
/// window again finds its slot empty and the `Result` was ignored, so the
/// click did nothing. Run after this update puts the window back.
fn on_front_window(cx: &mut App, f: impl FnOnce(&mut gpui_kit::Window, &mut App) + 'static) {
    let Some(window) = front_window(cx) else {
        tracing::warn!("menu action had no window");
        return;
    };
    cx.defer(move |cx| {
        if let Err(err) = window.update(cx, |_, window, cx| f(window, cx)) {
            tracing::warn!(%err, "menu action could not reach its window");
        }
    });
}

/// Registers shortcuts before menus and keeps menu contents synchronized with settings and tabs.
/// Call once after initialization, before opening the main window.
pub fn register_app_menus(cx: &mut App) {
    menus::bind_keys(cx);
    menus::set_menus(cx);
    cx.observe_global::<Settings>(menus::set_menus).detach();
    cx.observe_global::<naviduck_ui::tabs::ActiveMenu>(menus::set_menus)
        .detach();
    if let Some(host) = naviduck_plugin::PluginHost::try_global(cx) {
        cx.observe(&host, |_, cx| menus::set_menus(cx)).detach();
    }
    if let Some(sessions) = naviduck_session::sessions::Sessions::try_global(cx) {
        cx.observe(&sessions, |_, cx| menus::set_menus(cx)).detach();
    }
    if let Some(ws) = naviduck_app_state::workspace::Workspace::try_global(cx) {
        cx.observe(&ws, |_, cx| menus::set_menus(cx)).detach();
    }
}

fn register_host_ui_hooks(cx: &mut App) {
    use naviduck_app_state::registry::HostUiHooks;
    use naviduck_app_state::workspace::{Selection, Workspace};
    use naviduck_session::sessions::Sessions;
    use std::sync::Arc;

    cx.set_global(HostUiHooks {
        has_open_connection: Arc::new(|cx| {
            Sessions::try_global(cx).is_some_and(|s| s.read(cx).any_open())
        }),
        has_active_grid: Arc::new(|cx| naviduck_grid::active_grid(cx).is_some()),
        has_grid_selection: Arc::new(|cx| {
            naviduck_grid::active_grid(cx).is_some_and(|g| g.read(cx).has_selection(cx))
        }),
        has_active_editor: Arc::new(|cx| naviduck_query::active_editor(cx).is_some()),
        has_navigator_selection: Arc::new(|cx| {
            Workspace::try_global(cx)
                .is_some_and(|w| !matches!(w.read(cx).selection(), Selection::None))
        }),
        read_grid_selection: Arc::new(|cx| {
            naviduck_grid::active_grid(cx).and_then(|g| g.read(cx).selected_export_snapshot(cx))
        }),
        insert_editor_text: Arc::new(|text, cx| {
            let Some(editor) = naviduck_query::active_editor(cx) else {
                return Err("no active query editor".to_owned());
            };
            let Some(window) = front_window(cx) else {
                return Err("no window available for query editor".to_owned());
            };
            let text_now = text.to_owned();
            if window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |ed, cx| ed.insert_text(&text_now, false, window, cx));
                })
                .is_err()
            {
                // QuickJS tasks run inside the host window's update slot; defer until it returns.
                let text_later = text.to_owned();
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        editor.update(cx, |ed, cx| ed.insert_text(&text_later, false, window, cx));
                    });
                });
            }
            Ok(())
        }),
    });
}

/// Wires the app-menu actions to their listeners independently of menu presentation.
/// Register once per app: a second call adds a second listener for every action.
pub fn register_app_actions(cx: &mut App) {
    cx.on_action(
        |a: &naviduck_app_state::actions::TableStructureChanged, cx| {
            naviduck_navigator::catalog::Catalog::global(cx)
                .update(cx, |catalog, cx| catalog.refresh_scope(&a.scope, cx));
            naviduck_session::outline::OutlineCache::global(cx)
                .update(cx, |cache, cx| cache.ensure(&a.scope, true, cx));
        },
    );
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &ShowMainWindow, cx| present_main_window(cx));
    cx.on_action(|_: &BringAllToFront, cx| cx.activate(true));
    cx.on_action(|_: &Preferences, cx| preferences::open(cx));
    cx.on_action(
        |_: &naviduck_app_state::actions::OpenPluginsPreferences, cx| {
            cx.stop_propagation();
            preferences::open_plugins(cx);
        },
    );
    cx.on_action(|_: &naviduck_app_state::actions::OpenAiPreferences, cx| {
        cx.stop_propagation();
        preferences::open_ai(cx);
    });
    cx.on_action(|_: &CheckForUpdates, cx| {
        on_front_window(cx, update::manual_check);
    });
    cx.on_action(|_: &OpenHelp, cx| cx.open_url(REPO));
    cx.on_action(|_: &ReportIssue, cx| cx.open_url(&format!("{REPO}/issues/new")));
    cx.on_action(|_: &naviduck_app_state::actions::NewConnection, cx| {
        cx.stop_propagation();
        on_front_window(cx, |window, cx| {
            naviduck_connection::open_type_picker(window, cx)
        });
    });
    cx.on_action(|a: &naviduck_app_state::actions::NewConnectionOf, cx| {
        cx.stop_propagation();
        let driver = a.driver.clone();
        on_front_window(cx, move |window, cx| {
            naviduck_connection::open_new(driver, window, cx);
        });
    });
    cx.on_action(|_: &About, cx| {
        on_front_window(cx, |window, cx| {
            window.open_alert_dialog(cx, |alert, _, _| {
                alert
                    .title("Naviduck")
                    .description(format!(
                        "{}\n{}",
                        t!("about.version", version = update::current_label()),
                        t!("about.description")
                    ))
                    .ok_text(t!("prefs.ok").to_string())
            });
        });
    });
    cx.on_action(|a: &naviduck_app_state::actions::RunPluginCommand, cx| {
        if let Err(err) = naviduck_plugin::dispatch_command(&a.plugin_id, &a.command_id, cx) {
            on_front_window(cx, move |window, cx| {
                window.push_notification(
                    gpui_kit::component::notification::Notification::error(err),
                    cx,
                );
            });
        }
    });
    cx.on_action(|a: &naviduck_app_state::actions::OpenDataTransfer, cx| {
        cx.stop_propagation();
        naviduck_transfer::open_data_transfer_window(a.clone(), cx);
    });
    cx.on_action(|a: &naviduck_app_state::actions::OpenDataDictionary, cx| {
        cx.stop_propagation();
        naviduck_transfer::open_data_dictionary_window(a.clone(), cx);
    });
    cx.on_action(|a: &naviduck_app_state::actions::OpenDataSync, cx| {
        cx.stop_propagation();
        naviduck_transfer::open_data_sync_window(a.clone(), cx);
    });
    cx.on_action(|a: &naviduck_app_state::actions::OpenStructureSync, cx| {
        cx.stop_propagation();
        naviduck_transfer::open_structure_sync_window(a.clone(), cx);
    });
    cx.on_action(|a: &naviduck_app_state::actions::OpenBackupWindow, cx| {
        cx.stop_propagation();
        naviduck_automation::open_backup_window(a.clone(), cx);
    });
    cx.on_action(|a: &naviduck_app_state::actions::OpenRestoreWindow, cx| {
        cx.stop_propagation();
        naviduck_automation::open_restore_window(a.clone(), cx);
    });
    cx.on_action(
        |a: &naviduck_app_state::actions::OpenExtractSqlDialog, cx| {
            cx.stop_propagation();
            naviduck_automation::open_extract_sql_dialog(a.clone(), cx);
        },
    );
    cx.on_action(|a: &naviduck_app_state::actions::OpenDataGeneration, cx| {
        cx.stop_propagation();
        naviduck_automation::open_data_generation_window(a.clone(), cx);
    });
    cx.on_action(|_: &naviduck_app_state::actions::OpenBatchJobList, cx| {
        let action = Box::new(naviduck_app_state::actions::OpenBatchJobList);
        if let Some(target) = cx
            .try_global::<ForegroundMain>()
            .map(|m| m.window)
            .filter(|h| cx.windows().contains(h))
            .or_else(|| front_window(cx))
        {
            let _ = target.update(cx, |_, window, cx| window.dispatch_action(action, cx));
        }
    });
    cx.on_action(|_: &naviduck_app_state::actions::NewBatchJob, cx| {
        let action = Box::new(naviduck_app_state::actions::NewBatchJob);
        if let Some(target) = cx
            .try_global::<ForegroundMain>()
            .map(|m| m.window)
            .filter(|h| cx.windows().contains(h))
            .or_else(|| front_window(cx))
        {
            let _ = target.update(cx, |_, window, cx| window.dispatch_action(action, cx));
        }
    });
    cx.on_action(|a: &naviduck_app_state::actions::OpenBatchJob, cx| {
        let action = Box::new(a.clone());
        if let Some(target) = cx
            .try_global::<ForegroundMain>()
            .map(|m| m.window)
            .filter(|h| cx.windows().contains(h))
            .or_else(|| front_window(cx))
        {
            let _ = target.update(cx, |_, window, cx| window.dispatch_action(action, cx));
        }
    });
}

/// Dock icon for `cargo run`. A bundled `.app` gets `naviduck.icns` from
/// `scripts/bundle-macos.sh` or `cargo bundle`. gpui ignores `WindowOptions::icon`
/// on macOS, so the running Dock tile still comes from this image.
#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    const ICON: &[u8] = include_bytes!("../resources/naviduck.png");
    let Some(mtm) = MainThreadMarker::new() else {
        tracing::warn!("the dock icon must be set on the main thread");
        return;
    };
    let data =
        unsafe { NSData::initWithBytes_length(NSData::alloc(), ICON.as_ptr().cast(), ICON.len()) };
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        tracing::warn!("the dock icon image did not load");
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    unsafe { app.setApplicationIconImage(Some(&image)) };
}

#[cfg(not(target_os = "macos"))]
fn set_dock_icon() {}
