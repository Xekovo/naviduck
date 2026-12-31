//! Data Dictionary Step 3: Template Selection
//! (`DataDictionaryLayoutSelectionModule`, 81-data-dictionary.md §5.3).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use naviduck_schema::dictionary::{DataDictionaryConfig, DictionaryTemplate};
use naviduck_ui::assets::lucide;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use super::preview::render_template_thumbnail;

pub(crate) fn render_step3_templates<T: 'static>(
    cfg: &DataDictionaryConfig,
    on_select: impl Fn(&mut T, DictionaryTemplate, &mut Window, &mut Context<T>) + Copy + 'static,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let p = palette(cx);
    let templates = [
        (
            DictionaryTemplate::Standard,
            "dd-tpl-standard",
            t!("transfer.dd.tpl_standard").to_string(),
            t!("transfer.dd.tpl_standard_desc").to_string(),
        ),
        (
            DictionaryTemplate::Simple,
            "dd-tpl-simple",
            t!("transfer.dd.tpl_simple").to_string(),
            t!("transfer.dd.tpl_simple_desc").to_string(),
        ),
        (
            DictionaryTemplate::Modern,
            "dd-tpl-modern",
            t!("transfer.dd.tpl_modern").to_string(),
            t!("transfer.dd.tpl_modern_desc").to_string(),
        ),
        (
            DictionaryTemplate::Detailed,
            "dd-tpl-detailed",
            t!("transfer.dd.tpl_detailed").to_string(),
            t!("transfer.dd.tpl_detailed_desc").to_string(),
        ),
    ];

    v_flex()
        .size_full()
        .p(tokens::form::MARGIN.rems())
        .items_center()
        .justify_center()
        .child(
            h_flex()
                .flex_wrap()
                .justify_center()
                .gap(tokens::form::MARGIN.rems())
                .children(templates.into_iter().map(|(tpl, id, name, desc)| {
                    let active = cfg.template == tpl;
                    v_flex()
                        .id(id)
                        .test_support()
                        .w(tokens::dictionary::TEMPLATE_CARD_WIDTH.rems())
                        .h(tokens::dictionary::TEMPLATE_CARD_HEIGHT.rems())
                        .p_2()
                        .gap_2()
                        .rounded_md()
                        .border_2()
                        .border_color(if active { p.accent } else { p.separator })
                        .bg(if active { p.row_selected } else { p.control_bg })
                        .cursor_pointer()
                        .hover(|s| if active { s } else { s.bg(p.fill_tertiary) })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_select(this, tpl, window, cx);
                        }))
                        .child(render_template_thumbnail(tpl, cx))
                        .child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(tokens::font::SIZE_BODY.rems())
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(p.label)
                                        .child(name),
                                )
                                .when(active, |r| {
                                    r.child(lucide("check").xsmall().text_color(p.accent))
                                }),
                        )
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(desc),
                        )
                })),
        )
}
