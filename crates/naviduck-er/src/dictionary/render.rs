//! Self-contained HTML generator for model data dictionaries (`F-MDL-010`, 70-models-er.md §12).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use naviduck_schema::table_design::{EntryKind, TableDesign, column_properties, parse_entry};
use naviduck_sql::dialect::Dialect;
use rust_i18n::t;
use uuid::Uuid;

use crate::document::WorkspaceDoc;
use crate::document::model::{Model, ModelKind, TableRole};

use super::config::{CoverBackgroundMode, DataDictionaryConfig, DictionaryTemplate};

#[derive(Clone, Debug)]
pub struct DictionaryGenerateOptions {
    pub output_path: PathBuf,
    pub append_timestamp: bool,
    pub overwrite_existing: bool,
    pub continue_on_error: bool,
}

#[derive(Clone, Debug)]
pub struct DictionaryGenerateResult {
    pub output_path: PathBuf,
    pub section_count: usize,
    pub warnings: Vec<String>,
}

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

struct TocEntry {
    anchor: String,
    label: String,
    kind: String,
}

/// Renders a standalone, self-contained HTML document with inline CSS, `@page` print layout,
/// base64-embedded images, clickable TOC anchors, and verbatim model/object names.
pub fn render_dictionary_html(
    workspace: &WorkspaceDoc,
    dictionary_name: &str,
    cfg: &DataDictionaryConfig,
    dialect: Option<&dyn Dialect>,
    continue_on_error: bool,
) -> Result<(String, usize, Vec<String>), String> {
    let model = cfg
        .model_id
        .and_then(|id| workspace.model(id))
        .or_else(|| workspace.models.first())
        .ok_or_else(|| t!("er.dictionary.err_no_model").to_string())?;

    let mut warnings = Vec::new();
    let mut toc: Vec<TocEntry> = Vec::new();
    let mut sections_html = String::new();
    let mut section_count = 0usize;

    match &model.kind {
        ModelKind::Physical(spec) => {
            for db in &model.databases {
                for sc in &db.schemas {
                    let schema_label = if sc.name.is_empty() {
                        db.name.clone()
                    } else {
                        format!("{}.{}", db.name, sc.name)
                    };
                    let mut schema_body = String::new();
                    let mut has_any_in_schema = false;

                    for tbl in &sc.tables {
                        if !cfg.body.includes_object(tbl.id) {
                            continue;
                        }
                        has_any_in_schema = true;
                        section_count += 1;
                        let anchor = format!("obj-{}", tbl.id.simple());
                        let role_badge = tbl.role.badge();
                        toc.push(TocEntry {
                            anchor: anchor.clone(),
                            label: tbl.name().to_string(),
                            kind: role_badge
                                .map(|b| format!("{b} {}", t!("er.dictionary.kind_table")))
                                .unwrap_or_else(|| t!("er.dictionary.kind_table").to_string()),
                        });
                        render_table_section(
                            &mut schema_body,
                            &anchor,
                            &schema_label,
                            tbl.name(),
                            tbl.role,
                            &tbl.design,
                            cfg,
                            dialect,
                            continue_on_error,
                            &mut warnings,
                        )?;
                    }

                    if cfg.body.show_views {
                        for view in &sc.views {
                            if !cfg.body.includes_object(view.id) {
                                continue;
                            }
                            has_any_in_schema = true;
                            section_count += 1;
                            let anchor = format!("obj-{}", view.id.simple());
                            toc.push(TocEntry {
                                anchor: anchor.clone(),
                                label: view.name.clone(),
                                kind: t!("er.dictionary.kind_view").to_string(),
                            });
                            render_definition_section(
                                &mut schema_body,
                                &anchor,
                                &schema_label,
                                &t!("er.dictionary.kind_view"),
                                &view.name,
                                &view.body,
                                cfg,
                            );
                        }
                    }

                    if cfg.body.show_routines {
                        for routine in &sc.routines {
                            if !cfg.body.includes_object(routine.id) {
                                continue;
                            }
                            has_any_in_schema = true;
                            section_count += 1;
                            let anchor = format!("obj-{}", routine.id.simple());
                            let kind_str = match routine.kind {
                                crate::document::model::ModelRoutineKind::Procedure => {
                                    t!("er.dictionary.kind_procedure").to_string()
                                }
                                _ => t!("er.dictionary.kind_function").to_string(),
                            };
                            toc.push(TocEntry {
                                anchor: anchor.clone(),
                                label: routine.name.clone(),
                                kind: kind_str.clone(),
                            });
                            render_definition_section(
                                &mut schema_body,
                                &anchor,
                                &schema_label,
                                &kind_str,
                                &routine.name,
                                &routine.body,
                                cfg,
                            );
                        }
                    }

                    if has_any_in_schema {
                        if cfg.body.show_database_schema {
                            let _ = writeln!(
                                sections_html,
                                "<section class=\"schema-group\"><h2 class=\"schema-title\">{} ({} {})</h2>{}</section>",
                                escape_html(&schema_label),
                                escape_html(&spec.target_driver),
                                escape_html(&spec.target_version),
                                schema_body
                            );
                        } else {
                            sections_html.push_str(&schema_body);
                        }
                    }
                }
            }
        }
        ModelKind::Conceptual | ModelKind::Logical => {
            for ent in &model.entities {
                if !cfg.body.includes_object(ent.id) {
                    continue;
                }
                section_count += 1;
                let anchor = format!("obj-{}", ent.id.simple());
                toc.push(TocEntry {
                    anchor: anchor.clone(),
                    label: ent.name.clone(),
                    kind: t!("er.dictionary.kind_entity").to_string(),
                });
                let _ = writeln!(
                    sections_html,
                    "<article id=\"{}\" class=\"object-card\">",
                    anchor
                );
                if cfg.header_footer.include_breadcrumb_header {
                    let _ = writeln!(
                        sections_html,
                        "<div class=\"breadcrumb\">{} / {}</div>",
                        escape_html(&model.name),
                        escape_html(&ent.name)
                    );
                }
                let _ = writeln!(
                    sections_html,
                    "<h3>{} <span class=\"badge\">{}</span></h3>",
                    escape_html(&ent.name),
                    escape_html(&t!("er.dictionary.kind_entity"))
                );
                if cfg.body.show_table_comments && !ent.comment.trim().is_empty() {
                    let _ = writeln!(
                        sections_html,
                        "<p class=\"comment\">{}</p>",
                        escape_html(ent.comment.trim())
                    );
                }
                if cfg.body.show_columns {
                    let _ = writeln!(
                        sections_html,
                        "<h4>{}</h4><table><thead><tr><th>{}</th><th>{}</th><th>PK</th><th>{}</th><th>{}</th></tr></thead><tbody>",
                        escape_html(&t!("er.dictionary.sec_attributes")),
                        escape_html(&t!("er.model.col_field_name")),
                        escape_html(&t!("er.model.col_field_type")),
                        escape_html(&t!("er.dictionary.col_indexed")),
                        escape_html(&t!("er.model.table_comment")),
                    );
                    for attr in &ent.attributes {
                        let _ = writeln!(
                            sections_html,
                            "<tr><td class=\"mono\">{}</td><td class=\"mono\">{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                            escape_html(&attr.name),
                            escape_html(&attr.logical_type.to_string()),
                            if attr.primary_key { "✓" } else { "" },
                            if attr.indexed { "✓" } else { "" },
                            escape_html(&attr.comment),
                        );
                    }
                    sections_html.push_str("</tbody></table>");
                }
                sections_html.push_str("</article>");
            }

            if cfg.body.show_foreign_keys && !model.relationships.is_empty() {
                let included_rels: Vec<_> = model
                    .relationships
                    .iter()
                    .filter(|r| cfg.body.includes_object(r.id))
                    .collect();
                if !included_rels.is_empty() {
                    section_count += 1;
                    let anchor = "relationships".to_string();
                    toc.push(TocEntry {
                        anchor: anchor.clone(),
                        label: t!("er.model.cat_relationships").to_string(),
                        kind: t!("er.dictionary.kind_relationships").to_string(),
                    });
                    let _ = writeln!(
                        sections_html,
                        "<article id=\"{}\" class=\"object-card\"><h3>{}</h3><table><thead><tr><th>{}</th><th>{}</th><th>{}</th><th>{}</th></tr></thead><tbody>",
                        anchor,
                        escape_html(&t!("er.model.cat_relationships")),
                        escape_html(&t!("er.model.col_field_name")),
                        escape_html(&t!("er.dictionary.col_from")),
                        escape_html(&t!("er.dictionary.col_to")),
                        escape_html(&t!("er.dictionary.col_cardinality")),
                    );
                    for rel in included_rels {
                        let from_name = model
                            .find_entity(rel.from_entity)
                            .map(|e| e.name.as_str())
                            .unwrap_or("?");
                        let to_name = model
                            .find_entity(rel.to_entity)
                            .map(|e| e.name.as_str())
                            .unwrap_or("?");
                        let _ = writeln!(
                            sections_html,
                            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{} → {}</td></tr>",
                            escape_html(&rel.name),
                            escape_html(from_name),
                            escape_html(to_name),
                            escape_html(rel.from_cardinality.label()),
                            escape_html(rel.to_cardinality.label()),
                        );
                    }
                    sections_html.push_str("</tbody></table></article>");
                }
            }
        }
    }

    let html = assemble_html(workspace, model, dictionary_name, cfg, &toc, &sections_html);
    Ok((html, section_count, warnings))
}

#[allow(clippy::too_many_arguments)]
fn render_table_section(
    out: &mut String,
    anchor: &str,
    schema_label: &str,
    table_name: &str,
    role: TableRole,
    design: &TableDesign,
    cfg: &DataDictionaryConfig,
    dialect: Option<&dyn Dialect>,
    continue_on_error: bool,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let _ = writeln!(out, "<article id=\"{anchor}\" class=\"object-card\">");
    if cfg.header_footer.include_breadcrumb_header {
        let _ = writeln!(
            out,
            "<div class=\"breadcrumb\">{} / {}</div>",
            escape_html(schema_label),
            escape_html(table_name)
        );
    }
    let badge_html = role
        .badge()
        .map(|b| format!(" <span class=\"badge\">{b}</span>"))
        .unwrap_or_default();
    let _ = writeln!(out, "<h3>{}{badge_html}</h3>", escape_html(table_name));

    if cfg.body.show_table_comments && !design.comment.trim().is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"comment\">{}</p>",
            escape_html(design.comment.trim())
        );
    }

    let mut pk_cols = std::collections::HashSet::new();
    let mut fk_entries = Vec::new();
    let mut check_entries = Vec::new();
    for raw in &design.constraints {
        if let Some(d) = dialect {
            if let Some(parsed) = parse_entry(raw, d) {
                match parsed.kind {
                    EntryKind::Primary => {
                        if let Ok(fields) =
                            naviduck_schema::table_design::split_field_list(&parsed.fields, d)
                        {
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

    if cfg.body.show_columns {
        let _ = writeln!(
            out,
            "<h4>{}</h4><table><thead><tr><th>{}</th><th>{}</th><th>PK</th><th>{}</th><th>{}</th><th>{}</th></tr></thead><tbody>",
            escape_html(&t!("er.model.fields")),
            escape_html(&t!("er.model.col_field_name")),
            escape_html(&t!("er.model.col_field_type")),
            escape_html(&t!("er.model.col_field_not_null")),
            escape_html(&t!("er.dictionary.col_default")),
            escape_html(&t!("er.model.table_comment")),
        );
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
            let _ = writeln!(
                out,
                "<tr><td class=\"mono\">{}</td><td class=\"mono\">{}</td><td>{}</td><td>{}</td><td class=\"mono\">{}</td><td>{}</td></tr>",
                escape_html(&col.name),
                escape_html(&col_type),
                if is_pk { "✓" } else { "" },
                if not_null { "✓" } else { "" },
                escape_html(&default_val),
                escape_html(&col.comment),
            );
        }
        out.push_str("</tbody></table>");
    }

    if cfg.body.show_indexes && !design.indexes.is_empty() {
        let _ = writeln!(out, "<h4>{}</h4><ul>", escape_html(&t!("er.model.indexes")));
        for idx in &design.indexes {
            let _ = writeln!(out, "<li class=\"mono\">{}</li>", escape_html(idx));
        }
        out.push_str("</ul>");
    }

    if cfg.body.show_foreign_keys && !fk_entries.is_empty() {
        let _ = writeln!(
            out,
            "<h4>{}</h4><table><thead><tr><th>{}</th><th>{}</th><th>{}</th></tr></thead><tbody>",
            escape_html(&t!("er.model.foreign_keys")),
            escape_html(&t!("er.model.col_field_name")),
            escape_html(&t!("er.dictionary.col_references")),
            escape_html(&t!("er.dictionary.col_definition")),
        );
        for (name, fields, ref_tbl, ref_fields, raw) in fk_entries {
            let ref_summary = if ref_tbl.is_empty() {
                "—".to_string()
            } else if ref_fields.is_empty() {
                format!("{fields} → {ref_tbl}")
            } else {
                format!("{fields} → {ref_tbl}({ref_fields})")
            };
            let _ = writeln!(
                out,
                "<tr><td>{}</td><td class=\"mono\">{}</td><td class=\"mono\">{}</td></tr>",
                escape_html(if name.is_empty() { "FK" } else { &name }),
                escape_html(&ref_summary),
                escape_html(&raw),
            );
        }
        out.push_str("</tbody></table>");
    }

    if cfg.body.show_checks && !check_entries.is_empty() {
        let _ = writeln!(out, "<h4>{}</h4><ul>", escape_html(&t!("er.model.checks")));
        for (name, raw) in check_entries {
            if name.is_empty() {
                let _ = writeln!(out, "<li class=\"mono\">{}</li>", escape_html(&raw));
            } else {
                let _ = writeln!(
                    out,
                    "<li><strong>{}</strong>: <span class=\"mono\">{}</span></li>",
                    escape_html(&name),
                    escape_html(&raw)
                );
            }
        }
        out.push_str("</ul>");
    }

    out.push_str("</article>");
    Ok(())
}

fn render_definition_section(
    out: &mut String,
    anchor: &str,
    schema_label: &str,
    kind_label: &str,
    name: &str,
    sql: &str,
    cfg: &DataDictionaryConfig,
) {
    let _ = writeln!(out, "<article id=\"{anchor}\" class=\"object-card\">");
    if cfg.header_footer.include_breadcrumb_header {
        let _ = writeln!(
            out,
            "<div class=\"breadcrumb\">{} / {}</div>",
            escape_html(schema_label),
            escape_html(name)
        );
    }
    let _ = writeln!(
        out,
        "<h3>{} <span class=\"badge\">{}</span></h3><pre class=\"sql\">{}</pre></article>",
        escape_html(name),
        escape_html(kind_label),
        escape_html(sql.trim())
    );
}

fn assemble_html(
    workspace: &WorkspaceDoc,
    model: &Model,
    dictionary_name: &str,
    cfg: &DataDictionaryConfig,
    toc: &[TocEntry],
    sections_html: &str,
) -> String {
    let accent = cfg.template.accent_hex();
    let header_bg = cfg.template.header_bg_hex();
    let cover_title = if cfg.cover.cover_title.trim().is_empty() {
        dictionary_name.to_string()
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
        let _ = writeln!(
            html,
            "<div class=\"meta\">{} · {}</div>",
            escape_html(&workspace.name),
            escape_html(&model.name)
        );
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

    if cfg.include_toc && !toc.is_empty() {
        let _ = writeln!(
            html,
            "<nav class=\"toc\"><h2>{}</h2><ul>",
            escape_html(&t!("er.dictionary.tab_toc"))
        );
        for entry in toc {
            let _ = writeln!(
                html,
                "<li><a href=\"#{}\">{}</a><span class=\"toc-kind\">{}</span></li>",
                entry.anchor,
                escape_html(&entry.label),
                escape_html(&entry.kind)
            );
        }
        html.push_str("</ul></nav>");
    }

    if cfg.body.include_introduction {
        let intro = if cfg.body.introduction_text.trim().is_empty() {
            format!(
                "{}: {} ({})",
                t!("er.dictionary.model_summary"),
                model.name,
                workspace.name
            )
        } else {
            cfg.body.introduction_text.clone()
        };
        let _ = writeln!(
            html,
            "<section class=\"intro\">{}</section>",
            escape_html(&intro)
        );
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

/// Generates and atomically writes the self-contained HTML data dictionary to disk.
pub fn generate_dictionary_file(
    workspace: &WorkspaceDoc,
    dictionary_name: &str,
    cfg: &DataDictionaryConfig,
    dialect: Option<&dyn Dialect>,
    opts: &DictionaryGenerateOptions,
    cancel: &Arc<AtomicBool>,
) -> Result<DictionaryGenerateResult, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(t!("er.dictionary.err_canceled").to_string());
    }
    let output_path = resolve_output_path(&opts.output_path, opts.append_timestamp);
    let Some(parent) = output_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Err(t!(
            "er.dictionary.err_invalid_path",
            path = output_path.display().to_string()
        )
        .to_string());
    };
    if !parent.exists() {
        return Err(t!(
            "er.dictionary.err_dir_missing",
            dir = parent.display().to_string()
        )
        .to_string());
    }
    if output_path.exists() && !opts.overwrite_existing {
        return Err(t!(
            "er.dictionary.err_file_exists",
            path = output_path.display().to_string()
        )
        .to_string());
    }

    let (html, section_count, warnings) = render_dictionary_html(
        workspace,
        dictionary_name,
        cfg,
        dialect,
        opts.continue_on_error,
    )?;

    if cancel.load(Ordering::Relaxed) {
        return Err(t!("er.dictionary.err_canceled").to_string());
    }

    let file_name = output_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("DataDictionary.html");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4().simple()));
    if let Err(err) = std::fs::write(&tmp_path, html.as_bytes()) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(t!("er.dictionary.err_canceled").to_string());
    }
    if let Err(err) = std::fs::rename(&tmp_path, &output_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }

    Ok(DictionaryGenerateResult {
        output_path,
        section_count,
        warnings,
    })
}

fn escape_html(text: &str) -> String {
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
    use crate::document::model::{
        Model, ModelDefinition, ModelEntity, ModelRoutineKind, ModelTable, ModelingMethod,
        PhysicalSpec, TableRole,
    };
    use naviduck_schema::table_design::{DesignColumn, TableDesign};

    #[test]
    fn generates_self_contained_html_for_all_four_templates_and_guards_overwrite() {
        let mut ws = WorkspaceDoc::new("Commerce");
        let mut model = Model::new_physical(
            "CoreDB",
            PhysicalSpec {
                method: ModelingMethod::Dimensional,
                target_driver: "sqlite".into(),
                target_version: "3".into(),
            },
            None,
        );
        let mut fact = ModelTable::new("fact_orders", TableRole::Fact, TableDesign::new());
        fact.design.comment = "Fact orders table <raw>".into();
        fact.design
            .columns
            .push(DesignColumn::new(1, "order_id", "INTEGER PRIMARY KEY"));
        fact.design
            .columns
            .push(DesignColumn::new(2, "user_id", "INTEGER NOT NULL"));
        fact.design
            .constraints
            .push("CONSTRAINT fk_fact_user FOREIGN KEY (user_id) REFERENCES dim_users(id)".into());
        fact.design
            .indexes
            .push("CREATE INDEX idx_fact_user ON fact_orders (user_id)".into());
        model.databases[0].schemas[0].tables.push(fact);
        model.databases[0].schemas[0]
            .views
            .push(ModelDefinition::new(ModelRoutineKind::View, "v_orders"));
        ws.models.push(model);

        for tpl in DictionaryTemplate::ALL {
            let mut cfg = DataDictionaryConfig::default();
            cfg.apply_template_presets(tpl);
            let (html, count, warnings) =
                render_dictionary_html(&ws, "Order Dictionary", &cfg, None, false).unwrap();
            assert!(warnings.is_empty());
            assert_eq!(count, 2);
            assert!(html.contains("<!DOCTYPE html>"));
            assert!(html.contains("fact_orders"));
            assert!(html.contains("Fact orders table &lt;raw&gt;"));
            assert!(html.contains("v_orders"));
            assert!(html.contains("@page"));
            assert!(html.contains("href=\"#obj-"));
        }

        // Test atomic file generation, overwrite guard, and cancel leaving no temp file.
        let dir =
            std::env::temp_dir().join(format!("naviduck-dict-test-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("dict.html");
        let cfg = DataDictionaryConfig::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let res = generate_dictionary_file(
            &ws,
            "Order Dictionary",
            &cfg,
            None,
            &DictionaryGenerateOptions {
                output_path: target.clone(),
                append_timestamp: false,
                overwrite_existing: false,
                continue_on_error: false,
            },
            &cancel,
        )
        .unwrap();
        assert_eq!(res.output_path, target);
        assert!(target.exists());

        // Without overwrite_existing, existing file is preserved and error returned.
        let err = generate_dictionary_file(
            &ws,
            "Order Dictionary",
            &cfg,
            None,
            &DictionaryGenerateOptions {
                output_path: target.clone(),
                append_timestamp: false,
                overwrite_existing: false,
                continue_on_error: false,
            },
            &cancel,
        )
        .unwrap_err();
        assert!(!err.is_empty());

        // Canceled generation returns error and leaves no tmp files.
        let cancel_true = Arc::new(AtomicBool::new(true));
        let canceled_target = dir.join("canceled.html");
        assert!(
            generate_dictionary_file(
                &ws,
                "Order Dictionary",
                &cfg,
                None,
                &DictionaryGenerateOptions {
                    output_path: canceled_target.clone(),
                    append_timestamp: false,
                    overwrite_existing: true,
                    continue_on_error: false,
                },
                &cancel_true,
            )
            .is_err()
        );
        assert!(!canceled_target.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renders_conceptual_entities_and_relationships() {
        let mut ws = WorkspaceDoc::new("Domain");
        let mut model = Model::new_conceptual("Concepts");
        let mut e1 = ModelEntity::new("Customer");
        e1.comment = "Core buyer".into();
        model.entities.push(e1);
        ws.models.push(model);

        let cfg = DataDictionaryConfig::default();
        let (html, count, _) =
            render_dictionary_html(&ws, "Domain Dict", &cfg, None, false).unwrap();
        assert_eq!(count, 1);
        assert!(html.contains("Customer"));
        assert!(html.contains("Core buyer"));
    }
}
