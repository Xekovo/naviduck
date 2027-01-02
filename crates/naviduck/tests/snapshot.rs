//! Renders windows to PNGs with the platform headless renderer for side-by-side review
//! (no pixel assertions). Run `cargo test -p naviduck --test snapshot`; output goes to `target/snapshots/`.
//! AppKit requires the main thread, hence `harness = false`.

#[cfg(target_os = "linux")]
#[path = "snapshot/linux.rs"]
mod linux;

fn main() {
    #[cfg(target_os = "macos")]
    macos::run();
    #[cfg(target_os = "linux")]
    linux::run();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    println!("snapshot: skipped; this platform has no headless renderer");
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::Arc;

    use gpui_kit::component::{Theme, ThemeMode, WindowExt as _};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Focusable as _, HeadlessAppContext, InputEvent as _};
    use naviduck::main_window::MainWindow;
    use naviduck::state::AppState;
    use naviduck_app_state::actions::{
        NewConnection, NewConnectionOf, OpenBackupWindow, OpenDataDictionary, OpenDataGeneration,
        OpenDataSync, OpenDataTransfer, OpenExtractSqlDialog, OpenObject, OpenRestoreWindow,
        OpenStructureSync, ReopenConnectionId,
    };
    use naviduck_app_state::settings::Settings;
    use naviduck_app_state::store::ConnectionStore;
    use naviduck_app_state::workspace::{Selection, Workspace};
    use naviduck_db::driver::KeyValueData;
    use naviduck_model::connection::Connection;
    use naviduck_model::crypto::Key;
    use naviduck_model::object::{ObjectKind, ObjectRef, Scope};
    use naviduck_session::sessions::Sessions;
    use naviduck_ui::NaviduckAssets;

    pub fn run() {
        let home = std::env::temp_dir().join(format!("naviduck-snapshot-{}", std::process::id()));
        seed_snapshot_plugins(&home);
        // SAFETY: single-threaded startup; no thread reading the environment exists yet
        unsafe {
            std::env::set_var("NAVIDUCK_HOME", &home);
            std::env::set_var("LANG", "zh_CN.UTF-8");
        }
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
        std::fs::create_dir_all(&out).unwrap();

        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(NaviduckAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            naviduck::init(cx);
            cx.set_reduce_motion(true);
            seed(cx);
        });
        let mut options = cx.update(|cx| naviduck::main_window_options(&AppState::default(), cx));
        options.show = false;
        options.focus = false;
        let (handle, view) =
            naviduck_test_support::open_headless_window(&mut cx, options, |window, cx| {
                cx.new(|cx| MainWindow::new(AppState::default(), window, cx))
            });
        let main_view = view.clone();

        let shot_of =
            |cx: &mut HeadlessAppContext, handle: gpui_kit::AnyWindowHandle, name: &str| {
                // Icons and other assets load asynchronously; let the tasks finish before rendering
                for _ in 0..3 {
                    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                        .unwrap();
                    cx.run_until_parked();
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                let image = cx
                    .capture_screenshot(handle)
                    .expect("needs the Metal renderer");
                image.save(out.join(name)).unwrap();
                println!("saved {}", out.join(name).display());
            };
        let shot = |cx: &mut HeadlessAppContext, name: &str| shot_of(cx, handle, name);
        // One frame, before async loads park. `shot` waits long enough for SQLite to finish.
        let shot_now = |cx: &mut HeadlessAppContext, name: &str| {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            let image = cx
                .capture_screenshot(handle)
                .expect("needs the Metal renderer");
            image.save(out.join(name)).unwrap();
            println!("saved {}", out.join(name).display());
        };
        for (mode, name) in [
            (ThemeMode::Dark, "main-dark.png"),
            (ThemeMode::Light, "main-light.png"),
        ] {
            cx.update(|cx| Theme::change(mode, None, cx));
            shot(&mut cx, name);
        }
        // Command palette (Stage 2): grouped overview and filtered results in light and dark mode.
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.focus(&view.focus_handle(cx), cx);
            window.dispatch_action(Box::new(naviduck::actions::OpenCommandPalette), cx);
        })
        .unwrap();
        cx.run_until_parked();
        for (mode, name) in [
            (ThemeMode::Light, "command-palette-light.png"),
            (ThemeMode::Dark, "command-palette-dark.png"),
        ] {
            cx.update(|cx| Theme::change(mode, None, cx));
            shot(&mut cx, name);
        }
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.input("query", cx);
        })
        .unwrap();
        cx.run_until_parked();
        for (mode, name) in [
            (ThemeMode::Light, "command-palette-filtered-light.png"),
            (ThemeMode::Dark, "command-palette-filtered-dark.png"),
        ] {
            cx.update(|cx| Theme::change(mode, None, cx));
            shot(&mut cx, name);
        }
        cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
            .unwrap();
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        let dispatch = |cx: &mut HeadlessAppContext, action: Box<dyn gpui_kit::Action>| {
            cx.update_window(handle, |_, window, cx| {
                window.focus(&view.focus_handle(cx), cx);
                window.dispatch_action(action, cx);
            })
            .unwrap();
        };
        dispatch(&mut cx, Box::new(NewConnection));
        shot(&mut cx, "picker.png");
        cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
            .unwrap();
        for driver in ["mysql", "postgres", "sqlite", "mssql"] {
            dispatch(
                &mut cx,
                Box::new(NewConnectionOf {
                    driver: driver.into(),
                }),
            );
            shot(&mut cx, &format!("form-{driver}.png"));
            cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                .unwrap();
        }

        // Failed persistence keeps the editable connection form open with its entered values.
        let original_connections =
            cx.update(|cx| ConnectionStore::global(cx).read(cx).file().clone());
        let original_bytes = std::fs::read(home.join("connections.json")).unwrap();
        // `write_atomic` uses a unique temp name, so a `connections.tmp` directory no longer
        // blocks it. Removing write permission on the home directory does.
        let writable = std::fs::metadata(&home).unwrap().permissions();
        let mut locked = writable.clone();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            locked.set_mode(locked.mode() & !0o222);
        }
        #[cfg(not(unix))]
        locked.set_readonly(true);
        std::fs::set_permissions(&home, locked).unwrap();
        dispatch(
            &mut cx,
            Box::new(NewConnectionOf {
                driver: "mysql".into(),
            }),
        );
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("conn-name", cx);
            window.press("secondary-a", cx);
            window.input("保存失败示例", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("ok", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("conn-name").is_some(),
                "failed save retains the form"
            );
            assert!(
                ConnectionStore::global(cx).read(cx).file() == &original_connections,
                "failed save retains the existing connections"
            );
        })
        .unwrap();
        assert!(
            std::fs::read(home.join("connections.json")).unwrap() == original_bytes,
            "failed save leaves the original configuration on disk"
        );
        for (mode, name) in [
            (ThemeMode::Light, "connection-save-failed-light.png"),
            (ThemeMode::Dark, "connection-save-failed-dark.png"),
        ] {
            cx.update(|cx| Theme::change(mode, None, cx));
            shot(&mut cx, name);
        }
        std::fs::set_permissions(&home, writable).unwrap();
        cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
            .unwrap();
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

        // M2: open the sample SQLite database, expand to objects, show the object list and editor tabs
        let lite = cx.update(|cx| {
            ConnectionStore::global(cx)
                .read(cx)
                .connections()
                .iter()
                .find(|c| c.driver == "sqlite")
                .unwrap()
                .id
                .clone()
        });
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |w, cx| {
                w.select(Selection::Connection(lite.clone()), cx)
            });
            Sessions::global(cx).update(cx, |s, cx| s.open(lite.clone(), Default::default(), cx));
        });
        wait(&mut cx, |cx| {
            Sessions::global(cx).read(cx).state(&lite).is_open()
        });
        let scope = Scope::new(lite.clone(), "main", None);
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |w, cx| {
                w.select(Selection::Category(scope.clone(), ObjectKind::Table), cx)
            })
        });
        shot_now(&mut cx, "objects-loading.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_now(&mut cx, "objects-loading-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        wait(&mut cx, |cx| {
            matches!(
                naviduck_navigator::catalog::Catalog::global(cx)
                    .read(cx)
                    .objects(&scope, ObjectKind::Table),
                Some(naviduck_navigator::catalog::Load::Ready(_))
            )
        });
        let actor = ObjectRef {
            scope: scope.clone(),
            kind: ObjectKind::Table,
            name: "actor".into(),
        };
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |w, cx| w.select(Selection::Object(actor.clone()), cx))
        });
        shot(&mut cx, "objects.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "objects-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("view-list", cx);
        })
        .unwrap();
        shot(&mut cx, "objects-list.png");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("view-detail", cx);
        })
        .unwrap();
        // M7 Slice 2: Objects tab ER Diagram View on `app.db`
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("view-er", cx);
        })
        .unwrap();
        wait(&mut cx, |cx| {
            let catalog = naviduck_navigator::catalog::Catalog::global(cx).read(cx);
            matches!(
                catalog.objects(&scope, ObjectKind::Table),
                Some(naviduck_navigator::catalog::Load::Ready(_))
            ) && matches!(
                catalog.columns(&scope, "film_actor"),
                Some(naviduck_navigator::catalog::Load::Ready(_))
            ) && matches!(
                catalog.foreign_keys(&scope, "film_actor"),
                Some(naviduck_navigator::catalog::Load::Ready(_))
            )
        });
        cx.run_until_parked();
        shot(&mut cx, "m7-er-diagram-view-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "m7-er-diagram-view-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("view-detail", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let view = ObjectRef {
            scope,
            kind: ObjectKind::View,
            name: "actor_names".into(),
        };
        dispatch(&mut cx, Box::new(OpenObject { object: view }));
        wait(&mut cx, |_| false);
        shot(&mut cx, "ddl-tab.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "ddl-tab-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        dispatch(
            &mut cx,
            Box::new(OpenObject {
                object: actor.clone(),
            }),
        );
        wait(&mut cx, |_| false);
        shot(&mut cx, "viewer.png");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("toggle-filter", cx);
        })
        .unwrap();
        shot(&mut cx, "viewer-filter.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "viewer-filter-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("toggle-filter", cx);
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("viewer-find", cx);
            window.dispatch_action(Box::new(naviduck_grid::ShowReplace), cx);
        })
        .unwrap();
        shot(&mut cx, "viewer-find.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "viewer-find-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        let actor_ref = actor.clone();
        let wide = ObjectRef {
            name: "wide".into(),
            ..actor
        };
        dispatch(&mut cx, Box::new(OpenObject { object: wide }));
        wait(&mut cx, |_| false);
        shot(&mut cx, "viewer-wide.png");
        cx.update_window(handle, |_, window, cx| {
            // raw-px: a horizontal scroll across several columns
            let dx = gpui_kit::px(-2000.);
            let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(dx, gpui_kit::Pixels::ZERO));
            window.scroll(
                gpui_kit::ElementId::NamedInteger("row".into(), 0),
                delta,
                cx,
            );
        })
        .unwrap();
        shot(&mut cx, "viewer-wide-scrolled.png");
        cx.update_window(handle, |_, window, cx| {
            // raw-px: far past the last column, so the grid stops at its right edge
            let dx = gpui_kit::px(-100000.);
            let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(dx, gpui_kit::Pixels::ZERO));
            window.scroll(
                gpui_kit::ElementId::NamedInteger("row".into(), 0),
                delta,
                cx,
            );
        })
        .unwrap();
        shot(&mut cx, "viewer-wide-end.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "viewer-wide-end-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

        dispatch(&mut cx, Box::new(ReopenConnectionId::new(lite.clone())));
        cx.run_until_parked();
        shot(&mut cx, "session-reopen-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "session-reopen-dark.png");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.has_active_dialog(cx));
            window.click("cancel", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(cx.update(|cx| Sessions::global(cx).read(cx).state(&lite).is_open()));
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        // Keep the last batch SQL visible instead of replacing it with a sync SELECT.
        let record_settings = cx.update(|cx| {
            let s = Settings::global(cx);
            let saved = (s.sync_record, s.auto_begin_transaction);
            Settings::update(cx, |s| {
                s.sync_record = false;
                s.auto_begin_transaction = false;
            });
            saved
        });
        cx.update_window(handle, |_, window, cx| {
            // raw-px: return from the last column to the row markers before selecting.
            let dx = gpui_kit::px(100000.);
            window.scroll(
                gpui_kit::ElementId::NamedInteger("row".into(), 0),
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(dx, gpui_kit::Pixels::ZERO)),
                cx,
            );
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click_at(
                gpui_kit::ElementId::NamedInteger("row".into(), 0),
                gpui_kit::point(
                    naviduck_ui::tokens::grid::ROW_NUMBER_WIDTH.to_pixels(window.rem_size()) / 2.,
                    window.rem_size() / 2.,
                ),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| window.press("shift-down", cx))
            .unwrap();
        cx.run_until_parked();
        for button in ["row-delete", "row-apply"] {
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click(button, cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            let empty = cx
                .update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window
                        .try_find(gpui_kit::ElementId::NamedInteger("row".into(), 0))
                        .is_none()
                })
                .unwrap();
            if empty {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "batch delete did not commit"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        shot(&mut cx, "viewer-batch-delete-narrow-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "viewer-batch-delete-narrow-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        dispatch(&mut cx, Box::new(naviduck::actions::ToggleInfoPane));
        shot(&mut cx, "viewer-batch-delete-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "viewer-batch-delete-dark.png");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let button = window.find("show-sql").bounds();
            window.dispatch_event(
                gpui_kit::MouseMoveEvent {
                    position: gpui_kit::point(
                        button.right() + window.rem_size() / 2.,
                        button.center().y,
                    ),
                    pressed_button: None,
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();
        cx.advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        shot(&mut cx, "viewer-batch-delete-hover-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        shot(&mut cx, "viewer-batch-delete-hover-light.png");
        dispatch(&mut cx, Box::new(naviduck::actions::ToggleInfoPane));
        cx.update(|cx| {
            Theme::change(ThemeMode::Light, None, cx);
            Settings::update(cx, |s| {
                s.sync_record = record_settings.0;
                s.auto_begin_transaction = record_settings.1;
            });
        });

        // M3: a query editor with results, the explain plan, the console and the history log
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |w, cx| {
                w.select(Selection::Database(lite.clone(), "main".into()), cx)
            })
        });
        dispatch(&mut cx, Box::new(naviduck_app_state::actions::NewQuery));
        cx.run_until_parked();
        let editor = cx
            .update(|cx| naviduck_query::active_editor(cx))
            .expect("a query editor");
        cx.update_window(handle, |_, window, cx| {
            editor.update(cx, |e, cx| {
                e.set_text(
                    "-- NAME:演员\nSELECT * FROM actor;\nSELECT COUNT(*) AS films FROM film;\nSELECT * FROM nope;",
                    window,
                    cx,
                );
                e.run_all(window, cx);
            })
        })
        .unwrap();
        wait(&mut cx, |_| false);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let focus = editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            window.dispatch_action(Box::new(naviduck_grid::ShowReplace), cx);
        })
        .unwrap();
        shot(&mut cx, "query.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "query-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("query-find-done", cx);
        })
        .unwrap();
        dispatch(&mut cx, Box::new(naviduck::actions::ToggleInfoPane));
        cx.update(|cx| {
            naviduck_app_state::settings::Settings::update(cx, |s| {
                s.results_position = naviduck_app_state::settings::ResultsPosition::NewPage;
            });
        });
        cx.update_window(handle, |_, window, cx| {
            editor.update(cx, |e, cx| {
                e.set_text("SELECT a.first_name FROM actor AS a", window, cx);
            });
            window.render_frame(cx);
            window.click("query-builder", cx);
        })
        .unwrap();
        cx.run_until_parked();
        wait(&mut cx, |app| {
            naviduck_query::active_editor(app).is_some_and(|e| e.read(app).builder_catalog_loaded())
        });
        cx.update_window(handle, |_, window, cx| {
            editor.update(cx, |e, cx| {
                e.add_builder_object("film_actor", None, window, cx);
            });
        })
        .unwrap();
        wait(&mut cx, |app| {
            naviduck_query::active_editor(app)
                .and_then(|e| e.read(app).builder_query().cloned())
                .is_some_and(|q| !q.root.joins.is_empty())
        });
        shot(&mut cx, "query-builder.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "query-builder-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("builder-tab-select", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        shot(&mut cx, "query-builder-select-tab.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "query-builder-select-tab-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        dispatch(&mut cx, Box::new(naviduck::actions::ToggleInfoPane));
        cx.update(|cx| {
            naviduck_app_state::settings::Settings::update(cx, |s| {
                s.results_position = naviduck_app_state::settings::ResultsPosition::Below;
            });
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.dispatch_action(Box::new(naviduck_query::ToggleBuilder), cx);
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            editor.update(cx, |e, cx| {
                e.set_text("SELECT a.first_name, f.title FROM actor a JOIN film_actor fa ON fa.actor_id = a.id JOIN film f ON f.id = fa.film_id WHERE a.id = 1", window, cx);
                e.explain_all(window, cx);
            })
        })
        .unwrap();
        wait(&mut cx, |_| false);
        shot(&mut cx, "query-explain.png");
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::OpenHistoryLog),
        );
        for _ in 0..3 {
            cx.advance_clock(std::time::Duration::from_millis(300));
            cx.run_until_parked();
        }
        shot(&mut cx, "history.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "history-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

        // Share from the info pane's general page
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |w, cx| {
                w.select(Selection::Object(actor_ref.clone()), cx)
            })
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("info-share", cx);
        })
        .unwrap();
        shot(&mut cx, "share.png");
        cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
            .unwrap();

        // M4: open an existing table design and preview a pending field addition.
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::DesignTable {
                object: Some(actor_ref.clone()),
            }),
        );
        shot_now(&mut cx, "designer-loading.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_now(&mut cx, "designer-loading-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        wait(&mut cx, |_| false);
        shot(&mut cx, "designer.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "designer-dark.png");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("designer-add", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.click("designer-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        shot(&mut cx, "designer-preview-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        shot(&mut cx, "designer-preview.png");

        // Table designer pages and a narrow viewport retain their structured controls.
        for (page, name) in [
            ("fields", "designer-grid"),
            ("indexes", "designer-indexes"),
            ("foreign_keys", "designer-foreign-keys"),
            ("checks", "designer-checks"),
            ("options", "designer-options"),
        ] {
            cx.update_window(handle, |_, w, cx| {
                w.click(
                    gpui_kit::SharedString::from(format!("designer-page-{page}")),
                    cx,
                )
            })
            .unwrap();
            cx.run_until_parked();
            if page != "fields" && page != "options" {
                cx.update_window(handle, |_, w, cx| w.click("designer-add", cx))
                    .unwrap();
                cx.run_until_parked();
            }
            if page == "foreign_keys" {
                cx.update_window(handle, |_, w, cx| {
                    w.click("designer-entry-reference_table", cx);
                    w.press("secondary-a", cx);
                    w.input("actor", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(handle, |_, w, cx| {
                    w.click("designer-entry-reference_fields", cx);
                    w.input("\"id\"", cx);
                })
                .unwrap();
                wait(&mut cx, |_| false);
            }
            for (mode, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
                cx.update(|cx| Theme::change(mode, None, cx));
                shot(&mut cx, &format!("{name}-{suffix}.png"));
            }
        }
        cx.update_window(handle, |_, w, cx| w.click("designer-page-fields", cx))
            .unwrap();
        cx.run_until_parked();
        dispatch(&mut cx, Box::new(naviduck::actions::ToggleInfoPane));
        cx.run_until_parked();
        shot(&mut cx, "designer-wide-dark.png");
        // TestPlatform::resize changes only the capture dimensions, not the layout callback.
        // Open a genuinely narrow designer viewport instead of cropping the full-size frame.
        // raw-px: headless window rem size resolved from the shared font token.
        let snapshot_rem = gpui_kit::px(naviduck_ui::tokens::font::SIZE_BODY.value());
        let small_options = gpui_kit::WindowOptions {
            show: false,
            focus: false,
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                gpui_kit::point(gpui_kit::Pixels::ZERO, gpui_kit::Pixels::ZERO),
                gpui_kit::size(
                    naviduck_ui::tokens::window::MIN_WIDTH.to_pixels(snapshot_rem),
                    naviduck_ui::tokens::window::MIN_HEIGHT.to_pixels(snapshot_rem),
                ),
            ))),
            ..Default::default()
        };
        let small_ref = actor_ref.clone();
        let small =
            naviduck_test_support::open_headless_window(&mut cx, small_options, move |w, cx| {
                naviduck_designer::TableDesigner::open(small_ref, w, cx)
            });
        wait(&mut cx, |_| false);
        shot_of(&mut cx, small.0, "designer-minimum-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        shot_of(&mut cx, small.0, "designer-minimum-light.png");
        cx.update_window(small.0, |_, w, _| w.remove_window())
            .unwrap();
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::OpenDefinition {
                scope: actor_ref.scope.clone(),
                kind: "view".into(),
                name: None,
            }),
        );
        cx.run_until_parked();
        shot(&mut cx, "object-designer-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "object-designer-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::OpenTool {
                scope: Some(actor_ref.scope.clone()),
                tool: "users".into(),
                target: None,
            }),
        );
        cx.run_until_parked();
        shot(&mut cx, "users-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "users-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        dispatch(&mut cx, Box::new(naviduck::actions::ToggleInfoPane));
        // An independent SQL session changes a table that is already open in the viewer.
        let refresh_file = home.join("app.db");
        execute_sample_sql(
            &refresh_file,
            "CREATE TABLE refresh_example(id INTEGER PRIMARY KEY, name TEXT); \
             INSERT INTO refresh_example VALUES (1, '等待查询执行')",
        );
        let refresh_settings = cx.update(|cx| {
            let settings = Settings::global(cx);
            let saved = (settings.sync_record, settings.auto_begin_transaction);
            Settings::update(cx, |settings| {
                settings.sync_record = false;
                settings.auto_begin_transaction = false;
            });
            saved
        });
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::ToggleFocusMode),
        );
        dispatch(
            &mut cx,
            Box::new(OpenObject {
                object: ObjectRef {
                    scope: actor_ref.scope.clone(),
                    kind: ObjectKind::Table,
                    name: "refresh_example".into(),
                },
            }),
        );
        wait_for_table(&mut cx, handle, "等待查询执行");
        execute_sample_sql(
            &refresh_file,
            "ALTER TABLE refresh_example ADD COLUMN source TEXT; \
             UPDATE refresh_example SET name = 'SQL 已更新', source = '查询面板'; \
             INSERT INTO refresh_example VALUES (2, '新增记录', '查询面板')",
        );
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |workspace, cx| {
                workspace.database_changed(lite.clone(), cx)
            });
        });
        wait_for_table(&mut cx, handle, "SQL 已更新\t查询面板");
        for (mode, name) in [
            (ThemeMode::Light, "viewer-auto-refresh-light.png"),
            (ThemeMode::Dark, "viewer-auto-refresh-dark.png"),
        ] {
            cx.update(|cx| Theme::change(mode, None, cx));
            shot(&mut cx, name);
        }

        // Enter a real cell edit, then keep that draft when another SQL session updates the row.
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let rem = window.rem_size();
            let font = naviduck_ui::tokens::font::SIZE_BODY.to_pixels(rem).as_f32();
            let x = naviduck_ui::tokens::grid::ROW_NUMBER_WIDTH.to_pixels(rem)
                + naviduck_grid::grid::auto_width("id", ["1", "2"], font)
                + naviduck_grid::grid::auto_width("name", ["SQL 已更新", "新增记录"], font) / 2.;
            window.click_at(
                gpui_kit::ElementId::NamedInteger("row".into(), 0),
                gpui_kit::point(x, rem / 2.),
                cx,
            );
            window.press("enter", cx);
            window.render_frame(cx);
            window.press("secondary-a", cx);
            window.input("保留中的本地编辑", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        wait_for_table(&mut cx, handle, "保留中的本地编辑");
        execute_sample_sql(
            &refresh_file,
            "UPDATE refresh_example SET name = '数据库的后续值' WHERE id = 1",
        );
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |workspace, cx| {
                workspace.database_changed(lite.clone(), cx)
            });
        });
        cx.run_until_parked();
        wait_for_table(&mut cx, handle, "保留中的本地编辑");
        assert_eq!(
            execute_sample_sql(
                &refresh_file,
                "SELECT name FROM refresh_example WHERE id = 1"
            ),
            [vec![Some("数据库的后续值".into())]],
            "the notification retains local input without committing it"
        );
        for (mode, name) in [
            (ThemeMode::Light, "viewer-auto-refresh-pending-light.png"),
            (ThemeMode::Dark, "viewer-auto-refresh-pending-dark.png"),
        ] {
            cx.update(|cx| Theme::change(mode, None, cx));
            shot(&mut cx, name);
        }
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("row-discard", cx);
        })
        .unwrap();
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::ToggleFocusMode),
        );
        cx.update(|cx| {
            Theme::change(ThemeMode::Light, None, cx);
            Settings::update(cx, |settings| {
                settings.sync_record = refresh_settings.0;
                settings.auto_begin_transaction = refresh_settings.1;
            });
        });

        // Manage Connections, searching highlights the matches
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::ManageConnections),
        );
        cx.run_until_parked();
        let manage = cx
            .update(|cx| {
                cx.windows()
                    .into_iter()
                    .find(|w| w.window_id() != handle.window_id())
            })
            .unwrap();
        cx.update_window(manage, |_, window, cx| {
            window.render_frame(cx);
            window.click("manage-search", cx);
            window.input("sql", cx);
        })
        .unwrap();
        shot_of(&mut cx, manage, "manage.png");
        cx.update_window(manage, |_, window, cx| {
            let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                // raw-px: scroll the connection table sideways to show the later columns
                gpui_kit::px(-240.),
                gpui_kit::Pixels::ZERO,
            ));
            window
                .within("manage-connections")
                .scroll(("manage-conn", 0usize), delta, cx);
        })
        .unwrap();
        shot_of(&mut cx, manage, "manage-scrolled.png");

        cx.update(naviduck::preferences::open);
        cx.run_until_parked();
        let prefs = cx
            .update(|cx| {
                cx.windows().into_iter().find(|w| {
                    w.window_id() != handle.window_id() && w.window_id() != manage.window_id()
                })
            })
            .unwrap();
        shot_of(&mut cx, prefs, "preferences.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_of(&mut cx, prefs, "preferences-dark.png");
        cx.update_window(prefs, |_, window, cx| {
            window.render_frame(cx);
            naviduck::preferences::open_master_dialog(window, cx);
            window.render_frame(cx);
        })
        .unwrap();
        shot_of(&mut cx, prefs, "master-password.png");
        cx.update_window(prefs, |_, window, cx| window.close_all_dialogs(cx))
            .unwrap();
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(prefs, |_, window, cx| {
            window.render_frame(cx);
            window.click("prefs-page-plugins", cx);
            window.render_frame(cx);
            window.click("plugin-enable-hello-sample", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(prefs, |_, window, cx| {
            window.render_frame(cx);
            window.click("ok", cx);
        })
        .unwrap();
        cx.run_until_parked();
        shot_of(&mut cx, prefs, "preferences-plugins-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_of(&mut cx, prefs, "preferences-plugins-dark.png");

        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(prefs, |_, window, cx| {
            window.render_frame(cx);
            window.click("plugin-enable-permissioned-sample", cx);
        })
        .unwrap();
        cx.run_until_parked();
        shot_of(&mut cx, prefs, "plugin-auth-dialog-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_of(&mut cx, prefs, "plugin-auth-dialog-dark.png");

        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(prefs, |_, window, cx| {
            window.close_all_dialogs(cx);
            window.render_frame(cx);
            window.click("prefs-page-auto-recovery", cx);
        })
        .unwrap();
        cx.run_until_parked();
        shot_of(&mut cx, prefs, "m7-prefs-autorecovery-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_of(&mut cx, prefs, "m7-prefs-autorecovery-dark.png");

        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(prefs, |_, window, cx| {
            window.render_frame(cx);
            window.click("prefs-page-environment", cx);
        })
        .unwrap();
        cx.run_until_parked();
        shot_of(&mut cx, prefs, "m9-prefs-environment-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_of(&mut cx, prefs, "m9-prefs-environment-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

        // M11 Batch A: Preferences > AI & Select Model modal
        let ai_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let ai_port = ai_listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};
            for stream in ai_listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let body = r#"{"data":[{"id":"gpt-4.1"},{"id":"gpt-4o"},{"id":"gpt-4o-mini"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });
        cx.update(|cx| {
            let mut primary = naviduck_model::ai::AiAssistantProfile::new_for_provider(
                naviduck_model::ai::AiProviderKind::OpenAi,
                "OpenAI GPT-4.1",
            );
            primary.api_host = format!("http://127.0.0.1:{ai_port}/v1");
            primary.model = "gpt-4.1".into();
            primary.use_temperature = true;
            primary.temperature = 0.3;
            primary.instructions = "Prefer ANSI SQL and explicit column lists.".into();
            let local = naviduck_model::ai::AiAssistantProfile::new_for_provider(
                naviduck_model::ai::AiProviderKind::Ollama,
                "Local Ollama",
            );
            let ai_store = naviduck_app_state::ai_bridge::AiStore::global(cx);
            ai_store.update(cx, |s, cx| {
                s.upsert_assistant(primary, Some(Some("sk-snapshot-demo".into())), cx)
                    .unwrap();
                s.upsert_assistant(local, None, cx).unwrap();
            });
        });
        cx.update_window(prefs, |_, window, cx| {
            window.render_frame(cx);
            window.click("prefs-page-ai", cx);
        })
        .unwrap();
        cx.run_until_parked();
        shot_of(&mut cx, prefs, "m11-prefs-ai-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_of(&mut cx, prefs, "m11-prefs-ai-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

        cx.update_window(prefs, |_, window, cx| {
            window.render_frame(cx);
            window.click("ai-select-model", cx);
        })
        .unwrap();
        for _ in 0..100 {
            cx.run_until_parked();
            let ready = cx
                .update_window(prefs, |_, window, cx| {
                    window.render_frame(cx);
                    gpui_kit::test::TestWindowExt::try_find(
                        window,
                        gpui_kit::ElementId::NamedInteger("ai-model-row".into(), 0),
                    )
                    .is_some()
                })
                .unwrap_or(false);
            if ready {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        shot_of(&mut cx, prefs, "m11-model-chooser-light.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot_of(&mut cx, prefs, "m11-model-chooser-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        cx.update_window(prefs, |_, window, cx| {
            window.click("ai-model-cancel", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(prefs, |_, window, cx| {
            window.close_all_dialogs(cx);
            window.remove_window();
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.focus(&main_view.focus_handle(cx), cx);
            window.dispatch_action(Box::new(naviduck::actions::OpenCommandPalette), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.input("示例插件", cx);
        })
        .unwrap();
        cx.run_until_parked();
        for (mode, name) in [
            (ThemeMode::Light, "command-palette-plugin-light.png"),
            (ThemeMode::Dark, "command-palette-plugin-dark.png"),
        ] {
            cx.update(|cx| Theme::change(mode, None, cx));
            shot(&mut cx, name);
        }
        cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
            .unwrap();
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

        // M5 Slice 3: dockable plugin panels, placeholder recovery, and cell_formatters.
        {
            let formatted_db = home.join("app.db");
            execute_sample_sql(
                &formatted_db,
                "CREATE TABLE plugin_fmt_demo(id INTEGER PRIMARY KEY, created_at INTEGER, status INTEGER, amount REAL, payload TEXT); \
                 INSERT INTO plugin_fmt_demo VALUES \
                 (1, 1700000000, 1, 12500.5, '{\"region\":\"us-east\",\"ok\":true}'), \
                 (2, 1700086400, 0, 980.25, '{\"region\":\"eu-west\",\"retry\":3}');",
            );

            let s3_dir = home.join("plugins").join("slice3-inspector");
            std::fs::create_dir_all(s3_dir.join("panels")).unwrap();
            std::fs::write(
                s3_dir.join("gpui-shell.json"),
                r#"{"id":"slice3-inspector","name":"Row Inspector & Formatters","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{}}"#,
            )
            .unwrap();
            std::fs::write(
                s3_dir.join("naviduck.json"),
                serde_json::to_vec_pretty(&serde_json::json!({
                    "api": 1,
                    "permissions": [],
                    "cell_formatters": [
                        {
                            "id": "ts",
                            "match": { "types": ["integer", "bigint"], "column": "^created_at$" },
                            "display": { "kind": "unix_timestamp", "unit": "s", "format": "%Y-%m-%d %H:%M:%S", "timezone": "utc" }
                        },
                        {
                            "id": "status_enum",
                            "match": { "column": "^status$" },
                            "display": { "kind": "enum_map", "map": { "1": "Active", "0": "Suspended" } }
                        },
                        {
                            "id": "status_warn",
                            "match": { "column": "^status$", "value": "^0$" },
                            "display": { "kind": "color", "token": "warning" }
                        },
                        {
                            "id": "amount_fmt",
                            "match": { "column": "^amount$" },
                            "display": { "kind": "number", "decimals": 2, "thousands": true, "prefix": "$" }
                        },
                        {
                            "id": "payload_json",
                            "match": { "column": "^payload$" },
                            "display": { "kind": "json_pretty", "max_len": 32 }
                        }
                    ],
                    "panels": [{
                        "id": "inspector",
                        "title": "Row Inspector",
                        "title_zh": "行检查器",
                        "entry": "panels/inspector.js",
                        "placement": "right",
                        "size": 280.0
                    }]
                }))
                .unwrap(),
            )
            .unwrap();
            std::fs::write(
                s3_dir.join("main.js"),
                "import { View } from 'gpui-kit'; export default class Main extends View { render() { return null; } }",
            )
            .unwrap();
            std::fs::write(
                s3_dir.join("panels").join("inspector.js"),
                r#"
                import { View, div } from "gpui-kit";
                import { v_flex } from "gpui-base";
                import { Tag, Button, Separator } from "gpui-component";
                import * as navi from "naviduck";
                export default class SnapshotInspectorPanel extends View {
                    render() {
                        return v_flex()
                            .p_3()
                            .gap_2()
                            .child(Tag.new().variant("info").child("Plugin API v" + navi.api_version()))
                            .child(Separator.new())
                            .child(div().child("Row Inspector Panel (DockArea + ScriptView)"))
                            .child(Button.new("snapshot-refresh").size("small").outline().label("Refresh").on_click(() => navi.notify("info", "refreshed")));
                    }
                }
                "#,
            )
            .unwrap();

            cx.update_window(handle, |_, window, cx| {
                naviduck_plugin::PluginHost::global(cx).update(cx, |host, cx| {
                    host.refresh_discovery(Some(window), cx);
                    host.authorize_and_enable(
                        "slice3-inspector",
                        naviduck_model::plugins::GrantedCapabilities::default(),
                        Vec::new(),
                        Some(window),
                        cx,
                    )
                    .unwrap();
                });
            })
            .unwrap();
            cx.run_until_parked();

            dispatch(
                &mut cx,
                Box::new(OpenObject {
                    object: ObjectRef {
                        scope: Scope::new(lite.clone(), "main", None),
                        kind: ObjectKind::Table,
                        name: "plugin_fmt_demo".into(),
                    },
                }),
            );
            wait_for_table(&mut cx, handle, "12500.5");
            // Collapse selection from wait_for_table's SelectAll onto (0,0) so row 2's semantic
            // warning color is visible unhighlighted.
            cx.update_window(handle, |_, window, cx| {
                if let Some(grid) = naviduck_grid::active_grid(cx) {
                    grid.update(cx, |g, cx| g.update_model(cx, |m| m.select((0, 0), false)));
                }
                window.render_frame(cx);
            })
            .unwrap();

            for (mode, name) in [
                (ThemeMode::Light, "m5-cell-formatters-light.png"),
                (ThemeMode::Dark, "m5-cell-formatters-dark.png"),
            ] {
                cx.update(|cx| Theme::change(mode, None, cx));
                shot(&mut cx, name);
            }
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

            let panel_key =
                naviduck_app_state::registry::plugin_panel_key("slice3-inspector", "inspector");
            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::OpenPluginPanel {
                    panel_key: panel_key.clone(),
                }),
            );
            cx.run_until_parked();

            for (mode, name) in [
                (ThemeMode::Light, "m5-plugin-panel-light.png"),
                (ThemeMode::Dark, "m5-plugin-panel-dark.png"),
            ] {
                cx.update(|cx| Theme::change(mode, None, cx));
                shot(&mut cx, name);
            }

            cx.update_window(handle, |_, window, cx| {
                naviduck_plugin::PluginHost::global(cx).update(cx, |host, cx| {
                    host.disable_plugin("slice3-inspector", cx);
                });
                window.render_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();

            for (mode, name) in [
                (ThemeMode::Light, "m5-plugin-panel-placeholder-light.png"),
                (ThemeMode::Dark, "m5-plugin-panel-placeholder-dark.png"),
            ] {
                cx.update(|cx| Theme::change(mode, None, cx));
                shot(&mut cx, name);
            }

            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            if let Some((entity, _)) =
                cx.update(|cx| naviduck_plugin::find_open_plugin_panel(&panel_key, cx))
            {
                let pid = gpui_kit::component::dock::PanelId::from(entity.entity_id());
                dispatch(
                    &mut cx,
                    Box::new(naviduck_ui::tabs::CloseTabs {
                        panel: Some(pid),
                        which: naviduck_ui::tabs::Close::This,
                    }),
                );
                cx.run_until_parked();
            }
            dispatch(&mut cx, Box::new(naviduck_ui::tabs::CloseTab));
            cx.run_until_parked();
        }
        // Optional real-server snapshots also exercise the dialect option forms.
        if std::env::var_os("NAVIDUCK_LIVE").is_some() {
            for (driver, port, database, user, key, value) in [
                ("mysql", 13306, "sakila", "root", "engine", "InnoDB"),
                ("postgres", 15432, "pagila", "postgres", "fillfactor", "80"),
            ] {
                let id = cx.update(|cx| {
                    ConnectionStore::global(cx).update(cx, |store, cx| {
                        let mut c = Connection::new(driver);
                        c.name = format!("{driver} options");
                        c.general.host = "127.0.0.1".into();
                        c.general.port = Some(port);
                        c.general.database = Some(database.into());
                        c.general.user = user.into();
                        let id = c.id.clone();
                        store.upsert(c, &[], cx).unwrap();
                        id
                    })
                });
                cx.update(|cx| {
                    Sessions::global(cx).update(cx, |s, cx| {
                        s.open(
                            id.clone(),
                            naviduck_db::Secrets {
                                password: Some("naviduck".into()),
                                ..Default::default()
                            },
                            cx,
                        )
                    })
                });
                wait(&mut cx, |cx| {
                    Sessions::global(cx).read(cx).state(&id).is_open()
                });
                assert!(cx.update(|cx| Sessions::global(cx).read(cx).state(&id).is_open()));
                let designer_opts =
                    cx.update(|cx| naviduck::main_window_options(&AppState::default(), cx));
                let designer_conn = id.clone();
                let designer_db = database.to_string();
                let options_window = naviduck_test_support::open_headless_window(
                    &mut cx,
                    designer_opts,
                    move |w, cx| {
                        naviduck_designer::TableDesigner::new(
                            Scope::new(designer_conn, designer_db, Some("public".into())),
                            w,
                            cx,
                        )
                    },
                );
                cx.update_window(options_window.0, |_, w, cx| {
                    w.render_frame(cx);
                    w.click("designer-table-name", cx);
                    w.input("new_table", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(options_window.0, |_, w, cx| {
                    w.click("designer-page-options", cx)
                })
                .unwrap();
                cx.run_until_parked();
                let input = gpui_kit::SharedString::from(format!("designer-option-{key}"));
                cx.update_window(options_window.0, |_, w, cx| {
                    w.click(input.clone(), cx);
                    w.input(value, cx);
                })
                .unwrap();
                cx.run_until_parked();
                if driver == "postgres" {
                    cx.update_window(options_window.0, |_, w, cx| {
                        w.click(input.clone(), cx);
                        w.press("secondary-a", cx);
                        w.input("101", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(options_window.0, |_, w, cx| w.click("designer-save", cx))
                        .unwrap();
                    cx.run_until_parked();
                    cx.update_window(options_window.0, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(w.try_find("designer-execute").is_none());
                        w.click(input.clone(), cx);
                        w.press("secondary-a", cx);
                        w.input("80", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(options_window.0, |_, w, cx| {
                        w.click("designer-option-unlogged", cx)
                    })
                    .unwrap();
                    cx.run_until_parked();
                }
                for (mode, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
                    cx.update(|cx| Theme::change(mode, None, cx));
                    shot_of(
                        &mut cx,
                        options_window.0,
                        &format!("designer-options-{driver}-{suffix}.png"),
                    );
                }
                if driver == "mysql" {
                    cx.update_window(options_window.0, |_, w, cx| {
                        w.scroll(
                            input.clone(),
                            gpui_kit::ScrollDelta::Lines(gpui_kit::point(0., -16.)),
                            cx,
                        )
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(options_window.0, |_, w, cx| {
                        w.click("designer-option-table_comment", cx);
                        w.input("Table options preview", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    for (mode, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
                        cx.update(|cx| Theme::change(mode, None, cx));
                        shot_of(
                            &mut cx,
                            options_window.0,
                            &format!("designer-options-mysql-bottom-{suffix}.png"),
                        );
                    }
                }
                cx.update_window(options_window.0, |_, w, cx| {
                    w.click("designer-page-fields", cx)
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(options_window.0, |_, w, cx| {
                    if driver == "postgres" {
                        w.click("designer-field-identity", cx);
                        w.input("ALWAYS", cx);
                    } else {
                        w.click("designer-zerofill", cx);
                    }
                })
                .unwrap();
                cx.run_until_parked();
                for (mode, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
                    cx.update(|cx| Theme::change(mode, None, cx));
                    shot_of(
                        &mut cx,
                        options_window.0,
                        &format!("designer-attributes-{driver}-{suffix}.png"),
                    );
                }
                cx.update(|cx| {
                    use gpui_kit::component::dock::{BasePanel as _, PanelInfo};
                    let PanelInfo::Panel(value) = options_window.1.read(cx).dump(cx).info else {
                        panic!("table draft");
                    };
                    if driver == "mysql" {
                        assert!(
                            value["draft"]["options"]
                                .as_str()
                                .unwrap()
                                .contains("Table options preview")
                        );
                        assert!(
                            value["draft"]["columns"][0]["definition"]
                                .as_str()
                                .unwrap()
                                .contains("ZEROFILL")
                        );
                    } else {
                        assert_eq!(value["draft"]["unlogged"], true);
                        assert!(
                            value["draft"]["columns"][0]["definition"]
                                .as_str()
                                .unwrap()
                                .contains("GENERATED ALWAYS AS IDENTITY")
                        );
                    }
                });
                cx.update_window(options_window.0, |_, w, cx| w.click("designer-save", cx))
                    .unwrap();
                cx.run_until_parked();
                cx.update_window(options_window.0, |_, w, cx| {
                    w.render_frame(cx);
                    assert!(w.try_find("designer-execute").is_some());
                })
                .unwrap();
                cx.update_window(options_window.0, |_, w, _| w.remove_window())
                    .unwrap();
                if driver == "postgres" {
                    use gpui_kit::component::dock::{BasePanel as _, PanelInfo};
                    let name = format!("naviduck_comment_snapshot_{}", std::process::id());
                    let table = format!("public.\"{name}\"");
                    let sql = format!(
                        "CREATE TABLE {table}(id INTEGER PRIMARY KEY); COMMENT ON TABLE {table} IS '原表注释'; COMMENT ON COLUMN {table}.id IS '原字段注释'"
                    );
                    let job = cx
                        .update(|cx| {
                            Sessions::global(cx)
                                .read(cx)
                                .run_rel(&id, Some(database), move |r| {
                                    Box::pin(async move { r.execute(&sql).await })
                                })
                        })
                        .unwrap();
                    naviduck_db::runtime::runtime()
                        .block_on(job)
                        .unwrap()
                        .unwrap();
                    let comments_opts =
                        cx.update(|cx| naviduck::main_window_options(&AppState::default(), cx));
                    let comments_conn = id.clone();
                    let comments_db = database.to_string();
                    let comments_table = name.clone();
                    let comments_window = naviduck_test_support::open_headless_window(
                        &mut cx,
                        comments_opts,
                        move |w, cx| {
                            naviduck_designer::TableDesigner::open(
                                ObjectRef {
                                    scope: Scope::new(
                                        comments_conn,
                                        comments_db,
                                        Some("public".into()),
                                    ),
                                    kind: ObjectKind::Table,
                                    name: comments_table,
                                },
                                w,
                                cx,
                            )
                        },
                    );
                    let comments = comments_window.1;
                    wait(&mut cx, |cx| match comments.read(cx).dump(cx).info {
                        PanelInfo::Panel(value) => value["baseline"].is_object(),
                        _ => false,
                    });
                    cx.update(|cx| {
                        let PanelInfo::Panel(value) = comments.read(cx).dump(cx).info else {
                            panic!("comments draft")
                        };
                        assert_eq!(value["draft"]["comment"], "原表注释");
                        assert_eq!(value["draft"]["columns"][0]["comment"], "原字段注释");
                    });
                    cx.update_window(comments_window.0, |_, w, cx| {
                        w.render_frame(cx);
                        w.render_frame(cx);
                        let row = w.find(("row", 0usize)).bounds();
                        let col = w.find(("col-header", 7usize)).bounds();
                        w.click_at(
                            ("row", 0usize),
                            gpui_kit::point(
                                col.left() - row.left() + col.size.width / 4.,
                                row.size.height / 2.,
                            ),
                            cx,
                        );
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(comments_window.0, |_, w, cx| {
                        w.click("designer-field-comment", cx);
                        w.press("secondary-a", cx);
                        w.input("客户编号 O'Brien", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    for (mode, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
                        cx.update(|cx| Theme::change(mode, None, cx));
                        shot_of(
                            &mut cx,
                            comments_window.0,
                            &format!("designer-comments-postgres-fields-{suffix}.png"),
                        );
                    }
                    cx.update_window(comments_window.0, |_, w, cx| {
                        w.click("designer-page-options", cx)
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(comments_window.0, |_, w, cx| {
                        w.click("designer-option-table_comment", cx);
                        w.press("secondary-a", cx);
                        w.input("客户资料表 O'Brien", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    for (mode, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
                        cx.update(|cx| Theme::change(mode, None, cx));
                        shot_of(
                            &mut cx,
                            comments_window.0,
                            &format!("designer-comments-postgres-table-{suffix}.png"),
                        );
                    }
                    cx.update_window(comments_window.0, |_, w, cx| w.click("designer-save", cx))
                        .unwrap();
                    cx.run_until_parked();
                    for (mode, suffix) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
                        cx.update(|cx| Theme::change(mode, None, cx));
                        shot_of(
                            &mut cx,
                            comments_window.0,
                            &format!("designer-comments-postgres-preview-{suffix}.png"),
                        );
                    }
                    cx.update_window(comments_window.0, |_, w, _| w.remove_window())
                        .unwrap();
                    let sql = format!("DROP TABLE {table}");
                    let job = cx
                        .update(|cx| {
                            Sessions::global(cx)
                                .read(cx)
                                .run_rel(&id, Some(database), move |r| {
                                    Box::pin(async move { r.execute(&sql).await })
                                })
                        })
                        .unwrap();
                    naviduck_db::runtime::runtime()
                        .block_on(job)
                        .unwrap()
                        .unwrap();
                }
                cx.update(|cx| Sessions::global(cx).update(cx, |s, cx| s.close(&id, cx)));
            }
        }
        // Redis via the in-memory fake driver: keyspace tree, key editor and command console.
        // Collapse the table folders so the redis connection fits into the visible tree.
        cx.update(|cx| {
            Settings::update(cx, |s| s.show_schema_objects = false);
        });
        let kv_data = naviduck_test_support::kv::new_data();
        {
            let mut m = std::collections::BTreeMap::new();
            m.insert(
                "user:1001".to_string(),
                naviduck_test_support::kv::FakeKey::string("penelope"),
            );
            m.insert(
                "user:1002".to_string(),
                naviduck_test_support::kv::FakeKey::string("nick"),
            );
            m.insert(
                "user:1001:votes".to_string(),
                naviduck_test_support::kv::FakeKey::typed(
                    "hash",
                    KeyValueData::Hash(vec![
                        ("film".into(), "24".into()),
                        ("score".into(), "9".into()),
                    ]),
                ),
            );
            m.insert(
                "queue".to_string(),
                naviduck_test_support::kv::FakeKey::typed(
                    "list",
                    KeyValueData::List(vec!["a".into(), "b".into(), "c".into()]),
                ),
            );
            kv_data.lock().unwrap().insert(0, m);
        }
        cx.update(|cx| {
            cx.global_mut::<naviduck_session::DriverRegistry>()
                .0
                .register(
                    "redis-fake",
                    naviduck_app_state::registry::Source::Builtin,
                    Arc::new(naviduck_test_support::kv::FakeKvDriver::new(
                        kv_data.clone(),
                    )),
                )
                .unwrap();
            ConnectionStore::global(cx).update(cx, |s, cx| {
                let mut c = Connection::new("redis-fake");
                c.name = "本地 Redis".into();
                s.upsert(c, &[], cx).unwrap();
            });
        });
        let redis = cx.update(|cx| {
            ConnectionStore::global(cx)
                .read(cx)
                .connections()
                .iter()
                .find(|c| c.driver == "redis-fake")
                .unwrap()
                .id
                .clone()
        });
        cx.update(|cx| {
            Sessions::global(cx).update(cx, |s, cx| s.open(redis.clone(), Default::default(), cx));
        });
        wait(&mut cx, |cx| {
            Sessions::global(cx).read(cx).state(&redis).is_open()
        });
        // Selecting the database makes the navigator reveal and scan the keyspace.
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |w, cx| {
                w.select(Selection::Database(redis.clone(), "0".into()), cx)
            })
        });
        // Expand db0 like a user (double-click toggles a tree row) and wait for the SCAN page.
        let db0_row = format!("d:{}\u{1f}0", redis);
        cx.update_window(handle, |_, window, cx| {
            window.click_with_options(
                gpui_kit::SharedString::from(db0_row),
                gpui_kit::test::ClickOptions::new().with_count(2),
                cx,
            );
        })
        .unwrap();
        wait(&mut cx, |cx| {
            naviduck_navigator::keyspace::Keyspace::global(cx)
                .read(cx)
                .page(&redis, "0")
                .is_some_and(|p| !matches!(p.state, naviduck_navigator::keyspace::Load::Loading))
        });
        shot(&mut cx, "redis-navigator.png");
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::OpenKey {
                scope: Scope::new(redis.clone(), "0", None),
                key: "user:1001".into(),
            }),
        );
        shot(&mut cx, "redis-editor.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "redis-editor-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::KeyConsole {
                connection: redis.clone().into(),
            }),
        );
        shot(&mut cx, "redis-console.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "redis-console-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

        // M14 MongoDB: fake Document driver drives the navigator tree, collection viewer (Tree/Table/JSON) and console.
        let doc_data = naviduck_test_support::doc::new_data();
        {
            let mut root = doc_data.lock().unwrap();
            let shop = root.entry("shop".to_string()).or_default();
            shop.insert(
                "orders".to_string(),
                vec![
                    serde_json::json!({
                        "_id": {"$oid": "65f1a2b3c4d5e6f708192a3b"},
                        "orderNo": "ORD-1001",
                        "customer": "Alice",
                        "total": 128.5,
                        "paid": true,
                        "items": [{"sku": "SKU-1", "qty": 2}]
                    }),
                    serde_json::json!({
                        "_id": {"$oid": "65f1a2b3c4d5e6f708192a3c"},
                        "orderNo": "ORD-1002",
                        "customer": "Bob",
                        "total": 64.0,
                        "paid": false,
                        "items": [{"sku": "SKU-2", "qty": 1}]
                    }),
                ],
            );
            shop.insert(
                "users".to_string(),
                vec![serde_json::json!({"_id": "u1", "name": "Alice", "role": "admin"})],
            );
        }
        cx.update(|cx| {
            cx.global_mut::<naviduck_session::DriverRegistry>()
                .0
                .register(
                    "mongo-fake",
                    naviduck_app_state::registry::Source::Builtin,
                    Arc::new(naviduck_test_support::doc::FakeDocDriver::new(
                        doc_data.clone(),
                    )),
                )
                .unwrap();
            ConnectionStore::global(cx).update(cx, |s, cx| {
                let mut c = Connection::new("mongo-fake");
                c.name = "本地 MongoDB".into();
                s.upsert(c, &[], cx).unwrap();
            });
        });
        let mongo = cx.update(|cx| {
            ConnectionStore::global(cx)
                .read(cx)
                .connections()
                .iter()
                .find(|c| c.driver == "mongo-fake")
                .unwrap()
                .id
                .clone()
        });
        cx.update(|cx| {
            Sessions::global(cx).update(cx, |s, cx| s.open(mongo.clone(), Default::default(), cx));
        });
        wait(&mut cx, |cx| {
            Sessions::global(cx).read(cx).state(&mongo).is_open()
        });
        cx.update(|cx| {
            Workspace::global(cx).update(cx, |w, cx| {
                w.select(Selection::Database(mongo.clone(), "shop".into()), cx)
            })
        });
        let shop_row = format!("d:{}\u{1f}shop", mongo);
        cx.update_window(handle, |_, window, cx| {
            window.click_with_options(
                gpui_kit::SharedString::from(shop_row),
                gpui_kit::test::ClickOptions::new().with_count(2),
                cx,
            );
        })
        .unwrap();
        wait(&mut cx, |cx| {
            naviduck_navigator::docspace::DocCatalog::global(cx)
                .read(cx)
                .page(&mongo, "shop")
                .is_some_and(|p| !matches!(p.state, naviduck_navigator::docspace::Load::Loading))
        });
        shot(&mut cx, "mongo-navigator.png");
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::OpenCollection {
                scope: Scope::new(mongo.clone(), "shop", None),
                collection: "orders".into(),
            }),
        );
        shot(&mut cx, "mongo-viewer-tree.png");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("doc-mode-table", cx);
        })
        .unwrap();
        shot(&mut cx, "mongo-viewer-table.png");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("doc-mode-json", cx);
        })
        .unwrap();
        shot(&mut cx, "mongo-viewer-json.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "mongo-viewer-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        dispatch(
            &mut cx,
            Box::new(naviduck_app_state::actions::DocConsole {
                connection: mongo.clone().into(),
                database: Some("shop".into()),
            }),
        );
        shot(&mut cx, "mongo-console.png");
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        shot(&mut cx, "mongo-console-dark.png");
        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

        // M6 Batch A dialogs (Run SQL File & Export Result Set) in light and dark themes.
        let sqlite_id = cx.update(|cx| {
            ConnectionStore::global(cx)
                .read(cx)
                .connections()
                .iter()
                .find(|c| c.driver == "sqlite")
                .map(|c| c.id.clone())
        });
        if let Some(lite) = sqlite_id {
            cx.update(|cx| {
                Sessions::global(cx).update(cx, |s, cx| {
                    if !s.state(&lite).is_open() {
                        s.open(lite.clone(), Default::default(), cx);
                    }
                });
            });
            wait(&mut cx, |cx| {
                Sessions::global(cx).read(cx).state(&lite).is_open()
            });
            let sql_sample = home.join("seed_import.sql");
            std::fs::write(
                &sql_sample,
                "INSERT INTO actor(first_name, last_name) VALUES ('A', 'B');\n",
            )
            .unwrap();
            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::RunSqlFile {
                    scope: Some(Scope::new(lite.clone(), "main", None)),
                    path: Some(sql_sample),
                }),
            );
            shot(&mut cx, "m6-run-sql-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-run-sql-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("run-sql-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            let export_ds = Arc::new(naviduck_model::transfer::ExportDataset {
                columns: vec![
                    naviduck_model::transfer::ExportColumn {
                        name: "id".into(),
                        sql_type: Some("INTEGER".into()),
                        kind: naviduck_model::transfer::ExportColumnKind::Integer,
                    },
                    naviduck_model::transfer::ExportColumn {
                        name: "name".into(),
                        sql_type: Some("TEXT".into()),
                        kind: naviduck_model::transfer::ExportColumnKind::Text,
                    },
                    naviduck_model::transfer::ExportColumn {
                        name: "payload".into(),
                        sql_type: Some("BLOB".into()),
                        kind: naviduck_model::transfer::ExportColumnKind::Binary,
                    },
                ],
                rows: vec![vec![
                    naviduck_model::transfer::ExportValue::Int(1),
                    naviduck_model::transfer::ExportValue::Text("PENELOPE".into()),
                    naviduck_model::transfer::ExportValue::Text("(BLOB) 128 bytes".into()),
                ]],
                selection: Some(naviduck_model::transfer::ExportSelection {
                    row_start: 0,
                    row_end: 0,
                    col_start: 0,
                    col_end: 1,
                }),
                blob_placeholder_count: 1,
            });
            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::ExportResultSet {
                    title: "actor".into(),
                    dataset: export_ds,
                    scope: Some(Scope::new(lite.clone(), "main", None)),
                    table_name: Some("actor".into()),
                }),
            );
            shot(&mut cx, "m6-export-result-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-export-result-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("export-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            // M6 Batch B dialogs: Dump SQL, Export Connections, Import Connections (.ncx preview + bad cipher guard), and Import Conflict prompt.
            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::DumpSqlFile {
                    scope: Some(Scope::new(&lite, "main", None)),
                    tables: vec!["actor".into(), "film".into()],
                    include_data: true,
                }),
            );
            shot(&mut cx, "m6-dump-sql-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-dump-sql-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("dump-sql-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::ExportConnections),
            );
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("export-conn-passwords", cx);
            })
            .unwrap();
            cx.run_until_parked();
            shot(&mut cx, "m6-export-conn-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-export-conn-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("export-conn-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            let ncx_fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../naviduck-transfer/tests/fixtures/sample_v12.ncx");
            cx.update_window(handle, |_, window, cx| {
                naviduck_transfer::open_import_connections_dialog_with_path(
                    Some(ncx_fixture),
                    window,
                    cx,
                );
            })
            .unwrap();
            cx.run_until_parked();
            shot(&mut cx, "m6-import-conn-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-import-conn-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("import-conn-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            // Trigger import conflict prompt against an existing connection name.
            let existing_name = cx.update(|cx| {
                ConnectionStore::global(cx)
                    .read(cx)
                    .connections()
                    .first()
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| "ConflictConn".into())
            });
            let conflict_bundle = home.join("conflict.ndconn.json");
            let conflict_json = serde_json::json!({
                "version": 1,
                "format": "naviduck-connections",
                "exported_at": "2026-12-01T00:00:00Z",
                "crypto": { "kind": "none" },
                "groups": [],
                "connections": [{
                    "id": "c-conflict-fixture",
                    "name": existing_name,
                    "driver": "sqlite",
                    "general": { "file": "/tmp/conflict.db", "save_password": false }
                }]
            });
            std::fs::write(
                &conflict_bundle,
                serde_json::to_vec_pretty(&conflict_json).unwrap(),
            )
            .unwrap();
            cx.update_window(handle, |_, window, cx| {
                naviduck_transfer::open_import_connections_dialog_with_path(
                    Some(conflict_bundle),
                    window,
                    cx,
                );
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("import-conn-start", cx);
            })
            .unwrap();
            cx.run_until_parked();
            shot(&mut cx, "m6-import-conflict-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-import-conflict-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("import-conflict-cancel", cx);
                window.render_frame(cx);
                window.click("import-conn-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            // M6 Batch C wizards: 5-step Export Wizard, 8-step Import Wizard, and 441x222 Advanced modal.
            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::OpenExportWizard {
                    scope: Some(Scope::new(&lite, "main", None)),
                    tables: vec!["actor".into(), "film".into()],
                    views: Vec::new(),
                    queries: Vec::new(),
                }),
            );
            shot(&mut cx, "m6-export-wizard-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-export-wizard-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("ew-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            let wiz_csv = home.join("wizard_sample.csv");
            std::fs::write(
                &wiz_csv,
                "actor_id,first_name,last_name\n1,PENELOPE,GUINESS\n",
            )
            .unwrap();
            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::OpenImportWizard {
                    scope: Some(Scope::new(&lite, "main", None)),
                    table: Some("actor".into()),
                    paths: vec![wiz_csv],
                }),
            );
            shot(&mut cx, "m6-import-wizard-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-import-wizard-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

            // Advance to Step 7 and open the 441x222 Advanced options overlay for light/dark snapshots.
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("iw-next", cx); // Step 2
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("iw-next", cx); // Step 3
            })
            .unwrap();
            cx.run_until_parked();
            for _ in 0..4 {
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("iw-next", cx);
                })
                .unwrap();
                cx.run_until_parked();
            }
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("iw-advanced-btn", cx);
            })
            .unwrap();
            cx.run_until_parked();
            shot(&mut cx, "m6-import-wizard-adv-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m6-import-wizard-adv-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("iw-adv-ok", cx);
                window.render_frame(cx);
                window.click("iw-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            // M5 Slice 2: plugin TransferFormat + declarative options_schema + unavailable profile guard.
            let ndjson_dir = home.join("plugins/ndjson-sample");
            std::fs::create_dir_all(&ndjson_dir).unwrap();
            std::fs::write(
                ndjson_dir.join("gpui-shell.json"),
                r#"{"id":"ndjson-sample","name":"NDJSON Plugin","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":false}}"#,
            )
            .unwrap();
            std::fs::write(
                ndjson_dir.join("naviduck.json"),
                r#"{
                    "api": 1,
                    "permissions": [],
                    "formats": [{
                        "id": "ndjson",
                        "name": "NDJSON Stream (.ndjson)",
                        "titles": { "en": "NDJSON Stream (.ndjson)", "zh-CN": "NDJSON 流 (.ndjson)" },
                        "extensions": ["ndjson"],
                        "export": true,
                        "result_set_export": true,
                        "options_schema": [
                            { "key": "pretty", "kind": "checkbox", "title": "Pretty output", "titles": { "en": "Pretty output", "zh-CN": "格式化输出" }, "default": true }
                        ]
                    }]
                }"#,
            )
            .unwrap();
            std::fs::write(
                ndjson_dir.join("main.js"),
                "import { View } from 'gpui-kit'; export default class Nd extends View { render() { return null; } }",
            )
            .unwrap();
            cx.update(|cx| {
                naviduck_plugin::PluginHost::global(cx).update(cx, |host, cx| {
                    host.refresh_discovery(None, cx);
                    let v = host
                        .record("ndjson-sample")
                        .unwrap()
                        .validated
                        .clone()
                        .unwrap();
                    host.authorize_and_enable(
                        "ndjson-sample",
                        v.requested_capabilities.to_granted_all(),
                        Vec::new(),
                        None,
                        cx,
                    )
                    .unwrap();
                });
            });
            wait(&mut cx, |cx| {
                naviduck_plugin::PluginHost::global(cx)
                    .read(cx)
                    .record("ndjson-sample")
                    .is_some_and(|r| r.is_active())
            });

            let missing_prof = naviduck_model::transfer::ExportWizardProfileData {
                database: "main".into(),
                schema: None,
                format_id: "com.example.missing/parquet".into(),
                output_dir: home.to_string_lossy().into_owned(),
                same_file: false,
                same_file_name: "out.parquet".into(),
                encoding: "UTF-8".into(),
                add_timestamp: false,
                timestamp_format: "YYYYMMDD_HHMMSS".into(),
                continue_on_error: false,
                objects: Vec::new(),
                options: naviduck_model::transfer::FormatOptions::CustomJson("{}".into()),
            };
            naviduck_transfer::profile::save_export_profile(&lite, "missing_parquet", missing_prof)
                .unwrap();

            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::OpenExportWizard {
                    scope: Some(Scope::new(&lite, "main", None)),
                    tables: vec!["actor".into()],
                    views: Vec::new(),
                    queries: Vec::new(),
                }),
            );
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("ew-load-profile", cx);
            })
            .unwrap();
            cx.run_until_parked();
            shot(&mut cx, "m5-unavailable-format-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m5-unavailable-format-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

            // Switch to plugin format & advance to Step 4 to capture declarative options_schema.
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("ew-fmt-ndjson-sample/ndjson", cx);
            })
            .unwrap();
            cx.run_until_parked();
            for _ in 0..3 {
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("ew-next", cx);
                })
                .unwrap();
                cx.run_until_parked();
            }
            shot(&mut cx, "m5-plugin-format-options-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m5-plugin-format-options-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("ew-close", cx);
            })
            .unwrap();
            cx.run_until_parked();

            // M5 Slice 4: JS database driver in Picker and New Connection form (light & dark).
            let ch_dir = home.join("plugins/slice4-clickhouse");
            std::fs::create_dir_all(ch_dir.join("icons")).unwrap();
            std::fs::write(
                ch_dir.join("icons/ch.svg"),
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><rect width="32" height="32" rx="6" fill="#F59E0B"/><path d="M9 9h4v14H9zM15 9h4v14h-4zM21 13h4v10h-4z" fill="#1F2937"/></svg>"##,
            )
            .unwrap();
            std::fs::write(
                ch_dir.join("gpui-shell.json"),
                r#"{"id":"slice4-clickhouse","name":"ClickHouse JS","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":false}}"#,
            )
            .unwrap();
            std::fs::write(
                ch_dir.join("naviduck.json"),
                r#"{"api":1,"permissions":[],"drivers":[{"id":"clickhouse","name":"ClickHouse JS","family":"relational","icon":"icons/ch.svg","default_port":8123,"default_user":"analyst","default_database":"analytics","supports_network":true,"supports_ssl":true,"supports_ssh":false,"fields":["host","port","user","password","database"]}]}"#,
            )
            .unwrap();
            std::fs::write(
                ch_dir.join("main.js"),
                "import { View } from 'gpui-kit'; export default class S4 extends View { render() { return null; } }",
            )
            .unwrap();
            cx.update_window(handle, |_, window, cx| {
                naviduck_plugin::PluginHost::global(cx).update(cx, |host, cx| {
                    host.refresh_discovery(Some(window), cx);
                    host.authorize_and_enable(
                        "slice4-clickhouse",
                        Default::default(),
                        Vec::new(),
                        Some(window),
                        cx,
                    )
                    .unwrap();
                });
            })
            .unwrap();
            cx.run_until_parked();

            dispatch(&mut cx, Box::new(NewConnection));
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.scroll(
                    "picker-grid-scroll",
                    gpui_kit::ScrollDelta::Lines(gpui_kit::point(0., -12.)),
                    cx,
                );
                window.render_frame(cx);
                window.click("driver-slice4-clickhouse/clickhouse", cx);
            })
            .unwrap();
            cx.run_until_parked();
            shot(&mut cx, "m5-js-driver-picker-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m5-js-driver-picker-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                .unwrap();

            dispatch(
                &mut cx,
                Box::new(NewConnectionOf {
                    driver: "slice4-clickhouse/clickhouse".into(),
                }),
            );
            cx.run_until_parked();
            shot(&mut cx, "m5-js-driver-form-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m5-js-driver-form-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                .unwrap();

            cx.update(naviduck_plugin::shutdown_all);

            // M7 Slice 1: Model workspace list, overview, new model dialog, model editor, diagram editor & auto-layout.
            {
                use naviduck_er::document::diagram::{DiagramDoc, DiagramItemDoc, DiagramLayerDoc};
                use naviduck_er::document::model::{
                    Model, ModelRoutineKind, ModelTable, ModelingMethod, PhysicalSpec, TableRole,
                };
                use naviduck_er::document::store::{internal_workspace_path, save_workspace};
                use naviduck_er::document::{DataDictionaryDoc, WorkspaceDoc};
                use naviduck_schema::table_design::{DesignColumn, TableDesign};
                use naviduck_ui::diagram::ShapeKind;
                use naviduck_util::diagram::Rect;

                let mut ws = WorkspaceDoc::new("电商业务模型工作区");
                let mut model = Model::new_physical(
                    "核心交易库",
                    PhysicalSpec {
                        method: ModelingMethod::Relational,
                        target_driver: "mysql".into(),
                        target_version: "8.4".into(),
                    },
                    None,
                );
                let mut users = ModelTable::new("users", TableRole::Normal, TableDesign::new());
                users
                    .design
                    .columns
                    .push(DesignColumn::new(2, "username", "VARCHAR(64) NOT NULL"));
                users
                    .design
                    .columns
                    .push(DesignColumn::new(3, "email", "VARCHAR(255)"));
                let users_id = users.id;

                let mut orders = ModelTable::new("orders", TableRole::Normal, TableDesign::new());
                orders
                    .design
                    .columns
                    .push(DesignColumn::new(2, "user_id", "INTEGER NOT NULL"));
                orders
                    .design
                    .columns
                    .push(DesignColumn::new(3, "total_amount", "DECIMAL(10,2)"));
                orders.design.constraints.push(
                    "CONSTRAINT fk_orders_user FOREIGN KEY (user_id) REFERENCES users (id)".into(),
                );
                let orders_id = orders.id;

                let mut items =
                    ModelTable::new("order_items", TableRole::Normal, TableDesign::new());
                items
                    .design
                    .columns
                    .push(DesignColumn::new(2, "order_id", "INTEGER NOT NULL"));
                items
                    .design
                    .columns
                    .push(DesignColumn::new(3, "sku", "VARCHAR(32)"));
                items.design.constraints.push(
                    "CONSTRAINT fk_items_order FOREIGN KEY (order_id) REFERENCES orders (id)"
                        .into(),
                );
                let items_id = items.id;

                model.databases[0].schemas[0].tables.push(users);
                model.databases[0].schemas[0].tables.push(orders);
                model.databases[0].schemas[0].tables.push(items);
                model.databases[0].schemas[0].views.push(
                    naviduck_er::document::model::ModelDefinition::new(
                        ModelRoutineKind::View,
                        "active_orders",
                    ),
                );
                let model_id = model.id;
                ws.models.push(model);

                let mut diag = DiagramDoc::new("交易域 ER 图", Some(model_id));
                let l_id = diag.alloc_id();
                diag.layers.push(DiagramLayerDoc {
                    id: l_id,
                    rect: Rect::new(24.0, 24.0, 520.0, 320.0),
                    title: "订单核心域".into(),
                    title_top: true,
                    color: Some("blue".into()),
                    font_size: 12.0,
                    constrain_proportions: false,
                    locked: false,
                    z_index: -1,
                });
                let u_item = diag.alloc_id();
                diag.items.push(DiagramItemDoc::Table {
                    id: u_item,
                    model_id,
                    table_id: users_id,
                    rect: Rect::new(48.0, 72.0, 180.0, 96.0),
                    color: Some("blue".into()),
                    bold_border: false,
                    style_override: None,
                    constrain_proportions: false,
                    locked: false,
                    z_index: 0,
                });
                let o_item = diag.alloc_id();
                diag.items.push(DiagramItemDoc::Table {
                    id: o_item,
                    model_id,
                    table_id: orders_id,
                    rect: Rect::new(310.0, 72.0, 180.0, 96.0),
                    color: Some("green".into()),
                    bold_border: true,
                    style_override: None,
                    constrain_proportions: false,
                    locked: false,
                    z_index: 0,
                });
                let i_item = diag.alloc_id();
                diag.items.push(DiagramItemDoc::Table {
                    id: i_item,
                    model_id,
                    table_id: items_id,
                    rect: Rect::new(310.0, 210.0, 180.0, 96.0),
                    color: Some("purple".into()),
                    bold_border: false,
                    style_override: None,
                    constrain_proportions: false,
                    locked: false,
                    z_index: 0,
                });
                let note_id = diag.alloc_id();
                diag.items.push(DiagramItemDoc::Note {
                    id: note_id,
                    rect: Rect::new(48.0, 210.0, 170.0, 76.0),
                    is_label: false,
                    text: "订单拆单与结算流程说明".into(),
                    url: None,
                    font_size: 12.0,
                    bold: false,
                    italic: false,
                    color: Some("yellow".into()),
                    constrain_proportions: false,
                    locked: false,
                    z_index: 1,
                });
                let shape_id = diag.alloc_id();
                diag.items.push(DiagramItemDoc::Shape {
                    id: shape_id,
                    rect: Rect::new(560.0, 120.0, 80.0, 64.0),
                    shape: ShapeKind::Database,
                    fill_color: Some("orange".into()),
                    stroke_color: None,
                    stroke_width: 1.0,
                    dashed: false,
                    points: Vec::new(),
                    from_item: None,
                    to_item: None,
                    act_as_connector: false,
                    constrain_proportions: false,
                    locked: false,
                    z_index: 0,
                });
                ws.diagrams.push(diag);
                ws.dictionaries.push(DataDictionaryDoc::new("交易数据字典"));

                let ws_path = internal_workspace_path(ws.id);
                save_workspace(&ws_path, &mut ws).unwrap();

                dispatch(
                    &mut cx,
                    Box::new(naviduck_app_state::actions::OpenModelList),
                );
                cx.run_until_parked();
                shot(&mut cx, "m7-model-list-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-model-list-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                dispatch(
                    &mut cx,
                    Box::new(naviduck_er::OpenWorkspaceFile { path: ws_path }),
                );
                cx.run_until_parked();
                shot(&mut cx, "m7-workspace-detail-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-workspace-detail-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("er-ws-view-icon", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-workspace-icon-light.png");

                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("er-ws-view-detail", cx);
                    window.click("er-ws-new-model", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-new-model-dialog-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-new-model-dialog-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();

                // Open the Model editor tab
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("er-ws-cat-model", cx);
                    window.render_frame(cx);
                    window.click(("er-ws-detail-row", 0usize), cx);
                    window.press("enter", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-model-editor-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-model-editor-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Switch back to Overview and open the Diagram editor tab
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click(("er-ws-inner-tab", 0usize), cx);
                    window.render_frame(cx);
                    window.click("er-ws-cat-diagram", cx);
                    window.render_frame(cx);
                    window.click(("er-ws-detail-row", 0usize), cx);
                    window.press("enter", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-diagram-editor-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-diagram-editor-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Auto Layout dialog over diagram
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("er-tool-auto-layout-options", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-auto-layout-dialog-light.png");
                cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();
            }

            // M7 Slice 2: Reverse Database to Model wizard (Step 2 objects tree).
            {
                let lite_id = cx.update(|cx| {
                    ConnectionStore::global(cx)
                        .read(cx)
                        .connections()
                        .iter()
                        .find(|c| c.driver == "sqlite")
                        .map(|c| c.id.clone())
                        .expect("sqlite connection in seed")
                });
                let scope = naviduck_model::object::Scope::new(lite_id, "main", None);
                dispatch(
                    &mut cx,
                    Box::new(naviduck_app_state::actions::ReverseDatabaseToModel {
                        scope: Some(scope),
                    }),
                );
                cx.run_until_parked();
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("rev-next", cx);
                })
                .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while std::time::Instant::now() < deadline {
                    cx.run_until_parked();
                    let ready = cx
                        .update_window(handle, |_, window, cx| {
                            window.render_frame(cx);
                            window.try_find(("rev-obj-chk", 0usize)).is_some()
                        })
                        .unwrap();
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                shot(&mut cx, "m7-reverse-wizard-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-reverse-wizard-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();
            }

            // M7 Slice 3: Convert Model, Export SQL, and Compare Workspaces dialogs.
            {
                let mut ref_ws = naviduck_er::document::WorkspaceDoc::new("Reference ER");
                let sqlite = naviduck_sqlite::SqliteDialect;
                let mut ref_model = naviduck_er::document::model::Model::new_physical(
                    "Retail Physical",
                    naviduck_er::document::model::PhysicalSpec {
                        method: naviduck_er::document::model::ModelingMethod::Relational,
                        target_driver: "sqlite".into(),
                        target_version: "3".into(),
                    },
                    None,
                );
                let mut t_ref = naviduck_schema::table_design::TableDesign::blank(&sqlite);
                t_ref.name = "orders".into();
                t_ref
                    .columns
                    .push(naviduck_schema::table_design::DesignColumn::new(
                        2, "status", "TEXT",
                    ));
                ref_model.databases[0].schemas[0].tables.push(
                    naviduck_er::document::model::ModelTable::new(
                        "orders",
                        naviduck_er::document::model::TableRole::Normal,
                        t_ref,
                    ),
                );
                ref_ws.models.push(ref_model);
                let ref_path = naviduck_er::document::store::internal_workspace_path(ref_ws.id);
                naviduck_er::document::store::save_workspace(&ref_path, &mut ref_ws).unwrap();

                dispatch(&mut cx, Box::new(naviduck_app_state::actions::ConvertModel));
                cx.run_until_parked();
                shot(&mut cx, "m7-convert-dialog-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-convert-dialog-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();

                dispatch(
                    &mut cx,
                    Box::new(naviduck_app_state::actions::ExportModelSql),
                );
                cx.run_until_parked();
                shot(&mut cx, "m7-export-sql-dialog-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-export-sql-dialog-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();

                dispatch(
                    &mut cx,
                    Box::new(naviduck_app_state::actions::CompareModelWorkspaces),
                );
                cx.run_until_parked();
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("sync-compare", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-sync-compare-result-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-sync-compare-result-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();

                // M7 Slice 4: Dictionary editor (6 tabs), Generate Dictionary dialog, Dimensional ER diagram,
                // Model recovery dialog, and Auto Recovery preferences.
                use naviduck_er::document::WorkspaceDoc;
                use naviduck_er::document::diagram::{DiagramDoc, DiagramItemDoc};
                use naviduck_er::document::model::{
                    Model, ModelTable, ModelingMethod, PhysicalSpec, TableRole,
                };
                use naviduck_er::document::store::{internal_workspace_path, save_workspace};
                use naviduck_schema::table_design::{DesignColumn, TableDesign};
                use naviduck_util::diagram::Rect;
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click(("er-ws-inner-tab", 0usize), cx);
                    window.render_frame(cx);
                    window.click("er-ws-cat-dict", cx);
                    window.render_frame(cx);
                    window.click(("er-ws-detail-row", 0usize), cx);
                    window.press("enter", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-dictionary-editor-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-dictionary-editor-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("er-dict-generate", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-dictionary-generate-dialog-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-dictionary-generate-dialog-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();

                // Dimensional ER diagram with role badges and tinting
                let mut dim_ws = WorkspaceDoc::new("维度数仓模型");
                let mut dim_model = Model::new_physical(
                    "订单集市",
                    PhysicalSpec {
                        method: ModelingMethod::Dimensional,
                        target_driver: "postgres".into(),
                        target_version: "17".into(),
                    },
                    None,
                );
                let mut fact = ModelTable::new("fact_sales", TableRole::Fact, TableDesign::new());
                fact.design
                    .columns
                    .push(DesignColumn::new(2, "order_amount", "DECIMAL(12,2)"));
                let fact_id = fact.id;
                let dim_t =
                    ModelTable::new("dim_product", TableRole::Dimension, TableDesign::new());
                let dim_t_id = dim_t.id;
                let bridge = ModelTable::new("bridge_promo", TableRole::Bridge, TableDesign::new());
                let bridge_id = bridge.id;
                dim_model.databases[0].schemas[0].tables.push(fact);
                dim_model.databases[0].schemas[0].tables.push(dim_t);
                dim_model.databases[0].schemas[0].tables.push(bridge);
                let dim_model_id = dim_model.id;
                dim_ws.models.push(dim_model);
                let mut dim_diag = DiagramDoc::new("星型模型图", Some(dim_model_id));
                let f_item = dim_diag.alloc_id();
                dim_diag.items.push(DiagramItemDoc::Table {
                    id: f_item,
                    model_id: dim_model_id,
                    table_id: fact_id,
                    rect: Rect::new(48.0, 72.0, 180.0, 96.0),
                    color: None,
                    bold_border: false,
                    style_override: None,
                    constrain_proportions: false,
                    locked: false,
                    z_index: 0,
                });
                let d_item = dim_diag.alloc_id();
                dim_diag.items.push(DiagramItemDoc::Table {
                    id: d_item,
                    model_id: dim_model_id,
                    table_id: dim_t_id,
                    rect: Rect::new(48.0, 184.0, 180.0, 96.0),
                    color: None,
                    bold_border: false,
                    style_override: None,
                    constrain_proportions: false,
                    locked: false,
                    z_index: 0,
                });
                let b_item = dim_diag.alloc_id();
                dim_diag.items.push(DiagramItemDoc::Table {
                    id: b_item,
                    model_id: dim_model_id,
                    table_id: bridge_id,
                    rect: Rect::new(48.0, 296.0, 180.0, 96.0),
                    color: None,
                    bold_border: false,
                    style_override: None,
                    constrain_proportions: false,
                    locked: false,
                    z_index: 0,
                });
                dim_ws.diagrams.push(dim_diag);
                let mut dim_ws_disk = dim_ws.clone();
                let dim_path = internal_workspace_path(dim_ws.id);
                save_workspace(&dim_path, &mut dim_ws_disk).unwrap();
                dispatch(
                    &mut cx,
                    Box::new(naviduck_er::OpenWorkspaceFile { path: dim_path }),
                );
                cx.run_until_parked();
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("er-ws-cat-diagram", cx);
                    window.render_frame(cx);
                    window.click(("er-ws-detail-row", 0usize), cx);
                    window.press("enter", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-diagram-dimensional-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-diagram-dimensional-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Model Workspace recovery dialog snapshot
                let mut rec_ws = WorkspaceDoc::new("崩溃前未保存模型");
                rec_ws.autosave = Some(naviduck_er::document::AutosaveMeta {
                    source_path: None,
                    is_external: false,
                    on_quit: false,
                    saved_at: "2026-12-20 11:30:00".into(),
                    saved_at_ms: i64::MAX / 2,
                    open_tabs: Vec::new(),
                    active_tab: 0,
                    selected: None,
                });
                naviduck_er::recovery::write_snapshot(&rec_ws);
                cx.update_window(handle, |_, window, cx| {
                    naviduck_er::check_recovery(window, cx, |_, _, _| {});
                })
                .unwrap();
                cx.run_until_parked();
                shot(&mut cx, "m7-model-recovery-dialog-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot(&mut cx, "m7-model-recovery-dialog-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();
                naviduck_er::recovery::forget(rec_ws.id);
            }
        }

        // M8 Data Transfer window snapshots (light/dark Step 1, Options dialog, Step 2)
        let sqlite_id = cx.update(|cx| {
            ConnectionStore::global(cx)
                .read(cx)
                .connections()
                .iter()
                .find(|c| c.driver == "sqlite")
                .map(|c| c.id.clone())
        });
        if let Some(cid) = sqlite_id {
            cx.update(|cx| {
                if !Sessions::global(cx).read(cx).state(&cid).is_open() {
                    let id = cid.clone();
                    Sessions::global(cx).update(cx, |s, cx| {
                        s.open(id, naviduck_db::Secrets::default(), cx);
                    });
                }
            });
            wait(&mut cx, |app| {
                Sessions::global(app).read(app).state(&cid).is_open()
            });
            let prev_windows: Vec<_> = cx.update(|cx| cx.windows());
            let scope = Scope::new(cid, "main", None);
            dispatch(
                &mut cx,
                Box::new(OpenDataTransfer {
                    source: Some(scope.clone()),
                    target: Some(scope),
                    objects: Vec::new(),
                }),
            );
            cx.run_until_parked();
            wait(&mut cx, |app| {
                app.windows().iter().any(|w| !prev_windows.contains(w))
            });
            if let Some(dt_win) =
                cx.update(|cx| cx.windows().into_iter().find(|w| !prev_windows.contains(w)))
            {
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                shot_of(&mut cx, dt_win, "m8-data-transfer-step1-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dt_win, "m8-data-transfer-step1-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(dt_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dt-open-options", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, dt_win, "m8-data-transfer-options-light.png");
                cx.update_window(dt_win, |_, window, cx| window.close_all_dialogs(cx))
                    .unwrap();
                cx.run_until_parked();

                cx.update_window(dt_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dt-next", cx);
                })
                .unwrap();
                cx.run_until_parked();
                std::thread::sleep(std::time::Duration::from_millis(200));
                cx.run_until_parked();
                shot_of(&mut cx, dt_win, "m8-data-transfer-step2-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dt_win, "m8-data-transfer-step2-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(dt_win, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }

            // M8 Batch B: Data Synchronization 4-step window snapshots (light/dark)
            let ds_src_db = home.join("ds_src.db");
            let ds_dst_db = home.join("ds_dst.db");
            std::fs::write(&ds_src_db, b"").unwrap();
            std::fs::write(&ds_dst_db, b"").unwrap();
            naviduck_db::runtime::runtime().block_on(async {
                let drv = Arc::new(naviduck_sqlite::SqliteDriver::default());
                for (path, sql) in [
                    (
                        &ds_src_db,
                        "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer TEXT, total NUMERIC);
                         INSERT INTO orders VALUES (1, 'Alice', 100.00), (2, 'Bob', 250.50), (3, 'Carol', 75.00);",
                    ),
                    (
                        &ds_dst_db,
                        "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer TEXT, total NUMERIC);
                         INSERT INTO orders VALUES (1, 'Alice', 100.00), (2, 'Bob', 199.00), (4, 'Dave', 50.00);",
                    ),
                ] {
                    let mut s = naviduck_db::connect(
                        drv.clone(),
                        naviduck_db::ConnectParams {
                            file: Some(path.clone()),
                            ..Default::default()
                        },
                    )
                    .await
                    .unwrap();
                    s.relational().unwrap().execute(sql).await.unwrap();
                    s.close().await.unwrap();
                }
            });
            let mut ds_c1 = naviduck_model::connection::Connection::new("sqlite");
            ds_c1.name = "DS Source".into();
            ds_c1.general.file = Some(ds_src_db.to_string_lossy().into());
            let mut ds_c2 = naviduck_model::connection::Connection::new("sqlite");
            ds_c2.name = "DS Target".into();
            ds_c2.general.file = Some(ds_dst_db.to_string_lossy().into());
            let ds_c1_id = ds_c1.id.clone();
            let ds_c2_id = ds_c2.id.clone();
            cx.update(|cx| {
                ConnectionStore::global(cx).update(cx, |s, cx| {
                    s.upsert(ds_c1, &[], cx).unwrap();
                    s.upsert(ds_c2, &[], cx).unwrap();
                });
                Sessions::global(cx).update(cx, |s, cx| {
                    s.open(ds_c1_id.clone(), naviduck_db::Secrets::default(), cx);
                    s.open(ds_c2_id.clone(), naviduck_db::Secrets::default(), cx);
                });
            });
            wait(&mut cx, |app| {
                Sessions::global(app).read(app).state(&ds_c1_id).is_open()
                    && Sessions::global(app).read(app).state(&ds_c2_id).is_open()
            });

            let prev_ds_wins: Vec<_> = cx.update(|cx| cx.windows());
            dispatch(
                &mut cx,
                Box::new(OpenDataSync {
                    source: Some(Scope::new(ds_c1_id, "main", None)),
                    target: Some(Scope::new(ds_c2_id, "main", None)),
                }),
            );
            cx.run_until_parked();
            wait(&mut cx, |app| {
                app.windows().iter().any(|w| !prev_ds_wins.contains(w))
            });
            if let Some(ds_win) =
                cx.update(|cx| cx.windows().into_iter().find(|w| !prev_ds_wins.contains(w)))
            {
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                shot_of(&mut cx, ds_win, "m8-data-sync-step1-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, ds_win, "m8-data-sync-step1-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Step 2: Table Mapping
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while std::time::Instant::now() < deadline {
                    cx.run_until_parked();
                    let ready = cx
                        .update_window(ds_win, |_, window, cx| {
                            window.render_frame(cx);
                            if window.try_find("ds-auto-map").is_none() {
                                window.click("ds-next", cx);
                            }
                            window.try_find("ds-map-row-orders").is_some()
                        })
                        .unwrap_or(false);
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                shot_of(&mut cx, ds_win, "m8-data-sync-step2-light.png");

                // Step 3: Compare Results
                cx.update_window(ds_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("ds-compare-preview", cx);
                })
                .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while std::time::Instant::now() < deadline {
                    cx.run_until_parked();
                    let ready = cx
                        .update_window(ds_win, |_, window, cx| {
                            window.render_frame(cx);
                            window.try_find("ds-show-identical").is_some()
                        })
                        .unwrap_or(false);
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                shot_of(&mut cx, ds_win, "m8-data-sync-step3-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, ds_win, "m8-data-sync-step3-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Step 4: Deployment Script
                cx.update_window(ds_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("ds-next", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, ds_win, "m8-data-sync-step4-light.png");

                cx.update_window(ds_win, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }

            // M8 Structure Synchronization screenshots (Step 1 light/dark, Options light, Step 2 light/dark, Step 3 light)
            let ss_src_db = home.join("ss_src.db");
            let ss_dst_db = home.join("ss_dst.db");
            std::fs::write(&ss_src_db, b"").unwrap();
            std::fs::write(&ss_dst_db, b"").unwrap();
            naviduck_db::runtime::runtime().block_on(async {
                let drv = Arc::new(naviduck_sqlite::SqliteDriver::default());
                for (path, sql) in [
                    (
                        &ss_src_db,
                        "CREATE TABLE authors (id INTEGER PRIMARY KEY, name TEXT NOT NULL, bio TEXT);\n\
                         CREATE TABLE books (id INTEGER PRIMARY KEY, author_id INTEGER REFERENCES authors(id), title TEXT NOT NULL);\n\
                         CREATE VIEW v_books AS SELECT id, title FROM books;",
                    ),
                    (
                        &ss_dst_db,
                        "CREATE TABLE authors (id INTEGER PRIMARY KEY, name TEXT);\n\
                         CREATE TABLE legacy_table (id INTEGER PRIMARY KEY);",
                    ),
                ] {
                    let mut s = naviduck_db::connect(
                        drv.clone(),
                        naviduck_db::ConnectParams {
                            file: Some(path.clone()),
                            ..Default::default()
                        },
                    )
                    .await
                    .unwrap();
                    s.relational().unwrap().execute(sql).await.unwrap();
                    s.close().await.unwrap();
                }
            });
            let mut ss_c1 = naviduck_model::connection::Connection::new("sqlite");
            ss_c1.name = "SS Source".into();
            ss_c1.general.file = Some(ss_src_db.to_string_lossy().into());
            let mut ss_c2 = naviduck_model::connection::Connection::new("sqlite");
            ss_c2.name = "SS Target".into();
            ss_c2.general.file = Some(ss_dst_db.to_string_lossy().into());
            let ss_c1_id = ss_c1.id.clone();
            let ss_c2_id = ss_c2.id.clone();
            cx.update(|cx| {
                ConnectionStore::global(cx).update(cx, |s, cx| {
                    s.upsert(ss_c1, &[], cx).unwrap();
                    s.upsert(ss_c2, &[], cx).unwrap();
                });
                Sessions::global(cx).update(cx, |s, cx| {
                    s.open(ss_c1_id.clone(), naviduck_db::Secrets::default(), cx);
                    s.open(ss_c2_id.clone(), naviduck_db::Secrets::default(), cx);
                });
            });
            wait(&mut cx, |app| {
                Sessions::global(app).read(app).state(&ss_c1_id).is_open()
                    && Sessions::global(app).read(app).state(&ss_c2_id).is_open()
            });

            let prev_ss_wins: Vec<_> = cx.update(|cx| cx.windows());
            dispatch(
                &mut cx,
                Box::new(OpenStructureSync {
                    source: Some(Scope::new(ss_c1_id, "main", None)),
                    target: Some(Scope::new(ss_c2_id, "main", None)),
                }),
            );
            cx.run_until_parked();
            wait(&mut cx, |app| {
                app.windows().iter().any(|w| !prev_ss_wins.contains(w))
            });
            if let Some(ss_win) =
                cx.update(|cx| cx.windows().into_iter().find(|w| !prev_ss_wins.contains(w)))
            {
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                shot_of(&mut cx, ss_win, "m8-structure-sync-step1-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, ss_win, "m8-structure-sync-step1-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Options dialog
                cx.update_window(ss_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("ss-options", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, ss_win, "m8-structure-sync-options-light.png");
                cx.update_window(ss_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("ss-opt-ok", cx);
                })
                .unwrap();
                cx.run_until_parked();

                // Step 2: Compare Results + DDL Comparison
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while std::time::Instant::now() < deadline {
                    cx.run_until_parked();
                    let ready = cx
                        .update_window(ss_win, |_, window, cx| {
                            window.render_frame(cx);
                            if window.try_find("ss-step2-reorder").is_none()
                                && !window.has_active_dialog(cx)
                            {
                                window.click("ss-compare", cx);
                            }
                            window.try_find("ss-step2-reorder").is_some()
                        })
                        .unwrap_or(false);
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                cx.update_window(ss_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("ss-exp-schema_diff:table:authors", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, ss_win, "m8-structure-sync-step2-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, ss_win, "m8-structure-sync-step2-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Step 3: Deployment Script
                cx.update_window(ss_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("ss-next", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, ss_win, "m8-structure-sync-step3-light.png");

                cx.update_window(ss_win, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }

            // M8 Data Dictionary 5-step wizard screenshots
            let dd_db_path = home.join("dd_shot.db");
            std::fs::write(&dd_db_path, b"").unwrap();
            naviduck_db::runtime::runtime().block_on(async {
                let drv = Arc::new(naviduck_sqlite::SqliteDriver::default());
                let mut s = naviduck_db::connect(
                    drv,
                    naviduck_db::ConnectParams {
                        file: Some(dd_db_path.clone()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                s.relational()
                    .unwrap()
                    .execute(
                        "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT);
                         CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers(id), amount NUMERIC(10,2));
                         CREATE VIEW v_recent_orders AS SELECT id, amount FROM orders;",
                    )
                    .await
                    .unwrap();
                s.close().await.unwrap();
            });
            let mut dd_c = naviduck_model::connection::Connection::new("sqlite");
            dd_c.name = "Commerce SQLite".into();
            dd_c.general.file = Some(dd_db_path.to_string_lossy().into());
            let dd_cid = dd_c.id.clone();
            cx.update(|cx| {
                ConnectionStore::global(cx).update(cx, |s, cx| {
                    s.upsert(dd_c, &[], cx).unwrap();
                });
                Sessions::global(cx).update(cx, |s, cx| {
                    s.open(dd_cid.clone(), naviduck_db::Secrets::default(), cx);
                });
            });
            wait(&mut cx, |app| {
                Sessions::global(app).read(app).state(&dd_cid).is_open()
            });

            let prev_dd_wins: Vec<_> = cx.update(|cx| cx.windows());
            dispatch(
                &mut cx,
                Box::new(OpenDataDictionary {
                    scope: Some(Scope::new(dd_cid.clone(), "main", None)),
                }),
            );
            cx.run_until_parked();
            wait(&mut cx, |app| {
                app.windows().iter().any(|w| !prev_dd_wins.contains(w))
            });
            if let Some(dd_win) =
                cx.update(|cx| cx.windows().into_iter().find(|w| !prev_dd_wins.contains(w)))
            {
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                shot_of(&mut cx, dd_win, "m8-dictionary-step1-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dd_win, "m8-dictionary-step1-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Step 2: Objects & Order
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dd-next", cx);
                })
                .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while std::time::Instant::now() < deadline {
                    cx.run_until_parked();
                    let ready = cx
                        .update_window(dd_win, |_, window, cx| {
                            window.render_frame(cx);
                            window.try_find(("dd-s2-cand", 0usize)).is_some()
                                && window.try_find(("dd-s2-sel", 0usize)).is_some()
                        })
                        .unwrap_or(false);
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                shot_of(&mut cx, dd_win, "m8-dictionary-step2-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dd_win, "m8-dictionary-step2-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Step 3: Templates
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dd-next", cx);
                    window.render_frame(cx);
                    window.click("dd-tpl-modern", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, dd_win, "m8-dictionary-step3-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dd_win, "m8-dictionary-step3-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Step 4: Layout Settings (Cover light, Main Content dark, Paper light)
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dd-next", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, dd_win, "m8-dictionary-step4-cover-light.png");
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.within("dd-s4-tabs").click(3usize, cx);
                })
                .unwrap();
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dd_win, "m8-dictionary-step4-body-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.within("dd-s4-tabs").click(4usize, cx);
                })
                .unwrap();
                shot_of(&mut cx, dd_win, "m8-dictionary-step4-paper-light.png");

                // Step 5: File Config + Generate Result
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dd-next", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, dd_win, "m8-dictionary-step5-config-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dd_win, "m8-dictionary-step5-config-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Trigger generation via profile load to a controlled path in `home`
                let shot_out_dir = home.join("dd_shot_out");
                std::fs::create_dir_all(&shot_out_dir).unwrap();
                let shot_out = shot_out_dir.join("DataDictionary.html");
                let shot_prof = naviduck_model::transfer::DataDictionaryWizardProfileData {
                    scopes: vec![naviduck_model::transfer::DictionaryScopeSelection {
                        connection_id: dd_cid.clone(),
                        database: "main".into(),
                        schema: None,
                    }],
                    objects: vec![
                        naviduck_model::transfer::DictionaryObjectSelection {
                            connection_id: dd_cid.clone(),
                            database: "main".into(),
                            schema: None,
                            kind: "table".into(),
                            name: "customers".into(),
                        },
                        naviduck_model::transfer::DictionaryObjectSelection {
                            connection_id: dd_cid.clone(),
                            database: "main".into(),
                            schema: None,
                            kind: "table".into(),
                            name: "orders".into(),
                        },
                    ],
                    config: serde_json::json!({ "template": "modern" }),
                    output_path: shot_out.to_string_lossy().into_owned(),
                    append_timestamp: false,
                    overwrite_existing: true,
                    continue_on_error: true,
                };
                naviduck_transfer::profile::save_data_dictionary_profile(
                    &dd_cid,
                    "shot_prof",
                    shot_prof,
                )
                .unwrap();
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("xfer-load-profile", cx);
                    window.render_frame(cx);
                    window.click(("xfer-load-prof-item", 0usize), cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dd-start", cx);
                })
                .unwrap();
                let deadline_gen = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while std::time::Instant::now() < deadline_gen {
                    cx.run_until_parked();
                    let done = cx
                        .update_window(dd_win, |_, window, cx| {
                            window.render_frame(cx);
                            window.try_find("dd-s5-open-file").is_some()
                        })
                        .unwrap_or(false);
                    if done {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                shot_of(&mut cx, dd_win, "m8-dictionary-step5-result-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dd_win, "m8-dictionary-step5-result-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Error Result page via unwritable parent path
                let shot_err_out = dd_db_path.join("nested.html");
                let shot_err_prof = naviduck_model::transfer::DataDictionaryWizardProfileData {
                    scopes: vec![naviduck_model::transfer::DictionaryScopeSelection {
                        connection_id: dd_cid.clone(),
                        database: "main".into(),
                        schema: None,
                    }],
                    objects: vec![naviduck_model::transfer::DictionaryObjectSelection {
                        connection_id: dd_cid.clone(),
                        database: "main".into(),
                        schema: None,
                        kind: "table".into(),
                        name: "customers".into(),
                    }],
                    config: serde_json::json!({ "template": "modern" }),
                    output_path: shot_err_out.to_string_lossy().into_owned(),
                    append_timestamp: false,
                    overwrite_existing: true,
                    continue_on_error: true,
                };
                naviduck_transfer::profile::save_data_dictionary_profile(
                    &dd_cid,
                    "z_shot_err_prof",
                    shot_err_prof,
                )
                .unwrap();
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dd-back", cx);
                    window.render_frame(cx);
                    window.click("xfer-load-profile", cx);
                    window.render_frame(cx);
                    window.click(("xfer-load-prof-item", 1usize), cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(dd_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dd-start", cx);
                })
                .unwrap();
                let deadline_err = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while std::time::Instant::now() < deadline_err {
                    cx.run_until_parked();
                    let err_done = cx
                        .update_window(dd_win, |_, window, cx| {
                            window.render_frame(cx);
                            window.try_find("dd-start").is_none()
                                && window.try_find("dd-s5-cancel").is_none()
                                && window.try_find("dd-s5-open-file").is_none()
                                && window.try_find("dd-back").is_some()
                        })
                        .unwrap_or(false);
                    if err_done {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                shot_of(&mut cx, dd_win, "m8-dictionary-step5-error-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dd_win, "m8-dictionary-step5-error-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(dd_win, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }

            // M9 Batch B: Built-in Backup, Restore, and Extract SQL screenshots
            let bk_db_path = home.join("m9_backup_shot.db");
            std::fs::write(&bk_db_path, b"").unwrap();
            let bk_ndbak = home.join("m9_shot.ndbak");
            naviduck_db::runtime::runtime().block_on(async {
                use naviduck_db::Driver as _;

                let drv = Arc::new(naviduck_sqlite::SqliteDriver::default());
                let session = naviduck_db::session_exec::shared(
                    naviduck_db::connect(
                        drv.clone(),
                        naviduck_db::ConnectParams {
                            file: Some(bk_db_path.clone()),
                            database: Some("main".into()),
                            ..Default::default()
                        },
                    )
                    .await
                    .unwrap(),
                );
                naviduck_db::session_exec::run_on(session.clone(), |rel| {
                    Box::pin(async move {
                        rel.execute(
                            "CREATE TABLE accounts (id INTEGER PRIMARY KEY, owner TEXT NOT NULL);
                             CREATE VIEW v_accounts AS SELECT id, owner FROM accounts;
                             INSERT INTO accounts VALUES (1, 'Alice'), (2, '王五');",
                        )
                        .await?;
                        Ok(())
                    })
                })
                .await
                .unwrap()
                .unwrap();

                let dialect = drv.info().dialect.clone().unwrap();
                let mut bcfg = naviduck_automation_core::backup::BackupConfig::new(
                    Scope::new("bk-shot", "main", None),
                    bk_ndbak.clone(),
                );
                bcfg.connection_name = "Commerce SQLite".into();
                bcfg.driver = "sqlite".into();
                bcfg.comment = "M9 snapshot sample archive".into();
                naviduck_automation_core::backup::run_backup(
                    session,
                    dialect,
                    bcfg,
                    Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    Arc::new(std::sync::Mutex::new(None)),
                    |_| {},
                )
                .await;
            });

            let mut bk_conn = Connection::new("sqlite");
            bk_conn.name = "Commerce SQLite".into();
            bk_conn.general.file = Some(bk_db_path.to_string_lossy().into());
            let bk_cid = bk_conn.id.clone();
            cx.update(|cx| {
                ConnectionStore::global(cx).update(cx, |s, cx| {
                    s.upsert(bk_conn, &[], cx).unwrap();
                });
                Sessions::global(cx).update(cx, |s, cx| {
                    s.open(bk_cid.clone(), naviduck_db::Secrets::default(), cx);
                });
            });
            wait(&mut cx, |app| {
                Sessions::global(app).read(app).state(&bk_cid).is_open()
            });

            // 1. Backup window (General + Advanced light/dark)
            let prev_bk_wins: Vec<_> = cx.update(|cx| cx.windows());
            dispatch(
                &mut cx,
                Box::new(OpenBackupWindow {
                    scope: Some(Scope::new(bk_cid.clone(), "main", None)),
                }),
            );
            cx.run_until_parked();
            wait(&mut cx, |app| {
                app.windows().iter().any(|w| !prev_bk_wins.contains(w))
            });
            if let Some(bk_win) =
                cx.update(|cx| cx.windows().into_iter().find(|w| !prev_bk_wins.contains(w)))
            {
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                shot_of(&mut cx, bk_win, "m9-backup-general-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, bk_win, "m9-backup-general-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(bk_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.within("backup-tabs").click(2usize, cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, bk_win, "m9-backup-advanced-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, bk_win, "m9-backup-advanced-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(bk_win, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }

            // 2. Restore window (Advanced 17-options light/dark)
            let prev_res_wins: Vec<_> = cx.update(|cx| cx.windows());
            dispatch(
                &mut cx,
                Box::new(OpenRestoreWindow {
                    scope: Some(Scope::new(bk_cid.clone(), "main", None)),
                    path: Some(bk_ndbak.clone()),
                    name: Some("m9_shot".into()),
                }),
            );
            cx.run_until_parked();
            wait(&mut cx, |app| {
                app.windows().iter().any(|w| !prev_res_wins.contains(w))
            });
            if let Some(res_win) = cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .find(|w| !prev_res_wins.contains(w))
            }) {
                cx.update_window(res_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.within("restore-tabs").click(2usize, cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, res_win, "m9-restore-advanced-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, res_win, "m9-restore-advanced-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(res_win, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }

            // 3. Extract SQL dialog (light/dark)
            let prev_ext_wins: Vec<_> = cx.update(|cx| cx.windows());
            dispatch(
                &mut cx,
                Box::new(OpenExtractSqlDialog {
                    scope: Some(Scope::new(bk_cid.clone(), "main", None)),
                    path: Some(bk_ndbak),
                    name: Some("m9_shot".into()),
                }),
            );
            cx.run_until_parked();
            wait(&mut cx, |app| {
                app.windows().iter().any(|w| !prev_ext_wins.contains(w))
            });
            if let Some(ext_win) = cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .find(|w| !prev_ext_wins.contains(w))
            }) {
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                shot_of(&mut cx, ext_win, "m9-extract-sql-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, ext_win, "m9-extract-sql-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(ext_win, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }

            // 4. Data Generation 3-step wizard + Options + Order + SQL Preview (light/dark)
            let prev_dg_wins: Vec<_> = cx.update(|cx| cx.windows());
            dispatch(
                &mut cx,
                Box::new(OpenDataGeneration {
                    scope: Some(Scope::new(&bk_cid, "main", None)),
                    tables: Vec::new(),
                }),
            );
            cx.run_until_parked();
            wait(&mut cx, |app| {
                app.windows().iter().any(|w| !prev_dg_wins.contains(w))
            });
            if let Some(dg_win) =
                cx.update(|cx| cx.windows().into_iter().find(|w| !prev_dg_wins.contains(w)))
            {
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                shot_of(&mut cx, dg_win, "m9-datagen-step1-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dg_win, "m9-datagen-step1-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Step 1 -> Step 2
                cx.update_window(dg_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dg-next-btn", cx);
                })
                .unwrap();
                wait(&mut cx, |app| {
                    app.windows().into_iter().find(|w| *w == dg_win).is_some()
                });
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while std::time::Instant::now() < deadline {
                    cx.run_until_parked();
                    let ready = cx
                        .update_window(dg_win, |_, window, cx| {
                            window.render_frame(cx);
                            window.try_find("dg-sql-preview").is_some()
                        })
                        .unwrap_or(false);
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                shot_of(&mut cx, dg_win, "m9-datagen-step2-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dg_win, "m9-datagen-step2-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                // Options dialog
                cx.update_window(dg_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dg-options-btn", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, dg_win, "m9-datagen-options-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dg_win, "m9-datagen-options-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(dg_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dg-opt-ok", cx);
                })
                .unwrap();
                cx.run_until_parked();

                // Table Generation Order dialog
                cx.update_window(dg_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dg-order-btn", cx);
                })
                .unwrap();
                cx.run_until_parked();
                shot_of(&mut cx, dg_win, "m9-datagen-order-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dg_win, "m9-datagen-order-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(dg_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dg-order-ok", cx);
                })
                .unwrap();
                cx.run_until_parked();

                // SQL Preview dialog
                cx.update_window(dg_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dg-sql-preview", cx);
                })
                .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while std::time::Instant::now() < deadline {
                    cx.run_until_parked();
                    let ready = cx
                        .update_window(dg_win, |_, window, cx| {
                            window.render_frame(cx);
                            window.try_find("dg-preview-copy").is_some()
                        })
                        .unwrap_or(false);
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                shot_of(&mut cx, dg_win, "m9-datagen-sql-preview-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dg_win, "m9-datagen-sql-preview-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
                cx.update_window(dg_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dg-preview-ok", cx);
                })
                .unwrap();
                cx.run_until_parked();

                // Step 2 -> Step 3
                cx.update_window(dg_win, |_, window, cx| {
                    window.render_frame(cx);
                    window.click("dg-next-btn", cx);
                })
                .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while std::time::Instant::now() < deadline {
                    cx.run_until_parked();
                    let ready = cx
                        .update_window(dg_win, |_, window, cx| {
                            window.render_frame(cx);
                            window.try_find("dg-regenerate-btn").is_some()
                        })
                        .unwrap_or(false);
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                shot_of(&mut cx, dg_win, "m9-datagen-step3-light.png");
                cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
                shot_of(&mut cx, dg_win, "m9-datagen-step3-dark.png");
                cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

                cx.update_window(dg_win, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }

            // 5. Batch Jobs List, Designer, Notification Parameters, and Schedule Setup (Batch D)
            let q_scope = Scope::new(bk_cid.clone(), "main", None);
            let q_path = naviduck_model::queries::path_in(&home, &q_scope, "nightly_cleanup");
            std::fs::create_dir_all(q_path.parent().unwrap()).unwrap();
            std::fs::write(&q_path, "SELECT COUNT(*) FROM customers;").unwrap();
            naviduck_transfer_core::profile::save_backup_profile_in(
                &home,
                &bk_cid,
                "commerce-backup",
                naviduck_model::transfer::BackupProfileData {
                    connection_id: bk_cid.clone(),
                    database: "main".into(),
                    schema: None,
                    comment: "Nightly backup".into(),
                    selection: naviduck_model::transfer::BackupSelectionMode::All,
                    use_specified_file_name: true,
                    file_name: "commerce_nightly".into(),
                    compress: true,
                    encrypt: false,
                    ..Default::default()
                },
            )
            .unwrap();

            let mut batch_job =
                naviduck_model::automation::AutomationJob::new("Nightly Commerce Pipeline");
            batch_job.continue_on_error = true;
            batch_job.email.enabled = true;
            batch_job.email.smtp_host = "smtp.internal.local".into();
            batch_job.email.from = "dba@naviduck.local".into();
            batch_job.email.to = vec!["ops@naviduck.local".into()];
            batch_job.email.subject = "[Naviduck] Nightly Batch Report".into();
            batch_job.schedule = Some(naviduck_model::automation::ScheduleSpec {
                enabled: true,
                hour: "2".into(),
                minute: "30".into(),
                weekday: "1-5".into(),
                day: "*".into(),
                month: "*".into(),
                plist_label: Some("com.naviduck.batch.demo".into()),
            });
            let mut task_q = naviduck_model::automation::BatchTask::new(
                naviduck_model::automation::BatchTaskKind::Query {
                    object: naviduck_model::object::ObjectRef {
                        scope: q_scope.clone(),
                        kind: naviduck_model::object::ObjectKind::Query,
                        name: "nightly_cleanup".into(),
                    },
                },
            );
            task_q.attach_to_email = false;
            let mut task_bk = naviduck_model::automation::BatchTask::new(
                naviduck_model::automation::BatchTaskKind::Backup {
                    connection_id: bk_cid.clone(),
                    profile_name: "commerce-backup".into(),
                },
            );
            task_bk.attach_to_email = true;
            batch_job.tasks = vec![task_q, task_bk];
            batch_job.last_run = Some(naviduck_model::automation::JobRunSummary {
                started_at: "2027-01-01T02:30:00Z".into(),
                finished_at: "2027-01-01T02:30:04Z".into(),
                trigger: "scheduled".into(),
                status: naviduck_model::automation::JobRunStatus::Success,
                elapsed_ms: 4120,
                tasks_total: 2,
                tasks_succeeded: 2,
                tasks_failed: 0,
                error_summary: None,
                log_path: None,
            });
            let sample_job_id = batch_job.id.clone();
            naviduck_model::automation::save_job_in(&home, &batch_job).unwrap();

            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::OpenBatchJobList),
            );
            cx.run_until_parked();
            shot(&mut cx, "m9-batch-list-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m9-batch-list-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

            dispatch(
                &mut cx,
                Box::new(naviduck_app_state::actions::OpenBatchJob { id: sample_job_id }),
            );
            cx.run_until_parked();
            shot(&mut cx, "m9-batch-designer-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m9-batch-designer-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));

            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("batch-editor-params", cx);
            })
            .unwrap();
            cx.run_until_parked();
            shot(&mut cx, "m9-batch-params-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m9-batch-params-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("auto-param-cancel", cx);
            })
            .unwrap();
            cx.run_until_parked();

            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("batch-editor-schedule", cx);
            })
            .unwrap();
            cx.run_until_parked();
            shot(&mut cx, "m9-batch-schedule-light.png");
            cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
            shot(&mut cx, "m9-batch-schedule-dark.png");
            cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("sched-cancel-btn", cx);
            })
            .unwrap();
            cx.run_until_parked();
        }

        let _ = std::fs::remove_dir_all(home);
    }

    /// Waits for async loads (drivers run on the tokio runtime), at most 3 seconds.
    fn wait(cx: &mut HeadlessAppContext, done: impl Fn(&gpui_kit::App) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            cx.run_until_parked();
            if cx.update(|cx| done(cx)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Reads the actual grid selection through its normal Copy action until a load has finished.
    fn wait_for_table(
        cx: &mut HeadlessAppContext,
        handle: gpui_kit::AnyWindowHandle,
        expected: &str,
    ) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            let found = cx
                .update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    let row = gpui_kit::ElementId::NamedInteger("row".into(), 0);
                    if window.try_find(row.clone()).is_none() {
                        return false;
                    }
                    window.click_at(
                        row,
                        gpui_kit::point(
                            naviduck_ui::tokens::grid::ROW_NUMBER_WIDTH
                                .to_pixels(window.rem_size())
                                / 2.,
                            window.rem_size() / 2.,
                        ),
                        cx,
                    );
                    true
                })
                .unwrap();
            if found {
                cx.run_until_parked();
                let value = cx
                    .update_window(handle, |_, window, cx| {
                        window.render_frame(cx);
                        window.dispatch_action(Box::new(naviduck_grid::grid::SelectAll), cx);
                        window.dispatch_action(Box::new(naviduck_grid::grid::Copy), cx);
                        cx.read_from_clipboard().and_then(|item| item.text())
                    })
                    .unwrap();
                if value.is_some_and(|value| value.contains(expected)) {
                    return;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the visible table never contained {expected:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn execute_sample_sql(path: &std::path::Path, sql: &str) -> Vec<Vec<Option<String>>> {
        naviduck_db::runtime::runtime().block_on(async {
            let mut session = naviduck_db::connect(
                Arc::new(naviduck_sqlite::SqliteDriver::default()),
                naviduck_db::ConnectParams {
                    file: Some(path.into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            let sets = session.relational().unwrap().execute(sql).await.unwrap();
            session.close().await.unwrap();
            sets.into_iter()
                .last()
                .map(|set| set.rows)
                .unwrap_or_default()
        })
    }

    /// Sample SQLite database: a few tables, a view and an index.
    fn sample_db(path: &std::path::Path) {
        let params = naviduck_db::ConnectParams {
            file: Some(path.into()),
            create_new: true,
            ..Default::default()
        };
        // Enough tables to overflow the navigator, so the shot shows whether the tree fills the pane
        let mut logs: String = (1..=24)
            .map(|i| format!("CREATE TABLE log_{i:02}(id INTEGER PRIMARY KEY);"))
            .collect();
        // A wide table: its columns overflow the viewer, which must scroll horizontally
        let cols: Vec<String> = (0..30)
            .map(|i| format!("column_with_a_long_name_{i:02} TEXT"))
            .collect();
        logs.push_str(&format!(
            "CREATE TABLE wide(id INTEGER PRIMARY KEY, {});",
            cols.join(", ")
        ));
        logs.push_str("INSERT INTO wide(id) VALUES (1), (2);");
        // Names longer than the panes are truncated with an ellipsis, never wrapped
        logs.push_str("CREATE TABLE film_rental_statistics_by_store_and_category_monthly(id INTEGER PRIMARY KEY);");
        naviduck_db::runtime::runtime().block_on(async {
            let mut s = naviduck_db::connect(Arc::new(naviduck_sqlite::SqliteDriver::default()), params).await.unwrap();
            s.relational()
                .unwrap()
                .execute(&format!(
                    "CREATE TABLE actor(id INTEGER PRIMARY KEY, first_name TEXT NOT NULL, last_name TEXT NOT NULL);\
                     CREATE TABLE film(id INTEGER PRIMARY KEY, title TEXT, release_year INTEGER, rating TEXT);\
                     CREATE TABLE film_actor(actor_id INTEGER REFERENCES actor(id), film_id INTEGER REFERENCES film(id), PRIMARY KEY(actor_id, film_id));\
                     CREATE VIEW actor_names AS SELECT first_name || ' ' || last_name AS name FROM actor;\
                     CREATE INDEX idx_actor_last ON actor(last_name);\
                     INSERT INTO actor(first_name, last_name) VALUES ('PENELOPE','GUINESS'),('NICK','WAHLBERG');{logs}",
                ))
                .await
                .unwrap();
            s.close().await.unwrap();
        });
    }

    /// Seeds sample connections and a group, and selects one connection.
    fn seed(cx: &mut gpui_kit::App) {
        let store = ConnectionStore::global(cx);
        store.update(cx, |s, cx| {
            s.set_key(Key::random());
            let group = s.add_group("生产环境".into(), None, cx).unwrap();
            let mut my = Connection::new("mysql");
            my.name = "本地 MySQL".into();
            my.color = Some("blue".into());
            let mut pg = Connection::new("postgres");
            pg.name = "pagila".into();
            pg.group = Some(group);
            let mut lite = Connection::new("sqlite");
            lite.name = "app.db".into();
            let file = naviduck_model::paths::config_dir().join("app.db");
            sample_db(&file);
            lite.general.file = Some(file.to_string_lossy().into());
            for c in [my, pg, lite] {
                s.upsert(c, &[], cx).unwrap();
            }
        });
        let first = store.read(cx).connections()[0].id.clone();
        Workspace::global(cx).update(cx, |w, cx| w.select(Selection::Connection(first), cx));
    }

    fn seed_snapshot_plugins(home: &std::path::Path) {
        let plugins_dir = home.join("plugins");
        let write = |id: &str, shell_json: &str, navi_json: &str, js: &str| {
            let dir = plugins_dir.join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("gpui-shell.json"), shell_json).unwrap();
            std::fs::write(dir.join("naviduck.json"), navi_json).unwrap();
            std::fs::write(dir.join("main.js"), js).unwrap();
        };
        write(
            "hello-sample",
            r#"{"id":"hello-sample","name":"Sample Hello","version":"1.0.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":false}}"#,
            r#"{"api":1,"permissions":[],"commands":[{"id":"say-hello","title":"Sample Hello Command","title_zh":"示例插件命令","group":"tools","shortcut":"ctrl-alt-7","icon":"blocks"}]}"#,
            "import { View } from 'gpui-kit'; export default class Hello extends View { render() { return null; } }",
        );
        write(
            "permissioned-sample",
            r#"{"id":"permissioned-sample","name":"Connection Summary","version":"0.9.0","shell-version":"0.8.1","entry":"main.js","capabilities":{"storage":true,"clipboard":{"read":true}}}"#,
            r#"{"api":1,"permissions":["connections.read"],"commands":[{"id":"summary","title":"Summarize Connections"}]}"#,
            "import { View } from 'gpui-kit'; export default class Perm extends View { render() { return null; } }",
        );
        write(
            "future-api",
            r#"{"id":"future-api","name":"Future API Extension","version":"2.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":2}"#,
            "import { View } from 'gpui-kit'; export default class Fut extends View { render() { return null; } }",
        );
    }
}
