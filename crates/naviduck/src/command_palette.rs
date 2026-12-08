//! Command palette modal (03-plugin-api.md §2.2).
//!
//! Reads `CommandRegistry` read-only, filters and ranks entries by title, ID, keywords and
//! target, and dispatches the selected command's typed `Action` on the restored focus path.

use std::collections::BTreeMap;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::command::{
    Command, CommandGroup as PaletteGroup, CommandItem, CommandState,
};
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{
    Disableable as _, Icon, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    Keystroke, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div,
};
use naviduck_app_state::registry::{
    CommandAction, CommandEnabled, CommandGroup, CommandKeywords, CommandRegistry, CommandTarget,
};
use naviduck_app_state::settings::Settings;
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::actions::OpenCommandPalette;

/// Opens the command palette dialog if no other modal dialog is active.
pub(crate) fn open(return_focus: FocusHandle, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let view = cx.new(|cx| CommandPalette::new(return_focus, window, cx));
    let focus_view = view.clone();
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .p_0()
            .close_button(false)
            .entrance(DialogEntrance::None)
            .w(tokens::command_palette::WIDTH.to_pixels(window.rem_size()))
            .on_ok(|_, _, _| false)
            .content({
                let view = view.clone();
                move |content, _, _| content.p_0().child(view.clone())
            })
    });
    // `open_dialog` focuses the dialog frame itself, so move focus to the search input after.
    window.defer(cx, move |window, cx| {
        focus_view.update(cx, |palette, cx| palette.focus(window, cx));
    });
}

#[derive(Clone)]
pub(crate) struct PaletteCommand {
    pub id: SharedString,
    pub group: CommandGroup,
    pub group_title: SharedString,
    pub title: SharedString,
    pub icon: Option<SharedString>,
    pub shortcut: Option<SharedString>,
    pub keywords: CommandKeywords,
    pub target: CommandTarget,
    pub enabled: bool,
    pub action: CommandAction,
    pub enabled_fn: Option<CommandEnabled>,
    pub order: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedQuery {
    target_filters: Vec<String>,
    terms: Vec<String>,
}

fn parse_query(query: &str) -> ParsedQuery {
    let mut target_filters = Vec::new();
    let mut terms = Vec::new();
    for raw in query.split_whitespace() {
        let lower = raw.to_lowercase();
        if let Some(rest) = lower.strip_prefix("target:") {
            if !rest.is_empty() {
                target_filters.push(rest.to_string());
            }
        } else if let Some(rest) = lower.strip_prefix('@') {
            if !rest.is_empty() {
                target_filters.push(rest.to_string());
            }
        } else {
            terms.push(lower);
        }
    }
    ParsedQuery {
        target_filters,
        terms,
    }
}

pub(crate) fn canonical_target_names(target: CommandTarget) -> &'static [&'static str] {
    match target {
        CommandTarget::None => &["none", "global"],
        CommandTarget::Workspace => &["workspace"],
        CommandTarget::Connection => &["connection"],
        CommandTarget::Database => &["database"],
        CommandTarget::Object => &["object"],
        CommandTarget::Panel => &["panel"],
        CommandTarget::Tab => &["tab"],
    }
}

pub(crate) fn target_key(target: CommandTarget) -> &'static str {
    match target {
        CommandTarget::None => "none",
        CommandTarget::Workspace => "workspace",
        CommandTarget::Connection => "connection",
        CommandTarget::Database => "database",
        CommandTarget::Object => "object",
        CommandTarget::Panel => "panel",
        CommandTarget::Tab => "tab",
    }
}

pub(crate) fn target_label(target: CommandTarget) -> SharedString {
    match target {
        CommandTarget::None => t!("palette.target_none").to_string().into(),
        CommandTarget::Workspace => t!("palette.target_workspace").to_string().into(),
        CommandTarget::Connection => t!("palette.target_connection").to_string().into(),
        CommandTarget::Database => t!("palette.target_database").to_string().into(),
        CommandTarget::Object => t!("palette.target_object").to_string().into(),
        CommandTarget::Panel => t!("palette.target_panel").to_string().into(),
        CommandTarget::Tab => t!("palette.target_tab").to_string().into(),
    }
}

fn target_matches_filter(target: CommandTarget, filter: &str) -> bool {
    canonical_target_names(target)
        .iter()
        .any(|name| name.contains(filter))
        || target_label(target).to_lowercase().contains(filter)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct MatchRank {
    disabled: bool,
    full_bonus: u8,
    worst_term_tier: u8,
    sum_term_tier: u16,
    order: usize,
}

fn score_command(cmd: &PaletteCommand, terms: &[String]) -> Option<MatchRank> {
    let title_lower = cmd.title.to_lowercase();
    let id_lower = cmd.id.to_lowercase();
    let target_lbl_lower = target_label(cmd.target).to_lowercase();
    let target_names = canonical_target_names(cmd.target);

    let mut worst_term_tier = 0u8;
    let mut sum_term_tier = 0u16;

    for term in terms {
        let tier = if title_lower == *term {
            0
        } else if id_lower == *term {
            1
        } else if title_lower.starts_with(term.as_str()) {
            2
        } else if title_lower.contains(term.as_str()) {
            3
        } else if id_lower.starts_with(term.as_str()) {
            4
        } else if id_lower.contains(term.as_str())
            || cmd
                .keywords
                .iter()
                .any(|kw| kw.to_lowercase().contains(term.as_str()))
        {
            5
        } else if target_names.iter().any(|name| name.contains(term.as_str()))
            || target_lbl_lower.contains(term.as_str())
        {
            6
        } else {
            return None;
        };
        worst_term_tier = worst_term_tier.max(tier);
        sum_term_tier += u16::from(tier);
    }

    let joined = terms.join(" ");
    let full_bonus = if title_lower == joined {
        0
    } else if id_lower == joined {
        1
    } else if title_lower.starts_with(&joined) {
        2
    } else if title_lower.contains(&joined) {
        3
    } else if id_lower.starts_with(&joined) {
        4
    } else {
        5
    };

    Some(MatchRank {
        disabled: !cmd.enabled,
        full_bonus,
        worst_term_tier,
        sum_term_tier,
        order: cmd.order,
    })
}

fn group_sort_key(group: &CommandGroup) -> (usize, &str) {
    match group {
        CommandGroup::App => (0, ""),
        CommandGroup::File => (1, ""),
        CommandGroup::Edit => (2, ""),
        CommandGroup::View => (3, ""),
        CommandGroup::Connection => (4, ""),
        CommandGroup::Navigator => (5, ""),
        CommandGroup::Query => (6, ""),
        CommandGroup::Table => (7, ""),
        CommandGroup::Tools => (8, ""),
        CommandGroup::Window => (9, ""),
        CommandGroup::Help => (10, ""),
        CommandGroup::Tabs => (11, ""),
        CommandGroup::Other(name) => (12, name.as_ref()),
    }
}

pub(crate) enum FilteredView {
    Grouped(Vec<(SharedString, Vec<PaletteCommand>)>),
    Ranked(Vec<PaletteCommand>),
}

pub(crate) fn filter_and_sort(
    commands: &[PaletteCommand],
    query: &str,
    selected_target: Option<CommandTarget>,
) -> FilteredView {
    let parsed = parse_query(query);
    let eligible = commands.iter().filter(|cmd| {
        selected_target.is_none_or(|target| cmd.target == target)
            && parsed
                .target_filters
                .iter()
                .all(|f| target_matches_filter(cmd.target, f))
    });

    if parsed.terms.is_empty() {
        let mut buckets: BTreeMap<(usize, String), (SharedString, Vec<PaletteCommand>)> =
            BTreeMap::new();
        for cmd in eligible {
            let (rank, suffix) = group_sort_key(&cmd.group);
            let entry = buckets
                .entry((rank, suffix.to_string()))
                .or_insert_with(|| (cmd.group_title.clone(), Vec::new()));
            entry.1.push(cmd.clone());
        }
        for (_, items) in buckets.values_mut() {
            items.sort_by_key(|cmd| (!cmd.enabled, cmd.order));
        }
        return FilteredView::Grouped(buckets.into_values().collect());
    }

    let mut scored: Vec<(MatchRank, PaletteCommand)> = eligible
        .filter_map(|cmd| score_command(cmd, &parsed.terms).map(|rank| (rank, cmd.clone())))
        .collect();
    scored.sort_by_key(|(rank, _)| *rank);
    FilteredView::Ranked(scored.into_iter().map(|(_, cmd)| cmd).collect())
}

fn collect_commands(cx: &App) -> Vec<PaletteCommand> {
    let registry = cx.global::<CommandRegistry>();
    registry
        .iter()
        .enumerate()
        .filter(|(_, (_, _, info))| info.show_in_palette)
        .map(|(order, (id, _, info))| PaletteCommand {
            id: id.clone(),
            group: info.group.clone(),
            group_title: info.group.title(),
            title: info.label(),
            icon: info.icon.clone(),
            shortcut: info.shortcut.clone(),
            keywords: info.keywords.clone(),
            target: info.target,
            enabled: info.is_enabled(cx),
            action: info.action.clone(),
            enabled_fn: info.enabled.clone(),
            order,
        })
        .collect()
}

fn available_targets(commands: &[PaletteCommand]) -> Vec<CommandTarget> {
    const ORDER: [CommandTarget; 7] = [
        CommandTarget::None,
        CommandTarget::Workspace,
        CommandTarget::Connection,
        CommandTarget::Database,
        CommandTarget::Object,
        CommandTarget::Panel,
        CommandTarget::Tab,
    ];
    ORDER
        .into_iter()
        .filter(|target| commands.iter().any(|cmd| cmd.target == *target))
        .collect()
}

fn icon_name_from_path(path: &str) -> Option<&str> {
    path.strip_prefix("icons/")?.strip_suffix(".svg")
}

pub(crate) struct CommandPalette {
    command: Entity<CommandState>,
    return_focus: FocusHandle,
    query: String,
    target_filter: Option<CommandTarget>,
    displayed_groups: Vec<Vec<PaletteCommand>>,
    _subs: Vec<Subscription>,
}

impl CommandPalette {
    pub(crate) fn new(
        return_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let command = cx.new(|cx| CommandState::new(window, cx));
        let subs = vec![
            cx.observe_global::<Settings>(|_, cx| cx.notify()),
            cx.observe(&Workspace::global(cx), |_, _, cx| cx.notify()),
            cx.observe(&ConnectionStore::global(cx), |_, _, cx| cx.notify()),
        ];
        Self {
            command,
            return_focus,
            query: String::new(),
            target_filter: None,
            displayed_groups: Vec::new(),
            _subs: subs,
        }
    }

    pub(crate) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.command.update(cx, |cmd, cx| cmd.focus(window, cx));
    }

    fn first_enabled_index(&self) -> Option<IndexPath> {
        self.displayed_groups
            .iter()
            .enumerate()
            .find_map(|(section, items)| {
                items
                    .iter()
                    .position(|item| item.enabled)
                    .map(|row| IndexPath::new(row).section(section))
            })
    }

    fn sync_first_enabled(&self, window: &mut Window, cx: &mut Context<Self>) {
        let palette = cx.weak_entity();
        let command = self.command.clone();
        window.on_next_frame(move |window, cx| {
            let Some(first) = palette
                .update(cx, |this, _| this.first_enabled_index())
                .ok()
            else {
                return;
            };
            command.update(cx, |cmd, cx| {
                if cmd.selected_index() != first {
                    cmd.set_selected_index(first, window, cx);
                }
            });
        });
    }

    fn set_target_filter(
        &mut self,
        target: Option<CommandTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.target_filter == target {
            self.focus(window, cx);
            return;
        }
        self.target_filter = target;
        cx.notify();
        self.sync_first_enabled(window, cx);
        let command = self.command.clone();
        window.defer(cx, move |window, cx| {
            command.update(cx, |cmd, cx| cmd.focus(window, cx));
        });
    }

    fn confirm(&self, index: IndexPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .displayed_groups
            .get(index.section)
            .and_then(|group| group.get(index.row))
        else {
            return;
        };
        if !entry.enabled || !entry.enabled_fn.as_ref().is_none_or(|f| f(cx)) {
            return;
        }
        let action = (entry.action)();
        let return_focus = self.return_focus.clone();
        window.close_dialog(cx);
        window.focus(&return_focus, cx);
        window.dispatch_action(action, cx);
    }

    fn render_item(entry: &PaletteCommand, cx: &App) -> CommandItem {
        let p = palette(cx);
        let id = entry.id.clone();
        let title = entry.title.clone();
        let icon = entry.icon.clone();
        let shortcut = entry.shortcut.clone();
        let target = entry.target;
        let enabled = entry.enabled;

        let item = CommandItem::new()
            .label(title.clone())
            .disabled(!enabled)
            .child(move |_, cx| {
                let p = palette(cx);
                let title_color = if enabled { p.label } else { p.disabled_text };
                let meta_color = if enabled {
                    p.label_tertiary
                } else {
                    p.disabled_text
                };
                let target_color = if enabled {
                    p.label_secondary
                } else {
                    p.disabled_text
                };
                let icon_el = icon.as_ref().map(|path| {
                    let tint = if enabled {
                        icon_name_from_path(path)
                            .and_then(|name| tokens::icon_color(name, cx))
                            .unwrap_or(p.label_secondary)
                    } else {
                        p.disabled_text
                    };
                    Icon::default()
                        .path(path.clone())
                        .size(tokens::navigator::ROW_ICON.rems())
                        .text_color(tint)
                });
                let kbd_el = shortcut
                    .as_deref()
                    .and_then(|s| Keystroke::parse_with_os(s, cx.platform_info().os).ok())
                    .map(|ks| {
                        Kbd::new(ks).when(!enabled, |k| {
                            k.text_color(p.disabled_text).bg(p.fill_tertiary)
                        })
                    });

                h_flex()
                    .id(SharedString::from(format!("palette-cmd-{id}")))
                    .test_support()
                    .aria_label(title.clone())
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(tokens::navigator::ROW_ICON.rems())
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(icon_el),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(title_color)
                            .child(truncated(
                                SharedString::from(format!("palette-cmd-title-{id}")),
                                title.clone(),
                            )),
                    )
                    .child(
                        div()
                            .max_w(tokens::command_palette::ID_MAX_WIDTH.rems())
                            .min_w_0()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(meta_color)
                            .child(truncated(
                                SharedString::from(format!("palette-cmd-id-{id}")),
                                id.clone(),
                            )),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(p.fill_tertiary)
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(target_color)
                            .child(target_label(target)),
                    )
                    .children(kbd_el)
            });

        let _ = p;
        item
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let commands = collect_commands(cx);
        let targets = available_targets(&commands);
        if self
            .target_filter
            .is_some_and(|active| !targets.contains(&active))
        {
            self.target_filter = None;
        }

        let view = filter_and_sort(&commands, &self.query, self.target_filter);
        let mut command_el = Command::new(&self.command)
            .bordered(false)
            .filterable(false)
            .max_h(tokens::command_palette::MAX_LIST_HEIGHT.rems())
            .bg(p.window_bg)
            .text_color(p.label)
            .placeholder(t!("palette.placeholder").to_string());

        let mut displayed_groups = Vec::new();
        let mut total_count = 0usize;
        match view {
            FilteredView::Grouped(groups) => {
                for (group_title, items) in groups {
                    total_count += items.len();
                    let mut group = PaletteGroup::new().label(group_title);
                    for entry in &items {
                        group = group.item(Self::render_item(entry, cx));
                    }
                    displayed_groups.push(items);
                    command_el = command_el.group(group);
                }
            }
            FilteredView::Ranked(items) => {
                total_count = items.len();
                let rendered: Vec<CommandItem> = items
                    .iter()
                    .map(|entry| Self::render_item(entry, cx))
                    .collect();
                displayed_groups.push(items);
                command_el = command_el.items(rendered);
            }
        }
        self.displayed_groups = displayed_groups;

        let weak_query = cx.weak_entity();
        let weak_confirm = cx.weak_entity();
        let weak_empty = cx.weak_entity();
        let weak_footer = cx.weak_entity();
        let query_snapshot = self.query.clone();
        let target_snapshot = self.target_filter;

        command_el = command_el
            .on_query(move |next, window, cx| {
                let next = next.to_string();
                let _ = weak_query.update(cx, |this, cx| {
                    if this.query != next {
                        this.query = next;
                        cx.notify();
                        this.sync_first_enabled(window, cx);
                    }
                });
            })
            .on_confirm(move |index, window, cx| {
                let _ = weak_confirm.update(cx, |this, cx| {
                    this.confirm(index, window, cx);
                });
            })
            .empty(move |_, _, cx| {
                let p = palette(cx);
                let trimmed = query_snapshot.trim();
                let message: SharedString = if trimmed.is_empty() {
                    t!("palette.empty_available").to_string().into()
                } else {
                    t!("palette.empty_match", query = trimmed)
                        .to_string()
                        .into()
                };
                let weak = weak_empty.clone();
                v_flex()
                    .id("palette-empty")
                    .test_support()
                    .aria_label(message.clone())
                    .w_full()
                    .py_6()
                    .px_4()
                    .gap_2()
                    .items_center()
                    .justify_center()
                    .child(div().text_color(p.label_secondary).child(message))
                    .when(!trimmed.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_tertiary)
                                .child(t!("palette.empty_hint").to_string()),
                        )
                    })
                    .when(target_snapshot.is_some(), |col| {
                        col.child(
                            Button::new("palette-reset-target")
                                .small()
                                .outline()
                                .label(t!("palette.reset_target").to_string())
                                .on_click(move |_, window, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.set_target_filter(None, window, cx);
                                    });
                                }),
                        )
                    })
            })
            .footer(move |_, _, cx| {
                let p = palette(cx);
                let chip = |id_suffix: &str,
                            target: Option<CommandTarget>,
                            label: SharedString,
                            weak: gpui_kit::WeakEntity<CommandPalette>| {
                    let active = target_snapshot == target;
                    Button::new(SharedString::from(format!("palette-target-{id_suffix}")))
                        .xsmall()
                        .map(|btn| if active { btn.primary() } else { btn.ghost() })
                        .label(label)
                        .on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.set_target_filter(target, window, cx);
                            });
                        })
                };

                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .border_t_1()
                    .border_color(p.separator)
                    .bg(p.window_bg)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_1()
                            .child(chip(
                                "all",
                                None,
                                t!("palette.target_all").to_string().into(),
                                weak_footer.clone(),
                            ))
                            .children(targets.iter().copied().map(|target| {
                                chip(
                                    target_key(target),
                                    Some(target),
                                    target_label(target),
                                    weak_footer.clone(),
                                )
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_tertiary)
                            .child(t!("palette.count", count = total_count).to_string()),
                    )
            });

        div()
            .id("command-palette")
            .w_full()
            .min_w_0()
            .on_action(|_: &OpenCommandPalette, window, cx| {
                window.close_dialog(cx);
            })
            .child(command_el)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static LOCALE_LOCK: Mutex<()> = Mutex::new(());

    gpui_kit::actions!(palette_unit_test, [TestCmd]);

    fn sample(
        id: &'static str,
        group: CommandGroup,
        title: &'static str,
        target: CommandTarget,
        keywords: &'static [&'static str],
        enabled: bool,
        order: usize,
    ) -> PaletteCommand {
        PaletteCommand {
            id: id.into(),
            group: group.clone(),
            group_title: group.title(),
            title: title.into(),
            icon: None,
            shortcut: None,
            keywords: CommandKeywords::Static(keywords),
            target,
            enabled,
            action: std::sync::Arc::new(|| Box::new(TestCmd)),
            enabled_fn: None,
            order,
        }
    }

    #[test]
    fn empty_query_groups_by_command_group_with_enabled_first() {
        let _guard = LOCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        rust_i18n::set_locale("en");
        let commands = vec![
            sample(
                "query.run",
                CommandGroup::Query,
                "Run",
                CommandTarget::Panel,
                &[],
                false,
                0,
            ),
            sample(
                "query.new",
                CommandGroup::Query,
                "New Query",
                CommandTarget::Workspace,
                &[],
                true,
                1,
            ),
            sample(
                "app.about",
                CommandGroup::App,
                "About Naviduck",
                CommandTarget::None,
                &[],
                true,
                2,
            ),
        ];
        let FilteredView::Grouped(groups) = filter_and_sort(&commands, "", None) else {
            panic!("expected grouped results");
        };
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "Application");
        assert_eq!(groups[1].0, "Query");
        let query_ids: Vec<_> = groups[1].1.iter().map(|c| c.id.as_ref()).collect();
        assert_eq!(query_ids, ["query.new", "query.run"]);
    }

    #[test]
    fn search_ranks_enabled_and_exact_title_before_id_keywords_and_target() {
        let _guard = LOCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        rust_i18n::set_locale("en");
        let commands = vec![
            sample(
                "table.refresh",
                CommandGroup::Table,
                "Refresh",
                CommandTarget::Panel,
                &[],
                true,
                0,
            ),
            sample(
                "query.explain",
                CommandGroup::Query,
                "Explain",
                CommandTarget::Panel,
                &["plan", "sql"],
                true,
                1,
            ),
            sample(
                "query.new",
                CommandGroup::Query,
                "New Query",
                CommandTarget::Workspace,
                &["sql", "editor"],
                true,
                2,
            ),
            sample(
                "objects.queries",
                CommandGroup::Navigator,
                "Query",
                CommandTarget::Workspace,
                &[],
                false,
                3,
            ),
        ];

        // Exact title match on "Query" is disabled, so enabled "New Query" ranks first.
        let FilteredView::Ranked(items) = filter_and_sort(&commands, "query", None) else {
            panic!("expected ranked results");
        };
        let ids: Vec<_> = items.iter().map(|c| c.id.as_ref()).collect();
        assert_eq!(ids, ["query.new", "query.explain", "objects.queries"]);

        // Keyword match for "plan".
        let FilteredView::Ranked(items) = filter_and_sort(&commands, "plan", None) else {
            panic!("expected ranked results");
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "query.explain");

        // Target prefix filter "@panel" + search term "refresh".
        let FilteredView::Ranked(items) = filter_and_sort(&commands, "@panel refresh", None) else {
            panic!("expected ranked results");
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "table.refresh");

        // Target name as ordinary search term ("panel").
        let FilteredView::Ranked(items) = filter_and_sort(&commands, "panel", None) else {
            panic!("expected ranked results");
        };
        let ids: Vec<_> = items.iter().map(|c| c.id.as_ref()).collect();
        assert_eq!(ids, ["table.refresh", "query.explain"]);
    }

    #[test]
    fn target_filter_works_with_selected_target_and_localized_terms() {
        let _guard = LOCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        rust_i18n::set_locale("zh-CN");
        let commands = vec![
            sample(
                "query.run",
                CommandGroup::Query,
                "运行",
                CommandTarget::Panel,
                &[],
                true,
                0,
            ),
            sample(
                "connection.new",
                CommandGroup::Connection,
                "新建连接",
                CommandTarget::None,
                &[],
                true,
                1,
            ),
        ];
        let FilteredView::Ranked(items) = filter_and_sort(&commands, "面板", None) else {
            panic!("expected ranked results");
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "query.run");

        let FilteredView::Grouped(groups) =
            filter_and_sort(&commands, "", Some(CommandTarget::None))
        else {
            panic!("expected grouped results");
        };
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].1[0].id, "connection.new");
        rust_i18n::set_locale("en");
    }
}
