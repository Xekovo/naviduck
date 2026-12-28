//! Shared M8 independent-window chrome, main-window command forwarder, reentrancy guard,
//! step header/footer, profile load/save bar, and busy-close guard (80-data-transfer-sync.md §4.1).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, AnyElement, AnyWindowHandle, App, AppContext as _, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, WindowBounds, WindowOptions, div,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_model::transfer::{TransferError, TransferProfile};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{form_note, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::profile::{
    DiscoveredProfile, ProfileSubdir, list_all_profiles_of_kind, list_profiles,
    load_profile_from_path_any, save_profile_to_path,
};
use crate::ui::bridge::clamped_width;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum XferToolKind {
    DataTransfer,
    DataSync,
    StructureSync,
    DataDictionary,
}

impl XferToolKind {
    pub fn subdir(self) -> ProfileSubdir {
        match self {
            Self::DataTransfer => ProfileSubdir::DataTransfer,
            Self::DataSync => ProfileSubdir::DataSync,
            Self::StructureSync => ProfileSubdir::StructureSync,
            Self::DataDictionary => ProfileSubdir::DataDictionary,
        }
    }
}

type ForwardFn = Arc<dyn Fn(Box<dyn Action>, &mut App) + Send + Sync>;

struct MainWindowForwarder(ForwardFn);
impl Global for MainWindowForwarder {}

/// Registers the shell hook that forwards actions from independent M8 windows (such as opening
/// closed connections or opening generated scripts in Query Editor) to the main workspace window.
pub fn register_main_window_forwarder(
    f: impl Fn(Box<dyn Action>, &mut App) + Send + Sync + 'static,
    cx: &mut App,
) {
    cx.set_global(MainWindowForwarder(Arc::new(f)));
}

/// Dispatches an action into the main workspace window if registered; otherwise ignores safely.
pub(crate) fn dispatch_in_main_window(action: Box<dyn Action>, cx: &mut App) {
    if let Some(hook) = cx
        .try_global::<MainWindowForwarder>()
        .map(|h| Arc::clone(&h.0))
    {
        hook(action, cx);
    }
}

#[derive(Default)]
pub(crate) struct XferWindowRegistry {
    opening: Vec<XferToolKind>,
    open_windows: Vec<(XferToolKind, AnyWindowHandle)>,
}

impl Global for XferWindowRegistry {}

impl XferWindowRegistry {
    pub fn is_opening(kind: XferToolKind, cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|reg| reg.opening.contains(&kind))
    }

    pub fn begin_opening(kind: XferToolKind, cx: &mut App) {
        let reg = cx.default_global::<Self>();
        if !reg.opening.contains(&kind) {
            reg.opening.push(kind);
        }
    }

    pub fn end_opening(kind: XferToolKind, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.global_mut::<Self>().opening.retain(|k| *k != kind);
        }
    }

    pub fn register_window(kind: XferToolKind, handle: AnyWindowHandle, cx: &mut App) {
        let reg = cx.default_global::<Self>();
        reg.open_windows.push((kind, handle));
    }

    pub fn unregister_window(handle: AnyWindowHandle, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.global_mut::<Self>()
                .open_windows
                .retain(|(_, h)| *h != handle);
        }
    }

    pub fn _open_handles(kind: XferToolKind, cx: &App) -> Vec<AnyWindowHandle> {
        cx.try_global::<Self>()
            .map(|reg| {
                reg.open_windows
                    .iter()
                    .filter(|(k, _)| *k == kind)
                    .map(|(_, h)| *h)
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Builds `WindowOptions` for an M8 independent tool window (`816 × 690` with `min_size`).
pub(crate) fn xfer_window_options(
    min_w: tokens::Pt,
    min_h: tokens::Pt,
    cx: &mut App,
) -> WindowOptions {
    let default_size = tokens::window_size(
        tokens::transfer::SYNC_WINDOW_WIDTH,
        tokens::transfer::SYNC_WINDOW_HEIGHT,
    );
    let bounds = WindowBounds::Windowed(gpui_kit::Bounds::centered(None, default_size, cx));
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(tokens::window_size(min_w, min_h)),
        ..TitleBar::window_options()
    }
}

/// Renders the custom desktop `TitleBar` for an independent M8 window.
pub(crate) fn render_xfer_titlebar(
    title: impl Into<SharedString>,
    active_profile: Option<&str>,
) -> impl IntoElement {
    let title: SharedString = title.into();
    let full = if let Some(prof) = active_profile.filter(|s| !s.is_empty()) {
        format!("{title} - {prof}").into()
    } else {
        title
    };
    TitleBar::new().child(div().flex_1().flex().justify_center().child(full))
}

#[derive(Clone)]
pub(crate) struct StepBadge {
    pub number: usize,
    pub label: SharedString,
    pub active: bool,
    pub done: bool,
}

/// Renders a right-aligned action row at the bottom of custom modal dialogs.
pub(crate) fn action_dialog_footer(buttons: Vec<AnyElement>) -> impl IntoElement {
    h_flex()
        .w_full()
        .justify_end()
        .gap(tokens::form::ROW_GAP.rems())
        .pt(tokens::form::ROW_GAP.rems())
        .children(buttons)
}

/// Renders the `72pt` summary header banner shared across all M8 independent windows.
pub(crate) fn render_xfer_header(
    heading_text: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    steps: &[StepBadge],
    notice: Option<(bool, SharedString)>,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let heading_text: SharedString = heading_text.into();
    let subtitle: SharedString = subtitle.into();

    v_flex()
        .h(tokens::transfer::WINDOW_HEADER_HEIGHT.rems())
        .flex_shrink_0()
        .w_full()
        .px(tokens::form::MARGIN.rems())
        .py(tokens::form::ROW_GAP.rems())
        .bg(p.window_bg)
        .border_b_1()
        .border_color(p.separator)
        .justify_center()
        .gap(tokens::form::LABEL_GAP.rems())
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(tokens::form::MARGIN.rems())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_base()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(p.label)
                        .child(truncated("xfer-header-title", heading_text)),
                )
                .when(!steps.is_empty(), |row| {
                    row.child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(tokens::form::ROW_GAP.rems())
                            .children(steps.iter().map(|s| {
                                let t = cx.theme();
                                let bg = if s.active {
                                    t.primary
                                } else if s.done {
                                    p.row_selected
                                } else {
                                    p.fill_tertiary
                                };
                                let fg = if s.active {
                                    t.primary_foreground
                                } else if s.done {
                                    p.label
                                } else {
                                    p.label_secondary
                                };
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .px(tokens::form::ROW_GAP.rems())
                                    .py_1()
                                    .rounded_sm()
                                    .bg(bg)
                                    .text_color(fg)
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .child(format!("{}. {}", s.number, s.label))
                            })),
                    )
                }),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(tokens::form::ROW_GAP.rems())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.label_secondary)
                        .child(truncated("xfer-header-sub", subtitle)),
                )
                .when_some(notice, |row, (is_err, text)| {
                    row.child(
                        h_flex()
                            .flex_shrink_0()
                            .max_w_1_2()
                            .min_w_0()
                            .gap_1()
                            .items_center()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(if is_err { p.danger } else { p.icon_orange })
                            .child(lucide("triangle-alert").xsmall())
                            .child(truncated("xfer-header-notice", text)),
                    )
                }),
        )
}

/// Renders the bottom `64pt` action strip containing the ProfileBar, optional left controls, and
/// right-aligned uniform navigation buttons (`90 × 32 pt`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_xfer_footer(
    busy: bool,
    extra_left: Vec<AnyElement>,
    nav_buttons: Vec<AnyElement>,
    on_load_profile: impl Fn(&mut Window, &mut App) + 'static,
    on_save_profile: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    h_flex()
        .h(tokens::transfer::WINDOW_FOOTER_HEIGHT.rems())
        .flex_shrink_0()
        .w_full()
        .px(tokens::form::MARGIN.rems())
        .items_center()
        .justify_between()
        .gap(tokens::form::MARGIN.rems())
        .bg(p.window_bg)
        .border_t_1()
        .border_color(p.separator)
        .child(
            h_flex()
                .items_center()
                .gap(tokens::form::ROW_GAP.rems())
                .child(
                    Button::new("xfer-load-profile")
                        .small()
                        .disabled(busy)
                        .icon(lucide("folder-open"))
                        .label(t!("transfer.xfer.profile.load").to_string())
                        .on_click(move |_, window, cx| on_load_profile(window, cx)),
                )
                .child(
                    Button::new("xfer-save-profile")
                        .small()
                        .disabled(busy)
                        .icon(lucide("save"))
                        .label(t!("transfer.xfer.profile.save").to_string())
                        .on_click(move |_, window, cx| on_save_profile(window, cx)),
                )
                .children(extra_left),
        )
        .child(
            h_flex()
                .items_center()
                .gap(tokens::form::ROW_GAP.rems())
                .children(nav_buttons),
        )
}

/// Renders one uniform primary/secondary navigation button sized to `90 × 32 pt`.
pub(crate) fn nav_action_button(
    id: impl Into<gpui_kit::ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    danger: bool,
    disabled: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let btn = Button::new(id)
        .min_w(tokens::transfer::NAV_BUTTON_WIDTH.rems())
        .h(tokens::transfer::NAV_BUTTON_HEIGHT.rems())
        .label(label.into())
        .disabled(disabled)
        .on_click(move |_, window, cx| on_click(window, cx));
    let btn = if danger {
        btn.danger()
    } else if primary {
        btn.primary()
    } else {
        btn
    };
    btn.into_any_element()
}

/// Shows the busy-close confirmation `AlertDialog` when closing a window with an active task.
pub(crate) fn prompt_busy_close(
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_confirm = Arc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let on_confirm = Arc::clone(&on_confirm);
        alert
            .icon(lucide("triangle-alert"))
            .title(t!("transfer.xfer.common.busy_close_title").to_string())
            .description(t!("transfer.xfer.common.busy_close_desc").to_string())
            .show_cancel(true)
            .ok_text(t!("transfer.xfer.common.stop_and_close").to_string())
            .cancel_text(t!("transfer.xfer.common.cancel").to_string())
            .on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            })
    });
}

/// Opens the aggregated "Load Profile" dialog listing all profiles across connections plus
/// "Open from File…".
pub(crate) fn open_load_profile_dialog(
    kind: XferToolKind,
    window: &mut Window,
    cx: &mut App,
    on_loaded: impl Fn(String, TransferProfile, &mut Window, &mut App) + 'static,
) {
    let subdir = kind.subdir();
    let discovered: Vec<DiscoveredProfile> = list_all_profiles_of_kind(subdir);
    let store = ConnectionStore::global(cx).read(cx);
    let rows: Vec<(String, PathBuf)> = discovered
        .into_iter()
        .map(|entry| {
            let conn_label = store
                .get(&entry.connection_id)
                .map(|c| c.name.clone())
                .unwrap_or(entry.connection_id);
            (format!("{} — {conn_label}", entry.name), entry.path)
        })
        .collect();
    let on_loaded = Arc::new(on_loaded);

    window.open_dialog(cx, move |dialog, window, cx| {
        let p = palette(cx);
        let on_loaded_file = Arc::clone(&on_loaded);
        let rows = rows.clone();
        let body = v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .when(rows.is_empty(), |col| {
                col.child(form_note(t!("transfer.xfer.profile.empty").to_string(), cx))
            })
            .when(!rows.is_empty(), |col| {
                col.child(
                    div()
                        .id("xfer-load-prof-list")
                        .flex()
                        .flex_col()
                        .max_h(tokens::transfer::LIST_BOX_HEIGHT.rems())
                        .overflow_y_scrollbar()
                        .border_1()
                        .border_color(p.separator)
                        .rounded_sm()
                        .children(rows.into_iter().enumerate().map(|(idx, (label, path))| {
                            let cb = Arc::clone(&on_loaded);
                            let name_for_load = label.clone();
                            div()
                                .id(("xfer-load-prof-item", idx))
                                .px(tokens::form::ROW_GAP.rems())
                                .py_1()
                                .cursor_pointer()
                                .hover(|s| s.bg(p.fill_tertiary))
                                .text_size(tokens::font::SIZE_BODY.rems())
                                .text_color(p.label)
                                .on_click(move |_, window, cx| match load_profile_from_path_any(&path)
                                {
                                    Ok(prof) => {
                                        window.close_dialog(cx);
                                        cb(name_for_load.clone(), prof, window, cx);
                                    }
                                    Err(err) => {
                                        window.push_notification(
                                            gpui_kit::component::notification::Notification::error(
                                                t!("transfer.xfer.profile.load_failed", err = err)
                                                    .to_string(),
                                            ),
                                            cx,
                                        );
                                    }
                                })
                                .child(truncated(("xfer-load-prof-txt", idx), label))
                                .test_support()
                        })),
                )
            })
            .child(action_dialog_footer(vec![
                Button::new("xfer-open-profile-file")
                    .small()
                    .icon(lucide("folder-open"))
                    .label(t!("transfer.xfer.profile.open_from_file").to_string())
                    .on_click(move |_, window, cx| {
                        let cb = Arc::clone(&on_loaded_file);
                        let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: false,
                            prompt: Some(
                                t!("transfer.xfer.profile.open_from_file")
                                    .to_string()
                                    .into(),
                            ),
                        });
                        window
                            .spawn(cx, async move |cx| {
                                if let Ok(Ok(Some(paths))) = rx.await
                                    && let Some(path) = paths.into_iter().next()
                                {
                                    let _ = cx.update(|window, cx| {
                                        match load_profile_from_path_any(&path) {
                                            Ok(prof) => {
                                                let stem = path
                                                    .file_stem()
                                                    .and_then(|s| s.to_str())
                                                    .unwrap_or("profile")
                                                    .to_string();
                                                window.close_dialog(cx);
                                                cb(stem, prof, window, cx);
                                            }
                                            Err(err) => {
                                                window.push_notification(
                                                    gpui_kit::component::notification::Notification::error(
                                                        t!("transfer.xfer.profile.load_failed", err = err)
                                                            .to_string(),
                                                    ),
                                                    cx,
                                                );
                                            }
                                        }
                                    });
                                }
                            })
                            .detach();
                    })
                    .into_any_element(),
                Button::new("xfer-load-profile-cancel")
                    .small()
                    .label(t!("transfer.xfer.common.cancel").to_string())
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
            ]));

        dialog
            .w(clamped_width(tokens::transfer::EXPORT_CONN_WIDTH, window))
            .title(t!("transfer.xfer.profile.load").to_string())
            .child(body)
    });
}

/// Opens the "Save Profile" dialog providing `Save` (if active named profile exists),
/// `Save As…` (with name input + replace confirmation), and `Save to File…`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_save_profile_dialog(
    kind: XferToolKind,
    connection_id: Option<String>,
    active_profile: Option<String>,
    build_profile: impl Fn(&App) -> TransferProfile + 'static,
    on_saved: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let subdir = kind.subdir();
    let initial_name = active_profile.clone().unwrap_or_default();
    let name_input = cx.new(|cx| InputState::new(window, cx).default_value(initial_name));
    let build_profile = Arc::new(build_profile);
    let on_saved = Arc::new(on_saved);

    window.open_dialog(cx, move |dialog, window, cx| {
        let p = palette(cx);
        let conn_for_save = connection_id.clone();
        let conn_for_as = connection_id.clone();
        let active_for_save = active_profile.clone();
        let input_for_as = name_input.clone();
        let build_save = Arc::clone(&build_profile);
        let build_as = Arc::clone(&build_profile);
        let build_file = Arc::clone(&build_profile);
        let saved_cb_1 = Arc::clone(&on_saved);
        let saved_cb_2 = Arc::clone(&on_saved);

        let can_quick_save = conn_for_save.is_some()
            && active_for_save.as_ref().is_some_and(|n| !n.trim().is_empty());

        let body = v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(t!("transfer.xfer.profile.name_prompt").to_string()),
                    )
                    .child(
                        Input::new(&name_input)
                            .small()
                            .disabled(connection_id.is_none()),
                    ),
            )
            .child(action_dialog_footer(vec![
                Button::new("xfer-save-prof-file")
                    .small()
                    .icon(lucide("file-code"))
                    .label(t!("transfer.xfer.profile.save_to_file").to_string())
                    .on_click(move |_, window, cx| {
                        let profile = build_file(cx);
                        let suggested = format!("{}.json", subdir.folder_name());
                        let dir = crate::ui::bridge::default_export_dir();
                        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
                        window
                            .spawn(cx, async move |cx| {
                                if let Ok(Ok(Some(path))) = rx.await {
                                    let _ = cx.update(|window, cx| {
                                        match save_profile_to_path(&path, &profile) {
                                            Ok(()) => {
                                                window.close_dialog(cx);
                                                window.push_notification(
                                                    gpui_kit::component::notification::Notification::success(
                                                        t!(
                                                            "transfer.xfer.profile.saved",
                                                            name = path.display().to_string()
                                                        )
                                                        .to_string(),
                                                    ),
                                                    cx,
                                                );
                                            }
                                            Err(err) => {
                                                window.push_notification(
                                                    gpui_kit::component::notification::Notification::error(
                                                        t!("transfer.xfer.profile.save_failed", err = err)
                                                            .to_string(),
                                                    ),
                                                    cx,
                                                );
                                            }
                                        }
                                    });
                                }
                            })
                            .detach();
                    })
                    .into_any_element(),
                Button::new("xfer-save-prof-direct")
                    .small()
                    .disabled(!can_quick_save)
                    .label(t!("transfer.xfer.profile.save_item").to_string())
                    .on_click(move |_, window, cx| {
                        let (Some(cid), Some(name)) = (&conn_for_save, &active_for_save) else {
                            return;
                        };
                        let profile = build_save(cx);
                        match save_named_profile(cid, subdir, name, &profile) {
                            Ok(()) => {
                                window.close_dialog(cx);
                                saved_cb_1(name.clone(), window, cx);
                            }
                            Err(err) => {
                                window.push_notification(
                                    gpui_kit::component::notification::Notification::error(
                                        t!("transfer.xfer.profile.save_failed", err = err)
                                            .to_string(),
                                    ),
                                    cx,
                                );
                            }
                        }
                    })
                    .into_any_element(),
                Button::new("xfer-save-prof-as")
                    .small()
                    .primary()
                    .disabled(conn_for_as.is_none())
                    .label(t!("transfer.xfer.profile.save_as").to_string())
                    .on_click(move |_, window, cx| {
                        let Some(cid) = conn_for_as.clone() else {
                            return;
                        };
                        let raw_name = input_for_as.read(cx).value().trim().to_string();
                        if raw_name.is_empty() {
                            return;
                        }
                        let existing = list_profiles(&cid, subdir);
                        let profile = build_as(cx);
                        if existing.iter().any(|n| n.eq_ignore_ascii_case(&raw_name)) {
                            let cb = Arc::clone(&saved_cb_2);
                            let name_copy = raw_name.clone();
                            window.open_alert_dialog(cx, move |alert, _, _| {
                                let cb = Arc::clone(&cb);
                                let cid = cid.clone();
                                let name_copy = name_copy.clone();
                                let profile = profile.clone();
                                alert
                                    .icon(lucide("triangle-alert"))
                                    .title(t!("transfer.xfer.profile.replace_title").to_string())
                                    .description(
                                        t!(
                                            "transfer.xfer.profile.replace_desc",
                                            name = name_copy.clone()
                                        )
                                        .to_string(),
                                    )
                                    .show_cancel(true)
                                    .ok_text(t!("transfer.xfer.profile.replace_btn").to_string())
                                    .cancel_text(t!("transfer.xfer.common.cancel").to_string())
                                    .on_ok(move |_, window, cx| {
                                        if save_named_profile(&cid, subdir, &name_copy, &profile)
                                            .is_ok()
                                        {
                                            window.close_dialog(cx);
                                            cb(name_copy.clone(), window, cx);
                                        }
                                        true
                                    })
                            });
                        } else if save_named_profile(&cid, subdir, &raw_name, &profile).is_ok() {
                            window.close_dialog(cx);
                            saved_cb_2(raw_name, window, cx);
                        }
                    })
                    .into_any_element(),
            ]));

        dialog
            .w(clamped_width(tokens::transfer::EXPORT_CONN_WIDTH, window))
            .title(t!("transfer.xfer.profile.name_title").to_string())
            .child(body)
    });
}

fn save_named_profile(
    connection_id: &str,
    subdir: ProfileSubdir,
    name: &str,
    profile: &TransferProfile,
) -> Result<(), TransferError> {
    let path = crate::profile::profile_path_in(
        &naviduck_model::paths::config_dir(),
        connection_id,
        subdir,
        name,
    );
    crate::profile::save_profile_to_path(&path, profile)
}
