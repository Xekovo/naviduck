//! Plugin shortcut parsing, conflict detection against built-ins, and cleanup.

use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::{
    App, KeyBinding, KeyBindingContextPredicate, KeybindingKeystroke, Keystroke, OperatingSystem,
};
use naviduck_app_state::actions::RunPluginCommand;
use naviduck_app_state::registry::{CommandRegistry, Source};

/// Canonical string signature for matching `Keystroke` chords regardless of formatting spacing.
pub fn normalize_shortcut(raw: &str, os: OperatingSystem) -> Result<String, String> {
    let keystrokes = parse_keystrokes(raw, os)?;
    Ok(format_keystrokes(&keystrokes, os))
}

/// Parses a GPUI keystroke string such as `"cmd-shift-p"` or `"ctrl-k ctrl-c"`.
pub fn parse_keystrokes(raw: &str, os: OperatingSystem) -> Result<Vec<Keystroke>, String> {
    let mut out = Vec::new();
    for part in raw.split_whitespace() {
        let ks = Keystroke::parse_with_os(part, os)
            .map_err(|err| format!("invalid shortcut `{raw}`: {err}"))?;
        out.push(ks);
    }
    if out.is_empty() {
        return Err("shortcut must not be empty".to_owned());
    }
    Ok(out)
}

fn format_keystrokes(keystrokes: &[Keystroke], os: OperatingSystem) -> String {
    keystrokes
        .iter()
        .map(|ks| ks.unparse(os))
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_binding_keystrokes(keystrokes: &[KeybindingKeystroke], os: OperatingSystem) -> String {
    keystrokes
        .iter()
        .map(|ks| ks.unparse(os))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Collects all normalized shortcuts reserved by built-in bindings or already active plugins
/// other than `ignore_plugin_id`.
pub fn reserved_shortcuts(ignore_plugin_id: Option<&str>, cx: &App) -> HashSet<String> {
    let os = cx.platform_info().os;
    let mut reserved = HashSet::new();

    {
        let bindings = cx.key_bindings();
        let keymap = bindings.borrow();
        for binding in keymap.bindings() {
            if let Some(plugin_cmd) = binding.action().as_any().downcast_ref::<RunPluginCommand>()
                && Some(plugin_cmd.plugin_id.as_ref()) == ignore_plugin_id
            {
                continue;
            }
            let sig = format_binding_keystrokes(binding.keystrokes(), os);
            if !sig.is_empty() {
                reserved.insert(sig);
            }
        }
    }

    if let Some(registry) = cx.try_global::<CommandRegistry>() {
        for (_, source, cmd) in registry.iter() {
            let owned_by_ignored = matches!(
                source,
                Source::Plugin(pid) if Some(pid.as_ref()) == ignore_plugin_id
            );
            if owned_by_ignored {
                continue;
            }
            if let Some(shortcut) = &cmd.shortcut
                && let Ok(sig) = normalize_shortcut(shortcut, os)
            {
                reserved.insert(sig);
            }
        }
    }

    reserved
}

/// Attempts to register a shortcut for a plugin command if it parses and does not conflict with
/// built-in bindings or active plugin commands. Returns `Ok(true)` when bound, `Ok(false)` when
/// rejected because of a conflict, or `Err` when the shortcut syntax is invalid.
pub fn try_bind_plugin_shortcut(
    plugin_id: &str,
    command_id: &str,
    raw_shortcut: &str,
    reserved: &mut HashSet<String>,
    cx: &mut App,
) -> Result<bool, String> {
    let os = cx.platform_info().os;
    let sig = normalize_shortcut(raw_shortcut, os)?;
    if reserved.contains(&sig) {
        return Ok(false);
    }
    let predicate = KeyBindingContextPredicate::parse("MainWindow")
        .ok()
        .map(Rc::new);
    let binding = KeyBinding::load(
        raw_shortcut,
        Box::new(RunPluginCommand {
            plugin_id: plugin_id.to_owned().into(),
            command_id: command_id.to_owned().into(),
        }),
        predicate,
        false,
        None,
        cx,
    )
    .map_err(|err| format!("invalid shortcut `{raw_shortcut}`: {err}"))?;
    reserved.insert(sig);
    cx.bind_keys([binding]);
    Ok(true)
}

/// Removes every GPUI `KeyBinding` belonging to `plugin_id` without disturbing built-in
/// or other plugins' shortcuts.
pub fn remove_plugin_key_bindings(plugin_id: &str, cx: &mut App) {
    let retained: Vec<KeyBinding> = {
        let bindings = cx.key_bindings();
        let keymap = bindings.borrow();
        let has_target = keymap.bindings().any(|binding| {
            binding
                .action()
                .as_any()
                .downcast_ref::<RunPluginCommand>()
                .is_some_and(|act| act.plugin_id.as_ref() == plugin_id)
        });
        if !has_target {
            return;
        }
        keymap
            .bindings()
            .filter(|binding| {
                !binding
                    .action()
                    .as_any()
                    .downcast_ref::<RunPluginCommand>()
                    .is_some_and(|act| act.plugin_id.as_ref() == plugin_id)
            })
            .cloned()
            .collect()
    };

    cx.clear_key_bindings();
    cx.bind_keys(retained);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{KeyBinding, TestAppContext};
    use naviduck_app_state::registry::{CommandGroup, CommandInfo, CommandTitle};

    #[gpui_kit::test]
    fn rejects_builtin_conflicts_and_cleans_up_on_disable(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut reg = CommandRegistry::default();
            reg.register(
                "tabs.close",
                Source::Builtin,
                CommandInfo::new(
                    CommandGroup::Tabs,
                    CommandTitle::Static("Close".into()),
                    || Box::new(gpui_kit::NoAction),
                )
                .shortcut("cmd-w"),
            )
            .unwrap();
            cx.set_global(reg);
            cx.bind_keys([KeyBinding::new("cmd-w", gpui_kit::NoAction, None)]);

            let mut reserved = reserved_shortcuts(Some("sample"), cx);
            assert!(
                !try_bind_plugin_shortcut("sample", "bad", "cmd-w", &mut reserved, cx).unwrap()
            );
            if cfg!(target_os = "macos") {
                assert!(
                    !try_bind_plugin_shortcut("sample", "bad2", "secondary-w", &mut reserved, cx)
                        .unwrap()
                );
            }
            assert!(
                try_bind_plugin_shortcut("sample", "good", "ctrl-alt-9", &mut reserved, cx)
                    .unwrap()
            );

            let mut reserved_other = reserved_shortcuts(Some("other"), cx);
            assert!(
                !try_bind_plugin_shortcut("other", "dup", "ctrl-alt-9", &mut reserved_other, cx)
                    .unwrap()
            );
            assert!(
                try_bind_plugin_shortcut("other", "ok", "ctrl-alt-8", &mut reserved_other, cx)
                    .unwrap()
            );

            remove_plugin_key_bindings("sample", cx);

            let bindings = cx.key_bindings();
            let keymap = bindings.borrow();
            assert_eq!(keymap.bindings().count(), 2);
            assert!(!keymap.bindings().any(|b| {
                b.action()
                    .as_any()
                    .downcast_ref::<RunPluginCommand>()
                    .is_some_and(|a| a.plugin_id.as_ref() == "sample")
            }));
        });
    }
}
