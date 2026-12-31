//! Pure GPUI proportional paper sample preview (`DictionarySamplePreview`) for Step 3 template
//! cards and Step 4 Layout Settings (`81-data-dictionary.md` §§5.3, 5.4, 6.4 D1).

use gpui_kit::component::button::Button;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Entity, FontWeight, ImageSource, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Window, div, img,
};
use naviduck_schema::dictionary::{
    CoverBackgroundMode, DataDictionaryConfig, DictFontStyle, DictionaryTemplate,
};
use naviduck_ui::assets::{decode_base64_image, lucide};
use naviduck_ui::skin::truncated;
use naviduck_ui::theme::parse_hex;
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::PaperSpec;
use rust_i18n::t;

use crate::pipeline::dictionary::DictionaryObjectItem;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewSection {
    Cover = 0,
    Toc = 1,
    HeaderFooter = 2,
    Body = 3,
    Paper = 4,
}

const PAPER_BG_HEX: &str = "#ffffff";
const PAPER_INK_HEX: &str = "#111827";
const PAPER_MUTED_HEX: &str = "#64748b";
const PAPER_BORDER_HEX: &str = "#cbd5e1";

fn preview_color(hex: &str, fallback_hex: &str) -> gpui_kit::Hsla {
    parse_hex(hex)
        .or_else(|| parse_hex(fallback_hex))
        .unwrap_or_else(gpui_kit::black)
}

fn font_weight(style: &DictFontStyle) -> FontWeight {
    if style.bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    }
}

/// Renders a miniature template preview card inside Step 3 (`TEMPLATE_CARD_WIDTH × PREVIEW_HEIGHT`).
pub(crate) fn render_template_thumbnail(tpl: DictionaryTemplate, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    let accent = preview_color(tpl.accent_hex(), PAPER_INK_HEX);
    let header_bg = preview_color(tpl.header_bg_hex(), PAPER_BG_HEX);
    let paper_bg = preview_color(PAPER_BG_HEX, PAPER_BG_HEX);
    let border = preview_color(PAPER_BORDER_HEX, PAPER_BORDER_HEX);

    v_flex()
        .h(tokens::dictionary::PREVIEW_HEIGHT.rems())
        .w_full()
        .rounded_sm()
        .border_1()
        .border_color(p.separator)
        .bg(paper_bg)
        .p_2()
        .gap_1p5()
        .child(
            div()
                .h(tokens::Pt(8.).rems())
                .w_full()
                .rounded_sm()
                .bg(accent),
        )
        .child(
            div()
                .h(tokens::Pt(10.).rems())
                .w_3_4()
                .rounded_sm()
                .bg(header_bg)
                .border_1()
                .border_color(border),
        )
        .child(
            div()
                .h(tokens::Pt(6.).rems())
                .w_1_2()
                .rounded_sm()
                .bg(border),
        )
        .child(
            v_flex()
                .mt_1()
                .gap_1()
                .p_1()
                .border_1()
                .border_color(border)
                .child(div().h(tokens::Pt(7.).rems()).w_full().bg(header_bg))
                .child(div().h(tokens::Pt(5.).rems()).w_full().bg(border))
                .child(div().h(tokens::Pt(5.).rems()).w_full().bg(header_bg))
                .child(div().h(tokens::Pt(5.).rems()).w_3_4().bg(border)),
        )
}

/// Renders the proportional interactive paper preview pane on the left side of Step 4.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_sample_preview_pane<T: 'static>(
    cfg: &DataDictionaryConfig,
    section: PreviewSection,
    zoom: f32,
    dictionary_title: &str,
    objects: &[DictionaryObjectItem],
    preview_mode_select: &Entity<SelectState<Vec<SharedString>>>,
    on_zoom_out: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    on_zoom_in: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let p = palette(cx);
    let spec = PaperSpec {
        size: cfg.paper.size,
        orientation: cfg.paper.orientation,
        custom_width: cfg.paper.custom_width_pt,
        custom_height: cfg.paper.custom_height_pt,
    };
    let dims = spec.dimensions_pt();
    let ratio = (dims.height / dims.width.max(1.0)).clamp(0.55, 1.8);

    let base_w = tokens::dictionary::PREVIEW_MIN_WIDTH.value();
    let sheet_w = tokens::Pt(base_w * zoom);
    let sheet_h = tokens::Pt((base_w * ratio) * zoom);

    // Margins converted from mm to proportional preview pt
    let px_per_mm = (base_w * zoom) / (dims.width * 0.352778).max(1.0);
    let m_top = tokens::Pt((cfg.paper.margin_top_mm * px_per_mm).clamp(4.0, 48.0));
    let m_bot = tokens::Pt((cfg.paper.margin_bottom_mm * px_per_mm).clamp(4.0, 48.0));
    let m_left = tokens::Pt((cfg.paper.margin_left_mm * px_per_mm).clamp(4.0, 48.0));
    let m_right = tokens::Pt((cfg.paper.margin_right_mm * px_per_mm).clamp(4.0, 48.0));

    let paper_bg = preview_color(PAPER_BG_HEX, PAPER_BG_HEX);
    let ink = preview_color(PAPER_INK_HEX, PAPER_INK_HEX);
    let muted = preview_color(PAPER_MUTED_HEX, PAPER_MUTED_HEX);
    let border = preview_color(PAPER_BORDER_HEX, PAPER_BORDER_HEX);
    let accent = preview_color(cfg.template.accent_hex(), PAPER_INK_HEX);
    let header_bg = preview_color(cfg.template.header_bg_hex(), PAPER_BG_HEX);

    let cover_title = if cfg.cover.cover_title.trim().is_empty() {
        dictionary_title.to_string()
    } else {
        cfg.cover.cover_title.clone()
    };

    let sheet_inner: gpui_kit::AnyElement = match section {
        PreviewSection::Cover => {
            if !cfg.cover.include_cover {
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(muted)
                            .child(t!("transfer.dd.cover_disabled_preview").to_string()),
                    )
                    .into_any_element()
            } else {
                let bg = match cfg.cover.background_mode {
                    CoverBackgroundMode::None => paper_bg,
                    CoverBackgroundMode::Default | CoverBackgroundMode::Custom => header_bg,
                };
                let bg_img = if cfg.cover.background_mode == CoverBackgroundMode::Custom {
                    cfg.cover
                        .background_image
                        .as_ref()
                        .and_then(|i| decode_base64_image(&i.mime, &i.data_base64))
                } else {
                    None
                };
                let logo_img = cfg
                    .cover
                    .header_logo
                    .as_ref()
                    .and_then(|i| decode_base64_image(&i.mime, &i.data_base64));
                let title_col =
                    preview_color(&cfg.header_footer.title_font.color_hex, PAPER_INK_HEX);
                let sub_col =
                    preview_color(&cfg.header_footer.subtitle_font.color_hex, PAPER_MUTED_HEX);
                let title_sz = tokens::Pt(
                    (cfg.header_footer.title_font.size_pt * 0.55 * zoom).clamp(11.0, 26.0),
                );
                let sub_sz = tokens::Pt(
                    (cfg.header_footer.subtitle_font.size_pt * 0.72 * zoom).clamp(9.0, 16.0),
                );

                v_flex()
                    .size_full()
                    .bg(bg)
                    .border_t_2()
                    .border_color(accent)
                    .p_3()
                    .gap_2()
                    .relative()
                    .when_some(bg_img, |el, decoded| {
                        el.child(
                            img(ImageSource::Image(decoded))
                                .size_full()
                                .absolute()
                                .top_0()
                                .left_0()
                                .opacity(0.22),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(muted)
                                    .child(truncated(
                                        "dd-prev-cover-hdr",
                                        cfg.cover.cover_header.clone(),
                                    )),
                            )
                            .when_some(logo_img, |row, decoded| {
                                row.child(
                                    img(ImageSource::Image(decoded))
                                        .h(tokens::Pt(22.).rems())
                                        .max_w(tokens::Pt(64.).rems()),
                                )
                            })
                            .when(
                                cfg.cover.header_logo.is_some()
                                    && cfg
                                        .cover
                                        .header_logo
                                        .as_ref()
                                        .and_then(|i| decode_base64_image(&i.mime, &i.data_base64))
                                        .is_none(),
                                |row| {
                                    row.child(
                                        div()
                                            .p_1()
                                            .border_1()
                                            .border_color(border)
                                            .child(lucide("image").xsmall()),
                                    )
                                },
                            ),
                    )
                    .child(div().h_2())
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(title_sz.rems())
                            .font_weight(font_weight(&cfg.header_footer.title_font))
                            .when(cfg.header_footer.title_font.italic, |d| d.italic())
                            .text_color(title_col)
                            .child(truncated("dd-prev-cover-title", cover_title)),
                    )
                    .when(!cfg.cover.cover_subtitle.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(sub_sz.rems())
                                .font_weight(font_weight(&cfg.header_footer.subtitle_font))
                                .when(cfg.header_footer.subtitle_font.italic, |d| d.italic())
                                .text_color(sub_col)
                                .child(truncated(
                                    "dd-prev-cover-sub",
                                    cfg.cover.cover_subtitle.clone(),
                                )),
                        )
                    })
                    .when(!cfg.cover.cover_notes.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .pt_2()
                                .border_t_1()
                                .border_color(border)
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(muted)
                                .child(truncated(
                                    "dd-prev-cover-notes",
                                    cfg.cover.cover_notes.clone(),
                                )),
                        )
                    })
                    .child(div().flex_1())
                    .when(!cfg.cover.cover_footer.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(muted)
                                .child(truncated(
                                    "dd-prev-cover-ftr",
                                    cfg.cover.cover_footer.clone(),
                                )),
                        )
                    })
                    .into_any_element()
            }
        }
        PreviewSection::Toc => {
            if !cfg.include_toc {
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(muted)
                            .child(t!("transfer.dd.toc_disabled_preview").to_string()),
                    )
                    .into_any_element()
            } else {
                let sample_objs: Vec<_> = objects
                    .iter()
                    .filter(|o| !o.missing && !o.conn_missing)
                    .take(8)
                    .collect();
                v_flex()
                    .size_full()
                    .p_3()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .font_weight(FontWeight::BOLD)
                            .text_color(accent)
                            .child(t!("transfer.dd.tab_toc").to_string()),
                    )
                    .children(sample_objs.into_iter().enumerate().map(|(ix, o)| {
                        h_flex()
                            .w_full()
                            .justify_between()
                            .gap_2()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(ink)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(truncated(("dd-prev-toc", ix), o.name.clone())),
                            )
                            .child(div().text_color(muted).child(format!("{}", ix + 1)))
                    }))
                    .into_any_element()
            }
        }
        PreviewSection::HeaderFooter => {
            let ftr_col = preview_color(&cfg.header_footer.footer_font.color_hex, PAPER_MUTED_HEX);
            let ftr_sz =
                tokens::Pt((cfg.header_footer.footer_font.size_pt * 0.9 * zoom).clamp(7.5, 13.0));
            let first_obj = objects.first();
            let crumb = match first_obj {
                Some(o) if !o.scope_display().is_empty() => {
                    format!("{} › {}", o.scope_display(), o.name)
                }
                Some(o) => o.name.clone(),
                None => "app › users".to_string(),
            };
            v_flex()
                .size_full()
                .p_3()
                .justify_between()
                .child(
                    v_flex()
                        .gap_1()
                        .when(cfg.header_footer.include_breadcrumb_header, |col| {
                            col.child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(muted)
                                    .child(truncated("dd-prev-crumb", crumb)),
                            )
                            .child(div().h(tokens::pane::DIVIDER.rems()).bg(border))
                        })
                        .child(div().pt_3().h_4().w_3_4().bg(header_bg).rounded_sm())
                        .child(div().h_3().w_full().bg(border).rounded_sm()),
                )
                .child(
                    h_flex()
                        .w_full()
                        .pt_1()
                        .border_t_1()
                        .border_color(border)
                        .justify_between()
                        .text_size(ftr_sz.rems())
                        .font_weight(font_weight(&cfg.header_footer.footer_font))
                        .when(cfg.header_footer.footer_font.italic, |d| d.italic())
                        .text_color(ftr_col)
                        .child(
                            div()
                                .min_w_0()
                                .child(if cfg.header_footer.include_left_footer {
                                    cfg.header_footer.left_footer_text.clone()
                                } else {
                                    String::new()
                                }),
                        )
                        .child(if cfg.header_footer.include_page_number_right_footer {
                            "1"
                        } else {
                            ""
                        }),
                )
                .into_any_element()
        }
        PreviewSection::Body => {
            let h_col = preview_color(&cfg.body.heading_font.color_hex, PAPER_INK_HEX);
            let b_col = preview_color(&cfg.body.body_font.color_hex, PAPER_INK_HEX);
            let h_sz = tokens::Pt((cfg.body.heading_font.size_pt * 0.8 * zoom).clamp(9.0, 16.0));
            let b_sz = tokens::Pt((cfg.body.body_font.size_pt * 0.85 * zoom).clamp(8.0, 13.0));
            let intro_txt = if cfg.body.introduction_text.trim().is_empty() {
                t!("transfer.dd.intro_placeholder").to_string()
            } else {
                cfg.body.introduction_text.clone()
            };
            let sample_tables: Vec<String> = objects
                .iter()
                .filter(|o| !o.missing && !o.conn_missing)
                .take(2)
                .map(|o| o.name.clone())
                .collect();
            let sample_tables = if sample_tables.is_empty() {
                vec!["users".to_string()]
            } else {
                sample_tables
            };

            v_flex()
                .size_full()
                .p_3()
                .gap_2()
                .when(cfg.body.include_introduction, |col| {
                    col.child(
                        div()
                            .p_1p5()
                            .bg(header_bg)
                            .border_l_2()
                            .border_color(accent)
                            .text_size(b_sz.rems())
                            .text_color(b_col)
                            .child(truncated("dd-prev-intro", intro_txt)),
                    )
                })
                .children(sample_tables.into_iter().enumerate().map(|(ix, tbl)| {
                    v_flex()
                        .gap_1()
                        .border_1()
                        .border_color(border)
                        .p_1p5()
                        .rounded_sm()
                        .child(
                            div()
                                .text_size(h_sz.rems())
                                .font_weight(font_weight(&cfg.body.heading_font))
                                .when(cfg.body.heading_font.italic, |d| d.italic())
                                .text_color(h_col)
                                .child(truncated(("dd-prev-sec-title", ix), tbl)),
                        )
                        .when(cfg.body.show_columns, |card| {
                            card.child(
                                v_flex()
                                    .border_1()
                                    .border_color(border)
                                    .text_size(b_sz.rems())
                                    .text_color(b_col)
                                    .child(
                                        h_flex()
                                            .px_1()
                                            .bg(header_bg)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .justify_between()
                                            .child(t!("transfer.dd.lbl_col_name").to_string())
                                            .child(t!("transfer.dd.lbl_col_type").to_string())
                                            .child("PK"),
                                    )
                                    .child(
                                        h_flex()
                                            .px_1()
                                            .border_t_1()
                                            .border_color(border)
                                            .justify_between()
                                            .child("id")
                                            .child("INT")
                                            .child("✓"),
                                    )
                                    .child(
                                        h_flex()
                                            .px_1()
                                            .border_t_1()
                                            .border_color(border)
                                            .justify_between()
                                            .child("name")
                                            .child("VARCHAR")
                                            .child(""),
                                    ),
                            )
                        })
                }))
                .into_any_element()
        }
        PreviewSection::Paper => {
            let orient_lbl =
                if cfg.paper.orientation == naviduck_util::diagram::PaperOrientation::Portrait {
                    t!("transfer.dd.portrait").to_string()
                } else {
                    t!("transfer.dd.landscape").to_string()
                };
            let mm_dims = format!("{:.0} × {:.0} pt · {orient_lbl}", dims.width, dims.height);
            v_flex()
                .size_full()
                .p_2()
                .items_center()
                .justify_center()
                .gap_1()
                .text_size(tokens::font::SIZE_SMALL.rems())
                .text_color(muted)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink)
                        .child(mm_dims),
                )
                .child(format!(
                    "{}: {:.1} / {}: {:.1} / {}: {:.1} / {}: {:.1} cm",
                    t!("transfer.dd.margin_top"),
                    cfg.paper.margin_top_mm / 10.0,
                    t!("transfer.dd.margin_bottom"),
                    cfg.paper.margin_bottom_mm / 10.0,
                    t!("transfer.dd.margin_left"),
                    cfg.paper.margin_left_mm / 10.0,
                    t!("transfer.dd.margin_right"),
                    cfg.paper.margin_right_mm / 10.0,
                ))
                .into_any_element()
        }
    };

    v_flex()
        .w(tokens::dictionary::LAYOUT_PREVIEW_WIDTH.rems())
        .min_w(tokens::dictionary::PREVIEW_MIN_WIDTH.rems())
        .h_full()
        .border_r_1()
        .border_color(p.separator)
        .bg(p.fill_tertiary)
        .child(
            h_flex()
                .w_full()
                .px_3()
                .py_1p5()
                .border_b_1()
                .border_color(p.separator)
                .text_size(tokens::font::SIZE_SMALL.rems())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.label_secondary)
                .child(t!("transfer.dd.preview_heading").to_string()),
        )
        .child(
            div()
                .id("dd-s4-preview-scroll")
                .flex_1()
                .min_h_0()
                .p_3()
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    div()
                        .w(sheet_w.rems())
                        .h(sheet_h.rems())
                        .bg(paper_bg)
                        .border_1()
                        .border_color(p.separator)
                        .shadow_sm()
                        .pt(m_top.rems())
                        .pb(m_bot.rems())
                        .pl(m_left.rems())
                        .pr(m_right.rems())
                        .child(
                            div()
                                .size_full()
                                .border_1()
                                .border_color(border)
                                .overflow_hidden()
                                .child(sheet_inner),
                        ),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .px_3()
                .py_1p5()
                .border_t_1()
                .border_color(p.separator)
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("dd-s4-zoom-out")
                                .xsmall()
                                .outline()
                                .icon(lucide("minus"))
                                .tooltip(t!("transfer.dd.zoom_out").to_string())
                                .disabled(zoom <= 0.76)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    on_zoom_out(this, window, cx);
                                })),
                        )
                        .child(
                            Button::new("dd-s4-zoom-in")
                                .xsmall()
                                .outline()
                                .icon(lucide("plus"))
                                .tooltip(t!("transfer.dd.zoom_in").to_string())
                                .disabled(zoom >= 1.49)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    on_zoom_in(this, window, cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .w(tokens::Pt(140.).rems())
                        .child(Select::new(preview_mode_select).xsmall()),
                ),
        )
}
