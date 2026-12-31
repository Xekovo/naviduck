//! Data dictionary configuration editor and HTML generator dialog
//! (`ModelWorkspaceDataDictionaryDesignViewController`, `F-MDL-010`, 70-models-er.md §12).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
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
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};
use naviduck_session::DriverRegistry;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, heading, truncated};
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::{PaperOrientation, PaperSize};
use rust_i18n::t;
use uuid::Uuid;

use crate::document::model::{Model, ModelKind};
use crate::workspace_store::{WorkspaceStore, WorkspaceStoreEvent};

use super::config::{
    CoverBackgroundMode, DataDictionaryConfig, DictFontStyle, DictionaryTemplate,
    EmbeddedImageConfig, config_from_doc, write_config_to_doc,
};
use super::render::{
    DictionaryGenerateOptions, DictionaryGenerateResult, default_dictionary_filename,
    generate_dictionary_file,
};

const MAX_EMBEDDED_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const FONT_FAMILIES: [&str; 3] = ["sans-serif", "serif", "mono"];
const PAPER_SIZES: [PaperSize; 5] = [
    PaperSize::A4,
    PaperSize::Letter,
    PaperSize::A3,
    PaperSize::A5,
    PaperSize::Custom,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum DictionaryTab {
    Template,
    Cover,
    Toc,
    HeaderFooter,
    Body,
    Paper,
}

#[derive(Clone)]
struct SelectableObject {
    id: Uuid,
    name: String,
    kind_label: String,
}

pub struct DictionaryEditorView {
    pub store: Entity<WorkspaceStore>,
    pub dictionary_id: Uuid,
    active_tab: DictionaryTab,
    model_ids: Vec<Uuid>,
    model_select: Entity<SelectState<Vec<SharedString>>>,

    cover_header_input: Entity<InputState>,
    cover_title_input: Entity<InputState>,
    cover_subtitle_input: Entity<InputState>,
    cover_notes_input: Entity<InputState>,
    cover_footer_input: Entity<InputState>,

    left_footer_input: Entity<InputState>,
    intro_input: Entity<InputState>,
    object_search_input: Entity<InputState>,

    title_size_input: Entity<InputState>,
    subtitle_size_input: Entity<InputState>,
    footer_size_input: Entity<InputState>,
    heading_size_input: Entity<InputState>,
    body_size_input: Entity<InputState>,

    paper_width_input: Entity<InputState>,
    paper_height_input: Entity<InputState>,
    margin_top_input: Entity<InputState>,
    margin_bottom_input: Entity<InputState>,
    margin_left_input: Entity<InputState>,
    margin_right_input: Entity<InputState>,

    object_search: String,
    suppress_sync: bool,
    last_revision: u64,
    _subs: Vec<Subscription>,
}

type FontMutator = fn(&mut DataDictionaryConfig, Box<dyn FnOnce(&mut DictFontStyle)>) -> bool;
type SectionToggle = (
    &'static str,
    String,
    bool,
    fn(&mut DataDictionaryConfig, bool),
);

impl DictionaryEditorView {
    pub fn new(
        store: Entity<WorkspaceStore>,
        dictionary_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let doc = store.read(cx).doc.clone();
        let cfg = doc
            .dictionary(dictionary_id)
            .map(config_from_doc)
            .unwrap_or_default();

        let model_ids: Vec<Uuid> = doc.models.iter().map(|m| m.id).collect();
        let model_labels: Vec<SharedString> =
            doc.models.iter().map(|m| m.name.clone().into()).collect();
        let sel_model_idx = cfg
            .model_id
            .and_then(|id| model_ids.iter().position(|m| *m == id))
            .or_else(|| (!model_ids.is_empty()).then_some(0));
        let model_select = cx.new(|cx| {
            SelectState::new(
                model_labels,
                sel_model_idx.map(|r| IndexPath::default().row(r)),
                window,
                cx,
            )
        });

        let mk_input = |val: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(val))
        };

        let cover_header_input = mk_input(cfg.cover.cover_header.clone(), window, cx);
        let cover_title_input = mk_input(cfg.cover.cover_title.clone(), window, cx);
        let cover_subtitle_input = mk_input(cfg.cover.cover_subtitle.clone(), window, cx);
        let cover_notes_input = mk_input(cfg.cover.cover_notes.clone(), window, cx);
        let cover_footer_input = mk_input(cfg.cover.cover_footer.clone(), window, cx);
        let left_footer_input = mk_input(cfg.header_footer.left_footer_text.clone(), window, cx);
        let intro_input = mk_input(cfg.body.introduction_text.clone(), window, cx);
        let object_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("er.workspace.search_placeholder").to_string())
        });

        let title_size_input = mk_input(
            format!("{}", cfg.header_footer.title_font.size_pt),
            window,
            cx,
        );
        let subtitle_size_input = mk_input(
            format!("{}", cfg.header_footer.subtitle_font.size_pt),
            window,
            cx,
        );
        let footer_size_input = mk_input(
            format!("{}", cfg.header_footer.footer_font.size_pt),
            window,
            cx,
        );
        let heading_size_input = mk_input(format!("{}", cfg.body.heading_font.size_pt), window, cx);
        let body_size_input = mk_input(format!("{}", cfg.body.body_font.size_pt), window, cx);

        let paper_width_input = mk_input(format!("{}", cfg.paper.custom_width_pt), window, cx);
        let paper_height_input = mk_input(format!("{}", cfg.paper.custom_height_pt), window, cx);
        let margin_top_input = mk_input(format!("{}", cfg.paper.margin_top_mm), window, cx);
        let margin_bottom_input = mk_input(format!("{}", cfg.paper.margin_bottom_mm), window, cx);
        let margin_left_input = mk_input(format!("{}", cfg.paper.margin_left_mm), window, cx);
        let margin_right_input = mk_input(format!("{}", cfg.paper.margin_right_mm), window, cx);

        let mut subs = Vec::new();
        subs.push(
            cx.subscribe(&model_select, |this, state, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && let Some(&mid) = this.model_ids.get(ix.row)
                {
                    this.mutate_config(cx, |cfg| {
                        if cfg.model_id == Some(mid) {
                            return false;
                        }
                        cfg.model_id = Some(mid);
                        true
                    });
                }
            }),
        );

        let mut bind_text =
            |input: &Entity<InputState>,
             subs: &mut Vec<Subscription>,
             apply: fn(&mut DataDictionaryConfig, String) -> bool| {
                subs.push(
                    cx.subscribe_in(input, window, move |this, state, ev, _, cx| {
                        if this.suppress_sync {
                            return;
                        }
                        if let InputEvent::Change = ev {
                            let val = state.read(cx).value().to_string();
                            this.mutate_config(cx, move |cfg| apply(cfg, val));
                        }
                    }),
                );
            };
        bind_text(&cover_header_input, &mut subs, |c, v| {
            if c.cover.cover_header == v {
                return false;
            }
            c.cover.cover_header = v;
            true
        });
        bind_text(&cover_title_input, &mut subs, |c, v| {
            if c.cover.cover_title == v {
                return false;
            }
            c.cover.cover_title = v;
            true
        });
        bind_text(&cover_subtitle_input, &mut subs, |c, v| {
            if c.cover.cover_subtitle == v {
                return false;
            }
            c.cover.cover_subtitle = v;
            true
        });
        bind_text(&cover_notes_input, &mut subs, |c, v| {
            if c.cover.cover_notes == v {
                return false;
            }
            c.cover.cover_notes = v;
            true
        });
        bind_text(&cover_footer_input, &mut subs, |c, v| {
            if c.cover.cover_footer == v {
                return false;
            }
            c.cover.cover_footer = v;
            true
        });
        bind_text(&left_footer_input, &mut subs, |c, v| {
            if c.header_footer.left_footer_text == v {
                return false;
            }
            c.header_footer.left_footer_text = v;
            true
        });
        bind_text(&intro_input, &mut subs, |c, v| {
            if c.body.introduction_text == v {
                return false;
            }
            c.body.introduction_text = v;
            true
        });

        subs.push(
            cx.subscribe_in(&object_search_input, window, |this, state, ev, _, cx| {
                if let InputEvent::Change = ev {
                    this.object_search = state.read(cx).value().to_string();
                    cx.notify();
                }
            }),
        );

        let mut bind_num =
            |input: &Entity<InputState>,
             subs: &mut Vec<Subscription>,
             apply: fn(&mut DataDictionaryConfig, f32) -> bool| {
                subs.push(
                    cx.subscribe_in(input, window, move |this, state, ev, _, cx| {
                        if this.suppress_sync {
                            return;
                        }
                        if matches!(
                            ev,
                            InputEvent::Blur | InputEvent::PressEnter { .. } | InputEvent::Change
                        ) && let Ok(num) = state.read(cx).value().trim().parse::<f32>()
                            && num.is_finite()
                        {
                            this.mutate_config(cx, move |cfg| apply(cfg, num));
                        }
                    }),
                );
            };
        bind_num(&title_size_input, &mut subs, |c, n| {
            let clamped = n.clamp(8.0, 72.0);
            if (c.header_footer.title_font.size_pt - clamped).abs() < 0.01 {
                return false;
            }
            c.header_footer.title_font.size_pt = clamped;
            true
        });
        bind_num(&subtitle_size_input, &mut subs, |c, n| {
            let clamped = n.clamp(8.0, 48.0);
            if (c.header_footer.subtitle_font.size_pt - clamped).abs() < 0.01 {
                return false;
            }
            c.header_footer.subtitle_font.size_pt = clamped;
            true
        });
        bind_num(&footer_size_input, &mut subs, |c, n| {
            let clamped = n.clamp(6.0, 24.0);
            if (c.header_footer.footer_font.size_pt - clamped).abs() < 0.01 {
                return false;
            }
            c.header_footer.footer_font.size_pt = clamped;
            true
        });
        bind_num(&heading_size_input, &mut subs, |c, n| {
            let clamped = n.clamp(9.0, 36.0);
            if (c.body.heading_font.size_pt - clamped).abs() < 0.01 {
                return false;
            }
            c.body.heading_font.size_pt = clamped;
            true
        });
        bind_num(&body_size_input, &mut subs, |c, n| {
            let clamped = n.clamp(7.0, 24.0);
            if (c.body.body_font.size_pt - clamped).abs() < 0.01 {
                return false;
            }
            c.body.body_font.size_pt = clamped;
            true
        });
        bind_num(&paper_width_input, &mut subs, |c, n| {
            let clamped = n.clamp(100.0, 4000.0);
            if (c.paper.custom_width_pt - clamped).abs() < 0.01 {
                return false;
            }
            c.paper.custom_width_pt = clamped;
            true
        });
        bind_num(&paper_height_input, &mut subs, |c, n| {
            let clamped = n.clamp(100.0, 4000.0);
            if (c.paper.custom_height_pt - clamped).abs() < 0.01 {
                return false;
            }
            c.paper.custom_height_pt = clamped;
            true
        });
        bind_num(&margin_top_input, &mut subs, |c, n| {
            let clamped = n.clamp(0.0, 100.0);
            if (c.paper.margin_top_mm - clamped).abs() < 0.01 {
                return false;
            }
            c.paper.margin_top_mm = clamped;
            true
        });
        bind_num(&margin_bottom_input, &mut subs, |c, n| {
            let clamped = n.clamp(0.0, 100.0);
            if (c.paper.margin_bottom_mm - clamped).abs() < 0.01 {
                return false;
            }
            c.paper.margin_bottom_mm = clamped;
            true
        });
        bind_num(&margin_left_input, &mut subs, |c, n| {
            let clamped = n.clamp(0.0, 100.0);
            if (c.paper.margin_left_mm - clamped).abs() < 0.01 {
                return false;
            }
            c.paper.margin_left_mm = clamped;
            true
        });
        bind_num(&margin_right_input, &mut subs, |c, n| {
            let clamped = n.clamp(0.0, 100.0);
            if (c.paper.margin_right_mm - clamped).abs() < 0.01 {
                return false;
            }
            c.paper.margin_right_mm = clamped;
            true
        });

        let rev = store.read(cx).revision;
        subs.push(cx.subscribe_in(
            &store,
            window,
            |this, _, ev: &WorkspaceStoreEvent, window, cx| {
                if let WorkspaceStoreEvent::Changed = ev {
                    this.sync_from_store(window, cx);
                    cx.notify();
                }
            },
        ));

        Self {
            store,
            dictionary_id,
            active_tab: DictionaryTab::Template,
            model_ids,
            model_select,
            cover_header_input,
            cover_title_input,
            cover_subtitle_input,
            cover_notes_input,
            cover_footer_input,
            left_footer_input,
            intro_input,
            object_search_input,
            title_size_input,
            subtitle_size_input,
            footer_size_input,
            heading_size_input,
            body_size_input,
            paper_width_input,
            paper_height_input,
            margin_top_input,
            margin_bottom_input,
            margin_left_input,
            margin_right_input,
            object_search: String::new(),
            suppress_sync: false,
            last_revision: rev,
            _subs: subs,
        }
    }

    fn current_config(&self, cx: &App) -> DataDictionaryConfig {
        self.store
            .read(cx)
            .doc
            .dictionary(self.dictionary_id)
            .map(config_from_doc)
            .unwrap_or_default()
    }

    fn mutate_config(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DataDictionaryConfig) -> bool,
    ) {
        let dict_id = self.dictionary_id;
        let mut f = Some(f);
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let Some(dict) = doc.dictionaries.iter_mut().find(|d| d.id == dict_id) else {
                    return false;
                };
                let mut cfg = config_from_doc(dict);
                let changed = f.take().is_some_and(|op| op(&mut cfg));
                if changed {
                    write_config_to_doc(&cfg, dict);
                }
                changed
            });
        });
    }

    fn sync_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rev = self.store.read(cx).revision;
        if rev == self.last_revision {
            return;
        }
        self.last_revision = rev;
        let doc = self.store.read(cx).doc.clone();
        self.model_ids = doc.models.iter().map(|m| m.id).collect();
        let cfg = doc
            .dictionary(self.dictionary_id)
            .map(config_from_doc)
            .unwrap_or_default();
        let sel_idx = cfg
            .model_id
            .and_then(|id| self.model_ids.iter().position(|m| *m == id))
            .or_else(|| (!self.model_ids.is_empty()).then_some(0));
        let labels: Vec<SharedString> = doc.models.iter().map(|m| m.name.clone().into()).collect();
        self.model_select.update(cx, |s, cx| {
            s.set_items(labels, window, cx);
            s.set_selected_index(sel_idx.map(|r| IndexPath::default().row(r)), window, cx);
        });
    }

    fn pick_embedded_image(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        apply: fn(&mut DataDictionaryConfig, EmbeddedImageConfig) -> bool,
    ) {
        let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("er.dictionary.choose_image").to_string().into()),
        });
        cx.spawn_in(window, async move |this, cx| {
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
                    window.push_notification(t!("er.diagram.image_too_large").to_string(), cx);
                });
                return;
            }
            let Some(mime) = detect_image_mime(&path, &bytes) else {
                let _ = cx.update(|window, cx| {
                    window.push_notification(t!("er.diagram.image_invalid").to_string(), cx);
                });
                return;
            };
            let img = EmbeddedImageConfig {
                mime: mime.to_string(),
                data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            };
            let _ = this.update(cx, |this, cx| {
                this.mutate_config(cx, move |cfg| apply(cfg, img));
            });
        })
        .detach();
    }

    pub fn open_generate_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let dict_id = self.dictionary_id;
        let dialog_view = cx.new(|cx| GenerateDictionaryDialog::new(store, dict_id, window, cx));
        let view_for_dlg = dialog_view.clone();
        window.open_dialog(cx, move |dialog, window, _| {
            dialog
                .w(tokens::dictionary::DIALOG_WIDTH.to_pixels(window.rem_size()))
                .title(t!("er.dictionary.generate_dialog_title").to_string())
                .close_button(true)
                .keyboard(true)
                .child(view_for_dlg.clone())
        });
    }

    fn selected_model<'a>(
        &self,
        doc: &'a crate::document::WorkspaceDoc,
        cfg: &DataDictionaryConfig,
    ) -> Option<&'a Model> {
        cfg.model_id
            .and_then(|id| doc.model(id))
            .or_else(|| doc.models.first())
    }

    fn render_template_tab(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let templates = [
            (
                DictionaryTemplate::Standard,
                "er-dict-tpl-standard",
                t!("er.dictionary.tpl_standard").to_string(),
                t!("er.dictionary.tpl_standard_desc").to_string(),
                p.accent,
            ),
            (
                DictionaryTemplate::Simple,
                "er-dict-tpl-simple",
                t!("er.dictionary.tpl_simple").to_string(),
                t!("er.dictionary.tpl_simple_desc").to_string(),
                p.label_secondary,
            ),
            (
                DictionaryTemplate::Modern,
                "er-dict-tpl-modern",
                t!("er.dictionary.tpl_modern").to_string(),
                t!("er.dictionary.tpl_modern_desc").to_string(),
                p.icon_teal,
            ),
            (
                DictionaryTemplate::Detailed,
                "er-dict-tpl-detailed",
                t!("er.dictionary.tpl_detailed").to_string(),
                t!("er.dictionary.tpl_detailed_desc").to_string(),
                p.icon_purple,
            ),
        ];

        v_flex()
            .gap_3()
            .child(heading(t!("er.dictionary.choose_template").to_string()))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .children(templates.into_iter().map(|(tpl, id, name, desc, bar_col)| {
                        let active = cfg.template == tpl;
                        v_flex()
                            .id(id)
                            .test_support()
                            .w(tokens::dictionary::TEMPLATE_CARD_WIDTH.rems())
                            .h(tokens::dictionary::TEMPLATE_CARD_HEIGHT.rems())
                            .p_2()
                            .gap_2()
                            .rounded_md()
                            .border_1()
                            .border_color(if active { p.accent } else { p.separator })
                            .bg(if active { p.row_selected } else { p.control_bg })
                            .cursor_pointer()
                            .hover(|s| if active { s } else { s.bg(p.fill) })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.mutate_config(cx, |c| {
                                    c.apply_template_presets(tpl);
                                    true
                                });
                                this.sync_inputs_to_config(window, cx);
                            }))
                            .child(
                                v_flex()
                                    .h(tokens::dictionary::PREVIEW_HEIGHT.rems())
                                    .w_full()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(p.separator)
                                    .bg(p.window_bg)
                                    .p_2()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .h(tokens::Pt(6.).rems())
                                            .w_full()
                                            .rounded_sm()
                                            .bg(bar_col),
                                    )
                                    .child(
                                        div()
                                            .h(tokens::Pt(8.).rems())
                                            .w_3_4()
                                            .rounded_sm()
                                            .bg(p.fill),
                                    )
                                    .child(
                                        div()
                                            .h(tokens::Pt(5.).rems())
                                            .w_1_2()
                                            .rounded_sm()
                                            .bg(p.fill_tertiary),
                                    )
                                    .child(
                                        v_flex()
                                            .mt_1()
                                            .gap_1()
                                            .p_1()
                                            .border_1()
                                            .border_color(p.separator)
                                            .child(
                                                div()
                                                    .h(tokens::Pt(6.).rems())
                                                    .w_full()
                                                    .bg(p.row_alt),
                                            )
                                            .child(
                                                div()
                                                    .h(tokens::Pt(5.).rems())
                                                    .w_full()
                                                    .bg(p.fill_tertiary),
                                            )
                                            .child(
                                                div()
                                                    .h(tokens::Pt(5.).rems())
                                                    .w_full()
                                                    .bg(p.row_alt),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_BODY.rems())
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.label)
                                    .child(name),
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

    fn sync_inputs_to_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = self.current_config(cx);
        self.suppress_sync = true;
        self.title_size_input.update(cx, |s, cx| {
            s.set_value(
                format!("{}", cfg.header_footer.title_font.size_pt),
                window,
                cx,
            );
        });
        self.subtitle_size_input.update(cx, |s, cx| {
            s.set_value(
                format!("{}", cfg.header_footer.subtitle_font.size_pt),
                window,
                cx,
            );
        });
        self.footer_size_input.update(cx, |s, cx| {
            s.set_value(
                format!("{}", cfg.header_footer.footer_font.size_pt),
                window,
                cx,
            );
        });
        self.heading_size_input.update(cx, |s, cx| {
            s.set_value(format!("{}", cfg.body.heading_font.size_pt), window, cx);
        });
        self.body_size_input.update(cx, |s, cx| {
            s.set_value(format!("{}", cfg.body.body_font.size_pt), window, cx);
        });
        self.suppress_sync = false;
    }

    fn render_cover_tab(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let bg_modes = [
            (
                CoverBackgroundMode::Default,
                t!("er.dictionary.bg_default").to_string(),
            ),
            (
                CoverBackgroundMode::Custom,
                t!("er.dictionary.bg_custom").to_string(),
            ),
            (
                CoverBackgroundMode::None,
                t!("er.dictionary.bg_none").to_string(),
            ),
        ];
        let bg_ix = bg_modes
            .iter()
            .position(|(m, _)| *m == cfg.cover.background_mode);

        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("er-dict-cover-include")
                    .label(t!("er.dictionary.include_cover").to_string())
                    .checked(cfg.cover.include_cover)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        this.mutate_config(cx, |c| {
                            c.cover.include_cover = on;
                            true
                        });
                    })),
            )
            .child(FormRow::new(
                t!("er.dictionary.cover_logo").to_string(),
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("er-dict-cover-logo-pick")
                            .small()
                            .outline()
                            .label(t!("er.dictionary.choose_image").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_embedded_image(window, cx, |c, img| {
                                    c.cover.header_logo = Some(img);
                                    true
                                });
                            })),
                    )
                    .when(cfg.cover.header_logo.is_some(), |row| {
                        row.child(
                            Button::new("er-dict-cover-logo-clear")
                                .small()
                                .ghost()
                                .label(t!("er.dictionary.clear").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mutate_config(cx, |c| {
                                        c.cover.header_logo = None;
                                        true
                                    });
                                })),
                        )
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("er.dictionary.image_attached").to_string()),
                        )
                    }),
            ))
            .child(FormRow::new(
                t!("er.dictionary.cover_header").to_string(),
                Input::new(&self.cover_header_input).small().w_full(),
            ))
            .child(FormRow::new(
                t!("er.dictionary.cover_title").to_string(),
                Input::new(&self.cover_title_input).small().w_full(),
            ))
            .child(FormRow::new(
                t!("er.dictionary.cover_subtitle").to_string(),
                Input::new(&self.cover_subtitle_input).small().w_full(),
            ))
            .child(FormRow::new(
                t!("er.dictionary.cover_notes").to_string(),
                Input::new(&self.cover_notes_input).small().w_full(),
            ))
            .child(FormRow::new(
                t!("er.dictionary.cover_footer").to_string(),
                Input::new(&self.cover_footer_input).small().w_full(),
            ))
            .child(FormRow::new(
                t!("er.dictionary.cover_background").to_string(),
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        RadioGroup::horizontal("er-dict-cover-bg-mode")
                            .selected_index(bg_ix)
                            .children(bg_modes.iter().enumerate().map(|(ix, (_, lbl))| {
                                Radio::new(("er-dict-cover-bg", ix)).label(lbl.clone())
                            }))
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                let mode = match *ix {
                                    1 => CoverBackgroundMode::Custom,
                                    2 => CoverBackgroundMode::None,
                                    _ => CoverBackgroundMode::Default,
                                };
                                this.mutate_config(cx, |c| {
                                    c.cover.background_mode = mode;
                                    true
                                });
                            })),
                    )
                    .when(
                        cfg.cover.background_mode == CoverBackgroundMode::Custom,
                        |row| {
                            row.child(
                                Button::new("er-dict-cover-bg-pick")
                                    .small()
                                    .outline()
                                    .label(t!("er.dictionary.choose_image").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_embedded_image(window, cx, |c, img| {
                                            c.cover.background_image = Some(img);
                                            true
                                        });
                                    })),
                            )
                        },
                    ),
            ))
    }

    fn render_toc_tab(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("er-dict-toc-include")
                    .label(t!("er.dictionary.include_toc").to_string())
                    .checked(cfg.include_toc)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        this.mutate_config(cx, |c| {
                            c.include_toc = on;
                            true
                        });
                    })),
            )
            .child(
                div()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(p.label_secondary)
                    .child(t!("er.dictionary.toc_hint").to_string()),
            )
    }

    fn render_font_row(
        &self,
        id: &'static str,
        label: String,
        style: &DictFontStyle,
        size_input: &Entity<InputState>,
        mutate_style: FontMutator,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        FormRow::new(
            label,
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .children(FONT_FAMILIES.into_iter().enumerate().map(|(ix, fam)| {
                    let active = style.family == fam;
                    Button::new((id, ix))
                        .xsmall()
                        .map(|b| if active { b.primary() } else { b.outline() })
                        .label(fam)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mutate_config(cx, |c| {
                                mutate_style(c, Box::new(move |s| s.family = fam.to_string()))
                            });
                        }))
                }))
                .child(
                    div()
                        .w(tokens::Pt(60.).rems())
                        .child(Input::new(size_input).xsmall()),
                )
                .child(
                    Button::new((id, 10usize))
                        .xsmall()
                        .map(|b| if style.bold { b.primary() } else { b.outline() })
                        .label("B")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mutate_config(cx, |c| {
                                mutate_style(c, Box::new(|s| s.bold = !s.bold))
                            });
                        })),
                )
                .child(
                    Button::new((id, 11usize))
                        .xsmall()
                        .map(|b| {
                            if style.italic {
                                b.primary()
                            } else {
                                b.outline()
                            }
                        })
                        .label("I")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mutate_config(cx, |c| {
                                mutate_style(c, Box::new(|s| s.italic = !s.italic))
                            });
                        })),
                ),
        )
    }

    fn render_header_footer_tab(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("er-dict-hf-breadcrumb")
                    .label(t!("er.dictionary.include_breadcrumb").to_string())
                    .checked(cfg.header_footer.include_breadcrumb_header)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        this.mutate_config(cx, |c| {
                            c.header_footer.include_breadcrumb_header = on;
                            true
                        });
                    })),
            )
            .child(self.render_font_row(
                "er-dict-title-font",
                t!("er.dictionary.title_font").to_string(),
                &cfg.header_footer.title_font,
                &self.title_size_input,
                |c, f| {
                    f(&mut c.header_footer.title_font);
                    true
                },
                cx,
            ))
            .child(self.render_font_row(
                "er-dict-subtitle-font",
                t!("er.dictionary.subtitle_font").to_string(),
                &cfg.header_footer.subtitle_font,
                &self.subtitle_size_input,
                |c, f| {
                    f(&mut c.header_footer.subtitle_font);
                    true
                },
                cx,
            ))
            .child(
                Checkbox::new("er-dict-hf-left-footer")
                    .label(t!("er.dictionary.include_left_footer").to_string())
                    .checked(cfg.header_footer.include_left_footer)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        this.mutate_config(cx, |c| {
                            c.header_footer.include_left_footer = on;
                            true
                        });
                    })),
            )
            .child(FormRow::new(
                t!("er.dictionary.left_footer_text").to_string(),
                Input::new(&self.left_footer_input)
                    .small()
                    .disabled(!cfg.header_footer.include_left_footer)
                    .w_full(),
            ))
            .child(
                Checkbox::new("er-dict-hf-page-num")
                    .label(t!("er.dictionary.include_page_number").to_string())
                    .checked(cfg.header_footer.include_page_number_right_footer)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        this.mutate_config(cx, |c| {
                            c.header_footer.include_page_number_right_footer = on;
                            true
                        });
                    })),
            )
            .child(self.render_font_row(
                "er-dict-footer-font",
                t!("er.dictionary.footer_font").to_string(),
                &cfg.header_footer.footer_font,
                &self.footer_size_input,
                |c, f| {
                    f(&mut c.header_footer.footer_font);
                    true
                },
                cx,
            ))
    }

    fn render_body_tab(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let doc = self.store.read(cx).doc.clone();
        let model_objects = self
            .selected_model(&doc, cfg)
            .map(collect_model_objects)
            .unwrap_or_default();
        let filtered_objects: Vec<SelectableObject> = model_objects
            .iter()
            .filter(|o| {
                self.object_search.trim().is_empty()
                    || o.name
                        .to_ascii_lowercase()
                        .contains(&self.object_search.trim().to_ascii_lowercase())
            })
            .cloned()
            .collect();
        let selected_set = cfg.body.selected_set();

        let sections: [SectionToggle; 8] = [
            (
                "er-dict-sec-schema",
                t!("er.dictionary.sec_database_schema").to_string(),
                cfg.body.show_database_schema,
                |c, v| c.body.show_database_schema = v,
            ),
            (
                "er-dict-sec-comments",
                t!("er.dictionary.sec_table_comments").to_string(),
                cfg.body.show_table_comments,
                |c, v| c.body.show_table_comments = v,
            ),
            (
                "er-dict-sec-columns",
                t!("er.dictionary.sec_columns").to_string(),
                cfg.body.show_columns,
                |c, v| c.body.show_columns = v,
            ),
            (
                "er-dict-sec-indexes",
                t!("er.dictionary.sec_indexes").to_string(),
                cfg.body.show_indexes,
                |c, v| c.body.show_indexes = v,
            ),
            (
                "er-dict-sec-fks",
                t!("er.dictionary.sec_foreign_keys").to_string(),
                cfg.body.show_foreign_keys,
                |c, v| c.body.show_foreign_keys = v,
            ),
            (
                "er-dict-sec-checks",
                t!("er.dictionary.sec_checks").to_string(),
                cfg.body.show_checks,
                |c, v| c.body.show_checks = v,
            ),
            (
                "er-dict-sec-views",
                t!("er.dictionary.sec_views").to_string(),
                cfg.body.show_views,
                |c, v| c.body.show_views = v,
            ),
            (
                "er-dict-sec-routines",
                t!("er.dictionary.sec_routines").to_string(),
                cfg.body.show_routines,
                |c, v| c.body.show_routines = v,
            ),
        ];

        let all_ids: Vec<Uuid> = model_objects.iter().map(|o| o.id).collect();

        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(
                Checkbox::new("er-dict-body-intro")
                    .label(t!("er.dictionary.include_intro").to_string())
                    .checked(cfg.body.include_introduction)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        this.mutate_config(cx, |c| {
                            c.body.include_introduction = on;
                            true
                        });
                    })),
            )
            .child(FormRow::new(
                t!("er.dictionary.intro_text").to_string(),
                Input::new(&self.intro_input)
                    .small()
                    .disabled(!cfg.body.include_introduction)
                    .w_full(),
            ))
            .child(heading(t!("er.dictionary.content_sections").to_string()))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .children(sections.into_iter().map(|(id, lbl, checked, setter)| {
                        Checkbox::new(id)
                            .label(lbl)
                            .checked(checked)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                let on = *on;
                                this.mutate_config(cx, |c| {
                                    setter(c, on);
                                    true
                                });
                            }))
                    })),
            )
            .child(self.render_font_row(
                "er-dict-heading-font",
                t!("er.dictionary.heading_font").to_string(),
                &cfg.body.heading_font,
                &self.heading_size_input,
                |c, f| {
                    f(&mut c.body.heading_font);
                    true
                },
                cx,
            ))
            .child(self.render_font_row(
                "er-dict-body-font",
                t!("er.dictionary.body_font").to_string(),
                &cfg.body.body_font,
                &self.body_size_input,
                |c, f| {
                    f(&mut c.body.body_font);
                    true
                },
                cx,
            ))
            .child(heading(t!("er.dictionary.object_scope").to_string()))
            .child(
                RadioGroup::horizontal("er-dict-scope-mode")
                    .selected_index(Some(if cfg.body.all_objects { 0 } else { 1 }))
                    .child(
                        Radio::new("er-dict-scope-all")
                            .label(t!("er.dictionary.scope_all").to_string()),
                    )
                    .child(
                        Radio::new("er-dict-scope-subset")
                            .label(t!("er.dictionary.scope_subset").to_string()),
                    )
                    .on_click(cx.listener(move |this, ix: &usize, _, cx| {
                        let all = *ix == 0;
                        let ids = all_ids.clone();
                        this.mutate_config(cx, |c| {
                            c.body.all_objects = all;
                            if !all && c.body.selected_object_ids.is_empty() {
                                c.body.selected_object_ids = ids;
                            }
                            true
                        });
                    })),
            )
            .when(!cfg.body.all_objects, |col| {
                let all_ids_for_btn: Vec<Uuid> = model_objects.iter().map(|o| o.id).collect();
                col.child(
                    v_flex()
                        .gap_1p5()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.separator)
                        .bg(p.control_bg)
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.object_search_input).small()),
                                )
                                .child(
                                    Button::new("er-dict-obj-select-all")
                                        .xsmall()
                                        .outline()
                                        .label(t!("er.dictionary.select_all").to_string())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let ids = all_ids_for_btn.clone();
                                            this.mutate_config(cx, |c| {
                                                c.body.selected_object_ids = ids;
                                                true
                                            });
                                        })),
                                )
                                .child(
                                    Button::new("er-dict-obj-deselect-all")
                                        .xsmall()
                                        .outline()
                                        .label(t!("er.dictionary.deselect_all").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mutate_config(cx, |c| {
                                                c.body.selected_object_ids.clear();
                                                true
                                            });
                                        })),
                                ),
                        )
                        .child(
                            v_flex()
                                .id("er-dict-obj-list")
                                .h(tokens::dictionary::OBJECT_LIST_HEIGHT.rems())
                                .overflow_y_scrollbar()
                                .gap_1()
                                .children(filtered_objects.into_iter().enumerate().map(
                                    |(ix, obj)| {
                                        let oid = obj.id;
                                        let checked = selected_set.contains(&oid);
                                        h_flex()
                                            .px_1()
                                            .gap_2()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                Checkbox::new(("er-dict-obj-chk", ix))
                                                    .label(obj.name)
                                                    .checked(checked)
                                                    .on_click(cx.listener(
                                                        move |this, on: &bool, _, cx| {
                                                            let on = *on;
                                                            this.mutate_config(cx, |c| {
                                                                if on {
                                                                    if !c
                                                                        .body
                                                                        .selected_object_ids
                                                                        .contains(&oid)
                                                                    {
                                                                        c.body
                                                                            .selected_object_ids
                                                                            .push(oid);
                                                                    }
                                                                } else {
                                                                    c.body
                                                                        .selected_object_ids
                                                                        .retain(|id| *id != oid);
                                                                }
                                                                true
                                                            });
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                                    .text_color(p.label_secondary)
                                                    .child(obj.kind_label),
                                            )
                                    },
                                )),
                        ),
                )
            })
    }

    fn render_paper_tab(
        &self,
        cfg: &DataDictionaryConfig,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let size_labels = [
            (PaperSize::A4, "A4"),
            (PaperSize::Letter, "Letter"),
            (PaperSize::A3, "A3"),
            (PaperSize::A5, "A5"),
            (PaperSize::Custom, "Custom"),
        ];
        v_flex()
            .gap(tokens::form::ROW_GAP.rems())
            .child(FormRow::new(
                t!("er.diagram.prop_paper").to_string(),
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .children(size_labels.into_iter().enumerate().map(|(ix, (sz, lbl))| {
                        let active = cfg.paper.size == sz;
                        Button::new(("er-dict-paper-sz", ix))
                            .xsmall()
                            .map(|b| if active { b.primary() } else { b.outline() })
                            .label(lbl)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mutate_config(cx, |c| {
                                    c.paper.size = PAPER_SIZES[ix];
                                    true
                                });
                            }))
                    })),
            ))
            .child(FormRow::new(
                t!("er.diagram.prop_orientation").to_string(),
                RadioGroup::horizontal("er-dict-paper-orient")
                    .selected_index(Some(
                        if cfg.paper.orientation == PaperOrientation::Portrait {
                            0
                        } else {
                            1
                        },
                    ))
                    .child(
                        Radio::new("er-dict-orient-p").label(t!("er.diagram.portrait").to_string()),
                    )
                    .child(
                        Radio::new("er-dict-orient-l")
                            .label(t!("er.diagram.landscape").to_string()),
                    )
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        let orient = if *ix == 0 {
                            PaperOrientation::Portrait
                        } else {
                            PaperOrientation::Landscape
                        };
                        this.mutate_config(cx, |c| {
                            c.paper.orientation = orient;
                            true
                        });
                    })),
            ))
            .when(cfg.paper.size == PaperSize::Custom, |col| {
                col.child(FormRow::new(
                    t!("er.dictionary.custom_size_pt").to_string(),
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
                t!("er.dictionary.margins_mm").to_string(),
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(t!("er.dictionary.margin_top").to_string())
                    .child(
                        div()
                            .w(tokens::Pt(56.).rems())
                            .child(Input::new(&self.margin_top_input).small()),
                    )
                    .child(t!("er.dictionary.margin_bottom").to_string())
                    .child(
                        div()
                            .w(tokens::Pt(56.).rems())
                            .child(Input::new(&self.margin_bottom_input).small()),
                    )
                    .child(t!("er.dictionary.margin_left").to_string())
                    .child(
                        div()
                            .w(tokens::Pt(56.).rems())
                            .child(Input::new(&self.margin_left_input).small()),
                    )
                    .child(t!("er.dictionary.margin_right").to_string())
                    .child(
                        div()
                            .w(tokens::Pt(56.).rems())
                            .child(Input::new(&self.margin_right_input).small()),
                    ),
            ))
            .child(FormRow::new(
                t!("er.dictionary.page_background").to_string(),
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("er-dict-paper-bg-pick")
                            .small()
                            .outline()
                            .label(t!("er.dictionary.choose_image").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_embedded_image(window, cx, |c, img| {
                                    c.paper.background_image = Some(img);
                                    true
                                });
                            })),
                    )
                    .when(cfg.paper.background_image.is_some(), |row| {
                        row.child(
                            Button::new("er-dict-paper-bg-clear")
                                .small()
                                .ghost()
                                .label(t!("er.dictionary.clear").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mutate_config(cx, |c| {
                                        c.paper.background_image = None;
                                        true
                                    });
                                })),
                        )
                        .child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("er.dictionary.image_attached").to_string()),
                        )
                    }),
            ))
    }
}

impl Render for DictionaryEditorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let cfg = self.current_config(cx);
        let doc = self.store.read(cx).doc.clone();
        let has_models = !doc.models.is_empty();

        let tabs = [
            (
                DictionaryTab::Template,
                t!("er.dictionary.tab_template").to_string(),
            ),
            (
                DictionaryTab::Cover,
                t!("er.dictionary.tab_cover").to_string(),
            ),
            (DictionaryTab::Toc, t!("er.dictionary.tab_toc").to_string()),
            (
                DictionaryTab::HeaderFooter,
                t!("er.dictionary.tab_header_footer").to_string(),
            ),
            (
                DictionaryTab::Body,
                t!("er.dictionary.tab_body").to_string(),
            ),
            (
                DictionaryTab::Paper,
                t!("er.dictionary.tab_paper").to_string(),
            ),
        ];
        let selected_tab_ix = tabs
            .iter()
            .position(|(tab, _)| *tab == self.active_tab)
            .unwrap_or(0);

        v_flex()
            .id("er-dictionary-editor")
            .size_full()
            .bg(p.window_bg)
            .child(
                h_flex()
                    .h(tokens::dictionary::TOPBAR_HEIGHT.rems())
                    .flex_shrink_0()
                    .px_3()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("er-dict-generate")
                                    .small()
                                    .primary()
                                    .min_w(tokens::dictionary::GENERATE_WIDTH.rems())
                                    .icon(lucide("book-open"))
                                    .disabled(!has_models)
                                    .label(t!("er.dictionary.generate_btn").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_generate_dialog(window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(t!("er.workspace.prop_model").to_string()),
                            )
                            .child(
                                div()
                                    .w(tokens::Pt(220.).rems())
                                    .child(Select::new(&self.model_select).small()),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(truncated(
                                "er-dict-tpl-summary",
                                format!(
                                    "{}: {}",
                                    t!("er.dictionary.tab_template"),
                                    match cfg.template {
                                        DictionaryTemplate::Standard =>
                                            t!("er.dictionary.tpl_standard"),
                                        DictionaryTemplate::Simple =>
                                            t!("er.dictionary.tpl_simple"),
                                        DictionaryTemplate::Modern =>
                                            t!("er.dictionary.tpl_modern"),
                                        DictionaryTemplate::Detailed =>
                                            t!("er.dictionary.tpl_detailed"),
                                    }
                                ),
                            )),
                    ),
            )
            .child(
                TabBar::new("er-dict-tabs")
                    .selected_index(selected_tab_ix)
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.active_tab = match *ix {
                            1 => DictionaryTab::Cover,
                            2 => DictionaryTab::Toc,
                            3 => DictionaryTab::HeaderFooter,
                            4 => DictionaryTab::Body,
                            5 => DictionaryTab::Paper,
                            _ => DictionaryTab::Template,
                        };
                        cx.notify();
                    }))
                    .children(tabs.into_iter().map(|(_, label)| Tab::new().label(label))),
            )
            .child(
                div()
                    .id("er-dict-body-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .p_4()
                    .child(
                        v_flex()
                            .max_w(tokens::dictionary::DESIGN_WIDTH.rems())
                            .w_full()
                            .mx_auto()
                            .gap_3()
                            .child(match self.active_tab {
                                DictionaryTab::Template => {
                                    self.render_template_tab(&cfg, cx).into_any_element()
                                }
                                DictionaryTab::Cover => {
                                    self.render_cover_tab(&cfg, cx).into_any_element()
                                }
                                DictionaryTab::Toc => {
                                    self.render_toc_tab(&cfg, cx).into_any_element()
                                }
                                DictionaryTab::HeaderFooter => {
                                    self.render_header_footer_tab(&cfg, cx).into_any_element()
                                }
                                DictionaryTab::Body => {
                                    self.render_body_tab(&cfg, cx).into_any_element()
                                }
                                DictionaryTab::Paper => {
                                    self.render_paper_tab(&cfg, cx).into_any_element()
                                }
                            }),
                    ),
            )
    }
}

#[derive(Clone, PartialEq, Eq)]
enum GenerateStep {
    Configure,
    Running,
    Success(PathBuf, usize, Vec<String>),
    Failed(String),
}

struct GenerateDictionaryDialog {
    store: Entity<WorkspaceStore>,
    dictionary_id: Uuid,
    path_input: Entity<InputState>,
    append_timestamp: bool,
    overwrite_existing: bool,
    continue_on_error: bool,
    step: GenerateStep,
    cancel: Arc<AtomicBool>,
}

impl GenerateDictionaryDialog {
    fn new(
        store: Entity<WorkspaceStore>,
        dictionary_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let default_path = naviduck_model::paths::config_dir().join(default_dictionary_filename());
        let path_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(default_path.to_string_lossy().to_string())
        });
        Self {
            store,
            dictionary_id,
            path_input,
            append_timestamp: false,
            overwrite_existing: true,
            continue_on_error: false,
            step: GenerateStep::Configure,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let suggested = default_dictionary_filename();
        let current = PathBuf::from(self.path_input.read(cx).value().to_string());
        let dir = current
            .parent()
            .filter(|p| p.exists())
            .map(PathBuf::from)
            .unwrap_or_else(naviduck_model::paths::config_dir);
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("html");
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.path_input.update(cx, |inp, cx| {
                    inp.set_value(path.to_string_lossy().to_string(), window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn start_generate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_path = self.path_input.read(cx).value().trim().to_string();
        if raw_path.is_empty() {
            self.step = GenerateStep::Failed(t!("er.dictionary.err_no_path").to_string());
            cx.notify();
            return;
        }
        let workspace = self.store.read(cx).doc.clone();
        let Some(dict) = workspace.dictionary(self.dictionary_id).cloned() else {
            self.step = GenerateStep::Failed(t!("er.dictionary.err_no_model").to_string());
            cx.notify();
            return;
        };
        let cfg = config_from_doc(&dict);
        let dialect = cfg
            .model_id
            .and_then(|id| workspace.model(id))
            .or_else(|| workspace.models.first())
            .and_then(|m| m.kind.target_driver())
            .and_then(|drv| DriverRegistry::dialect(cx, drv));

        let opts = DictionaryGenerateOptions {
            output_path: PathBuf::from(raw_path),
            append_timestamp: self.append_timestamp,
            overwrite_existing: self.overwrite_existing,
            continue_on_error: self.continue_on_error,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.step = GenerateStep::Running;
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            generate_dictionary_file(
                &workspace,
                &dict.name,
                &cfg,
                dialect.as_deref(),
                &opts,
                &cancel,
            )
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.cancel.load(Ordering::Relaxed) {
                    this.step = GenerateStep::Configure;
                    cx.notify();
                    return;
                }
                match res {
                    Ok(DictionaryGenerateResult {
                        output_path,
                        section_count,
                        warnings,
                    }) => {
                        this.step = GenerateStep::Success(output_path, section_count, warnings);
                    }
                    Err(err) => {
                        this.step = GenerateStep::Failed(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for GenerateDictionaryDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        match &self.step {
            GenerateStep::Configure => v_flex()
                .id("er-dict-gen-configure")
                .w_full()
                .gap_3()
                .child(FormRow::new(
                    t!("er.dictionary.export_to_file").to_string(),
                    h_flex()
                        .gap_2()
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.path_input).small()),
                        )
                        .child(
                            Button::new("er-dict-gen-browse")
                                .small()
                                .outline()
                                .label("…")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.browse(window, cx)),
                                ),
                        ),
                ))
                .child(
                    Checkbox::new("er-dict-gen-timestamp")
                        .label(t!("er.dictionary.append_timestamp").to_string())
                        .checked(self.append_timestamp)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.append_timestamp = *on;
                            cx.notify();
                        })),
                )
                .child(
                    Checkbox::new("er-dict-gen-overwrite")
                        .label(t!("er.dictionary.overwrite_existing").to_string())
                        .checked(self.overwrite_existing)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.overwrite_existing = *on;
                            cx.notify();
                        })),
                )
                .child(
                    Checkbox::new("er-dict-gen-continue")
                        .label(t!("er.dictionary.continue_on_error").to_string())
                        .checked(self.continue_on_error)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.continue_on_error = *on;
                            cx.notify();
                        })),
                )
                .child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .pt_2()
                        .child(
                            Button::new("er-dict-gen-close-cfg")
                                .outline()
                                .label(t!("er.workspace.cancel").to_string())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("er-dict-gen-start")
                                .primary()
                                .label(t!("er.dictionary.generate_btn").to_string())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_generate(window, cx);
                                })),
                        ),
                )
                .into_any_element(),
            GenerateStep::Running => v_flex()
                .id("er-dict-gen-running")
                .w_full()
                .gap_3()
                .child(div().child(t!("er.dictionary.generating").to_string()))
                .child(Progress::new("er-dict-gen-progress").value(50.0))
                .child(
                    h_flex().justify_end().child(
                        Button::new("er-dict-gen-cancel")
                            .outline()
                            .label(t!("er.workspace.cancel").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel.store(true, Ordering::Relaxed);
                                this.step = GenerateStep::Configure;
                                cx.notify();
                            })),
                    ),
                )
                .into_any_element(),
            GenerateStep::Success(path, sections, warnings) => {
                let open_path = path.clone();
                let reveal_path = path.clone();
                v_flex()
                    .id("er-dict-gen-success")
                    .w_full()
                    .gap_3()
                    .child(Alert::success(
                        "er-dict-gen-ok-alert",
                        t!("er.dictionary.generated_success", count = *sections).to_string(),
                    ))
                    .child(FormRow::new(
                        t!("er.dictionary.file_path").to_string(),
                        div()
                            .min_w_0()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(truncated(
                                "er-dict-gen-out-path",
                                path.display().to_string(),
                            )),
                    ))
                    .when(!warnings.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.danger)
                                .child(warnings.join("\n")),
                        )
                    })
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .pt_2()
                            .child(
                                Button::new("er-dict-gen-reveal")
                                    .outline()
                                    .icon(lucide("folder-open"))
                                    .label(t!("er.dictionary.open_folder").to_string())
                                    .on_click(move |_, _, cx| {
                                        cx.reveal_path(&reveal_path);
                                    }),
                            )
                            .child(
                                Button::new("er-dict-gen-open")
                                    .outline()
                                    .icon(lucide("external-link"))
                                    .label(t!("er.dictionary.open_file").to_string())
                                    .on_click(move |_, _, cx| {
                                        cx.open_url(&naviduck_util::format::file_url_from_path(
                                            &open_path,
                                        ));
                                    }),
                            )
                            .child(
                                Button::new("er-dict-gen-close")
                                    .primary()
                                    .label(t!("er.diagram.close").to_string())
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            ),
                    )
                    .into_any_element()
            }
            GenerateStep::Failed(err) => v_flex()
                .id("er-dict-gen-failed")
                .w_full()
                .gap_3()
                .child(Alert::error("er-dict-gen-err-alert", err.clone()))
                .child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("er-dict-gen-back")
                                .outline()
                                .label(t!("er.dictionary.back").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step = GenerateStep::Configure;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("er-dict-gen-close-err")
                                .primary()
                                .label(t!("er.diagram.close").to_string())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
                .into_any_element(),
        }
    }
}

fn collect_model_objects(model: &Model) -> Vec<SelectableObject> {
    let mut out = Vec::new();
    match &model.kind {
        ModelKind::Physical(_) => {
            for db in &model.databases {
                for sc in &db.schemas {
                    for t in &sc.tables {
                        out.push(SelectableObject {
                            id: t.id,
                            name: t.name().to_string(),
                            kind_label: t
                                .role
                                .badge()
                                .map(|b| format!("{b} {}", t!("er.dictionary.kind_table")))
                                .unwrap_or_else(|| t!("er.dictionary.kind_table").to_string()),
                        });
                    }
                    for v in &sc.views {
                        out.push(SelectableObject {
                            id: v.id,
                            name: v.name.clone(),
                            kind_label: t!("er.dictionary.kind_view").to_string(),
                        });
                    }
                    for r in &sc.routines {
                        out.push(SelectableObject {
                            id: r.id,
                            name: r.name.clone(),
                            kind_label: t!("er.dictionary.kind_function").to_string(),
                        });
                    }
                }
            }
        }
        ModelKind::Conceptual | ModelKind::Logical => {
            for e in &model.entities {
                out.push(SelectableObject {
                    id: e.id,
                    name: e.name.clone(),
                    kind_label: t!("er.dictionary.kind_entity").to_string(),
                });
            }
            for r in &model.relationships {
                out.push(SelectableObject {
                    id: r.id,
                    name: r.name.clone(),
                    kind_label: t!("er.dictionary.kind_relationships").to_string(),
                });
            }
        }
    }
    out
}

fn detect_image_mime(path: &std::path::Path, bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("image/png");
    }
    if bytes.len() >= 3 && &bytes[0..3] == b"\xff\xd8\xff" {
        return Some("image/jpeg");
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return Some("image/bmp");
    }
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    {
        return Some("image/svg+xml");
    }
    None
}
