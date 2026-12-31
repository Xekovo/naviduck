//! Compact font style editor (`family`, `size_pt`, hex color + swatch presets, bold, italic)
//! bound to [`DictFontStyle`] (`81-data-dictionary.md` §5.4).

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div,
};
use naviduck_schema::dictionary::DictFontStyle;
use naviduck_ui::skin::FormRow;
use naviduck_ui::theme::{parse_hex, to_hex};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

const FONT_FAMILIES: [&str; 3] = ["sans-serif", "serif", "mono"];
const COLOR_PRESETS: [&str; 8] = [
    "#111827", "#1f2937", "#4b5563", "#1d4ed8", "#0f766e", "#4338ca", "#b91c1c", "#b45309",
];

pub(crate) type FontUpdateFn = Box<dyn FnOnce(&mut DictFontStyle) + Send>;
type MutateCallback = Arc<dyn Fn(FontUpdateFn, &mut App) + Send + Sync>;

pub(crate) struct FontStyleEditor {
    id: &'static str,
    label: String,
    family_select: Entity<SelectState<Vec<SharedString>>>,
    size_input: Entity<InputState>,
    color_input: Entity<InputState>,
    color_invalid: bool,
    suppress_sync: bool,
    mutate: MutateCallback,
    _subs: Vec<Subscription>,
}

impl FontStyleEditor {
    pub fn new(
        id: &'static str,
        label: String,
        initial: &DictFontStyle,
        mutate: impl Fn(FontUpdateFn, &mut App) + Send + Sync + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fam_labels: Vec<SharedString> = vec![
            t!("transfer.dd.font_sans").to_string().into(),
            t!("transfer.dd.font_serif").to_string().into(),
            t!("transfer.dd.font_mono").to_string().into(),
        ];
        let fam_idx = FONT_FAMILIES
            .iter()
            .position(|f| *f == initial.family)
            .unwrap_or(0);
        let family_select = cx.new(|cx| {
            SelectState::new(
                fam_labels,
                Some(IndexPath::default().row(fam_idx)),
                window,
                cx,
            )
        });
        let size_input =
            cx.new(|cx| InputState::new(window, cx).default_value(format!("{}", initial.size_pt)));
        let color_input =
            cx.new(|cx| InputState::new(window, cx).default_value(initial.color_hex.clone()));

        let mutate: MutateCallback = Arc::new(mutate);
        let cb_fam = Arc::clone(&mutate);
        let cb_sz = Arc::clone(&mutate);
        let cb_col = Arc::clone(&mutate);

        let subs = vec![
            cx.subscribe(&family_select, move |this, sel, ev: &SelectEvent<_>, cx| {
                if this.suppress_sync {
                    return;
                }
                let SelectEvent::Confirm(_) = ev;
                if let Some(row) = sel.read(cx).selected_index(cx).map(|i| i.row) {
                    let fam = FONT_FAMILIES.get(row).copied().unwrap_or("sans-serif");
                    cb_fam(
                        Box::new(move |s| {
                            s.family = fam.to_string();
                        }),
                        cx,
                    );
                }
            }),
            cx.subscribe(&size_input, move |this, st, ev: &InputEvent, cx| {
                if this.suppress_sync || !matches!(ev, InputEvent::Change) {
                    return;
                }
                if let Ok(v) = st.read(cx).value().trim().parse::<f32>()
                    && (6.0..=72.0).contains(&v)
                {
                    cb_sz(
                        Box::new(move |s| {
                            s.size_pt = v;
                        }),
                        cx,
                    );
                }
            }),
            cx.subscribe(&color_input, move |this, st, ev: &InputEvent, cx| {
                if this.suppress_sync || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let txt = st.read(cx).value().trim().to_string();
                if let Some(parsed) = parse_hex(&txt) {
                    this.color_invalid = false;
                    let canonical = to_hex(parsed);
                    cb_col(
                        Box::new(move |s| {
                            s.color_hex = canonical;
                        }),
                        cx,
                    );
                } else {
                    this.color_invalid = true;
                }
                cx.notify();
            }),
        ];

        Self {
            id,
            label,
            family_select,
            size_input,
            color_input,
            color_invalid: false,
            suppress_sync: false,
            mutate,
            _subs: subs,
        }
    }

    pub fn sync(&mut self, style: &DictFontStyle, window: &mut Window, cx: &mut Context<Self>) {
        self.suppress_sync = true;
        let fam_idx = FONT_FAMILIES
            .iter()
            .position(|f| *f == style.family)
            .unwrap_or(0);
        self.family_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::default().row(fam_idx)), window, cx);
        });
        self.size_input.update(cx, |s, cx| {
            s.set_value(format!("{}", style.size_pt), window, cx);
        });
        self.color_input.update(cx, |s, cx| {
            s.set_value(style.color_hex.clone(), window, cx);
        });
        self.color_invalid = false;
        self.suppress_sync = false;
        cx.notify();
    }

    pub fn render_editor(&self, style: &DictFontStyle, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let swatch = parse_hex(&style.color_hex).unwrap_or(p.label);
        let bold = style.bold;
        let italic = style.italic;

        FormRow::new(
            self.label.clone(),
            v_flex()
                .w_full()
                .gap_1p5()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .w(tokens::Pt(100.).rems())
                                .child(Select::new(&self.family_select).xsmall()),
                        )
                        .child(
                            div()
                                .w(tokens::Pt(48.).rems())
                                .child(Input::new(&self.size_input).xsmall()),
                        )
                        .child(
                            Button::new((self.id, 10usize))
                                .xsmall()
                                .map(|b| if bold { b.primary() } else { b.outline() })
                                .label("B")
                                .tooltip(t!("transfer.dd.font_bold").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    (this.mutate)(
                                        Box::new(|s| {
                                            s.bold = !s.bold;
                                        }),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new((self.id, 11usize))
                                .xsmall()
                                .map(|b| if italic { b.primary() } else { b.outline() })
                                .label("I")
                                .tooltip(t!("transfer.dd.font_italic").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    (this.mutate)(
                                        Box::new(|s| {
                                            s.italic = !s.italic;
                                        }),
                                        cx,
                                    );
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .w(tokens::Pt(14.).rems())
                                .h(tokens::Pt(14.).rems())
                                .rounded_sm()
                                .border_1()
                                .border_color(p.separator)
                                .bg(swatch),
                        )
                        .child(
                            div()
                                .w(tokens::Pt(74.).rems())
                                .child(Input::new(&self.color_input).xsmall()),
                        )
                        .children(COLOR_PRESETS.into_iter().enumerate().map(|(ix, hex)| {
                            let col = parse_hex(hex).unwrap_or(p.label);
                            div()
                                .id((self.id, 100usize + ix))
                                .w(tokens::Pt(13.).rems())
                                .h(tokens::Pt(13.).rems())
                                .rounded_sm()
                                .border_1()
                                .border_color(if style.color_hex.eq_ignore_ascii_case(hex) {
                                    p.accent
                                } else {
                                    p.separator
                                })
                                .bg(col)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.suppress_sync = true;
                                    this.color_input.update(cx, |s, cx| {
                                        s.set_value(hex.to_string(), window, cx);
                                    });
                                    this.color_invalid = false;
                                    this.suppress_sync = false;
                                    (this.mutate)(
                                        Box::new(move |s| {
                                            s.color_hex = hex.to_string();
                                        }),
                                        cx,
                                    );
                                }))
                        }))
                        .when(self.color_invalid, |row| {
                            row.child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.danger)
                                    .child(t!("transfer.dd.font_hex_invalid").to_string()),
                            )
                        }),
                ),
        )
    }
}
