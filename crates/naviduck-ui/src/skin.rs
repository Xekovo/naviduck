//! Skin components with the AppKit look. Behavior comes from GPUI elements and gpui-component
//! components; these only handle appearance and sizing.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::{Icon, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement, Rems, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, relative,
};

use crate::tokens::{self, palette};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A code editor used as one line. Code-editor mode reserves empty rows under
/// the last line; that room is the hover scrollbar and what the wheel scrolls.
/// The caller has already set the language to SQL. The clause highlighter
/// paints column names in a fragment, which the statement grammar drops.
pub fn single_line_state(state: EditorState, cx: &mut Context<EditorState>) -> EditorState {
    let mut state = state
        .scroll_beyond_last_line(Some(0))
        .cursor_surrounding_lines(Some(0));
    crate::theme::use_clause_highlighter(&mut state, cx);
    state
}

/// A SQL editor that should look like `Input::small`. The code editor's own line
/// is 1.5× the mono font plus padding, which is taller than that control: the
/// glyphs clip. A line height of 1 fits one row inside. Pair it with
/// [`single_line_state`], or the editor still scrolls into the empty rows it
/// keeps under the last line.
pub fn single_line_sql(state: &Entity<EditorState>) -> Editor {
    Editor::new(state)
        .small()
        .h(tokens::find::CONTROL_HEIGHT.rems())
        .line_height(relative(1.))
        .overflow_hidden()
}

/// Single-line text as Navicat shows it: never wraps, overflow ends in an ellipsis, and the full
/// text appears on hover. Use it for every label whose content comes from data or user input.
// ponytail: the tooltip also shows when the text fits; measuring the shaped line would hide it then
pub fn truncated(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let text = text.into();
    let tip = text.clone();
    // GPUI's nowrap still lays out explicit line breaks as separate lines.
    let display = if text.contains(['\r', '\n']) {
        text.replace(['\r', '\n'], " ").into()
    } else {
        text
    };
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .line_clamp(1)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .child(display)
}

/// Bars standing in for rows that have not loaded. Widths cycle through fractions of the parent
/// so the block does not read as one slab. `subline` draws a shorter bar under each row.
pub fn skeleton_rows(count: usize, row_height: Rems, subline: Option<Rems>) -> impl IntoElement {
    const WIDTHS: [f32; 8] = [0.72, 0.55, 0.64, 0.48, 0.60, 0.42, 0.68, 0.50];
    v_flex()
        .w_full()
        .gap(tokens::info::ROW_GAP.rems())
        .children((0..count).map(|i| {
            let width = WIDTHS[i % WIDTHS.len()];
            let bar = |fraction: f32, height: Rems| {
                Skeleton::new().h(height).w(relative(fraction)).rounded_sm()
            };
            v_flex()
                .child(bar(width, row_height))
                .when_some(subline, |stack, height| {
                    let detail = (WIDTHS[(i + 3) % WIDTHS.len()] * 0.65).clamp(0.28, 0.55);
                    stack.child(bar(detail, height))
                })
        }))
}

/// Makes the dialog's Confirm (Enter in a single-line field, or on the dialog itself) call `ok` on
/// `view`, the same method its OK button calls. `ok` closes the dialog itself when it succeeds.
/// Do not also subscribe to the field's PressEnter: the input propagates Enter, so both would run.
pub fn confirm_with<V: 'static>(
    dialog: gpui_kit::component::dialog::Dialog,
    view: &gpui_kit::Entity<V>,
    ok: fn(&mut V, &mut Window, &mut gpui_kit::Context<V>),
) -> gpui_kit::component::dialog::Dialog {
    let view = view.clone();
    dialog.on_ok(move |_, window, cx| {
        view.update(cx, |v, cx| ok(v, window, cx));
        false
    })
}

/// Byte ranges of `query` in `text`, ignoring ASCII case (folding ASCII keeps byte offsets valid).
pub fn find_matches(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let (t, q) = (text.as_bytes(), query.as_bytes());
    let mut out = Vec::new();
    let mut i = 0;
    while !q.is_empty() && i + q.len() <= t.len() {
        if t[i..i + q.len()].eq_ignore_ascii_case(q) {
            out.push(i..i + q.len());
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

/// `text` with every match of `query` drawn on the find highlight.
pub fn highlighted(text: impl Into<SharedString>, query: &str, cx: &App) -> gpui_kit::StyledText {
    let text = text.into();
    let style = gpui_kit::HighlightStyle {
        background_color: Some(palette(cx).find_highlight),
        color: Some(gpui_kit::black()),
        ..Default::default()
    };
    let ranges = find_matches(&text, query);
    gpui_kit::StyledText::new(text).with_highlights(ranges.into_iter().map(|r| (r, style)))
}

/// Main toolbar item: icon on top, label below (Navicat's Expanded toolbar style).
#[derive(IntoElement)]
pub struct ToolbarItem {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    icon_color: Option<Hsla>,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl ToolbarItem {
    pub fn new(id: impl Into<ElementId>, icon: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            icon_color: None,
            disabled: false,
            on_click: None,
        }
    }

    pub fn icon_color(mut self, color: Hsla) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for ToolbarItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette(cx);
        let fg = if self.disabled {
            p.disabled_text
        } else {
            p.label
        };
        let icon = self.icon.size(tokens::toolbar::ITEM_ICON.rems());
        let icon = match self.icon_color {
            Some(color) if !self.disabled => icon.text_color(color),
            _ => icon,
        };
        v_flex()
            .id(self.id)
            .items_center()
            .justify_center()
            .min_w(tokens::toolbar::ITEM_MIN_WIDTH.rems())
            .px_1()
            .gap_0p5()
            .rounded_md()
            .text_color(fg)
            .child(icon)
            .child(
                div()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .line_height(tokens::font::LINE_SMALL.rems())
                    .child(self.label),
            )
            .when(!self.disabled, |this| {
                this.active(move |s| s.bg(p.fill_tertiary))
                    .when_some(self.on_click, |this, on_click| {
                        this.on_click(move |e, w, cx| on_click(e, w, cx))
                    })
            })
    }
}

/// Form row: right-aligned label + 6pt gap + control, matching the nib layout of Navicat's
/// connection form.
#[derive(IntoElement)]
pub struct FormRow {
    label: Option<SharedString>,
    control: AnyElement,
    compact: bool,
    hug: bool,
    label_width: tokens::Pt,
}

impl FormRow {
    pub fn new(label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            label: Some(label.into()),
            control: control.into_any_element(),
            compact: false,
            hug: false,
            label_width: tokens::form::LABEL_COLUMN,
        }
    }

    /// A row without a label whose control is left-aligned with the controls above (e.g. a checkbox).
    pub fn bare(control: impl IntoElement) -> Self {
        Self {
            label: None,
            control: control.into_any_element(),
            compact: false,
            hug: false,
            label_width: tokens::form::LABEL_COLUMN,
        }
    }

    /// Size the label to its text instead of the connection form's label column.
    /// Small dialogs use this so a short label does not push the field to the right.
    pub fn hug_label(mut self) -> Self {
        self.hug = true;
        self
    }

    /// Compact row (22pt) used on the Advanced page.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
}

impl RenderOnce for FormRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette(cx);
        let height = if self.compact {
            tokens::form::COMPACT_ROW_HEIGHT
        } else {
            tokens::form::ROW_HEIGHT
        };
        let hug = self.hug;
        h_flex()
            .w_full()
            .min_w_0()
            .min_h(height.rems())
            .gap(tokens::form::LABEL_GAP.rems())
            .when(hug, |row| row.min_w_0())
            // A hugged row with no label (a checkbox, an error) starts at the left edge.
            // The connection form keeps an empty column so those rows line up with the fields.
            .when(!hug || self.label.is_some(), |row| {
                row.child(
                    div()
                        .flex_none()
                        .when(!hug, |d| d.w(self.label_width.rems()))
                        .text_right()
                        .text_color(p.label)
                        .line_height(tokens::form::LABEL_HEIGHT.rems())
                        .children(self.label.map(|l| SharedString::from(format!("{l}:")))),
                )
            })
            .child(div().flex_1().min_w_0().child(self.control))
    }
}

/// 11pt note text below a form.
pub fn form_note(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .text_size(tokens::font::SIZE_SMALL.rems())
        .line_height(tokens::form::NOTE_HEIGHT.rems())
        .text_color(palette(cx).label_secondary)
        .child(text.into())
}

/// Dialog heading (Semibold 13pt).
/// Cancel/OK row shared by the connection dialogs. The caller owns both
/// labels and the OK action; the ids stay `cancel`/`ok` for tests and Enter.
pub fn dialog_footer(
    cancel: impl Into<SharedString>,
    ok: impl Into<SharedString>,
    on_ok: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .justify_end()
        .gap_2()
        .pt_2()
        .child(
            Button::new("cancel")
                .label(cancel.into())
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .child(Button::new("ok").primary().label(ok.into()).on_click(on_ok))
}

/// Keep / discard / commit row used by the unsaved-tab dialogs. `prefix` keeps
/// element ids unique per surface (`close`, `query-close`).
pub fn close_prompt_footer(
    prefix: &'static str,
    keep: impl Into<SharedString>,
    discard: impl Into<SharedString>,
    primary: impl Into<SharedString>,
    on_keep: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_discard: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_primary: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id = move |suffix: &str| gpui_kit::ElementId::Name(format!("{prefix}-{suffix}").into());
    h_flex()
        .w_full()
        .justify_end()
        .gap_2()
        .child(Button::new(id("keep")).label(keep).on_click(on_keep))
        .child(
            Button::new(id("discard"))
                .label(discard)
                .on_click(on_discard),
        )
        .child(
            Button::new(id("commit"))
                .primary()
                .label(primary)
                .on_click(on_primary),
        )
}

/// Two-option dialog footer: Cancel and one primary action, with stable button ids.
pub fn two_choice_footer(
    prefix: &'static str,
    cancel: impl Into<SharedString>,
    confirm: impl Into<SharedString>,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id = move |suffix: &str| gpui_kit::ElementId::Name(format!("{prefix}-{suffix}").into());
    h_flex()
        .w_full()
        .justify_end()
        .gap_2()
        .child(Button::new(id("cancel")).label(cancel).on_click(on_cancel))
        .child(
            Button::new(id("confirm"))
                .primary()
                .label(confirm)
                .on_click(on_confirm),
        )
}

pub fn heading(text: impl Into<SharedString>) -> impl IntoElement {
    div().font_weight(FontWeight::SEMIBOLD).child(text.into())
}

#[cfg(test)]
mod tests {
    use super::find_matches;
    use gpui_kit::component::input::EditorState;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _, Render,
        ScrollDelta, Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, div, point,
        px, size,
    };

    #[test]
    fn matches_ignore_ascii_case_and_keep_utf8_offsets() {
        assert_eq!(
            find_matches("本地 MySQL mysql", "mysql"),
            vec![7..12, 13..18]
        );
        assert_eq!(find_matches("数据库", "据"), vec![3..6]);
        assert_eq!(find_matches("aaaa", "aa"), vec![0..2, 2..4]);
        assert!(find_matches("abc", "").is_empty());
        assert!(find_matches("ab", "abc").is_empty());
    }

    struct LineHost {
        editor: Entity<EditorState>,
        limited: bool,
    }

    impl Render for LineHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let editor = if self.limited {
                super::single_line_sql(&self.editor)
            } else {
                gpui_kit::component::input::Editor::new(&self.editor)
                    .h(crate::tokens::find::CONTROL_HEIGHT.rems())
            };
            // raw-px: the test window only has to be wider than the field.
            div().size_full().child(editor.w(px(240.)))
        }
    }

    fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
        use std::future::Future as _;
        let mut task = std::pin::pin!(task);
        match task
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        {
            std::task::Poll::Ready(output) => output,
            std::task::Poll::Pending => panic!("the task has not finished; run the executor first"),
        }
    }

    fn laid_out(
        cx: &mut TestAppContext,
        limited: bool,
    ) -> (gpui_kit::AnyWindowHandle, Entity<EditorState>) {
        let opening = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        // raw-px: room around the one-line field.
                        size(px(320.), px(120.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let state = cx.new(|cx| {
                        let state = EditorState::new(window, cx)
                            .language("sql")
                            .default_value("id > 10");
                        if limited {
                            super::single_line_state(state, cx)
                        } else {
                            state
                        }
                    });
                    cx.new(|_| LineHost {
                        editor: state,
                        limited,
                    })
                },
            )
        });
        cx.run_until_parked();
        let (handle, host) = ready(opening).unwrap();
        let editor = cx.update(|cx| host.read(cx).editor.clone());
        (handle, editor)
    }

    fn scroll_y(cx: &mut TestAppContext, limited: bool) -> gpui_kit::Pixels {
        let (handle, editor) = laid_out(cx, limited);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            editor.update(cx, |state, cx| {
                // raw-px: a scroll offset past any one-line viewport
                state.set_scroll_offset(point(px(0.), px(-500.)), cx);
            });
            window.render_frame(cx);
            window.scroll(
                ("input", editor.entity_id()),
                // raw-px: a wheel notch downward
                ScrollDelta::Pixels(point(px(0.), px(-80.))),
                cx,
            );
            editor.read(cx).scroll_offset().y
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn a_single_line_sql_editor_does_not_scroll(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
        });
        let open = scroll_y(cx, false);
        assert!(
            open < px(0.), // raw-px: still below the top of the text
            "a code editor keeps rows under the last line"
        );
        assert_eq!(scroll_y(cx, true), px(0.)); // raw-px: the top of the text
    }
}
