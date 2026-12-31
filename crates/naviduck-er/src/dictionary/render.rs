//! Thin compatibility wrappers delegating M7 model data dictionary rendering and atomic
//! output to the shared engine in `naviduck-schema::dictionary`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use naviduck_schema::dictionary::render_html;
pub use naviduck_schema::dictionary::{
    default_dictionary_filename, resolve_output_path, write_html_atomic,
};
use naviduck_sql::dialect::Dialect;
use rust_i18n::t;

use crate::document::WorkspaceDoc;

use super::adapter::{er_dictionary_labels, workspace_to_render_model};
use super::config::DataDictionaryConfig;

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

/// Renders a standalone, self-contained HTML document with inline CSS, `@page` print layout,
/// base64-embedded images, clickable TOC anchors, and verbatim model/object names.
pub fn render_dictionary_html(
    workspace: &WorkspaceDoc,
    dictionary_name: &str,
    cfg: &DataDictionaryConfig,
    dialect: Option<&dyn Dialect>,
    continue_on_error: bool,
) -> Result<(String, usize, Vec<String>), String> {
    let labels = er_dictionary_labels();
    let model = workspace_to_render_model(
        workspace,
        dictionary_name,
        cfg,
        dialect,
        &labels,
        continue_on_error,
    )?;
    render_html(&model, cfg, &labels, continue_on_error, "")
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

    write_html_atomic(&output_path, &html)?;

    Ok(DictionaryGenerateResult {
        output_path,
        section_count,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::{DictionaryTemplate, config_from_doc, write_config_to_doc};
    use crate::document::DataDictionaryDoc;
    use crate::document::model::{
        Cardinality, EntityAttribute, LogicalType, Model, ModelDefinition, ModelEntity,
        ModelRelationship, ModelRoutineKind, ModelTable, ModelingMethod, PhysicalSpec, TableRole,
    };
    use naviduck_schema::table_design::{DesignColumn, TableDesign};
    use uuid::Uuid;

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

    #[test]
    fn mixed_model_html_preserves_structure_escaping_and_stable_anchors() {
        let mut ws = WorkspaceDoc::new("Enterprise");
        let mut phys = Model::new_physical(
            "Billing",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "sqlite".into(),
                target_version: "3".into(),
            },
            None,
        );
        let mut tbl = ModelTable::new("bill<items>&\"raw\"", TableRole::Normal, TableDesign::new());
        tbl.design
            .columns
            .push(DesignColumn::new(1, "id", "INTEGER PRIMARY KEY"));
        tbl.design
            .columns
            .push(DesignColumn::new(2, "total", "DECIMAL(10,2) NOT NULL"));
        tbl.design
            .indexes
            .push("CREATE INDEX idx_total ON bill(total)".into());
        tbl.design.constraints.push("CHECK (total >= 0)".into());
        let expected_tbl_anchor = format!("obj-{}", tbl.id.simple());
        phys.databases[0].schemas[0].tables.push(tbl);
        let mut view = ModelDefinition::new(ModelRoutineKind::View, "v_bill");
        view.body = "SELECT id FROM bill".into();
        phys.databases[0].schemas[0].views.push(view);
        let mut func = ModelDefinition::new(ModelRoutineKind::Function, "fn_tax");
        func.body = "CREATE FUNCTION fn_tax() RETURNS INT BEGIN RETURN 1; END".into();
        phys.databases[0].schemas[0].routines.push(func);
        let phys_id = phys.id;
        ws.models.push(phys);

        let mut log_model = Model::new_logical("LogicalBilling");
        let mut e1 = ModelEntity::new("Invoice");
        e1.attributes.push(EntityAttribute {
            id: Uuid::new_v4(),
            name: "inv_no".into(),
            logical_type: LogicalType::VarChar { length: Some(32) },
            primary_key: true,
            indexed: true,
            nullable: false,
            comment: "Invoice key".into(),
        });
        let e2 = ModelEntity::new("LineItem");
        let rel = ModelRelationship {
            id: Uuid::new_v4(),
            name: "has_lines".into(),
            from_entity: e1.id,
            to_entity: e2.id,
            from_cardinality: Cardinality::One,
            to_cardinality: Cardinality::ZeroOrMany,
            optional: true,
            identifying: false,
            comment: String::new(),
        };
        log_model.entities.push(e1);
        log_model.entities.push(e2);
        log_model.relationships.push(rel);
        let log_id = log_model.id;
        ws.models.push(log_model);

        let mut cfg = DataDictionaryConfig {
            model_id: Some(phys_id),
            ..Default::default()
        };
        cfg.apply_template_presets(DictionaryTemplate::Modern);
        let (html1, count1, _) =
            render_dictionary_html(&ws, "Billing Dict", &cfg, None, false).unwrap();
        let (html2, count2, _) =
            render_dictionary_html(&ws, "Billing Dict", &cfg, None, false).unwrap();
        assert_eq!(count1, 3);
        assert_eq!(count1, count2);
        assert_eq!(html1, html2);
        assert!(html1.contains(&format!("id=\"{expected_tbl_anchor}\"")));
        assert!(html1.contains("bill&lt;items&gt;&amp;&quot;raw&quot;"));
        assert!(html1.contains("#0f766e"));
        assert!(html1.contains("A4 portrait"));

        cfg.model_id = Some(log_id);
        let (log_html, log_count, _) =
            render_dictionary_html(&ws, "Logical Dict", &cfg, None, false).unwrap();
        assert_eq!(log_count, 3);
        assert!(log_html.contains("Invoice"));
        assert!(log_html.contains("has_lines"));
    }

    #[test]
    fn nmodel_doc_config_adapter_preserves_json_fields_and_template() {
        let mut doc = DataDictionaryDoc::new("Saved");
        doc.template = "detailed".into();
        doc.config = serde_json::json!({
            "include_toc": false,
            "paper": { "size": "a3", "orientation": "landscape", "margin_top_mm": 20.0 }
        });
        let cfg = config_from_doc(&doc);
        assert_eq!(cfg.template, DictionaryTemplate::Detailed);
        assert!(!cfg.include_toc);
        assert_eq!(cfg.paper.margin_top_mm, 20.0);

        write_config_to_doc(&cfg, &mut doc);
        let reloaded = config_from_doc(&doc);
        assert_eq!(cfg, reloaded);
    }
}
