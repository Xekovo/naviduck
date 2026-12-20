//! Export Model to SQL/Script File dialog (`ModelExportWindowController` 579×453pt,
//! `F-MDL-006`, 70-models-er.md §8.1).

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Subscription, Window, div,
};
use naviduck_app_state::actions::OpenQueryDraft;
use naviduck_session::DriverRegistry;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::dialogs::versions_for_driver;
use crate::document::model::Model;
use crate::workspace::{ModelWorkspacePanel, active_workspace_panel};

use super::{
    ExportObjectKind, ExportObjectSelection, ExportSqlOptions, generate_model_sql,
    write_model_sql_atomic,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportTab {
    General,
    Advanced,
}

#[derive(Clone)]
struct ExportObjectRow {
    id: Uuid,
    kind: ExportObjectKind,
    name: String,
    selected: bool,
}

fn clamped_export_width(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let max_w = window.viewport_size().width - tokens::transfer::WIZARD_MARGIN.to_pixels(rem);
    tokens::model::EXPORT_WIDTH
        .to_pixels(rem)
        .min(max_w.max(tokens::form::FIELD_WIDTH.to_pixels(rem)))
}

fn clamped_export_body_height(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let chrome = tokens::model::WIZARD_FOOTER_HEIGHT.to_pixels(rem)
        + tokens::transfer::WIZARD_MARGIN.to_pixels(rem) * 2.5;
    let max_h = (window.viewport_size().height - chrome)
        .max(tokens::transfer::PREVIEW_HEIGHT.to_pixels(rem));
    tokens::model::EXPORT_BODY_HEIGHT.to_pixels(rem).min(max_h)
}

/// Opens the Export Model to SQL/Script File dialog (`579×453pt`).
pub fn open_export_model_sql_dialog(
    panel: Option<Entity<ModelWorkspacePanel>>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(panel) = panel.or_else(|| active_workspace_panel(cx)) else {
        window.push_notification(t!("er.export_sql.err_no_workspace").to_string(), cx);
        return;
    };
    let physical_models: Vec<Model> = panel
        .read(cx)
        .store()
        .read(cx)
        .doc
        .models
        .iter()
        .filter(|m| m.kind.is_physical())
        .cloned()
        .collect();
    if physical_models.is_empty() {
        window.push_notification(t!("er.export_sql.err_no_physical_models").to_string(), cx);
        return;
    }

    let view = cx.new(|cx| ExportModelSqlDialog::new(panel, physical_models, window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(clamped_export_width(window))
            .title(t!("er.export_sql.title").to_string())
            .close_button(true)
            .keyboard(true)
            .child(view.clone())
    });
}

struct ExportModelSqlDialog {
    _panel: Entity<ModelWorkspacePanel>,
    models: Vec<Model>,
    selected_model_idx: usize,
    tab: ExportTab,

    path_input: Entity<InputState>,
    model_select: Entity<SelectState<Vec<SharedString>>>,
    db_select: Entity<SelectState<Vec<SharedString>>>,
    schema_select: Entity<SelectState<Vec<SharedString>>>,
    version_select: Entity<SelectState<Vec<SharedString>>>,

    databases: Vec<String>,
    selected_db_idx: usize,
    schemas: Vec<String>,
    selected_schema_idx: usize,
    rows: Vec<ExportObjectRow>,

    opts: ExportSqlOptions,
    open_after: bool,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

impl ExportModelSqlDialog {
    fn new(
        panel: Entity<ModelWorkspacePanel>,
        models: Vec<Model>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let active_model_id = panel
            .read(cx)
            .active_model_editor()
            .map(|m| m.read(cx).model_id);
        let selected_model_idx = active_model_id
            .and_then(|id| models.iter().position(|m| m.id == id))
            .unwrap_or(0);
        let default_dir = dirs_default_sql_path(&models[selected_model_idx].name);
        let path_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(default_dir.to_string_lossy().to_string())
        });

        let model_labels: Vec<SharedString> =
            models.iter().map(|m| m.name.clone().into()).collect();
        let model_select = cx.new(|cx| {
            SelectState::new(
                model_labels,
                Some(IndexPath::default().row(selected_model_idx)),
                window,
                cx,
            )
        });
        let db_select = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let schema_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let version_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));

        let mut this = Self {
            _panel: panel,
            models,
            selected_model_idx,
            tab: ExportTab::General,
            path_input,
            model_select,
            db_select,
            schema_select,
            version_select,
            databases: Vec::new(),
            selected_db_idx: 0,
            schemas: Vec::new(),
            selected_schema_idx: 0,
            rows: Vec::new(),
            opts: ExportSqlOptions::default(),
            open_after: false,
            error: None,
            _subs: Vec::new(),
        };

        this.reload_model_selectors(window, cx);

        let sub_model = cx.subscribe_in(
            &this.model_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.models.len()
                {
                    this.selected_model_idx = ix.row;
                    this.reload_model_selectors(window, cx);
                    cx.notify();
                }
            },
        );
        let sub_db = cx.subscribe_in(
            &this.db_select,
            window,
            |this: &mut Self, state, ev, window, cx| {
                if let SelectEvent::Confirm(_) = ev
                    && let Some(ix) = state.read(cx).selected_index(cx)
                    && ix.row < this.databases.len()
                {
                    this.selected_db_idx = ix.row;
                    this.reload_schema_selector(window, cx);
                    cx.notify();
                }
            },
        );
        let sub_schema = cx.subscribe(&this.schema_select, |this: &mut Self, state, ev, cx| {
            if let SelectEvent::Confirm(_) = ev
                && let Some(ix) = state.read(cx).selected_index(cx)
                && ix.row < this.schemas.len()
            {
                this.selected_schema_idx = ix.row;
                this.reload_objects();
                cx.notify();
            }
        });
        let sub_ver = cx.subscribe(&this.version_select, |this: &mut Self, state, ev, cx| {
            if let SelectEvent::Confirm(_) = ev
                && let Some(val) = state.read(cx).selected_value()
            {
                this.opts.server_version = val.to_string();
            }
        });
        this._subs = vec![sub_model, sub_db, sub_schema, sub_ver];
        this
    }

    fn reload_model_selectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = &self.models[self.selected_model_idx];
        self.databases = model.databases.iter().map(|d| d.name.clone()).collect();
        self.selected_db_idx = 0;
        let db_labels: Vec<SharedString> = self
            .databases
            .iter()
            .cloned()
            .map(SharedString::from)
            .collect();
        let db_sel = (!db_labels.is_empty()).then_some(IndexPath::default().row(0));
        self.db_select.update(cx, |s, cx| {
            s.set_items(db_labels, window, cx);
            s.set_selected_index(db_sel, window, cx);
        });

        let versions: Vec<SharedString> = model
            .kind
            .target_driver()
            .map(versions_for_driver)
            .unwrap_or_default()
            .into_iter()
            .map(SharedString::from)
            .collect();
        let target_ver = model.kind.target_version().unwrap_or("");
        let ver_ix = versions
            .iter()
            .position(|v| v.as_ref() == target_ver)
            .unwrap_or(0);
        self.opts.server_version = versions
            .get(ver_ix)
            .map(|v| v.to_string())
            .unwrap_or_default();
        let ver_sel = (!versions.is_empty()).then_some(IndexPath::default().row(ver_ix));
        self.version_select.update(cx, |s, cx| {
            s.set_items(versions, window, cx);
            s.set_selected_index(ver_sel, window, cx);
        });

        self.reload_schema_selector(window, cx);
    }

    fn reload_schema_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = &self.models[self.selected_model_idx];
        self.schemas = model
            .databases
            .get(self.selected_db_idx)
            .map(|db| db.schemas.iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        self.selected_schema_idx = 0;
        let labels: Vec<SharedString> = self
            .schemas
            .iter()
            .map(|s| {
                if s.is_empty() {
                    SharedString::from("(default)")
                } else {
                    SharedString::from(s.clone())
                }
            })
            .collect();
        let sel = (!labels.is_empty()).then_some(IndexPath::default().row(0));
        self.schema_select.update(cx, |s, cx| {
            s.set_items(labels, window, cx);
            s.set_selected_index(sel, window, cx);
        });
        self.reload_objects();
    }

    fn reload_objects(&mut self) {
        self.rows.clear();
        let Some(db) = self
            .models
            .get(self.selected_model_idx)
            .and_then(|m| m.databases.get(self.selected_db_idx))
        else {
            return;
        };
        let Some(schema) = db.schemas.get(self.selected_schema_idx) else {
            return;
        };
        self.opts.database = db.name.clone();
        self.opts.schema = schema.name.clone();

        for t in &schema.tables {
            self.rows.push(ExportObjectRow {
                id: t.id,
                kind: ExportObjectKind::Table,
                name: t.design.name.clone(),
                selected: true,
            });
        }
        for v in &schema.views {
            self.rows.push(ExportObjectRow {
                id: v.id,
                kind: ExportObjectKind::View,
                name: v.name.clone(),
                selected: true,
            });
        }
        for r in &schema.routines {
            let kind = match r.kind {
                crate::document::model::ModelRoutineKind::Procedure => ExportObjectKind::Procedure,
                _ => ExportObjectKind::Function,
            };
            self.rows.push(ExportObjectRow {
                id: r.id,
                kind,
                name: r.name.clone(),
                selected: true,
            });
        }
    }

    fn browse_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model_name = self.models[self.selected_model_idx].name.clone();
        let suggested = format!("{model_name}.sql");
        let dir = PathBuf::from(self.path_input.read(cx).value().to_string())
            .parent()
            .filter(|p| p.exists())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let fut = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut path))) = fut.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("sql");
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.path_input.update(cx, |inp, cx| {
                    inp.set_value(path.to_string_lossy().to_string(), window, cx);
                });
                this.error = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn run_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_path = self.path_input.read(cx).value().trim().to_string();
        if raw_path.is_empty() {
            self.error = Some(t!("er.export_sql.err_no_path").to_string());
            cx.notify();
            return;
        }
        let path = PathBuf::from(&raw_path);
        let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
            self.error = Some(t!("er.export_sql.err_invalid_path").to_string());
            cx.notify();
            return;
        };
        if !parent.exists() {
            self.error = Some(
                t!(
                    "er.export_sql.err_dir_missing",
                    dir = parent.display().to_string()
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        let selected: HashSet<Uuid> = self
            .rows
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.id)
            .collect();
        if selected.is_empty() {
            self.error = Some(t!("er.export_sql.err_no_objects").to_string());
            cx.notify();
            return;
        }

        let model = self.models[self.selected_model_idx].clone();
        let Some(dialect) = model
            .kind
            .target_driver()
            .and_then(|id| DriverRegistry::dialect(cx, id))
        else {
            self.error = Some(t!("er.export_sql.err_no_dialect").to_string());
            cx.notify();
            return;
        };

        let result = match generate_model_sql(
            &model,
            dialect.as_ref(),
            &self.opts,
            &ExportObjectSelection {
                selected_ids: Some(selected),
            },
        ) {
            Ok(r) => r,
            Err(err) => {
                self.error = Some(err);
                cx.notify();
                return;
            }
        };

        let open_after = self.open_after;
        let sql_text = Rc::new(result.sql);
        let stmt_count = result.statement_count;
        let path_rc = Rc::new(path.clone());
        let finish_write = {
            let sql_text = sql_text.clone();
            let path_rc = path_rc.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                if let Err(err) = write_model_sql_atomic(&path_rc, &sql_text) {
                    window.push_notification(err, cx);
                    return;
                }
                window.close_all_dialogs(cx);
                window.push_notification(
                    t!(
                        "er.export_sql.done_toast",
                        count = stmt_count,
                        path = path_rc.display().to_string()
                    )
                    .to_string(),
                    cx,
                );
                if open_after {
                    window.dispatch_action(
                        Box::new(OpenQueryDraft {
                            connection: "".into(),
                            database: "".into(),
                            schema: None,
                            sql: sql_text.as_str().to_string().into(),
                        }),
                        cx,
                    );
                }
            })
        };

        if path.exists() {
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| raw_path.clone());
            window.open_alert_dialog(cx, move |alert, _, _| {
                let finish = finish_write.clone();
                alert
                    .title(t!("er.export_sql.overwrite_title").to_string())
                    .description(
                        t!("er.export_sql.overwrite_body", name = file_name.clone()).to_string(),
                    )
                    .ok_text(t!("er.export_sql.overwrite_btn").to_string())
                    .cancel_text(t!("er.workspace.cancel").to_string())
                    .on_ok(move |_, window, cx| {
                        finish(window, cx);
                        true
                    })
            });
        } else {
            finish_write(window, cx);
        }
    }
}

fn dirs_default_sql_path(model_name: &str) -> PathBuf {
    let safe = model_name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let base = if safe.is_empty() {
        "model".to_string()
    } else {
        safe
    };
    std::env::temp_dir().join(format!("{base}.sql"))
}

impl Render for ExportModelSqlDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body_h = clamped_export_body_height(window);
        let driver_id = self
            .models
            .get(self.selected_model_idx)
            .and_then(|m| m.kind.target_driver())
            .unwrap_or("");
        let dialect = DriverRegistry::dialect(cx, driver_id);
        let supports_drop_cascade = dialect
            .as_ref()
            .is_some_and(|d| d.features().supports_drop_cascade);
        let supports_exclude = dialect
            .as_ref()
            .is_some_and(|d| d.features().supports_exclude);

        let selected_count = self.rows.iter().filter(|r| r.selected).count();

        v_flex()
            .w_full()
            .gap_3()
            .child(
                TabBar::new("export-sql-tabs")
                    .selected_index(if self.tab == ExportTab::General { 0 } else { 1 })
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.tab = if *ix == 0 {
                            ExportTab::General
                        } else {
                            ExportTab::Advanced
                        };
                        cx.notify();
                    }))
                    .child(Tab::new().label(t!("er.export_sql.tab_general").to_string()))
                    .child(Tab::new().label(t!("er.export_sql.tab_advanced").to_string())),
            )
            .child(if self.tab == ExportTab::General {
                v_flex()
                    .h(body_h)
                    .gap_2()
                    .child(
                        FormRow::new(
                            t!("er.export_sql.file_path").to_string(),
                            h_flex()
                                .gap_2()
                                .w_full()
                                .min_w_0()
                                .child(Input::new(&self.path_input).small().flex_1().min_w_0())
                                .child(
                                    Button::new("export-sql-browse")
                                        .xsmall()
                                        .outline()
                                        .label("…")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.browse_path(window, cx);
                                        })),
                                ),
                        )
                        .hug_label(),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().child(
                                    FormRow::new(
                                        t!("er.reverse.target_model").to_string(),
                                        Select::new(&self.model_select).small().w_full(),
                                    )
                                    .hug_label(),
                                ),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    FormRow::new(
                                        t!("er.export_sql.catalog").to_string(),
                                        Select::new(&self.db_select).small().w_full(),
                                    )
                                    .hug_label(),
                                ),
                            ),
                    )
                    .when(self.schemas.iter().any(|s| !s.is_empty()), |col| {
                        col.child(
                            FormRow::new(
                                t!("er.reverse.schema").to_string(),
                                Select::new(&self.schema_select).small().w_full(),
                            )
                            .hug_label(),
                        )
                    })
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .text_color(p.label_secondary)
                                    .child(
                                        t!(
                                            "er.reverse.selected_count",
                                            selected = selected_count,
                                            total = self.rows.len()
                                        )
                                        .to_string(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("export-sql-select-all")
                                            .xsmall()
                                            .outline()
                                            .label(t!("er.reverse.select_all").to_string())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                for row in &mut this.rows {
                                                    row.selected = true;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("export-sql-deselect-all")
                                            .xsmall()
                                            .outline()
                                            .label(t!("er.reverse.deselect_all").to_string())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                for row in &mut this.rows {
                                                    row.selected = false;
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .rounded_md()
                            .border_1()
                            .border_color(p.separator)
                            .bg(p.control_bg)
                            .overflow_y_scrollbar()
                            .children(self.rows.iter().enumerate().map(|(ix, row)| {
                                let icon = match row.kind {
                                    ExportObjectKind::Table => "table",
                                    ExportObjectKind::View => "eye",
                                    ExportObjectKind::Function | ExportObjectKind::Procedure => {
                                        "square-function"
                                    }
                                };
                                h_flex()
                                    .h(tokens::model::IMPORT_TREE_ROW_HEIGHT.rems())
                                    .px_2()
                                    .gap_2()
                                    .items_center()
                                    .border_b_1()
                                    .border_color(p.grid_line)
                                    .child(
                                        Checkbox::new(("export-obj-chk", ix))
                                            .checked(row.selected)
                                            .on_click(cx.listener(move |this, v, _, cx| {
                                                if let Some(r) = this.rows.get_mut(ix) {
                                                    r.selected = *v;
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(lucide(icon).text_color(p.icon_blue))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(tokens::font::SIZE_BODY.rems())
                                            .text_color(p.label)
                                            .child(truncated(
                                                ("export-obj-name", ix),
                                                row.name.clone(),
                                            )),
                                    )
                            })),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .h(body_h)
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(p.separator)
                    .bg(p.control_bg)
                    .overflow_y_scrollbar()
                    .child(
                        FormRow::new(
                            t!("er.export_sql.server_version").to_string(),
                            Select::new(&self.version_select).small().w_full(),
                        )
                        .hug_label(),
                    )
                    .child(
                        Checkbox::new("export-opt-schema")
                            .label(t!("er.export_sql.opt_include_schema").to_string())
                            .checked(self.opts.include_schema_name)
                            .on_click(cx.listener(|this, v, _, cx| {
                                this.opts.include_schema_name = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("export-opt-drop")
                            .label(t!("er.export_sql.opt_include_drop").to_string())
                            .checked(self.opts.include_drop_sql)
                            .on_click(cx.listener(|this, v, _, cx| {
                                this.opts.include_drop_sql = *v;
                                if !*v {
                                    this.opts.drop_cascade = false;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div().pl_5().child(
                            Checkbox::new("export-opt-drop-cascade")
                                .disabled(!self.opts.include_drop_sql || !supports_drop_cascade)
                                .label(t!("er.export_sql.opt_drop_cascade").to_string())
                                .checked(self.opts.drop_cascade && supports_drop_cascade)
                                .on_click(cx.listener(|this, v, _, cx| {
                                    this.opts.drop_cascade = *v;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        Checkbox::new("export-opt-pk")
                                            .label(t!("er.export_sql.opt_primary_keys").to_string())
                                            .checked(self.opts.include_primary_keys)
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.opts.include_primary_keys = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("export-opt-indexes")
                                            .label(t!("er.export_sql.opt_indexes").to_string())
                                            .checked(self.opts.include_indexes)
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.opts.include_indexes = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("export-opt-fk")
                                            .label(t!("er.export_sql.opt_foreign_keys").to_string())
                                            .checked(self.opts.include_foreign_keys)
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.opts.include_foreign_keys = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("export-opt-uniques")
                                            .label(t!("er.export_sql.opt_uniques").to_string())
                                            .checked(self.opts.include_uniques)
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.opts.include_uniques = *v;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        Checkbox::new("export-opt-checks")
                                            .label(t!("er.export_sql.opt_checks").to_string())
                                            .checked(self.opts.include_checks)
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.opts.include_checks = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("export-opt-triggers")
                                            .label(t!("er.export_sql.opt_triggers").to_string())
                                            .checked(self.opts.include_triggers)
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.opts.include_triggers = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("export-opt-charset")
                                            .label(t!("er.export_sql.opt_charset").to_string())
                                            .checked(self.opts.include_character_set)
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.opts.include_character_set = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("export-opt-autoinc")
                                            .label(
                                                t!("er.export_sql.opt_auto_increment").to_string(),
                                            )
                                            .checked(self.opts.include_auto_increment)
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.opts.include_auto_increment = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .when(supports_exclude, |col| {
                                        col.child(
                                            Checkbox::new("export-opt-excludes")
                                                .label(t!("er.export_sql.opt_excludes").to_string())
                                                .checked(self.opts.include_excludes)
                                                .on_click(cx.listener(|this, v, _, cx| {
                                                    this.opts.include_excludes = *v;
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .into_any_element()
            })
            .when_some(self.error.as_ref(), |col, err| {
                col.child(Alert::error("export-sql-error", err.clone()))
            })
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        Checkbox::new("export-sql-open-after")
                            .label(t!("er.export_sql.open_after").to_string())
                            .checked(self.open_after)
                            .on_click(cx.listener(|this, v, _, cx| {
                                this.open_after = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("export-sql-cancel")
                                    .outline()
                                    .label(t!("er.workspace.cancel").to_string())
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("export-sql-ok")
                                    .primary()
                                    .label(t!("er.workspace.ok").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run_export(window, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}
