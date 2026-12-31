//! Data Dictionary Step 4: Layout Settings & Live Sample Preview
//! (`DataDictionaryLayoutTemplateModule`, 81-data-dictionary.md §5.4).

use std::sync::Arc;

use base64::Engine as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div,
};
use naviduck_schema::dictionary::{
    CoverBackgroundMode, DataDictionaryConfig, DictFontStyle, EmbeddedImageConfig,
};
use naviduck_ui::skin::{FormRow, form_note, heading};
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::{PaperOrientation, PaperSize};
use rust_i18n::t;

use crate::pipeline::dictionary::DictionaryObjectItem;

use super::font_editor::{FontStyleEditor, FontUpdateFn};
use super::preview::{PreviewSection, render_sample_preview_pane};

const MAX_EMBEDDED_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const PAPER_SIZES: [PaperSize; 5] = [
    PaperSize::A4,
    PaperSize::A3,
    PaperSize::A5,
    PaperSize::Letter,
    PaperSize::Custom,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayoutTab {
    Cover = 0,
    Toc = 1,
    HeaderFooter = 2,
    Body = 3,
    Paper = 4,
}

impl LayoutTab {
    fn as_preview(self) -> PreviewSection {
        match self {
            Self::Cover => PreviewSection::Cover,
            Self::Toc => PreviewSection::Toc,
            Self::HeaderFooter => PreviewSection::HeaderFooter,
            Self::Body => PreviewSection::Body,
            Self::Paper => PreviewSection::Paper,
        }
    }
}

pub(crate) type ConfigMutateFn =
    Arc<dyn Fn(Box<dyn FnOnce(&mut DataDictionaryConfig)>, &mut App) + Send + Sync>;

pub(crate) struct Step4LayoutState {
    pub active_tab: LayoutTab,
    pub preview_override: Option<PreviewSection>,
    pub preview_zoom: f32,
    preview_mode_select: Entity<SelectState<Vec<SharedString>>>,

    cover_header_input: Entity<InputState>,
    cover_title_input: Entity<InputState>,
    cover_subtitle_input: Entity<InputState>,
    cover_notes_input: Entity<TextareaState>,
    cover_footer_input: Entity<InputState>,

    left_footer_input: Entity<InputState>,
    intro_input: Entity<TextareaState>,

    title_font_editor: Entity<FontStyleEditor>,
    subtitle_font_editor: Entity<FontStyleEditor>,
    footer_font_editor: Entity<FontStyleEditor>,
    heading_font_editor: Entity<FontStyleEditor>,
    body_font_editor: Entity<FontStyleEditor>,

    paper_size_select: Entity<SelectState<Vec<SharedString>>>,
    paper_width_input: Entity<InputState>,
    paper_height_input: Entity<InputState>,
    margin_top_cm_input: Entity<InputState>,
    margin_bottom_cm_input: Entity<InputState>,
    margin_left_cm_input: Entity<InputState>,
    margin_right_cm_input: Entity<InputState>,

    suppress_sync: bool,
    mutate_cfg: ConfigMutateFn,
    _subs: Vec<Subscription>,
}

impl Step4LayoutState {
    pub fn new(
        initial: &DataDictionaryConfig,
        mutate_cfg: impl Fn(Box<dyn FnOnce(&mut DataDictionaryConfig)>, &mut App)
        + Send
        + Sync
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mutate_cfg: ConfigMutateFn = Arc::new(mutate_cfg);
        let mk_input = |val: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(val))
        };

        let preview_labels: Vec<SharedString> = vec![
            t!("transfer.dd.preview_auto").to_string().into(),
            t!("transfer.dd.tab_cover").to_string().into(),
            t!("transfer.dd.tab_toc").to_string().into(),
            t!("transfer.dd.tab_header_footer").to_string().into(),
            t!("transfer.dd.tab_body").to_string().into(),
            t!("transfer.dd.tab_paper").to_string().into(),
        ];
        let preview_mode_select = cx.new(|cx| {
            SelectState::new(
                preview_labels,
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });

        let cover_header_input = mk_input(initial.cover.cover_header.clone(), window, cx);
        let cover_title_input = mk_input(initial.cover.cover_title.clone(), window, cx);
        let cover_subtitle_input = mk_input(initial.cover.cover_subtitle.clone(), window, cx);
        let cover_notes_input = cx.new(|cx| {
            TextareaState::new(window, cx).default_value(initial.cover.cover_notes.clone())
        });
        let cover_footer_input = mk_input(initial.cover.cover_footer.clone(), window, cx);
        let left_footer_input =
            mk_input(initial.header_footer.left_footer_text.clone(), window, cx);
        let intro_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(initial.body.introduction_text.clone())
                .placeholder(t!("transfer.dd.intro_placeholder").to_string())
        });

        let mk_font_editor = |id: &'static str,
                              label: String,
                              style: &DictFontStyle,
                              extract: fn(&mut DataDictionaryConfig) -> &mut DictFontStyle,
                              window: &mut Window,
                              cx: &mut Context<Self>| {
            let m = Arc::clone(&mutate_cfg);
            cx.new(|cx| {
                FontStyleEditor::new(
                    id,
                    label,
                    style,
                    move |op: FontUpdateFn, cx| {
                        m(
                            Box::new(move |cfg| {
                                op(extract(cfg));
                            }),
                            cx,
                        );
                    },
                    window,
                    cx,
                )
            })
        };

        let title_font_editor = mk_font_editor(
            "dd-font-title",
            t!("transfer.dd.title_font").to_string(),
            &initial.header_footer.title_font,
            |c| &mut c.header_footer.title_font,
            window,
            cx,
        );
        let subtitle_font_editor = mk_font_editor(
            "dd-font-subtitle",
            t!("transfer.dd.subtitle_font").to_string(),
            &initial.header_footer.subtitle_font,
            |c| &mut c.header_footer.subtitle_font,
            window,
            cx,
        );
        let footer_font_editor = mk_font_editor(
            "dd-font-footer",
            t!("transfer.dd.footer_font").to_string(),
            &initial.header_footer.footer_font,
            |c| &mut c.header_footer.footer_font,
            window,
            cx,
        );
        let heading_font_editor = mk_font_editor(
            "dd-font-heading",
            t!("transfer.dd.heading_font").to_string(),
            &initial.body.heading_font,
            |c| &mut c.body.heading_font,
            window,
            cx,
        );
        let body_font_editor = mk_font_editor(
            "dd-font-body",
            t!("transfer.dd.body_font").to_string(),
            &initial.body.body_font,
            |c| &mut c.body.body_font,
            window,
            cx,
        );

        let paper_labels: Vec<SharedString> = vec![
            t!("transfer.dd.paper_a4").to_string().into(),
            t!("transfer.dd.paper_a3").to_string().into(),
            t!("transfer.dd.paper_a5").to_string().into(),
            t!("transfer.dd.paper_letter").to_string().into(),
            t!("transfer.dd.paper_custom").to_string().into(),
        ];
        let paper_idx = PAPER_SIZES
            .iter()
            .position(|s| *s == initial.paper.size)
            .unwrap_or(0);
        let paper_size_select = cx.new(|cx| {
            SelectState::new(
                paper_labels,
                Some(IndexPath::default().row(paper_idx)),
                window,
                cx,
            )
        });

        let paper_width_input = mk_input(format!("{}", initial.paper.custom_width_pt), window, cx);
        let paper_height_input =
            mk_input(format!("{}", initial.paper.custom_height_pt), window, cx);
        let fmt_cm = |mm: f32| format!("{:.1}", mm / 10.0);
        let margin_top_cm_input = mk_input(fmt_cm(initial.paper.margin_top_mm), window, cx);
        let margin_bottom_cm_input = mk_input(fmt_cm(initial.paper.margin_bottom_mm), window, cx);
        let margin_left_cm_input = mk_input(fmt_cm(initial.paper.margin_left_mm), window, cx);
        let margin_right_cm_input = mk_input(fmt_cm(initial.paper.margin_right_mm), window, cx);

        let mut subs = Vec::new();
        subs.push(cx.subscribe(
            &preview_mode_select,
            |this, sel, ev: &SelectEvent<_>, cx| {
                let SelectEvent::Confirm(_) = ev;
                let row = sel.read(cx).selected_index(cx).map(|i| i.row).unwrap_or(0);
                this.preview_override = match row {
                    1 => Some(PreviewSection::Cover),
                    2 => Some(PreviewSection::Toc),
                    3 => Some(PreviewSection::HeaderFooter),
                    4 => Some(PreviewSection::Body),
                    5 => Some(PreviewSection::Paper),
                    _ => None,
                };
                cx.notify();
            },
        ));

        let m_paper = Arc::clone(&mutate_cfg);
        subs.push(cx.subscribe(
            &paper_size_select,
            move |this, sel, ev: &SelectEvent<_>, cx| {
                if this.suppress_sync {
                    return;
                }
                let SelectEvent::Confirm(_) = ev;
                if let Some(row) = sel.read(cx).selected_index(cx).map(|i| i.row)
                    && let Some(&sz) = PAPER_SIZES.get(row)
                {
                    m_paper(
                        Box::new(move |cfg| {
                            cfg.paper.size = sz;
                        }),
                        cx,
                    );
                }
            },
        ));

        let mut bind_text =
            |input: &Entity<InputState>,
             subs: &mut Vec<Subscription>,
             apply: fn(&mut DataDictionaryConfig, String)| {
                let m = Arc::clone(&mutate_cfg);
                subs.push(cx.subscribe(input, move |this, st, ev: &InputEvent, cx| {
                    if this.suppress_sync || !matches!(ev, InputEvent::Change) {
                        return;
                    }
                    let val = st.read(cx).value().to_string();
                    m(Box::new(move |cfg| apply(cfg, val)), cx);
                }));
            };

        bind_text(&cover_header_input, &mut subs, |c, v| {
            c.cover.cover_header = v
        });
        bind_text(&cover_title_input, &mut subs, |c, v| {
            c.cover.cover_title = v
        });
        bind_text(&cover_subtitle_input, &mut subs, |c, v| {
            c.cover.cover_subtitle = v
        });
        bind_text(&cover_footer_input, &mut subs, |c, v| {
            c.cover.cover_footer = v
        });
        bind_text(&left_footer_input, &mut subs, |c, v| {
            c.header_footer.left_footer_text = v
        });

        let m_notes = Arc::clone(&mutate_cfg);
        subs.push(
            cx.subscribe(&cover_notes_input, move |this, st, ev: &InputEvent, cx| {
                if this.suppress_sync || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let val = st.read(cx).value().to_string();
                m_notes(Box::new(move |c| c.cover.cover_notes = val), cx);
            }),
        );

        let m_intro = Arc::clone(&mutate_cfg);
        subs.push(
            cx.subscribe(&intro_input, move |this, st, ev: &InputEvent, cx| {
                if this.suppress_sync || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let val = st.read(cx).value().to_string();
                m_intro(Box::new(move |c| c.body.introduction_text = val), cx);
            }),
        );

        let mut bind_num = |input: &Entity<InputState>,
                            subs: &mut Vec<Subscription>,
                            min: f32,
                            max: f32,
                            apply: fn(&mut DataDictionaryConfig, f32)| {
            let m = Arc::clone(&mutate_cfg);
            subs.push(cx.subscribe(input, move |this, st, ev: &InputEvent, cx| {
                if this.suppress_sync || !matches!(ev, InputEvent::Change) {
                    return;
                }
                if let Ok(v) = st.read(cx).value().trim().parse::<f32>()
                    && (min..=max).contains(&v)
                {
                    m(Box::new(move |cfg| apply(cfg, v)), cx);
                }
            }));
        };

        bind_num(&paper_width_input, &mut subs, 100.0, 5000.0, |c, v| {
            c.paper.custom_width_pt = v
        });
        bind_num(&paper_height_input, &mut subs, 100.0, 5000.0, |c, v| {
            c.paper.custom_height_pt = v
        });
        bind_num(&margin_top_cm_input, &mut subs, 0.0, 10.0, |c, cm| {
            c.paper.margin_top_mm = (cm * 10.0 * 100.0).round() / 100.0
        });
        bind_num(&margin_bottom_cm_input, &mut subs, 0.0, 10.0, |c, cm| {
            c.paper.margin_bottom_mm = (cm * 10.0 * 100.0).round() / 100.0
        });
        bind_num(&margin_left_cm_input, &mut subs, 0.0, 10.0, |c, cm| {
            c.paper.margin_left_mm = (cm * 10.0 * 100.0).round() / 100.0
        });
        bind_num(&margin_right_cm_input, &mut subs, 0.0, 10.0, |c, cm| {
            c.paper.margin_right_mm = (cm * 10.0 * 100.0).round() / 100.0
        });

        Self {
            active_tab: LayoutTab::Cover,
            preview_override: None,
            preview_zoom: 1.0,
            preview_mode_select,
            cover_header_input,
            cover_title_input,
            cover_subtitle_input,
            cover_notes_input,
            cover_footer_input,
            left_footer_input,
            intro_input,
            title_font_editor,
            subtitle_font_editor,
            footer_font_editor,
            heading_font_editor,
            body_font_editor,
            paper_size_select,
            paper_width_input,
            paper_height_input,
            margin_top_cm_input,
            margin_bottom_cm_input,
            margin_left_cm_input,
            margin_right_cm_input,
            suppress_sync: false,
            mutate_cfg,
            _subs: subs,
        }
    }

    pub fn sync_from_config(
        &mut self,
        cfg: &DataDictionaryConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suppress_sync = true;
        self.cover_header_input.update(cx, |s, cx| {
            s.set_value(cfg.cover.cover_header.clone(), window, cx);
        });
        self.cover_title_input.update(cx, |s, cx| {
            s.set_value(cfg.cover.cover_title.clone(), window, cx);
        });
        self.cover_subtitle_input.update(cx, |s, cx| {
            s.set_value(cfg.cover.cover_subtitle.clone(), window, cx);
        });
        self.cover_notes_input.update(cx, |s, cx| {
            s.set_value(cfg.cover.cover_notes.clone(), window, cx);
        });
        self.cover_footer_input.update(cx, |s, cx| {
            s.set_value(cfg.cover.cover_footer.clone(), window, cx);
        });
        self.left_footer_input.update(cx, |s, cx| {
            s.set_value(cfg.header_footer.left_footer_text.clone(), window, cx);
        });
        self.intro_input.update(cx, |s, cx| {
            s.set_value(cfg.body.introduction_text.clone(), window, cx);
        });
        self.title_font_editor.update(cx, |e, cx| {
            e.sync(&cfg.header_footer.title_font, window, cx)
        });
        self.subtitle_font_editor.update(cx, |e, cx| {
            e.sync(&cfg.header_footer.subtitle_font, window, cx)
        });
        self.footer_font_editor.update(cx, |e, cx| {
            e.sync(&cfg.header_footer.footer_font, window, cx)
        });
        self.heading_font_editor
            .update(cx, |e, cx| e.sync(&cfg.body.heading_font, window, cx));
        self.body_font_editor
            .update(cx, |e, cx| e.sync(&cfg.body.body_font, window, cx));

        let paper_idx = PAPER_SIZES
            .iter()
            .position(|s| *s == cfg.paper.size)
            .unwrap_or(0);
        self.paper_size_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::default().row(paper_idx)), window, cx);
        });
        self.paper_width_input.update(cx, |s, cx| {
            s.set_value(format!("{}", cfg.paper.custom_width_pt), window, cx);
        });
        self.paper_height_input.update(cx, |s, cx| {
            s.set_value(format!("{}", cfg.paper.custom_height_pt), window, cx);
        });
        let fmt_cm = |mm: f32| format!("{:.1}", mm / 10.0);
        self.margin_top_cm_input.update(cx, |s, cx| {
            s.set_value(fmt_cm(cfg.paper.margin_top_mm), window, cx);
        });
        self.margin_bottom_cm_input.update(cx, |s, cx| {
            s.set_value(fmt_cm(cfg.paper.margin_bottom_mm), window, cx);
        });
        self.margin_left_cm_input.update(cx, |s, cx| {
            s.set_value(fmt_cm(cfg.paper.margin_left_mm), window, cx);
        });
        self.margin_right_cm_input.update(cx, |s, cx| {
            s.set_value(fmt_cm(cfg.paper.margin_right_mm), window, cx);
        });
        self.suppress_sync = false;
        cx.notify();
    }

    fn pick_image(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        apply: fn(&mut DataDictionaryConfig, EmbeddedImageConfig),
    ) {
        let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("transfer.dd.choose_image").to_string().into()),
        });
        let mutate = Arc::clone(&self.mutate_cfg);
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let Ok(bytes) = std::fs::read(&path) else {
                return;
            };
            if bytes.len() > MAX_EMBEDDED_IMAGE_BYTES {
                let _ = cx.update(|window, cx| {
                    window.push_notification(
                        Notification::error(t!("transfer.dd.image_too_large").to_string()),
                        cx,
                    );
                });
                return;
            }
            let mime = if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
                Some("image/png")
            } else if bytes.len() >= 3 && &bytes[0..3] == b"\xff\xd8\xff" {
                Some("image/jpeg")
            } else {
                None
            };
            let Some(mime) = mime else {
                let _ = cx.update(|window, cx| {
                    window.push_notification(
                        Notification::error(t!("transfer.dd.image_invalid").to_string()),
                        cx,
                    );
                });
                return;
            };
            let img = EmbeddedImageConfig {
                mime: mime.to_string(),
                data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            };
            let _ = cx.update(|_, cx| {
                mutate(Box::new(move |cfg| apply(cfg, img)), cx);
            });
        })
        .detach();
    }

    pub fn render_step(
        &self,
        cfg: &DataDictionaryConfig,
        dictionary_title: &str,
        objects: &[DictionaryObjectItem],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let tabs = [
            (LayoutTab::Cover, t!("transfer.dd.tab_cover").to_string()),
            (LayoutTab::Toc, t!("transfer.dd.tab_toc").to_string()),
            (
                LayoutTab::HeaderFooter,
                t!("transfer.dd.tab_header_footer").to_string(),
            ),
            (LayoutTab::Body, t!("transfer.dd.tab_body").to_string()),
            (LayoutTab::Paper, t!("transfer.dd.tab_paper").to_string()),
        ];

        let preview_section = self
            .preview_override
            .unwrap_or_else(|| self.active_tab.as_preview());

        let right_body: gpui_kit::AnyElement = match self.active_tab {
            LayoutTab::Cover => self.render_cover_panel(cfg, cx).into_any_element(),
            LayoutTab::Toc => self.render_toc_panel(cfg, cx).into_any_element(),
            LayoutTab::HeaderFooter => self.render_header_footer_panel(cfg, cx).into_any_element(),
            LayoutTab::Body => self.render_body_panel(cfg, cx).into_any_element(),
            LayoutTab::Paper => self.render_paper_panel(cfg, cx).into_any_element(),
        };

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(tokens::dictionary::LAYOUT_NAV_HEIGHT.rems())
                    .flex_shrink_0()
                    .w_full()
                    .px(tokens::form::MARGIN.rems())
                    .items_center()
                    .border_b_1()
                    .border_color(p.separator)
                    .bg(p.window_bg)
                    .child(
                        TabBar::new("dd-s4-tabs")
                            .segmented()
                            .selected_index(self.active_tab as usize)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.active_tab = match *ix {
                                    1 => LayoutTab::Toc,
                                    2 => LayoutTab::HeaderFooter,
                                    3 => LayoutTab::Body,
                                    4 => LayoutTab::Paper,
                                    _ => LayoutTab::Cover,
                                };
                                cx.notify();
                            }))
                            .children(tabs.into_iter().map(|(_, lbl)| Tab::new().label(lbl))),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(render_sample_preview_pane(
                        cfg,
                        preview_section,
                        self.preview_zoom,
                        dictionary_title,
                        objects,
                        &self.preview_mode_select,
                        |this, _, cx| {
                            this.preview_zoom = (this.preview_zoom - 0.25).max(0.75);
                            cx.notify();
                        },
                        |this, _, cx| {
                            this.preview_zoom = (this.preview_zoom + 0.25).min(1.5);
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(
                        div()
                            .id("dd-s4-settings-scroll")
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .overflow_y_scrollbar()
                            .p(tokens::form::MARGIN.rems())
                            .child(right_body),
                    ),
            )
    }

    fn render_cover_panel(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let disabled = !cfg.cover.include_cover;
        let bg_modes = [
            t!("transfer.dd.bg_default").to_string(),
            t!("transfer.dd.bg_custom").to_string(),
            t!("transfer.dd.bg_none").to_string(),
        ];
        let bg_ix = match cfg.cover.background_mode {
            CoverBackgroundMode::Default => 0,
            CoverBackgroundMode::Custom => 1,
            CoverBackgroundMode::None => 2,
        };

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("dd-s4-cover-inc")
                    .label(t!("transfer.dd.include_cover").to_string())
                    .checked(cfg.cover.include_cover)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        (this.mutate_cfg)(Box::new(move |c| c.cover.include_cover = on), cx);
                    })),
            )
            .child(FormRow::new(
                t!("transfer.dd.header_logo").to_string(),
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("dd-s4-logo-pick")
                            .small()
                            .outline()
                            .disabled(disabled)
                            .label(t!("transfer.dd.choose_image").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_image(window, cx, |c, img| {
                                    c.cover.header_logo = Some(img);
                                });
                            })),
                    )
                    .when(cfg.cover.header_logo.is_some(), |row| {
                        row.child(
                            Button::new("dd-s4-logo-clear")
                                .small()
                                .ghost()
                                .disabled(disabled)
                                .label(t!("transfer.dd.clear").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    (this.mutate_cfg)(Box::new(|c| c.cover.header_logo = None), cx);
                                })),
                        )
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("transfer.dd.image_attached").to_string()),
                        )
                    }),
            ))
            .child(FormRow::new(
                t!("transfer.dd.cover_header").to_string(),
                Input::new(&self.cover_header_input)
                    .small()
                    .disabled(disabled)
                    .w_full(),
            ))
            .child(FormRow::new(
                t!("transfer.dd.cover_title").to_string(),
                Input::new(&self.cover_title_input)
                    .small()
                    .disabled(disabled)
                    .w_full(),
            ))
            .child(FormRow::new(
                t!("transfer.dd.cover_subtitle").to_string(),
                Input::new(&self.cover_subtitle_input)
                    .small()
                    .disabled(disabled)
                    .w_full(),
            ))
            .child(FormRow::new(
                t!("transfer.dd.cover_notes").to_string(),
                Textarea::new(&self.cover_notes_input)
                    .small()
                    .disabled(disabled)
                    .h(tokens::Pt(64.).rems())
                    .w_full(),
            ))
            .child(FormRow::new(
                t!("transfer.dd.background_image").to_string(),
                v_flex()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(
                                RadioGroup::horizontal("dd-s4-bg-mode")
                                    .disabled(disabled)
                                    .selected_index(Some(bg_ix))
                                    .children(bg_modes.into_iter().enumerate().map(|(ix, lbl)| {
                                        Radio::new(("dd-s4-bg-opt", ix)).label(lbl)
                                    }))
                                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                        let mode = match *ix {
                                            1 => CoverBackgroundMode::Custom,
                                            2 => CoverBackgroundMode::None,
                                            _ => CoverBackgroundMode::Default,
                                        };
                                        (this.mutate_cfg)(
                                            Box::new(move |c| c.cover.background_mode = mode),
                                            cx,
                                        );
                                    })),
                            )
                            .when(
                                cfg.cover.background_mode == CoverBackgroundMode::Custom,
                                |row| {
                                    row.child(
                                        Button::new("dd-s4-bg-pick")
                                            .small()
                                            .outline()
                                            .disabled(disabled)
                                            .label(t!("transfer.dd.choose_image").to_string())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.pick_image(window, cx, |c, img| {
                                                    c.cover.background_image = Some(img);
                                                });
                                            })),
                                    )
                                },
                            ),
                    )
                    .when(
                        cfg.cover.background_mode == CoverBackgroundMode::Custom
                            && cfg.cover.background_image.is_none(),
                        |col| {
                            col.child(form_note(
                                t!("transfer.dd.custom_bg_missing_hint").to_string(),
                                cx,
                            ))
                        },
                    ),
            ))
            .child(FormRow::new(
                t!("transfer.dd.cover_footer").to_string(),
                Input::new(&self.cover_footer_input)
                    .small()
                    .disabled(disabled)
                    .w_full(),
            ))
    }

    fn render_toc_panel(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("dd-s4-toc-inc")
                    .label(t!("transfer.dd.include_toc").to_string())
                    .checked(cfg.include_toc)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        (this.mutate_cfg)(Box::new(move |c| c.include_toc = on), cx);
                    })),
            )
            .child(form_note(t!("transfer.dd.toc_hint").to_string(), cx))
    }

    fn render_header_footer_panel(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let title_style = cfg.header_footer.title_font.clone();
        let sub_style = cfg.header_footer.subtitle_font.clone();
        let ftr_style = cfg.header_footer.footer_font.clone();

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("dd-s4-hf-crumb")
                    .label(t!("transfer.dd.include_breadcrumb").to_string())
                    .checked(cfg.header_footer.include_breadcrumb_header)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        (this.mutate_cfg)(
                            Box::new(move |c| c.header_footer.include_breadcrumb_header = on),
                            cx,
                        );
                    })),
            )
            .child(self.title_font_editor.update(cx, |ed, cx| {
                ed.render_editor(&title_style, cx).into_any_element()
            }))
            .child(self.subtitle_font_editor.update(cx, |ed, cx| {
                ed.render_editor(&sub_style, cx).into_any_element()
            }))
            .child(
                Checkbox::new("dd-s4-hf-left-ftr")
                    .label(t!("transfer.dd.include_left_footer").to_string())
                    .checked(cfg.header_footer.include_left_footer)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        (this.mutate_cfg)(
                            Box::new(move |c| c.header_footer.include_left_footer = on),
                            cx,
                        );
                    })),
            )
            .child(FormRow::new(
                t!("transfer.dd.left_footer_text").to_string(),
                Input::new(&self.left_footer_input)
                    .small()
                    .disabled(!cfg.header_footer.include_left_footer)
                    .w_full(),
            ))
            .child(
                Checkbox::new("dd-s4-hf-page-num")
                    .label(t!("transfer.dd.include_page_num").to_string())
                    .checked(cfg.header_footer.include_page_number_right_footer)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        (this.mutate_cfg)(
                            Box::new(move |c| {
                                c.header_footer.include_page_number_right_footer = on
                            }),
                            cx,
                        );
                    })),
            )
            .child(self.footer_font_editor.update(cx, |ed, cx| {
                ed.render_editor(&ftr_style, cx).into_any_element()
            }))
    }

    fn render_body_panel(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let heading_style = cfg.body.heading_font.clone();
        let body_style = cfg.body.body_font.clone();
        type BodyToggle = (
            &'static str,
            String,
            bool,
            fn(&mut DataDictionaryConfig, bool),
        );
        let toggles: [BodyToggle; 8] = [
            (
                "dd-s4-sec-db",
                t!("transfer.dd.sec_db_schema").to_string(),
                cfg.body.show_database_schema,
                |c, v| c.body.show_database_schema = v,
            ),
            (
                "dd-s4-sec-comment",
                t!("transfer.dd.sec_comments").to_string(),
                cfg.body.show_table_comments,
                |c, v| c.body.show_table_comments = v,
            ),
            (
                "dd-s4-sec-cols",
                t!("transfer.dd.sec_columns").to_string(),
                cfg.body.show_columns,
                |c, v| c.body.show_columns = v,
            ),
            (
                "dd-s4-sec-idx",
                t!("transfer.dd.sec_indexes").to_string(),
                cfg.body.show_indexes,
                |c, v| c.body.show_indexes = v,
            ),
            (
                "dd-s4-sec-fk",
                t!("transfer.dd.sec_fks").to_string(),
                cfg.body.show_foreign_keys,
                |c, v| c.body.show_foreign_keys = v,
            ),
            (
                "dd-s4-sec-chk",
                t!("transfer.dd.sec_checks").to_string(),
                cfg.body.show_checks,
                |c, v| c.body.show_checks = v,
            ),
            (
                "dd-s4-sec-views",
                t!("transfer.dd.sec_views").to_string(),
                cfg.body.show_views,
                |c, v| c.body.show_views = v,
            ),
            (
                "dd-s4-sec-routines",
                t!("transfer.dd.sec_routines").to_string(),
                cfg.body.show_routines,
                |c, v| c.body.show_routines = v,
            ),
        ];

        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("dd-s4-body-intro")
                    .label(t!("transfer.dd.include_intro").to_string())
                    .checked(cfg.body.include_introduction)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        (this.mutate_cfg)(Box::new(move |c| c.body.include_introduction = on), cx);
                    })),
            )
            .child(FormRow::new(
                t!("transfer.dd.intro_label").to_string(),
                Textarea::new(&self.intro_input)
                    .small()
                    .disabled(!cfg.body.include_introduction)
                    .h(tokens::Pt(64.).rems())
                    .w_full(),
            ))
            .child(heading(t!("transfer.dd.content_sections").to_string()))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .children(toggles.into_iter().map(|(id, lbl, checked, setter)| {
                        Checkbox::new(id)
                            .label(lbl)
                            .checked(checked)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                let on = *on;
                                (this.mutate_cfg)(Box::new(move |c| setter(c, on)), cx);
                            }))
                    })),
            )
            .child(self.heading_font_editor.update(cx, |ed, cx| {
                ed.render_editor(&heading_style, cx).into_any_element()
            }))
            .child(self.body_font_editor.update(cx, |ed, cx| {
                ed.render_editor(&body_style, cx).into_any_element()
            }))
    }

    fn render_paper_panel(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let orient_ix = if cfg.paper.orientation == PaperOrientation::Portrait {
            0
        } else {
            1
        };
        v_flex()
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(FormRow::new(
                t!("transfer.dd.paper_size").to_string(),
                div()
                    .w(tokens::Pt(180.).rems())
                    .child(Select::new(&self.paper_size_select).small()),
            ))
            .when(cfg.paper.size == PaperSize::Custom, |col| {
                col.child(FormRow::new(
                    t!("transfer.dd.custom_size_pt").to_string(),
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(tokens::Pt(80.).rems())
                                .child(Input::new(&self.paper_width_input).small()),
                        )
                        .child("×")
                        .child(
                            div()
                                .w(tokens::Pt(80.).rems())
                                .child(Input::new(&self.paper_height_input).small()),
                        ),
                ))
            })
            .child(FormRow::new(
                t!("transfer.dd.orientation").to_string(),
                RadioGroup::horizontal("dd-s4-paper-orient")
                    .selected_index(Some(orient_ix))
                    .child(
                        Radio::new("dd-s4-orient-p").label(t!("transfer.dd.portrait").to_string()),
                    )
                    .child(
                        Radio::new("dd-s4-orient-l").label(t!("transfer.dd.landscape").to_string()),
                    )
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        let orient = if *ix == 0 {
                            PaperOrientation::Portrait
                        } else {
                            PaperOrientation::Landscape
                        };
                        (this.mutate_cfg)(Box::new(move |c| c.paper.orientation = orient), cx);
                    })),
            ))
            .child(FormRow::new(
                t!("transfer.dd.margins_cm").to_string(),
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(t!("transfer.dd.margin_top").to_string())
                            .child(
                                div()
                                    .w(tokens::Pt(70.).rems())
                                    .child(Input::new(&self.margin_top_cm_input).small()),
                            )
                            .child(t!("transfer.dd.margin_bottom").to_string())
                            .child(
                                div()
                                    .w(tokens::Pt(70.).rems())
                                    .child(Input::new(&self.margin_bottom_cm_input).small()),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(t!("transfer.dd.margin_left").to_string())
                            .child(
                                div()
                                    .w(tokens::Pt(70.).rems())
                                    .child(Input::new(&self.margin_left_cm_input).small()),
                            )
                            .child(t!("transfer.dd.margin_right").to_string())
                            .child(
                                div()
                                    .w(tokens::Pt(70.).rems())
                                    .child(Input::new(&self.margin_right_cm_input).small()),
                            ),
                    ),
            ))
    }
}
