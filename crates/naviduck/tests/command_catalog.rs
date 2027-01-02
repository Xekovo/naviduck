//! The command catalogue is metadata-only in this stage, but it must still initialize as one
//! complete inventory: unique ids, localized labels, parseable shortcuts, and working actions.

use std::collections::HashSet;

use gpui_kit::{Action, Keystroke, TestAppContext};

#[derive(Debug)]
struct Command {
    id: String,
    group: String,
    label: String,
    title_key: Option<String>,
    shortcut: Option<String>,
    action: String,
    show_in_palette: bool,
    enabled: bool,
}

#[gpui_kit::test]
fn built_in_commands_form_a_complete_localized_catalogue(cx: &mut TestAppContext) {
    let home =
        std::env::temp_dir().join(format!("naviduck-command-catalog-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: this test binary has a single test; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };

    cx.update(|cx| {
        naviduck::init(cx);
        rust_i18n::set_locale("en");
    });

    let commands = read_commands(cx);
    let expected = if cfg!(target_os = "macos") { 165 } else { 164 };
    assert_eq!(
        commands.len(),
        expected,
        "update this count deliberately when adding or removing a built-in command"
    );
    let ids: HashSet<_> = commands.iter().map(|command| command.id.as_str()).collect();
    assert_eq!(ids.len(), commands.len(), "command ids must be unique");

    for locale in ["en", "zh-CN"] {
        cx.update(|_| rust_i18n::set_locale(locale));
        for command in read_commands(cx) {
            assert!(!command.id.is_empty());
            assert!(
                !command.group.is_empty() && !command.group.starts_with("command.group."),
                "{} has raw/empty group `{}` in {locale}",
                command.id,
                command.group
            );
            assert!(!command.action.is_empty(), "{} has no action", command.id);
            assert!(
                !command.label.is_empty(),
                "{} has no label in {locale}",
                command.id
            );
            assert_ne!(
                Some(command.label.as_str()),
                command.title_key.as_deref(),
                "{} resolves to its raw i18n key in {locale}",
                command.id
            );
            if let Some(shortcut) = &command.shortcut {
                Keystroke::parse_with_os(shortcut, gpui_kit::OperatingSystem::Mac).unwrap_or_else(
                    |error| panic!("{} has an invalid shortcut: {error}", command.id),
                );
            }
            assert!(
                command.show_in_palette,
                "built-in catalog command {} should be visible in palette unless explicitly hidden",
                command.id
            );
        }
    }

    cx.update(|_| rust_i18n::set_locale("en"));

    for id in [
        "app.about",
        "query.new",
        "query.run",
        "table.refresh",
        "view.navigation_pane",
        "tools.data_transfer",
        "tools.data_generation",
        "tools.data_dictionary",
        "tools.data_sync",
        "tools.structure_sync",
        "tools.dump_sql_file",
        "tools.restore_backup",
        "tools.extract_sql",
        "file.new_backup",
        "file.run_sql_file",
        "file.import_wizard",
        "file.export_wizard",
        "tools.console",
        "file.close_tab",
        "connection.new",
        "connection.close",
        "objects.tables",
        "objects.backups",
        "objects.users",
    ] {
        assert!(ids.contains(id), "missing command {id}");
    }

    // Explicit exclusions must stay out of the static command catalog:
    // dynamic favorites, recent objects, per-driver connection items, parameterized actions,
    // system edit actions, and the palette toggle itself.
    let excluded_actions = [
        naviduck::actions::OpenCommandPalette::name_for_type(),
        naviduck::actions::OpenFavorite { ix: 0 }.name(),
        naviduck::actions::OpenFavoriteId { id: 1 }.name(),
        naviduck::actions::AddFavoriteWithId { id: 1 }.name(),
        naviduck::actions::OpenRecent { ix: 0 }.name(),
        naviduck_app_state::actions::NewConnectionOf {
            driver: "mysql".into(),
        }
        .name(),
        gpui_kit::base::input::Undo.name(),
        gpui_kit::base::input::Cut.name(),
        gpui_kit::base::input::Copy.name(),
        gpui_kit::base::input::Paste.name(),
        gpui_kit::base::input::SelectAll.name(),
    ];
    for command in &commands {
        assert!(
            !excluded_actions.contains(&command.action.as_str()),
            "excluded action `{}` leaked into CommandRegistry as `{}`",
            command.action,
            command.id
        );
    }

    // Target-dependent built-ins must evaluate their `enabled` predicate safely and reflect
    // missing workspace scope.
    let tables = commands
        .iter()
        .find(|command| command.id == "objects.tables")
        .unwrap();
    assert!(
        !tables.enabled,
        "objects.tables is disabled with no database selected"
    );

    let english = commands
        .iter()
        .find(|command| command.id == "query.new")
        .unwrap()
        .label
        .clone();
    assert_eq!(english, "New Query");
    assert_eq!(
        commands
            .iter()
            .find(|command| command.id == "query.new")
            .unwrap()
            .action,
        naviduck_app_state::actions::NewQuery::name_for_type()
    );

    cx.update(|_| rust_i18n::set_locale("zh-CN"));
    let chinese = read_commands(cx)
        .into_iter()
        .find(|command| command.id == "query.new")
        .unwrap()
        .label;
    assert_eq!(chinese, "新建查询");

    assert!(commands.iter().any(|c| c.id == "file.new_batch_job"));
    assert!(commands.iter().any(|c| c.id == "objects.automation"));

    Keystroke::parse_with_os("secondary-shift-p", gpui_kit::OperatingSystem::Mac)
        .expect("command palette shortcut must parse");

    cx.update(|_| rust_i18n::set_locale("en"));
    let _ = std::fs::remove_dir_all(&home);
}

fn read_commands(cx: &mut TestAppContext) -> Vec<Command> {
    cx.update(|cx| {
        let registry = cx.global::<naviduck_app_state::registry::CommandRegistry>();
        registry
            .iter()
            .map(|(id, _, info)| Command {
                id: id.to_string(),
                group: info.group.title().to_string(),
                label: info.label().to_string(),
                title_key: info.title.key().map(str::to_string),
                shortcut: info.shortcut.as_ref().map(ToString::to_string),
                action: (info.action)().name().to_string(),
                show_in_palette: info.show_in_palette,
                enabled: info.is_enabled(cx),
            })
            .collect()
    })
}
