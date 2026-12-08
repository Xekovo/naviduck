//! "Export Result" dialog (`F-IO-003`, 60-import-export.md §4.3).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::ExportResultSet;
use naviduck_app_state::registry::{FormatRegistry, TransferFormat};
use naviduck_app_state::workspace::Workspace;
use naviduck_model::transfer::{
    CancelFlag, CsvOptions, ExcelOptions, ExportDataset, ExportScope, FormatOptions, HtmlOptions,
    JsonOptions, LineEnding, MarkdownOptions, SqlInsertOptions, TransferError, TransferStats,
    TxtOptions, XmlOptions,
};
use naviduck_session::sessions::Sessions;
use naviduck_sql::dialect::Dialect;
use naviduck_ui::skin::{FormRow, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::codec::DialectSqlSyntax;
use crate::encoding::TextEncoding;
use crate::io::AtomicFileWriter;
use crate::ui::custom_options::{CustomOptionsState, render_custom_options};
use crate::ui::encoding_display_name;

#[derive(Clone)]
struct RegisteredFormat {
    id: SharedString,
    extension: String,
    format: Arc<dyn TransferFormat>,
}

enum ExportPhase {
    Configuring,
    ConfirmOverwrite(PathBuf),
    Running,
    Done { path: PathBuf, stats: TransferStats },
    Cancelled,
    Failed(String),
}

const DELIMITERS: &[(u8, &str)] = &[
    (b',', "transfer.export_result.delim.comma"),
    (b'\t', "transfer.export_result.delim.tab"),
    (b';', "transfer.export_result.delim.semicolon"),
    (b'|', "transfer.export_result.delim.pipe"),
];

const LINE_ENDINGS: &[(LineEnding, &str)] = &[
    (LineEnding::Lf, "transfer.export_result.line_ending.lf"),
    (LineEnding::Crlf, "transfer.export_result.line_ending.crlf"),
];

/// Opens the "Export Result" dialog (`540 × 430`) from a grid viewer or query result tab.
pub fn open_export_result_dialog(action: ExportResultSet, window: &mut Window, cx: &mut App) {
    let scope = action.scope.clone().or_else(|| {
        let sel = Workspace::global(cx).read(cx).selection();
        sel.scope().or_else(|| {
            sel.connection_id()
                .map(|cid| naviduck_model::object::Scope::new(cid.clone(), String::new(), None))
        })
    });
    let dialect = scope
        .as_ref()
        .and_then(|s| Sessions::global(cx).read(cx).dialect(&s.connection));
    let has_dialect = dialect.is_some();

    let mut formats = Vec::new();
    for (_, _, entry) in cx.global::<FormatRegistry>().iter() {
        let fmt = entry.format().clone();
        if fmt.supports_result_set_export(has_dialect) {
            let meta = fmt.meta();
            let ext = meta
                .extensions
                .first()
                .cloned()
                .unwrap_or_else(|| "txt".into());
            formats.push(RegisteredFormat {
                id: meta.id.clone().into(),
                extension: ext,
                format: fmt,
            });
        }
    }

    let view =
        cx.new(|cx| ExportResultDialog::new(action, scope.as_ref(), dialect, formats, window, cx));
    let watch = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let busy = matches!(watch.read(cx).phase, ExportPhase::Running);
        dialog
            .w(tokens::transfer::EXPORT_RESULT_WIDTH.to_pixels(window.rem_size()))
            .title(t!("transfer.export_result.title").to_string())
            .close_button(!busy)
            .keyboard(!busy)
            .child(view.clone())
    });
}

pub(crate) struct ExportResultDialog {
    dataset: Arc<ExportDataset>,
    schema_name: Option<String>,
    dialect: Option<Arc<dyn Dialect>>,
    formats: Vec<RegisteredFormat>,
    format_select: Entity<SelectState<Vec<SharedString>>>,
    encoding_select: Entity<SelectState<Vec<SharedString>>>,
    delim_select: Entity<SelectState<Vec<SharedString>>>,
    eol_select: Entity<SelectState<Vec<SharedString>>>,
    scope: ExportScope,
    csv_headers: bool,
    csv_null_as_literal: bool,
    json_legacy: bool,
    xml_attrs: bool,
    table_input: Entity<InputState>,
    sql_columns: bool,
    sql_transaction: bool,
    custom_options: CustomOptionsState,
    path_input: Entity<InputState>,
    phase: ExportPhase,
    cancel_flag: Arc<CancelFlag>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl ExportResultDialog {
    fn new(
        action: ExportResultSet,
        resolved_scope: Option<&naviduck_model::object::Scope>,
        dialect: Option<Arc<dyn Dialect>>,
        formats: Vec<RegisteredFormat>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let default_scope = ExportScope::All;
        let fmt_labels: Vec<SharedString> =
            formats.iter().map(|f| f.format.display_name()).collect();
        let format_select = cx.new(|cx| {
            let sel = (!fmt_labels.is_empty()).then(|| IndexPath::default().row(0));
            SelectState::new(fmt_labels, sel, window, cx)
        });
        let encodings: Vec<SharedString> = TextEncoding::EXPORT_CHOICES
            .iter()
            .copied()
            .map(encoding_display_name)
            .collect();
        let encoding_select =
            cx.new(|cx| SelectState::new(encodings, Some(IndexPath::default().row(0)), window, cx));
        let delim_labels = vec![
            t!("transfer.export_result.delim.comma").to_string().into(),
            t!("transfer.export_result.delim.tab").to_string().into(),
            t!("transfer.export_result.delim.semicolon")
                .to_string()
                .into(),
            t!("transfer.export_result.delim.pipe").to_string().into(),
        ];
        let delim_select = cx.new(|cx| {
            SelectState::new(delim_labels, Some(IndexPath::default().row(0)), window, cx)
        });
        let eol_labels = vec![
            t!("transfer.export_result.line_ending.lf")
                .to_string()
                .into(),
            t!("transfer.export_result.line_ending.crlf")
                .to_string()
                .into(),
        ];
        let eol_select = cx
            .new(|cx| SelectState::new(eol_labels, Some(IndexPath::default().row(0)), window, cx));

        let table_default = action
            .table_name
            .as_ref()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "result".to_string());
        let table_input = cx.new(|cx| InputState::new(window, cx).default_value(table_default));

        let default_ext = formats
            .first()
            .map(|f| f.extension.as_str())
            .unwrap_or("csv");
        let base_dir = dirs_default();
        let clean_title = sanitize_filename(&action.title);
        let initial_path = base_dir
            .join(format!("{clean_title}.{default_ext}"))
            .to_string_lossy()
            .into_owned();
        let path_input = cx.new(|cx| InputState::new(window, cx).default_value(initial_path));

        let schema_name = resolved_scope.and_then(|s| s.schema.clone());
        let _subs = vec![
            cx.observe(&path_input, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &format_select,
                window,
                |this, _, _: &SelectEvent<Vec<SharedString>>, window, cx| {
                    this.on_format_changed(window, cx);
                },
            ),
        ];

        let mut custom_options = CustomOptionsState::default();
        if let Some(first) = formats.first() {
            custom_options.sync(first.format.options_schema(), window, cx);
        }

        Self {
            dataset: action.dataset,
            schema_name,
            dialect,
            formats,
            format_select,
            encoding_select,
            delim_select,
            eol_select,
            scope: default_scope,
            csv_headers: true,
            csv_null_as_literal: false,
            json_legacy: false,
            xml_attrs: false,
            table_input,
            sql_columns: true,
            sql_transaction: true,
            custom_options,
            path_input,
            phase: ExportPhase::Configuring,
            cancel_flag: Arc::new(CancelFlag::new(false)),
            task: None,
            _subs,
        }
    }

    fn selected_format(&self, cx: &App) -> Option<&RegisteredFormat> {
        let idx = self
            .format_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        self.formats.get(idx)
    }

    fn on_format_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ext, schema)) = self
            .selected_format(cx)
            .map(|f| (f.extension.clone(), f.format.options_schema().to_vec()))
        else {
            return;
        };
        self.custom_options.sync(&schema, window, cx);
        let current = self.path_input.read(cx).value().to_string();
        if current.trim().is_empty() {
            cx.notify();
            return;
        }
        let mut path = PathBuf::from(&current);
        path.set_extension(&ext);
        let next = path.to_string_lossy().into_owned();
        if next != current {
            self.path_input
                .update(cx, |s, cx| s.set_value(next, window, cx));
        }
        cx.notify();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.path_input.read(cx).value().to_string();
        let current_path = PathBuf::from(&current);
        let dir = current_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
            .to_path_buf();
        let ext = self
            .selected_format(cx)
            .map(|f| f.extension.as_str())
            .unwrap_or("csv");
        let mut suggested_path = current_path;
        suggested_path.set_extension(ext);
        let suggested = suggested_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("result.csv")
            .to_string();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        let input = self.path_input.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let text = path.to_string_lossy().into_owned();
                let _ = input.update_in(cx, |s, window, cx| s.set_value(text, window, cx));
            }
        })
        .detach();
    }

    fn selected_encoding(&self, cx: &App) -> TextEncoding {
        let idx = self
            .encoding_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        TextEncoding::EXPORT_CHOICES
            .get(idx)
            .copied()
            .unwrap_or(TextEncoding::Utf8)
    }

    fn build_options(&self, format_id: &str, cx: &App) -> FormatOptions {
        let delim_idx = self
            .delim_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        let eol_idx = self
            .eol_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        let encoding = self.selected_encoding(cx);
        let delim = DELIMITERS.get(delim_idx).map_or(b',', |(b, _)| *b);
        let eol = LINE_ENDINGS
            .get(eol_idx)
            .map_or(LineEnding::Lf, |(e, _)| *e);
        let null_marker = if self.csv_null_as_literal {
            "NULL".into()
        } else {
            String::new()
        };
        let utf8_bom = matches!(encoding, TextEncoding::Utf8Bom);
        match format_id {
            "sql" => FormatOptions::SqlInsert(SqlInsertOptions {
                table_name: self.table_input.read(cx).value().trim().to_string(),
                schema_name: self.schema_name.clone(),
                include_column_list: self.sql_columns,
                batch_rows: 100,
                wrap_transaction: self.sql_transaction,
                ..Default::default()
            }),
            "csv" => FormatOptions::Csv(CsvOptions {
                delimiter: delim,
                quote: Some(b'"'),
                line_ending: eol,
                include_headers: self.csv_headers,
                null_marker,
                utf8_bom,
                ..Default::default()
            }),
            "txt" => FormatOptions::Txt(TxtOptions {
                delimiter: delim,
                quote: Some(b'"'),
                line_ending: eol,
                include_headers: self.csv_headers,
                null_marker,
                utf8_bom,
                ..Default::default()
            }),
            "xlsx" => FormatOptions::Excel(ExcelOptions {
                include_headers: self.csv_headers,
                ..Default::default()
            }),
            "json" => FormatOptions::Json(JsonOptions {
                legacy_records_wrapper: self.json_legacy,
                pretty: true,
                ..Default::default()
            }),
            "xml" => FormatOptions::Xml(XmlOptions {
                use_attributes: self.xml_attrs,
                ..Default::default()
            }),
            "html" => FormatOptions::Html(HtmlOptions {
                include_headers: self.csv_headers,
                null_marker,
                utf8_bom,
                ..Default::default()
            }),
            "markdown" => FormatOptions::Markdown(MarkdownOptions {
                include_headers: self.csv_headers,
                null_marker: if self.csv_null_as_literal {
                    "NULL".into()
                } else {
                    String::new()
                },
                ..Default::default()
            }),
            other => {
                let _ = other;
                let schema = self
                    .selected_format(cx)
                    .map(|f| f.format.options_schema())
                    .unwrap_or(&[]);
                FormatOptions::CustomJson(self.custom_options.to_json_string(schema, cx))
            }
        }
    }

    fn request_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.phase, ExportPhase::Running) {
            return;
        }
        let path_text = self.path_input.read(cx).value().trim().to_string();
        if path_text.is_empty() {
            return;
        }
        let target = PathBuf::from(&path_text);
        if target.exists() {
            self.phase = ExportPhase::ConfirmOverwrite(target);
            cx.notify();
            return;
        }
        self.start_export(target, window, cx);
    }

    fn start_export(&mut self, target: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fmt) = self.selected_format(cx).cloned() else {
            return;
        };
        if cx.global::<FormatRegistry>().get(&fmt.id).is_none() {
            self.phase = ExportPhase::Failed(
                t!("transfer.wizard.format_unavailable", id = fmt.id).to_string(),
            );
            cx.notify();
            return;
        }
        let encoding = self.selected_encoding(cx).label().to_string();
        let options = self.build_options(&fmt.id, cx);
        let sliced = self.dataset.sliced(self.scope);
        let dialect = self.dialect.clone();

        self.cancel_flag = Arc::new(CancelFlag::new(false));
        let cancel = self.cancel_flag.clone();
        self.phase = ExportPhase::Running;

        let target_clone = target.clone();
        let handle = naviduck_db::runtime::spawn(async move {
            tokio::task::spawn_blocking(move || {
                let mut writer = AtomicFileWriter::create(&target_clone)?;
                let syntax_guard = dialect.as_deref().map(|d| DialectSqlSyntax {
                    dialect: d,
                    connection_scope: None,
                });
                let syntax_ref = syntax_guard
                    .as_ref()
                    .map(|s| s as &dyn naviduck_model::transfer::SqlSyntax);
                let stats = fmt.format.export_result_set(
                    &sliced,
                    &options,
                    &encoding,
                    syntax_ref,
                    &mut writer,
                    &cancel,
                )?;
                writer.commit()?;
                Ok::<TransferStats, TransferError>(stats)
            })
            .await
            .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?
        });

        let task = cx.spawn_in(window, async move |this, cx| {
            let outcome = match handle.await {
                Ok(res) => res,
                Err(err) => Err(TransferError::Io(std::io::Error::other(err.to_string()))),
            };
            let _ = this.update(cx, |this, cx| {
                this.task = None;
                this.phase = match outcome {
                    Ok(stats) => ExportPhase::Done {
                        path: target,
                        stats,
                    },
                    Err(TransferError::Cancelled) => ExportPhase::Cancelled,
                    Err(err) => ExportPhase::Failed(err.to_string()),
                };
                cx.notify();
            });
        });
        self.task = Some(task);
        cx.notify();
    }

    fn cancel_export(&mut self, cx: &mut Context<Self>) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        cx.notify();
    }
}

fn dirs_default() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| {
            let desktop = h.join("Desktop");
            if desktop.is_dir() { desktop } else { h }
        })
        .unwrap_or_else(std::env::temp_dir)
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "result".into()
    } else {
        trimmed.to_string()
    }
}

impl Render for ExportResultDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = matches!(self.phase, ExportPhase::Running);
        let has_selection = self.dataset.selection.is_some();
        let all_rows = self.dataset.row_count_for(ExportScope::All);
        let sel_rows = self.dataset.row_count_for(ExportScope::Selection);
        let selected_fmt = self.selected_format(cx);
        let selected_fmt_id = selected_fmt
            .map(|f| f.id.clone())
            .unwrap_or_else(|| "csv".into());
        let supports_encoding =
            selected_fmt.is_none_or(|f| f.format.meta().capabilities.supports_encoding);
        let has_path = !self.path_input.read(cx).value().trim().is_empty();

        v_flex()
            .w_full()
            .min_w_0()
            .gap(tokens::form::ROW_GAP.rems())
            .when(self.dataset.blob_placeholder_count > 0, |el| {
                el.child(
                    div()
                        .w_full()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.icon_orange)
                        .text_color(p.icon_orange)
                        .child(
                            t!(
                                "transfer.export_result.blob_notice",
                                count = self.dataset.blob_placeholder_count
                            )
                            .to_string(),
                        ),
                )
            })
            .child(
                FormRow::new(
                    t!("transfer.export_result.scope").to_string(),
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("export-scope-all")
                                .small()
                                .when(self.scope == ExportScope::All, |b| b.primary())
                                .label(
                                    t!("transfer.export_result.scope_all", rows = all_rows)
                                        .to_string(),
                                )
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.scope = ExportScope::All;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("export-scope-selection")
                                .small()
                                .when(self.scope == ExportScope::Selection, |b| b.primary())
                                .label(
                                    t!("transfer.export_result.scope_selection", rows = sel_rows)
                                        .to_string(),
                                )
                                .disabled(busy || !has_selection)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.scope = ExportScope::Selection;
                                    cx.notify();
                                })),
                        ),
                )
                .hug_label(),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.export_result.format").to_string(),
                                Select::new(&self.format_select).small().disabled(busy),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.export_result.encoding").to_string(),
                                Select::new(&self.encoding_select)
                                    .small()
                                    .disabled(busy || !supports_encoding),
                            )
                            .hug_label(),
                        ),
                    ),
            )
            .when(matches!(selected_fmt_id.as_ref(), "csv" | "txt"), |el| {
                el.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_4()
                        .child(
                            div().flex_1().min_w_0().child(
                                FormRow::new(
                                    t!("transfer.export_result.delimiter").to_string(),
                                    Select::new(&self.delim_select).small().disabled(busy),
                                )
                                .hug_label(),
                            ),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                FormRow::new(
                                    t!("transfer.export_result.line_ending").to_string(),
                                    Select::new(&self.eol_select).small().disabled(busy),
                                )
                                .hug_label(),
                            ),
                        ),
                )
                .child(
                    h_flex()
                        .gap_4()
                        .child(
                            Checkbox::new("export-csv-headers")
                                .label(t!("transfer.export_result.include_headers").to_string())
                                .checked(self.csv_headers)
                                .disabled(busy)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.csv_headers = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("export-csv-null")
                                .label(t!("transfer.export_result.null_as_literal").to_string())
                                .checked(self.csv_null_as_literal)
                                .disabled(busy)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.csv_null_as_literal = *checked;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(
                matches!(selected_fmt_id.as_ref(), "xlsx" | "html" | "markdown"),
                |el| {
                    el.child(
                        h_flex().gap_4().child(
                            Checkbox::new("export-headers-opt")
                                .label(t!("transfer.export_result.include_headers").to_string())
                                .checked(self.csv_headers)
                                .disabled(busy)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.csv_headers = *checked;
                                    cx.notify();
                                })),
                        ),
                    )
                },
            )
            .when(selected_fmt_id.as_ref() == "json", |el| {
                el.child(
                    Checkbox::new("export-json-legacy")
                        .label(t!("transfer.wizard.json_legacy").to_string())
                        .checked(self.json_legacy)
                        .disabled(busy)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.json_legacy = *checked;
                            cx.notify();
                        })),
                )
            })
            .when(selected_fmt_id.as_ref() == "xml", |el| {
                el.child(
                    Checkbox::new("export-xml-attrs")
                        .label(t!("transfer.wizard.xml_use_attrs").to_string())
                        .checked(self.xml_attrs)
                        .disabled(busy)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.xml_attrs = *checked;
                            cx.notify();
                        })),
                )
            })
            .when(selected_fmt_id.as_ref() == "sql", |el| {
                el.child(
                    FormRow::new(
                        t!("transfer.export_result.table_name").to_string(),
                        Input::new(&self.table_input).small().disabled(busy),
                    )
                    .hug_label(),
                )
                .child(
                    h_flex()
                        .gap_4()
                        .child(
                            Checkbox::new("export-sql-cols")
                                .label(t!("transfer.export_result.include_column_list").to_string())
                                .checked(self.sql_columns)
                                .disabled(busy)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.sql_columns = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("export-sql-tx")
                                .label(t!("transfer.export_result.wrap_transaction").to_string())
                                .checked(self.sql_transaction)
                                .disabled(busy)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.sql_transaction = *checked;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(
                self.selected_format(cx).and_then(|f| {
                    render_custom_options(
                        "export-result-opt",
                        &self.custom_options,
                        f.format.options_schema(),
                        busy,
                        |this, key, checked, cx| {
                            this.custom_options.set_bool(key, checked);
                            cx.notify();
                        },
                        cx,
                    )
                }),
                |el, plugin_opts| el.child(plugin_opts),
            )
            .child(
                FormRow::new(
                    t!("transfer.export_result.file").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.path_input).small().disabled(busy)),
                        )
                        .child(
                            Button::new("export-choose")
                                .small()
                                .label(t!("transfer.export_result.choose_file").to_string())
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse(window, cx);
                                })),
                        ),
                )
                .hug_label(),
            )
            .when_some(
                match &self.phase {
                    ExportPhase::ConfirmOverwrite(p) => Some(p.clone()),
                    _ => None,
                },
                |el, existing| {
                    let display = existing.to_string_lossy().into_owned();
                    let target_for_confirm = existing.clone();
                    el.child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(p.icon_orange)
                            .child(
                                div().text_color(p.icon_orange).child(
                                    t!("transfer.export_result.overwrite_body", path = display)
                                        .to_string(),
                                ),
                            )
                            .child(
                                h_flex()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        Button::new("export-overwrite-cancel")
                                            .small()
                                            .label(
                                                t!("transfer.export_result.cancel_btn").to_string(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.phase = ExportPhase::Configuring;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("export-overwrite-confirm")
                                            .small()
                                            .danger()
                                            .label(
                                                t!("transfer.export_result.overwrite_confirm")
                                                    .to_string(),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.start_export(
                                                    target_for_confirm.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when(busy, |el| {
                el.child(
                    Progress::new("export-result-progress")
                        .w_full()
                        .loading(true),
                )
            })
            .when_some(
                match &self.phase {
                    ExportPhase::Done { path, stats } => Some((path.clone(), stats.clone())),
                    _ => None,
                },
                |el, (done_path, stats)| {
                    let path_text = done_path.to_string_lossy().into_owned();
                    let open_target = done_path.clone();
                    let reveal_target = done_path.clone();
                    el.child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(p.success)
                            .child(
                                truncated(
                                    "export-done-msg",
                                    t!(
                                        "transfer.export_result.done",
                                        rows = stats.rows_written,
                                        bytes = stats.bytes_written,
                                        path = path_text
                                    )
                                    .to_string(),
                                )
                                .text_color(p.success),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("export-open-file")
                                            .small()
                                            .label(
                                                t!("transfer.export_result.open_file").to_string(),
                                            )
                                            .on_click(move |_, _, cx| {
                                                cx.open_with_system(&open_target);
                                            }),
                                    )
                                    .child(
                                        Button::new("export-reveal-file")
                                            .small()
                                            .label(
                                                t!("transfer.export_result.reveal_file")
                                                    .to_string(),
                                            )
                                            .on_click(move |_, _, cx| {
                                                cx.reveal_path(&reveal_target);
                                            }),
                                    ),
                            ),
                    )
                },
            )
            .when(matches!(self.phase, ExportPhase::Cancelled), |el| {
                el.child(
                    div()
                        .text_color(p.icon_orange)
                        .child(t!("transfer.export_result.cancelled").to_string()),
                )
            })
            .when_some(
                match &self.phase {
                    ExportPhase::Failed(err) => Some(err.clone()),
                    _ => None,
                },
                |el, err| {
                    el.child(
                        truncated(
                            "export-error-msg",
                            t!("transfer.export_result.failed", error = err).to_string(),
                        )
                        .text_color(p.danger),
                    )
                },
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("export-close")
                            .label(t!("transfer.export_result.close_btn").to_string())
                            .disabled(busy)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .when(busy, |row| {
                        row.child(
                            Button::new("export-cancel")
                                .danger()
                                .label(t!("transfer.export_result.cancel_btn").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_export(cx);
                                })),
                        )
                    })
                    .when(!busy, |row| {
                        let fmt_available = self
                            .selected_format(cx)
                            .is_some_and(|f| cx.global::<FormatRegistry>().get(&f.id).is_some());
                        row.child(
                            Button::new("export-start")
                                .primary()
                                .label(t!("transfer.export_result.export_btn").to_string())
                                .disabled(!has_path || !fmt_available)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.request_export(window, cx);
                                })),
                        )
                    }),
            )
    }
}
