//! Shared self-contained HTML data dictionary renderer (`F-MDL-010`, `F-TOOL-004`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use naviduck_model::paths::write_atomic;
use naviduck_sql::dialect::Dialect;

use crate::table_design::{
    EntryKind, TableDesign, column_properties, parse_entry, split_field_list,
};

use super::config::{CoverBackgroundMode, DataDictionaryConfig, DictionaryTemplate};
use super::labels::DictionaryLabels;
use super::model::{BulletItem, DictionaryBlock, DictionaryRenderModel, DictionarySection};

pub fn default_dictionary_filename() -> String {
    let now = jiff::Zoned::now();
    format!(
        "DataDictionary_{:04}{:02}{:02}{:02}{:02}{:02}.html",
        now.year(),
        now.month(),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
    )
}

pub fn resolve_output_path(raw: &Path, append_timestamp: bool) -> PathBuf {
    let mut path = raw.to_path_buf();
    if path.extension().is_none() {
        path.set_extension("html");
    }
    if append_timestamp {
        let now = jiff::Zoned::now();
        let ts = format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}",
            now.year(),
            now.month(),
            now.day(),
            now.hour(),
            now.minute(),
            now.second(),
        );
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("DataDictionary");
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("html");
        if !stem.ends_with(&ts) {
            let new_name = format!("{stem}_{ts}.{ext}");
            path.set_file_name(new_name);
        }
    }
    path
}

/// Builds a neutral [`DictionarySection`] for a relational table from a [`TableDesign`],
/// sharing constraint/column/index/FK/check parsing across M7 models and M8 live databases.
#[allow(clippy::too_many_arguments)]
pub fn table_section_from_design(
    anchor_id: String,
    group_heading: Option<String>,
    breadcrumb_prefix: Option<String>,
    table_name: &str,
    toc_label: String,
    toc_kind: String,
    badges: Vec<String>,
    design: &TableDesign,
    cfg: &DataDictionaryConfig,
    dialect: Option<&dyn Dialect>,
    labels: &DictionaryLabels,
    continue_on_error: bool,
    warnings: &mut Vec<String>,
) -> Result<DictionarySection, String> {
    let mut pk_cols = std::collections::HashSet::new();
    let mut fk_entries = Vec::new();
    let mut check_entries = Vec::new();
    for raw in &design.constraints {
        if let Some(d) = dialect {
            if let Some(parsed) = parse_entry(raw, d) {
                match parsed.kind {
                    EntryKind::Primary => {
                        if let Ok(fields) = split_field_list(&parsed.fields, d) {
                            for f in fields {
                                pk_cols.insert(f.to_ascii_lowercase());
                            }
                        }
                    }
                    EntryKind::ForeignKey => {
                        fk_entries.push((
                            parsed.name,
                            parsed.fields,
                            parsed.reference_table,
                            parsed.reference_fields,
                            raw.clone(),
                        ));
                    }
                    EntryKind::Check => {
                        check_entries.push((parsed.name, raw.clone()));
                    }
                    _ => {}
                }
            } else {
                let msg = format!("{table_name}: could not parse constraint `{raw}`");
                if !continue_on_error {
                    return Err(msg);
                }
                warnings.push(msg);
                check_entries.push((String::new(), raw.clone()));
            }
        } else if raw.to_ascii_uppercase().contains("FOREIGN KEY") {
            fk_entries.push((
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                raw.clone(),
            ));
        } else if raw.to_ascii_uppercase().contains("CHECK") {
            check_entries.push((String::new(), raw.clone()));
        }
    }

    let mut blocks = Vec::new();

    if cfg.body.show_columns {
        let headers = vec![
            labels.col_field_name.clone(),
            labels.col_field_type.clone(),
            "PK".to_string(),
            labels.col_not_null.clone(),
            labels.col_default.clone(),
            labels.col_comment.clone(),
        ];
        let mut rows = Vec::with_capacity(design.columns.len());
        for col in &design.columns {
            let props = dialect.map(|d| column_properties(&col.definition, d));
            let col_type = props
                .as_ref()
                .map(|p| p.data_type.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| col.definition.clone());
            let not_null = props
                .as_ref()
                .map(|p| p.not_null)
                .unwrap_or_else(|| col.definition.to_ascii_uppercase().contains("NOT NULL"));
            let default_val = props
                .as_ref()
                .map(|p| p.default.clone())
                .unwrap_or_default();
            let is_pk = pk_cols.contains(&col.name.to_ascii_lowercase())
                || col.definition.to_ascii_uppercase().contains("PRIMARY KEY");
            rows.push(vec![
                col.name.clone(),
                col_type,
                if is_pk { "✓".into() } else { String::new() },
                if not_null {
                    "✓".into()
                } else {
                    String::new()
                },
                default_val,
                col.comment.clone(),
            ]);
        }
        blocks.push(DictionaryBlock::Table {
            heading: labels.fields.clone(),
            headers,
            rows,
            mono_cols: vec![true, true, false, false, true, false],
        });
    }

    if cfg.body.show_indexes && !design.indexes.is_empty() {
        blocks.push(DictionaryBlock::Bullets {
            heading: labels.indexes.clone(),
            items: design
                .indexes
                .iter()
                .map(|idx| BulletItem {
                    label: None,
                    text: idx.clone(),
                })
                .collect(),
        });
    }

    if cfg.body.show_foreign_keys && !fk_entries.is_empty() {
        let headers = vec![
            labels.col_field_name.clone(),
            labels.col_references.clone(),
            labels.col_definition.clone(),
        ];
        let mut rows = Vec::with_capacity(fk_entries.len());
        for (name, fields, ref_tbl, ref_fields, raw) in fk_entries {
            let ref_summary = if ref_tbl.is_empty() {
                "—".to_string()
            } else if ref_fields.is_empty() {
                format!("{fields} → {ref_tbl}")
            } else {
                format!("{fields} → {ref_tbl}({ref_fields})")
            };
            rows.push(vec![
                if name.is_empty() {
                    "FK".to_string()
                } else {
                    name
                },
                ref_summary,
                raw,
            ]);
        }
        blocks.push(DictionaryBlock::Table {
            heading: labels.foreign_keys.clone(),
            headers,
            rows,
            mono_cols: vec![false, true, true],
        });
    }

    if cfg.body.show_checks && !check_entries.is_empty() {
        blocks.push(DictionaryBlock::Bullets {
            heading: labels.checks.clone(),
            items: check_entries
                .into_iter()
                .map(|(name, raw)| BulletItem {
                    label: (!name.is_empty()).then_some(name),
                    text: raw,
                })
                .collect(),
        });
    }

    let raw_comment = if !design.comment.trim().is_empty() {
        Some(design.comment.trim().to_string())
    } else if let Some(d) = dialect {
        crate::table_design::table_option(&design.options, "table_comment", d)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let comment = if cfg.body.show_table_comments {
        raw_comment
    } else {
        None
    };

    Ok(DictionarySection {
        anchor_id,
        group_heading,
        breadcrumb_prefix,
        title: table_name.to_string(),
        toc_label,
        toc_kind,
        badges,
        comment,
        blocks,
    })
}

/// Renders a standalone, self-contained HTML document with inline CSS, `@page` print layout,
/// base64-embedded images, clickable TOC anchors, and verbatim model/object names.
pub fn render_html(
    model: &DictionaryRenderModel,
    cfg: &DataDictionaryConfig,
    labels: &DictionaryLabels,
    _continue_on_error: bool,
    generated_at: &str,
) -> Result<(String, usize, Vec<String>), String> {
    let mut sections_html = String::new();
    let mut current_group: Option<String> = None;

    for section in &model.sections {
        if section.group_heading != current_group {
            if current_group.is_some() {
                sections_html.push_str("</section>\n");
            }
            current_group = section.group_heading.clone();
            if let Some(heading) = &current_group {
                let _ = write!(
                    sections_html,
                    "<section class=\"schema-group\"><h2 class=\"schema-title\">{}</h2>",
                    escape_html(heading)
                );
            }
        }
        render_section(&mut sections_html, section, cfg);
    }
    if current_group.is_some() {
        sections_html.push_str("</section>\n");
    }

    let html = assemble_html(model, cfg, labels, &sections_html, generated_at);
    Ok((html, model.sections.len(), model.warnings.clone()))
}

fn render_section(out: &mut String, section: &DictionarySection, cfg: &DataDictionaryConfig) {
    let _ = writeln!(
        out,
        "<article id=\"{}\" class=\"object-card\">",
        escape_html(&section.anchor_id)
    );
    if cfg.header_footer.include_breadcrumb_header
        && let Some(prefix) = &section.breadcrumb_prefix
    {
        let _ = writeln!(
            out,
            "<div class=\"breadcrumb\">{} / {}</div>",
            escape_html(prefix),
            escape_html(&section.title)
        );
    }
    let mut badge_html = String::new();
    for b in &section.badges {
        let _ = write!(
            badge_html,
            " <span class=\"badge\">{}</span>",
            escape_html(b)
        );
    }
    let _ = writeln!(out, "<h3>{}{badge_html}</h3>", escape_html(&section.title));

    if cfg.body.show_table_comments
        && let Some(comment) = &section.comment
        && !comment.trim().is_empty()
    {
        let _ = writeln!(
            out,
            "<p class=\"comment\">{}</p>",
            escape_html(comment.trim())
        );
    }

    for block in &section.blocks {
        match block {
            DictionaryBlock::Table {
                heading,
                headers,
                rows,
                mono_cols,
            } => {
                let _ = write!(out, "<h4>{}</h4><table><thead><tr>", escape_html(heading));
                for h in headers {
                    let _ = write!(out, "<th>{}</th>", escape_html(h));
                }
                out.push_str("</tr></thead><tbody>\n");
                for row in rows {
                    out.push_str("<tr>");
                    for (ix, cell) in row.iter().enumerate() {
                        if mono_cols.get(ix).copied().unwrap_or(false) {
                            let _ = write!(out, "<td class=\"mono\">{}</td>", escape_html(cell));
                        } else {
                            let _ = write!(out, "<td>{}</td>", escape_html(cell));
                        }
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</tbody></table>");
            }
            DictionaryBlock::Bullets { heading, items } => {
                let _ = writeln!(out, "<h4>{}</h4><ul>", escape_html(heading));
                for item in items {
                    if let Some(label) = &item.label {
                        let _ = writeln!(
                            out,
                            "<li><strong>{}</strong>: <span class=\"mono\">{}</span></li>",
                            escape_html(label),
                            escape_html(&item.text)
                        );
                    } else {
                        let _ =
                            writeln!(out, "<li class=\"mono\">{}</li>", escape_html(&item.text));
                    }
                }
                out.push_str("</ul>");
            }
            DictionaryBlock::CodeBlock { heading, text } => {
                if let Some(h) = heading {
                    let _ = writeln!(out, "<h4>{}</h4>", escape_html(h));
                }
                let _ = writeln!(out, "<pre class=\"sql\">{}</pre>", escape_html(text.trim()));
            }
        }
    }

    out.push_str("</article>\n");
}

fn assemble_html(
    model: &DictionaryRenderModel,
    cfg: &DataDictionaryConfig,
    labels: &DictionaryLabels,
    sections_html: &str,
    generated_at: &str,
) -> String {
    let accent = cfg.template.accent_hex();
    let header_bg = cfg.template.header_bg_hex();
    let cover_title = if cfg.cover.cover_title.trim().is_empty() {
        model.dictionary_title.clone()
    } else {
        cfg.cover.cover_title.clone()
    };
    let page_bg_css = match (&cfg.paper.background_color_hex, &cfg.paper.background_image) {
        (_, Some(img)) => format!(
            "background-image: url('{}'); background-size: cover; background-repeat: no-repeat;",
            img.data_uri()
        ),
        (Some(col), None) if !col.trim().is_empty() => format!("background-color: {};", col.trim()),
        _ => "background-color: #ffffff;".to_string(),
    };
    let cover_bg_css = match cfg.cover.background_mode {
        CoverBackgroundMode::None => "background: #ffffff;".to_string(),
        CoverBackgroundMode::Custom => {
            if let Some(img) = &cfg.cover.background_image {
                format!(
                    "background-image: url('{}'); background-size: cover; background-position: center;",
                    img.data_uri()
                )
            } else {
                format!("background: linear-gradient(135deg, {header_bg} 0%, #ffffff 70%);")
            }
        }
        CoverBackgroundMode::Default => match cfg.template {
            DictionaryTemplate::Simple => {
                "background: #f8fafc; border-top: 4px solid #334155;".to_string()
            }
            DictionaryTemplate::Modern => format!(
                "background: linear-gradient(135deg, {header_bg} 0%, #ffffff 65%); border-left: 8px solid {accent};"
            ),
            DictionaryTemplate::Detailed => format!(
                "background: linear-gradient(160deg, {header_bg} 0%, #ffffff 75%); border: 1px solid {accent};"
            ),
            DictionaryTemplate::Standard => format!(
                "background: linear-gradient(180deg, {header_bg} 0%, #ffffff 55%); border-top: 6px solid {accent};"
            ),
        },
    };
    let row_stripe = if matches!(
        cfg.template,
        DictionaryTemplate::Detailed | DictionaryTemplate::Standard
    ) {
        "tbody tr:nth-child(even) { background: #f8fafc; }"
    } else {
        ""
    };
    let card_border = match cfg.template {
        DictionaryTemplate::Simple => "border-bottom: 1px solid #e2e8f0; border-radius: 0;",
        DictionaryTemplate::Modern => {
            "border: 1px solid #e2e8f0; border-left: 4px solid var(--accent); border-radius: 8px;"
        }
        _ => "border: 1px solid #cbd5e1; border-radius: 6px;",
    };

    let mut html = String::with_capacity(16 * 1024);
    let _ = writeln!(
        html,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>\n:root {{ --accent: {accent}; --header-bg: {header_bg}; }}\n@page {{ size: {}; margin: {:.1}mm {:.1}mm {:.1}mm {:.1}mm; }}\n* {{ box-sizing: border-box; }}\nbody {{ margin: 0; padding: 24px 32px; color: {}; font-family: {}; font-size: {:.1}pt; line-height: 1.5; {page_bg_css} }}\n.page-wrap {{ max-width: 960px; margin: 0 auto; }}\n.cover {{ padding: 48px 40px; margin-bottom: 32px; border-radius: 8px; page-break-after: always; {cover_bg_css} }}\n.cover-header {{ font-size: 10pt; color: #64748b; text-transform: uppercase; letter-spacing: 0.06em; margin-bottom: 16px; display: flex; align-items: center; justify-content: space-between; }}\n.cover-logo {{ max-height: 48px; max-width: 180px; }}\n.cover-title {{ margin: 24px 0 8px; font-family: {}; font-size: {:.1}pt; color: {}; font-weight: {}; font-style: {}; }}\n.cover-subtitle {{ margin: 0 0 18px; font-family: {}; font-size: {:.1}pt; color: {}; font-weight: {}; font-style: {}; }}\n.cover-notes {{ white-space: pre-wrap; color: #475569; margin-top: 20px; padding-top: 16px; border-top: 1px solid #e2e8f0; }}\n.cover-footer {{ margin-top: 36px; font-size: 9.5pt; color: #64748b; }}\n.toc {{ margin-bottom: 28px; padding: 20px 24px; background: #f8fafc; border: 1px solid #e2e8f0; border-radius: 6px; page-break-after: always; }}\n.toc h2 {{ margin: 0 0 12px; color: var(--accent); }}\n.toc ul {{ list-style: none; padding: 0; margin: 0; columns: 2; column-gap: 24px; }}\n.toc li {{ margin: 4px 0; break-inside: avoid; }}\n.toc a {{ color: #1e293b; text-decoration: none; }}\n.toc a:hover {{ color: var(--accent); text-decoration: underline; }}\n.toc-kind {{ font-size: 8.5pt; color: #64748b; margin-left: 6px; }}\n.intro {{ margin-bottom: 24px; padding: 14px 18px; background: var(--header-bg); border-left: 4px solid var(--accent); border-radius: 4px; }}\n.schema-title {{ color: var(--accent); border-bottom: 2px solid var(--accent); padding-bottom: 4px; margin-top: 28px; }}\n.object-card {{ padding: 16px 20px; margin: 16px 0; background: #ffffff; break-inside: avoid; {card_border} }}\n.object-card h3 {{ margin: 0 0 8px; font-family: {}; font-size: {:.1}pt; color: {}; font-weight: {}; font-style: {}; }}\n.object-card h4 {{ margin: 14px 0 6px; font-size: 10.5pt; color: #334155; }}\n.breadcrumb {{ font-size: 8.5pt; color: #64748b; margin-bottom: 4px; }}\n.badge {{ display: inline-block; font-size: 8.5pt; padding: 1px 6px; border-radius: 4px; background: var(--header-bg); color: var(--accent); border: 1px solid #cbd5e1; vertical-align: middle; }}\n.comment {{ color: #475569; margin: 4px 0 10px; }}\ntable {{ width: 100%; border-collapse: collapse; margin: 6px 0 10px; font-size: 9.5pt; }}\nth, td {{ border: 1px solid #e2e8f0; padding: 5px 8px; text-align: left; vertical-align: top; }}\nth {{ background: var(--header-bg); color: #0f172a; font-weight: 600; }}\n{row_stripe}\n.mono {{ font-family: Menlo, Monaco, Consolas, monospace; font-size: 9pt; }}\npre.sql {{ background: #f8fafc; border: 1px solid #e2e8f0; border-radius: 4px; padding: 10px 12px; overflow-x: auto; font-family: Menlo, Monaco, Consolas, monospace; font-size: 9pt; margin: 6px 0 0; }}\n.doc-footer {{ margin-top: 32px; padding-top: 10px; border-top: 1px solid #e2e8f0; display: flex; justify-content: space-between; font-family: {}; font-size: {:.1}pt; color: {}; font-weight: {}; font-style: {}; }}\n@media print {{ body {{ padding: 0; }} .doc-footer {{ position: fixed; bottom: 0; left: 0; right: 0; }} .page-num::after {{ content: counter(page); }} }}\n</style>\n</head>\n<body>\n<div class=\"page-wrap\">",
        escape_html(&cover_title),
        cfg.paper.css_page_size(),
        cfg.paper.margin_top_mm,
        cfg.paper.margin_right_mm,
        cfg.paper.margin_bottom_mm,
        cfg.paper.margin_left_mm,
        cfg.body.body_font.color_hex,
        cfg.body.body_font.css_font_family(),
        cfg.body.body_font.size_pt,
        cfg.header_footer.title_font.css_font_family(),
        cfg.header_footer.title_font.size_pt,
        cfg.header_footer.title_font.color_hex,
        if cfg.header_footer.title_font.bold {
            "700"
        } else {
            "400"
        },
        if cfg.header_footer.title_font.italic {
            "italic"
        } else {
            "normal"
        },
        cfg.header_footer.subtitle_font.css_font_family(),
        cfg.header_footer.subtitle_font.size_pt,
        cfg.header_footer.subtitle_font.color_hex,
        if cfg.header_footer.subtitle_font.bold {
            "700"
        } else {
            "400"
        },
        if cfg.header_footer.subtitle_font.italic {
            "italic"
        } else {
            "normal"
        },
        cfg.body.heading_font.css_font_family(),
        cfg.body.heading_font.size_pt,
        cfg.body.heading_font.color_hex,
        if cfg.body.heading_font.bold {
            "700"
        } else {
            "600"
        },
        if cfg.body.heading_font.italic {
            "italic"
        } else {
            "normal"
        },
        cfg.header_footer.footer_font.css_font_family(),
        cfg.header_footer.footer_font.size_pt,
        cfg.header_footer.footer_font.color_hex,
        if cfg.header_footer.footer_font.bold {
            "700"
        } else {
            "400"
        },
        if cfg.header_footer.footer_font.italic {
            "italic"
        } else {
            "normal"
        },
    );

    if cfg.cover.include_cover {
        html.push_str("<section class=\"cover\">");
        html.push_str("<div class=\"cover-header\">");
        let _ = write!(
            html,
            "<span>{}</span>",
            escape_html(&cfg.cover.cover_header)
        );
        if let Some(logo) = &cfg.cover.header_logo {
            let _ = write!(
                html,
                "<img class=\"cover-logo\" src=\"{}\" alt=\"Logo\"/>",
                logo.data_uri()
            );
        }
        html.push_str("</div>");
        let _ = writeln!(
            html,
            "<h1 class=\"cover-title\">{}</h1>",
            escape_html(&cover_title)
        );
        if !cfg.cover.cover_subtitle.trim().is_empty() {
            let _ = writeln!(
                html,
                "<p class=\"cover-subtitle\">{}</p>",
                escape_html(&cfg.cover.cover_subtitle)
            );
        }
        let meta = match &model.cover_meta_line {
            Some(line) if !line.trim().is_empty() && !generated_at.trim().is_empty() => {
                format!("{line} · {generated_at}")
            }
            Some(line) if !line.trim().is_empty() => line.clone(),
            _ => generated_at.to_string(),
        };
        if !meta.trim().is_empty() {
            let _ = writeln!(html, "<div class=\"meta\">{}</div>", escape_html(&meta));
        }
        if !cfg.cover.cover_notes.trim().is_empty() {
            let _ = writeln!(
                html,
                "<div class=\"cover-notes\">{}</div>",
                escape_html(&cfg.cover.cover_notes)
            );
        }
        if !cfg.cover.cover_footer.trim().is_empty() {
            let _ = writeln!(
                html,
                "<div class=\"cover-footer\">{}</div>",
                escape_html(&cfg.cover.cover_footer)
            );
        }
        html.push_str("</section>");
    }

    if cfg.include_toc && !model.sections.is_empty() {
        let _ = writeln!(
            html,
            "<nav class=\"toc\"><h2>{}</h2><ul>",
            escape_html(&labels.tab_toc)
        );
        for sec in &model.sections {
            let _ = writeln!(
                html,
                "<li><a href=\"#{}\">{}</a><span class=\"toc-kind\">{}</span></li>",
                escape_html(&sec.anchor_id),
                escape_html(&sec.toc_label),
                escape_html(&sec.toc_kind)
            );
        }
        html.push_str("</ul></nav>");
    }

    if cfg.body.include_introduction {
        let intro = if cfg.body.introduction_text.trim().is_empty() {
            model.default_introduction.clone()
        } else {
            cfg.body.introduction_text.clone()
        };
        if !intro.trim().is_empty() {
            let _ = writeln!(
                html,
                "<section class=\"intro\">{}</section>",
                escape_html(&intro)
            );
        }
    }

    html.push_str(sections_html);

    if cfg.header_footer.include_left_footer || cfg.header_footer.include_page_number_right_footer {
        html.push_str("<footer class=\"doc-footer\"><span>");
        if cfg.header_footer.include_left_footer {
            html.push_str(&escape_html(&cfg.header_footer.left_footer_text));
        }
        html.push_str("</span><span>");
        if cfg.header_footer.include_page_number_right_footer {
            html.push_str("<span class=\"page-num\"></span>");
        }
        html.push_str("</span></footer>");
    }

    html.push_str("</div>\n</body>\n</html>\n");
    html
}

/// Writes the rendered HTML document to `path` atomically (creating parent directories if needed).
pub fn write_html_atomic(path: &Path, html: &str) -> Result<(), String> {
    write_atomic(path, html.as_bytes()).map_err(|e| e.to_string())
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_util::diagram::{PaperOrientation, PaperSize};
    use uuid::Uuid;

    #[test]
    fn nmodel_config_json_fixture_round_trips_identically() {
        let fixture = serde_json::json!({
            "model_id": "11111111-2222-3333-4444-555555555555",
            "template": "modern",
            "cover": {
                "include_cover": true,
                "header_logo": {
                    "mime": "image/png",
                    "data_base64": "iVBORw0KGgo="
                },
                "cover_header": "HeaderText",
                "cover_title": "Sales Dict",
                "cover_subtitle": "Model Docs",
                "cover_notes": "Line 1\nLine 2",
                "background_mode": "custom",
                "background_image": {
                    "mime": "image/jpeg",
                    "data_base64": "/9j/4AAQ"
                },
                "cover_footer": "Confidential"
            },
            "include_toc": false,
            "header_footer": {
                "include_breadcrumb_header": false,
                "title_font": { "family": "serif", "size_pt": 24.0, "color_hex": "#0f766e", "bold": true, "italic": true },
                "subtitle_font": { "family": "sans-serif", "size_pt": 13.0, "color_hex": "#4b5563", "bold": false, "italic": false },
                "include_left_footer": true,
                "left_footer_text": "Naviduck Custom",
                "include_page_number_right_footer": false,
                "footer_font": { "family": "mono", "size_pt": 9.0, "color_hex": "#6b7280", "bold": false, "italic": false }
            },
            "body": {
                "include_introduction": true,
                "introduction_text": "Intro text",
                "show_database_schema": true,
                "show_table_comments": true,
                "show_columns": true,
                "show_indexes": false,
                "show_foreign_keys": true,
                "show_checks": false,
                "show_views": true,
                "show_routines": false,
                "all_objects": false,
                "selected_object_ids": ["aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"],
                "heading_font": { "family": "sans-serif", "size_pt": 15.0, "color_hex": "#0f766e", "bold": true, "italic": false },
                "body_font": { "family": "sans-serif", "size_pt": 10.5, "color_hex": "#1f2937", "bold": false, "italic": false }
            },
            "paper": {
                "size": "letter",
                "orientation": "landscape",
                "custom_width_pt": 595.0,
                "custom_height_pt": 842.0,
                "margin_top_mm": 12.5,
                "margin_bottom_mm": 12.5,
                "margin_left_mm": 18.0,
                "margin_right_mm": 18.0,
                "background_color_hex": "#fafafa",
                "background_image": null
            }
        });

        let cfg = DataDictionaryConfig::from_json_value(&fixture, "standard");
        assert_eq!(
            cfg.model_id,
            Some(Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap())
        );
        assert_eq!(cfg.template, DictionaryTemplate::Modern);
        assert_eq!(cfg.paper.size, PaperSize::Letter);
        assert_eq!(cfg.paper.orientation, PaperOrientation::Landscape);
        assert!(!cfg.include_toc);
        assert!(!cfg.body.all_objects);
        assert_eq!(cfg.body.selected_object_ids.len(), 1);
        assert_eq!(cfg.apply_to_json_value(), fixture);
    }

    #[test]
    fn table_section_reads_inline_mysql_comment_option() {
        let dialect = naviduck_mysql::MysqlDialect;
        let design = TableDesign {
            name: "dd_dept".into(),
            columns: vec![crate::table_design::DesignColumn {
                id: 1,
                original: None,
                name: "id".into(),
                definition: "int NOT NULL PRIMARY KEY".into(),
                comment: String::new(),
            }],
            options: "ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='部门主表'".into(),
            ..TableDesign::blank(&dialect)
        };
        let sec = table_section_from_design(
            "obj-1".into(),
            None,
            None,
            "dd_dept",
            "dd_dept".into(),
            "Table".into(),
            vec!["Table".into()],
            &design,
            &DataDictionaryConfig::default(),
            Some(&dialect),
            &DictionaryLabels::default(),
            true,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(sec.comment.as_deref(), Some("部门主表"));
    }
}
