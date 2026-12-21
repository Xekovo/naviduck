//! Headless integration tests for startup configuration directory migration (F-REL-004).

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use naviduck::main_window::MainWindow;
use naviduck::state::AppState;
use naviduck_app_state::favorites::Favorites;
use naviduck_app_state::settings::{Appearance, Settings};
use naviduck_app_state::snippets::Snippets;
use naviduck_app_state::store::ConnectionStore;

#[gpui_kit::test]
fn startup_migrates_legacy_config_dir_and_surfaces_failures_without_clobbering(
    cx: &mut TestAppContext,
) {
    let home =
        std::env::temp_dir().join(format!("naviduck-shell-migration-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("profiles/c-1")).unwrap();
    // SAFETY: each integration test file runs as its own process.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };

    // Legacy files + one future-version state.json + one corrupt snippets.json.
    std::fs::write(
        home.join("settings.json"),
        r#"{"appearance":"dark","language":"en"}"#,
    )
    .unwrap();
    let future_state = r#"{"version":99,"show_toolbar":false}"#;
    std::fs::write(home.join("state.json"), future_state).unwrap();
    std::fs::write(
        home.join("connections.json"),
        r#"{"crypto":{"kind":"machine"},"groups":[],"connections":[]}"#,
    )
    .unwrap();
    std::fs::write(
        home.join("favorites.json"),
        r#"{"favorites":[],"recent":[]}"#,
    )
    .unwrap();
    let corrupt_snippets = "{corrupt";
    std::fs::write(home.join("snippets.json"), corrupt_snippets).unwrap();
    std::fs::write(home.join("profiles/c-1/.vgroups.json"), r#"{"groups":[]}"#).unwrap();

    cx.update(|cx| {
        naviduck::init(cx);
        let report = naviduck::startup_migration_report(cx).expect("migration report set");
        assert_eq!(report.migrated.len(), 4);
        assert_eq!(report.failures.len(), 2);
        assert!(report.backup_dir.is_some());
        assert_eq!(Settings::global(cx).appearance, Appearance::Dark);
        assert!(
            ConnectionStore::global(cx)
                .read(cx)
                .connections()
                .is_empty()
        );
        assert!(Favorites::global(cx).read(cx).favorites().is_empty());
        assert!(Snippets::global(cx).read(cx).all().count() > 0);
    });

    let (state, mut options) = cx.update(|cx| {
        let state = cx.global::<AppState>().clone();
        let options = naviduck::main_window_options(&state, cx);
        (state, options)
    });
    options.show = false;
    let (handle, view) = naviduck_test_support::open_window(cx, options, move |window, cx| {
        cx.new(|cx| MainWindow::new(state, window, cx))
    });
    cx.update_window(handle, |_, window, cx| {
        naviduck::present_migration_failures(window, cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.has_active_dialog(cx),
            "migration failure alert must be shown to the user"
        );
        view.update(cx, |main, cx| main.save_state(window, cx));
    })
    .unwrap();

    // Failing original files remain untouched even after save_state.
    assert_eq!(
        std::fs::read_to_string(home.join("state.json")).unwrap(),
        future_state
    );
    assert_eq!(
        std::fs::read_to_string(home.join("snippets.json")).unwrap(),
        corrupt_snippets
    );

    // Migrated files carry version: 1.
    for rel in [
        "settings.json",
        "connections.json",
        "favorites.json",
        "profiles/c-1/.vgroups.json",
    ] {
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(home.join(rel)).unwrap()).unwrap();
        assert_eq!(v["version"], 1, "{rel}");
    }

    // Now test a clean legacy directory with all 7 managed files and verify idempotency.
    let clean_home = std::env::temp_dir().join(format!(
        "naviduck-shell-migration-clean-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&clean_home);
    std::fs::create_dir_all(clean_home.join("profiles/c-2")).unwrap();
    std::fs::write(
        clean_home.join("settings.json"),
        r#"{"appearance":"light"}"#,
    )
    .unwrap();
    std::fs::write(clean_home.join("state.json"), r#"{"show_toolbar":true}"#).unwrap();
    std::fs::write(
        clean_home.join("connections.json"),
        r#"{"crypto":{"kind":"machine"},"groups":[],"connections":[]}"#,
    )
    .unwrap();
    std::fs::write(
        clean_home.join("favorites.json"),
        r#"{"favorites":[],"recent":[]}"#,
    )
    .unwrap();
    std::fs::write(clean_home.join("snippets.json"), r#"[]"#).unwrap();
    std::fs::write(
        clean_home.join("profiles/c-2/.vgroups.json"),
        r#"{"groups":[]}"#,
    )
    .unwrap();
    std::fs::write(
        clean_home.join("profiles/c-2/.column-widths.json"),
        r#"{"tables":{}}"#,
    )
    .unwrap();

    let clean_report = naviduck_model::migration::migrate_config_dir(&clean_home);
    assert!(!clean_report.has_failures());
    assert_eq!(clean_report.migrated.len(), 7);
    assert!(clean_report.backup_dir.is_some());

    // Re-running migration on the clean directory is a zero-write no-op.
    let rerun = naviduck_model::migration::migrate_config_dir(&clean_home);
    assert!(!rerun.has_failures());
    assert!(rerun.migrated.is_empty());
    assert!(rerun.backup_dir.is_none());

    let _ = std::fs::remove_dir_all(&clean_home);
    let _ = std::fs::remove_dir_all(&home);
}
