//! Headless UI integration tests for the Stage 2 command palette.

use gpui_kit::component::{IndexPath, WindowExt as _};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, Focusable as _, TestAppContext};
use naviduck::main_window::MainWindow;
use naviduck::state::AppState;
use naviduck_app_state::registry::{
    CommandGroup, CommandInfo, CommandRegistry, CommandTarget, CommandTitle, Source,
};
use naviduck_app_state::settings::{Language, Settings};

gpui_kit::actions!(palette_ui_test, [HiddenTestAction]);

// A single test keeps the process-wide i18n backend and environment isolated.
#[gpui_kit::test]
fn command_palette_filters_respects_flags_and_dispatches_actions(cx: &mut TestAppContext) {
    let home =
        std::env::temp_dir().join(format!("naviduck-command-palette-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: this binary has one test and no background tasks have started yet.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };
    cx.executor().allow_parking();

    cx.update(|cx| {
        naviduck::init_with_settings(
            cx,
            Settings {
                language: Language::En,
                ..Settings::default()
            },
        );
        cx.set_reduce_motion(true);
        naviduck::register_app_menus(cx);
        naviduck::register_app_actions(cx);
        // Register a hidden command to prove `show_in_palette = false` is respected.
        cx.global_mut::<CommandRegistry>()
            .register(
                "test.hidden_command",
                Source::Builtin,
                CommandInfo::new(
                    CommandGroup::App,
                    CommandTitle::static_text("Secret Hidden Command"),
                    || Box::new(HiddenTestAction),
                )
                .hidden_from_palette(),
            )
            .unwrap();
    });

    let (main, view) = cx.update(|cx| {
        let mut options = naviduck::main_window_options(&AppState::default(), cx);
        options.show = false;
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| MainWindow::new(AppState::default(), window, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();

    // 1. Open and toggle closed with `secondary-shift-p`, restoring focus.
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&view.focus_handle(cx), cx);
        window.press("secondary-shift-p", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx), "palette dialog should open");
        assert!(window.find("command").visible());
        assert!(window.find("palette-target-all").visible());
        window.press("secondary-shift-p", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(!window.has_active_dialog(cx), "second press toggles closed");
        assert!(view.focus_handle(cx).is_focused(window));
    })
    .unwrap();

    // 2. Hidden (`show_in_palette = false`) and empty state + two-step Escape.
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&view.focus_handle(cx), cx);
        window.press("secondary-shift-p", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.input("Secret Hidden Command", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(IndexPath::new(0).section(0)).is_none(),
            "hidden command must not appear in palette"
        );
        assert!(
            window
                .find_by_label("No commands match “Secret Hidden Command”")
                .visible()
        );
        // Enter in empty state must keep the palette open.
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        // First Escape clears the non-empty query without closing.
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        assert!(window.try_find(IndexPath::new(0).section(0)).is_some());
    })
    .unwrap();

    // 3. Disabled (`enabled = false`) commands render but cannot be confirmed.
    cx.update_window(main, |_, window, cx| {
        window.input("objects.tables", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        let row = window.find(IndexPath::new(0).section(0));
        assert!(row.visible());
        assert_eq!(row.selected(), Some(false));
        assert!(
            window.find_by_label("Tables").visible(),
            "disabled objects.tables should still appear in palette"
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.has_active_dialog(cx),
            "Enter on a disabled item must not close or dispatch"
        );
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // 4. Target filter chips + empty-state reset + inline `@target` + keyword search + Enter dispatch (`query.new` opens a QueryEditor).
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.click("palette-target-workspace", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find_by_label("About Naviduck").is_none(),
            "global app.about should be filtered out under Workspace target"
        );
        window.input("About Naviduck", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find_by_label("No commands match “About Naviduck”")
                .visible()
        );
        window.click("palette-reset-target", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find_by_label("About Naviduck").visible());
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.input("@workspace editor", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find_by_label("New Query").visible());
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(!window.has_active_dialog(cx), "palette closes on confirm");
        assert!(
            naviduck_query::active_editor(cx).is_some(),
            "confirming query.new must dispatch NewQuery and open a query editor"
        );
    })
    .unwrap();

    // 5. Panel-scoped command dispatch via restored focus (`format.upper_case`).
    let editor = cx
        .update(|cx| naviduck_query::active_editor(cx))
        .expect("query editor should be active");
    cx.update_window(main, |_, window, cx| {
        editor.update(cx, |e, cx| e.set_text("select 1", window, cx));
        window.render_frame(cx);
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        window.press("secondary-a", cx);
        window.press("secondary-shift-p", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.input("format.upper_case", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(editor.read(cx).text(cx), "SELECT 1");
    })
    .unwrap();

    // 6. Language switch re-resolves localized command titles, targets, and empty states.
    cx.update(|cx| {
        Settings::update(cx, |s| s.language = Language::ZhCn);
        rust_i18n::set_locale("zh-CN");
    });
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.focus(&view.focus_handle(cx), cx);
        window.press("secondary-shift-p", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find_by_label("关于 Naviduck").visible());
        window.input("新建查询", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find_by_label("新建查询").visible());
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let _ = CommandTarget::None;
    cx.update(|_| rust_i18n::set_locale("en"));
    let _ = std::fs::remove_dir_all(&home);
}
