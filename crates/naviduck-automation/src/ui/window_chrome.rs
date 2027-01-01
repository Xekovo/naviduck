//! Shared independent-window chrome, reentrancy guards, target scope resolution, password
//! prompt, and message-log view for M9 backup / restore / extract SQL windows.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, Window, WindowBounds,
    WindowOptions, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_db::Family;
use naviduck_model::object::Scope;
use naviduck_session::sessions::Sessions;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::truncated;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AutomationWindowKind {
    Backup,
    Restore,
    ExtractSql,
}

#[derive(Default)]
pub(crate) struct AutomationWindowRegistry {
    opening: Vec<AutomationWindowKind>,
    open_windows: Vec<(AutomationWindowKind, AnyWindowHandle)>,
}

impl Global for AutomationWindowRegistry {}

impl AutomationWindowRegistry {
    pub fn is_opening(kind: AutomationWindowKind, cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|reg| reg.opening.contains(&kind))
    }

    pub fn begin_opening(kind: AutomationWindowKind, cx: &mut App) {
        let reg = cx.default_global::<Self>();
        if !reg.opening.contains(&kind) {
            reg.opening.push(kind);
        }
    }

    pub fn end_opening(kind: AutomationWindowKind, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.global_mut::<Self>().opening.retain(|k| *k != kind);
        }
    }

    pub fn register_window(kind: AutomationWindowKind, handle: AnyWindowHandle, cx: &mut App) {
        cx.default_global::<Self>()
            .open_windows
            .push((kind, handle));
    }

    pub fn unregister_window(handle: AnyWindowHandle, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.global_mut::<Self>()
                .open_windows
                .retain(|(_, h)| *h != handle);
        }
    }
}

pub(crate) fn automation_window_options(
    width: tokens::Pt,
    height: tokens::Pt,
    min_w: tokens::Pt,
    min_h: tokens::Pt,
    cx: &mut App,
) -> WindowOptions {
    let default_size = tokens::window_size(width, height);
    let bounds = WindowBounds::Windowed(gpui_kit::Bounds::centered(None, default_size, cx));
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(tokens::window_size(min_w, min_h)),
        ..TitleBar::window_options()
    }
}

pub(crate) fn render_window_titlebar(title: impl Into<SharedString>) -> impl IntoElement {
    TitleBar::new().child(div().flex_1().flex().justify_center().child(title.into()))
}

/// Resolves an initial relational `Scope` from an action or workspace selection.
pub(crate) fn resolve_relational_scope(explicit: Option<Scope>, cx: &App) -> Option<Scope> {
    let candidate = explicit.or_else(|| {
        let sel = Workspace::global(cx).read(cx).selection();
        sel.scope().or_else(|| {
            sel.connection_id()
                .map(|id| Scope::new(id.clone(), String::new(), None))
        })
    });
    if let Some(scope) = candidate
        && is_open_relational(&scope.connection, cx)
    {
        return Some(fill_scope_db(scope, cx));
    }
    first_open_relational_scope(cx)
}

pub(crate) fn is_open_relational(conn_id: &str, cx: &App) -> bool {
    let sessions = Sessions::global(cx).read(cx);
    let driver = ConnectionStore::global(cx)
        .read(cx)
        .get(conn_id)
        .map(|c| c.driver.clone())
        .unwrap_or_default();
    sessions.state(conn_id).is_open()
        && sessions.dialect(conn_id).is_some()
        && naviduck_session::DriverRegistry::get(cx, &driver)
            .is_some_and(|d| d.info().family == Family::Relational)
}

pub(crate) fn first_open_relational_scope(cx: &App) -> Option<Scope> {
    let store = ConnectionStore::global(cx).read(cx);
    for conn in store.connections() {
        if is_open_relational(&conn.id, cx) {
            return Some(fill_scope_db(
                Scope::new(conn.id.clone(), String::new(), None),
                cx,
            ));
        }
    }
    None
}

pub(crate) fn fill_scope_db(mut scope: Scope, cx: &App) -> Scope {
    if scope.database.is_empty() {
        let sessions = Sessions::global(cx).read(cx);
        let fallback_db = ConnectionStore::global(cx)
            .read(cx)
            .get(&scope.connection)
            .and_then(|c| c.general.database.clone())
            .filter(|d| !d.is_empty())
            .or_else(|| match sessions.state(&scope.connection) {
                naviduck_session::sessions::ConnState::Open { databases, .. } => {
                    databases.first().cloned()
                }
                _ => None,
            })
            .unwrap_or_else(|| "main".into());
        scope.database = fallback_db;
    }
    scope
}

pub(crate) fn prompt_busy_close(
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_confirm = std::rc::Rc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let on_confirm = on_confirm.clone();
        alert
            .title(t!("automation.common.busy_close_title").to_string())
            .description(t!("automation.common.busy_close_desc").to_string())
            .icon(lucide("triangle-alert"))
            .show_cancel(true)
            .cancel_text(t!("automation.common.cancel").to_string())
            .ok_text(t!("automation.common.busy_close_confirm").to_string())
            .on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            })
    });
}

/// Opens a modal password dialog for encrypted `.ndbak` archives.
pub(crate) fn open_unlock_dialog(
    window: &mut Window,
    cx: &mut App,
    on_submit: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let pw_input = cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder(t!("automation.common.password").to_string())
    });
    pw_input.update(cx, |s, cx| s.focus(window, cx));
    let submit = std::rc::Rc::new(on_submit);
    window.open_dialog(cx, move |dialog, _, cx| {
        let p = palette(cx);
        let input_btn = pw_input.clone();
        let submit_btn = submit.clone();
        dialog
            .title(t!("automation.common.unlock_title").to_string())
            .child(
                v_flex()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(t!("automation.common.unlock_desc").to_string()),
                    )
                    .child(Input::new(&pw_input).small().w_full()),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("ndbak-unlock-cancel")
                            .ghost()
                            .label(t!("automation.common.cancel").to_string())
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("ndbak-unlock-ok")
                            .primary()
                            .label(t!("automation.common.unlock").to_string())
                            .on_click(move |_, window, cx| {
                                let pw = input_btn.read(cx).value().to_string();
                                window.close_dialog(cx);
                                submit_btn(pw, window, cx);
                            }),
                    ),
            )
    });
}

/// Shared message log panel (progress bar, stats grid, scrollable log view) used by Backup & Restore.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_message_log_panel(
    id_prefix: &'static str,
    objects_label: String,
    processed_label: String,
    transferred_label: String,
    errors_label: String,
    elapsed_label: String,
    progress_pct: Option<f32>,
    running: bool,
    status_line: String,
    logs: &[SharedString],
    cx: &App,
) -> AnyElement {
    let p = palette(cx);
    let stat_item = |label: SharedString, value: String| {
        v_flex()
            .gap_0p5()
            .child(
                div()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label_secondary)
                    .child(label),
            )
            .child(
                div()
                    .text_size(tokens::font::SIZE_BODY.rems())
                    .text_color(p.label)
                    .child(value),
            )
    };

    let progress = if running && progress_pct.is_none() {
        Progress::new((id_prefix, 1usize)).w_full().loading(true)
    } else {
        Progress::new((id_prefix, 1usize))
            .w_full()
            .value(progress_pct.unwrap_or(0.0).clamp(0.0, 100.0))
    };

    v_flex()
        .size_full()
        .gap(tokens::form::ROW_GAP.rems())
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(p.separator)
                .bg(p.control_bg)
                .child(stat_item(
                    t!("automation.common.stats_objects").into(),
                    objects_label,
                ))
                .child(stat_item(
                    t!("automation.common.stats_processed").into(),
                    processed_label,
                ))
                .child(stat_item(
                    t!("automation.common.stats_transferred").into(),
                    transferred_label,
                ))
                .child(stat_item(
                    t!("automation.common.stats_errors").into(),
                    errors_label,
                ))
                .child(stat_item(
                    t!("automation.common.stats_elapsed").into(),
                    elapsed_label,
                )),
        )
        .child(
            div()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .text_color(p.label_secondary)
                .child(truncated((id_prefix, 2usize), status_line)),
        )
        .child(progress)
        .child(
            div()
                .id((id_prefix, 3usize))
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .rounded_md()
                .border_1()
                .border_color(p.separator)
                .bg(p.control_bg)
                .p_2()
                .child(
                    v_flex()
                        .gap_1()
                        .children(logs.iter().enumerate().map(|(ix, line)| {
                            div()
                                .id((id_prefix, 100 + ix))
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label)
                                .child(line.clone())
                        })),
                ),
        )
        .into_any_element()
}
