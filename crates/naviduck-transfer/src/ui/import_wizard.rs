//! 8-Step Import Wizard modal dialog (`F-IO-001`, `754 × 506`, + `441 × 222` Advanced modal,
//! 60-import-export.md §4.6.2).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, div,
};
use naviduck_app_state::actions::OpenImportWizard;
use naviduck_app_state::registry::FormatRegistry;
use naviduck_app_state::workspace::Workspace;
use naviduck_db::{CancelHandle, ColumnInfo};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    BinaryEncoding, CsvOptions, DataFormatOptions, DateOrder, ExcelOptions, FieldMapping,
    FormatOptions, ImportAdvancedOptions, ImportInspection, ImportMode, ImportStats,
    ImportWizardProfileData, JsonOptions, LineEnding, TableMapping, TextFieldMode, TxtOptions,
    XmlOptions,
};
use naviduck_session::sessions::{Sessions, SessionsEvent, SharedSession};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::skin::{FormRow, form_note, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::codec::value_format::format_datetime_preview;
use crate::encoding::TextEncoding;
use crate::pipeline::import::{
    ImportTableJob, ImportWizardConfig, ImportWizardEvent, ImportWizardReport, run_import_wizard,
};
use crate::pipeline::mapping::{
    clear_field_matches, infer_field_mappings, match_fields_by_order, preview_parsed_rows,
    smart_match_fields,
};
use crate::profile::{ProfileSubdir, list_profiles, load_import_profile, save_import_profile};
use crate::ui::bridge::{
    FormatImportBridge, WizardFormatItem, binary_encoding_label, clamped_body_height,
    clamped_width, date_order_label, import_mode_desc, import_mode_label, list_wizard_formats,
    resolve_wizard_scope,
};
use crate::ui::custom_options::{CustomOptionsState, render_custom_options};
use crate::ui::encoding_display_name;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImportStep {
    Format = 0,
    Files = 1,
    RecordFormat = 2,
    FormatOptions = 3,
    MapTables = 4,
    MapFields = 5,
    ImportMode = 6,
    Execute = 7,
}

impl ImportStep {
    const ALL: &'static [Self] = &[
        Self::Format,
        Self::Files,
        Self::RecordFormat,
        Self::FormatOptions,
        Self::MapTables,
        Self::MapFields,
        Self::ImportMode,
        Self::Execute,
    ];

    fn number(self) -> usize {
        self as usize + 1
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ImportRunPhase {
    Idle,
    ConfirmCopy,
    Connecting,
    Running { current_table: String },
    Finished,
    Cancelled,
    Aborted(String),
}

#[derive(Clone)]
struct DiscoveredSource {
    file_path: String,
    source_id: String,
    display_name: String,
    headers: Vec<String>,
    sample_rows: Vec<Vec<Option<String>>>,
    selected: bool,
}

const DATE_ORDERS: &[DateOrder] = &[
    DateOrder::Ymd,
    DateOrder::Mdy,
    DateOrder::Dmy,
    DateOrder::Ydm,
    DateOrder::Dym,
    DateOrder::Myd,
];
const BINARY_ENCODINGS: &[BinaryEncoding] = &[
    BinaryEncoding::HexPrefix,
    BinaryEncoding::Base64,
    BinaryEncoding::None,
];

/// Opens the 8-step Import Wizard (`754 × 506`).
pub fn open_import_wizard(action: OpenImportWizard, window: &mut Window, cx: &mut App) {
    let scope = resolve_wizard_scope(action.scope.clone(), cx);
    let dialect = scope
        .as_ref()
        .and_then(|s| Sessions::global(cx).read(cx).dialect(&s.connection));
    let formats = list_wizard_formats(cx, true, dialect.is_some());
    let view = cx.new(|cx| ImportWizardDialog::new(action, scope, dialect, formats, window, cx));
    let watch = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let busy = watch.read(cx).is_busy();
        dialog
            .w(clamped_width(tokens::transfer::IMPORT_WIZARD_WIDTH, window))
            .title(t!("transfer.import_wizard.title").to_string())
            .close_button(!busy)
            .keyboard(!busy)
            .child(view.clone())
    });
}

pub(crate) struct ImportWizardDialog {
    scope: Option<Scope>,
    dialect: Option<Arc<dyn Dialect>>,
    prefill_table: Option<String>,
    formats: Vec<WizardFormatItem>,
    selected_format_idx: usize,
    step: ImportStep,

    // Step 2: Files & encoding
    files: Vec<PathBuf>,
    path_input: Entity<InputState>,
    encoding_select: Entity<SelectState<Vec<SharedString>>>,
    inspect_error: Option<String>,

    // Step 3: Record / Tag / Sheet options
    plain_mode: TextFieldMode,
    delim_select: Entity<SelectState<Vec<SharedString>>>,
    eol_select: Entity<SelectState<Vec<SharedString>>>,
    fixed_breaks: Vec<usize>,
    available_tags: Vec<String>,
    tag_input: Entity<InputState>,
    xml_attrs_as_fields: bool,
    inspect_warnings: Vec<String>,
    discovered: Vec<DiscoveredSource>,

    // Step 4: Format options
    has_headers: bool,
    header_row_input: Entity<InputState>,
    first_row_input: Entity<InputState>,
    last_row_input: Entity<InputState>,
    data_format: DataFormatOptions,
    date_order_select: Entity<SelectState<Vec<SharedString>>>,
    binary_enc_select: Entity<SelectState<Vec<SharedString>>>,
    date_sep_input: Entity<InputState>,
    time_sep_input: Entity<InputState>,
    decimal_input: Entity<InputState>,
    custom_options: CustomOptionsState,

    // Step 5: Table mappings + existing table metadata
    existing_tables: Vec<String>,
    table_columns_cache: HashMap<String, Vec<ColumnInfo>>,
    table_mappings: Vec<TableMapping>,

    // Step 6: Field mappings + 20-row preview
    field_mappings: HashMap<String, Vec<FieldMapping>>,
    active_map_idx: usize,

    // Step 7: Import mode + Advanced 441x222 overlay
    mode: ImportMode,
    advanced: ImportAdvancedOptions,
    show_advanced: bool,
    max_kb_input: Entity<InputState>,

    // Profiles
    profile_name_input: Entity<InputState>,
    saved_profiles: Vec<String>,
    profile_select: Entity<SelectState<Vec<SharedString>>>,
    profile_notice: Option<String>,
    missing_profile_format: Option<String>,

    // Step 8: Execution
    phase: ImportRunPhase,
    stats: ImportStats,
    logs: Vec<SharedString>,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl ImportWizardDialog {
    fn new(
        action: OpenImportWizard,
        scope: Option<Scope>,
        dialect: Option<Arc<dyn Dialect>>,
        formats: Vec<WizardFormatItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected_format_idx = action
            .paths
            .first()
            .and_then(|p| p.extension()?.to_str())
            .and_then(|ext| {
                formats.iter().position(|f| {
                    f.format
                        .meta()
                        .extensions
                        .iter()
                        .any(|e| e.eq_ignore_ascii_case(ext))
                })
            })
            .unwrap_or(0);

        let path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("transfer.import_wizard.path_placeholder").to_string())
        });
        let encodings: Vec<SharedString> = TextEncoding::RUN_SQL_CHOICES
            .iter()
            .copied()
            .map(encoding_display_name)
            .collect();
        let encoding_select =
            cx.new(|cx| SelectState::new(encodings, Some(IndexPath::default().row(0)), window, cx));

        let delim_labels: Vec<SharedString> = vec![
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
        let eol_labels: Vec<SharedString> = vec![
            t!("transfer.export_result.line_ending.lf")
                .to_string()
                .into(),
            t!("transfer.export_result.line_ending.crlf")
                .to_string()
                .into(),
        ];
        let eol_select = cx
            .new(|cx| SelectState::new(eol_labels, Some(IndexPath::default().row(0)), window, cx));

        let tag_input = cx.new(|cx| InputState::new(window, cx).default_value("RECORD"));
        let header_row_input = cx.new(|cx| InputState::new(window, cx).default_value("1"));
        let first_row_input = cx.new(|cx| InputState::new(window, cx).default_value("2"));
        let last_row_input = cx.new(|cx| InputState::new(window, cx));

        let df = DataFormatOptions::default();
        let date_order_labels: Vec<SharedString> = DATE_ORDERS
            .iter()
            .copied()
            .map(|o| SharedString::from(date_order_label(o)))
            .collect();
        let date_order_select = cx.new(|cx| {
            SelectState::new(
                date_order_labels,
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });
        let bin_labels: Vec<SharedString> = BINARY_ENCODINGS
            .iter()
            .copied()
            .map(binary_encoding_label)
            .collect();
        let binary_enc_select = cx
            .new(|cx| SelectState::new(bin_labels, Some(IndexPath::default().row(0)), window, cx));
        let date_sep_input =
            cx.new(|cx| InputState::new(window, cx).default_value(df.date_separator.clone()));
        let time_sep_input =
            cx.new(|cx| InputState::new(window, cx).default_value(df.time_separator.clone()));
        let decimal_input =
            cx.new(|cx| InputState::new(window, cx).default_value(df.decimal_symbol.clone()));

        let adv = ImportAdvancedOptions::default();
        let max_kb_input = cx
            .new(|cx| InputState::new(window, cx).default_value(adv.max_statement_kb.to_string()));

        let profile_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("transfer.wizard.profile_placeholder").to_string())
        });
        let saved_profiles = scope
            .as_ref()
            .map(|s| list_profiles(&s.connection, ProfileSubdir::Import))
            .unwrap_or_default();
        let prof_labels: Vec<SharedString> = saved_profiles
            .iter()
            .map(|n| SharedString::from(n.clone()))
            .collect();
        let profile_select = cx.new(|cx| {
            let sel = (!prof_labels.is_empty()).then(|| IndexPath::default().row(0));
            SelectState::new(prof_labels, sel, window, cx)
        });

        let subs = if let Some(sc) = &scope {
            let conn = sc.connection.clone();
            vec![cx.subscribe(
                &Sessions::global(cx),
                move |this, _, ev: &SessionsEvent, cx| {
                    let lost = match ev {
                        SessionsEvent::Closed(connection)
                        | SessionsEvent::Reopening(connection) => connection == &conn,
                        _ => false,
                    };
                    if lost && this.is_busy() {
                        this.stop(cx);
                        this.phase =
                            ImportRunPhase::Aborted(t!("transfer.wizard.session_lost").to_string());
                        cx.notify();
                    }
                },
            )]
        } else {
            Vec::new()
        };

        let mut custom_options = CustomOptionsState::default();
        if let Some(first) = formats.get(selected_format_idx) {
            custom_options.sync(first.format.options_schema(), window, cx);
        }

        let mut this = Self {
            scope: scope.clone(),
            dialect,
            prefill_table: action.table.map(|s| s.to_string()),
            formats,
            selected_format_idx,
            step: ImportStep::Format,
            files: action.paths,
            path_input,
            encoding_select,
            inspect_error: None,
            plain_mode: TextFieldMode::Delimited,
            delim_select,
            eol_select,
            fixed_breaks: vec![8, 20],
            available_tags: Vec::new(),
            tag_input,
            xml_attrs_as_fields: true,
            inspect_warnings: Vec::new(),
            discovered: Vec::new(),
            has_headers: true,
            header_row_input,
            first_row_input,
            last_row_input,
            data_format: df,
            date_order_select,
            binary_enc_select,
            date_sep_input,
            time_sep_input,
            decimal_input,
            custom_options,
            existing_tables: Vec::new(),
            table_columns_cache: HashMap::new(),
            table_mappings: Vec::new(),
            field_mappings: HashMap::new(),
            active_map_idx: 0,
            mode: ImportMode::Append,
            advanced: adv,
            show_advanced: false,
            max_kb_input,
            profile_name_input,
            saved_profiles,
            profile_select,
            profile_notice: None,
            missing_profile_format: None,
            phase: ImportRunPhase::Idle,
            stats: ImportStats::default(),
            logs: Vec::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            task: None,
            _subs: subs,
        };
        if let Some(sc) = scope {
            this.load_existing_tables(sc, cx);
        }
        this
    }

    fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            ImportRunPhase::Connecting | ImportRunPhase::Running { .. }
        )
    }

    fn selected_format(&self) -> Option<&WizardFormatItem> {
        self.formats.get(self.selected_format_idx)
    }

    fn selected_format_id(&self) -> &str {
        self.selected_format()
            .map(|f| f.id.as_ref())
            .unwrap_or("csv")
    }

    fn selected_encoding(&self, cx: &App) -> TextEncoding {
        let supports_enc = self
            .selected_format()
            .is_none_or(|f| f.format.meta().capabilities.supports_encoding);
        if !supports_enc {
            return TextEncoding::Utf8;
        }
        let idx = self
            .encoding_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        TextEncoding::RUN_SQL_CHOICES
            .get(idx)
            .copied()
            .unwrap_or(TextEncoding::Auto)
    }

    fn current_data_format(&self, cx: &App) -> DataFormatOptions {
        let mut df = self.data_format.clone();
        if let Some(ix) = self.date_order_select.read(cx).selected_index(cx)
            && let Some(o) = DATE_ORDERS.get(ix.row)
        {
            df.date_order = *o;
        }
        if let Some(ix) = self.binary_enc_select.read(cx).selected_index(cx)
            && let Some(b) = BINARY_ENCODINGS.get(ix.row)
        {
            df.binary_encoding = *b;
        }
        let dsep = self.date_sep_input.read(cx).value().to_string();
        if !dsep.is_empty() {
            df.date_separator = dsep;
        }
        let tsep = self.time_sep_input.read(cx).value().to_string();
        if !tsep.is_empty() {
            df.time_separator = tsep;
        }
        let dec = self.decimal_input.read(cx).value().to_string();
        if !dec.is_empty() {
            df.decimal_symbol = dec;
        }
        df
    }

    fn build_format_options(&self, cx: &App) -> FormatOptions {
        let delim = match self
            .delim_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0)
        {
            1 => b'\t',
            2 => b';',
            3 => b'|',
            _ => b',',
        };
        let eol = match self
            .eol_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0)
        {
            1 => LineEnding::Crlf,
            _ => LineEnding::Lf,
        };
        let header_row = self
            .header_row_input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(1)
            .max(1);
        let first_data_row = self
            .first_row_input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(if self.has_headers { header_row + 1 } else { 1 })
            .max(1);
        let last_data_row = self
            .last_row_input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|&n| n >= first_data_row);
        let df = self.current_data_format(cx);
        let tag = self.tag_input.read(cx).value().trim().to_string();

        match self.selected_format_id() {
            "csv" => FormatOptions::Csv(CsvOptions {
                delimiter: delim,
                line_ending: eol,
                include_headers: self.has_headers,
                header_row,
                first_data_row,
                last_data_row,
                data_format: df,
                ..Default::default()
            }),
            "txt" => FormatOptions::Txt(TxtOptions {
                mode: self.plain_mode,
                delimiter: delim,
                fixed_widths: self.fixed_breaks.clone(),
                line_ending: eol,
                include_headers: self.has_headers,
                header_row,
                first_data_row,
                last_data_row,
                data_format: df,
                ..Default::default()
            }),
            "xlsx" => FormatOptions::Excel(ExcelOptions {
                include_headers: self.has_headers,
                header_row,
                first_data_row,
                last_data_row,
                data_format: df,
                ..Default::default()
            }),
            "json" => FormatOptions::Json(JsonOptions {
                record_path: if tag == "RECORD" { String::new() } else { tag },
                data_format: df,
                ..Default::default()
            }),
            "xml" => FormatOptions::Xml(XmlOptions {
                record_tag: if tag.is_empty() { "RECORD".into() } else { tag },
                treat_attrs_as_fields: self.xml_attrs_as_fields,
                data_format: df,
                ..Default::default()
            }),
            other => {
                let _ = other;
                let schema = self
                    .selected_format()
                    .map(|f| f.format.options_schema())
                    .unwrap_or(&[]);
                FormatOptions::CustomJson(self.custom_options.to_json_string(schema, cx))
            }
        }
    }

    fn unavailable_format_id(&self, cx: &App) -> Option<String> {
        if let Some(missing) = &self.missing_profile_format {
            return Some(missing.clone());
        }
        let Some(fmt) = self.selected_format() else {
            return Some(String::new());
        };
        if cx.global::<FormatRegistry>().get(&fmt.id).is_none() {
            return Some(fmt.id.to_string());
        }
        None
    }

    fn load_existing_tables(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let dialect_c = self.dialect.clone();
        let conn = scope.connection.clone();
        let db = scope.database.clone();
        let Some(handle) = Sessions::global(cx).read(cx).run_rel(
            &conn,
            (!db.is_empty()).then_some(db.as_str()),
            move |rel| {
                Box::pin(async move {
                    let objs = rel.list_objects(&scope, ObjectKind::Table).await?;
                    let tables: Vec<String> = objs
                        .into_iter()
                        .map(|o| o.name)
                        .filter(|n| !dialect_c.as_ref().is_some_and(|d| d.is_system_object(n)))
                        .collect();
                    Ok(tables)
                })
            },
        ) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(tables)) = handle.await {
                let _ = this.update(cx, |this, cx| {
                    this.existing_tables = tables;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn browse_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("transfer.import_wizard.choose_files").to_string().into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await {
                let _ = this.update(cx, |this, cx| {
                    for p in paths {
                        if !this.files.contains(&p) {
                            this.files.push(p);
                        }
                    }
                    this.inspect_error = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn add_typed_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.path_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let pb = PathBuf::from(&raw);
        if !self.files.contains(&pb) {
            self.files.push(pb);
        }
        self.path_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.inspect_error = None;
        cx.notify();
    }

    fn inspect_added_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(fmt) = self.selected_format().map(|f| f.format.clone()) else {
            return false;
        };
        if self.files.is_empty() {
            self.inspect_error = Some(t!("transfer.import_wizard.no_files_err").to_string());
            return false;
        }
        let opts = self.build_format_options(cx);
        let enc = self.selected_encoding(cx).label().to_string();

        let mut new_sources = Vec::new();
        let mut all_tags = Vec::new();
        let mut all_warnings = Vec::new();
        let mut detected_delim = None;

        for path in &self.files {
            match fmt.inspect_import_path(path, &opts, &enc) {
                Ok(ImportInspection {
                    sources,
                    available_tags,
                    detected_delimiter,
                    warnings,
                }) => {
                    if detected_delim.is_none() {
                        detected_delim = detected_delimiter;
                    }
                    for tag in available_tags {
                        if !all_tags.contains(&tag) {
                            all_tags.push(tag);
                        }
                    }
                    for w in warnings {
                        if !all_warnings.contains(&w) {
                            all_warnings.push(w);
                        }
                    }
                    for s in sources {
                        new_sources.push(DiscoveredSource {
                            file_path: path.to_string_lossy().into_owned(),
                            source_id: s.source_id,
                            display_name: s.display_name,
                            headers: s.headers,
                            sample_rows: s.sample_rows,
                            selected: true,
                        });
                    }
                }
                Err(err) => {
                    self.inspect_error = Some(err.to_string());
                    return false;
                }
            }
        }

        if new_sources.is_empty() {
            self.inspect_error = Some(t!("transfer.import_wizard.no_sources_err").to_string());
            return false;
        }

        if let Some(d) = detected_delim {
            let row = match d {
                b'\t' => 1,
                b';' => 2,
                b'|' => 3,
                _ => 0,
            };
            self.delim_select.update(cx, |sel, cx| {
                sel.set_selected_index(Some(IndexPath::default().row(row)), window, cx)
            });
        }
        if !all_tags.is_empty() && self.tag_input.read(cx).value().trim() == "RECORD" {
            let first = all_tags[0].clone();
            self.tag_input
                .update(cx, |s, cx| s.set_value(first, window, cx));
        }

        self.available_tags = all_tags;
        self.inspect_warnings = all_warnings;
        self.discovered = new_sources;
        self.inspect_error = None;
        true
    }

    fn build_table_mappings(&mut self) {
        let selected_sources: Vec<DiscoveredSource> = self
            .discovered
            .iter()
            .filter(|s| s.selected)
            .cloned()
            .collect();
        let prefill = self.prefill_table.clone();
        self.table_mappings = selected_sources
            .into_iter()
            .enumerate()
            .map(|(idx, src)| {
                let candidate = if idx == 0 {
                    prefill
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| src.display_name.clone())
                } else {
                    src.display_name.clone()
                };
                let exists = self
                    .existing_tables
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(&candidate));
                TableMapping {
                    file_path: src.file_path,
                    source_id: src.source_id,
                    source_name: src.display_name,
                    target_table: candidate,
                    is_new: !exists,
                    selected: true,
                }
            })
            .collect();
    }

    fn ensure_target_columns_loaded_then_build_fields(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            self.rebuild_all_field_mappings(cx);
            return;
        };
        let to_fetch: Vec<String> = self
            .table_mappings
            .iter()
            .filter(|m| {
                m.selected && !m.is_new && !self.table_columns_cache.contains_key(&m.target_table)
            })
            .map(|m| m.target_table.clone())
            .collect();
        if to_fetch.is_empty() {
            self.rebuild_all_field_mappings(cx);
            return;
        }
        let conn = scope.connection.clone();
        let db = scope.database.clone();
        let Some(handle) = Sessions::global(cx).read(cx).run_rel(
            &conn,
            (!db.is_empty()).then_some(db.as_str()),
            move |rel| {
                Box::pin(async move {
                    let mut out = Vec::with_capacity(to_fetch.len());
                    for tbl in to_fetch {
                        let cols = rel.table_columns(&scope, &tbl).await.unwrap_or_default();
                        out.push((tbl, cols));
                    }
                    Ok(out)
                })
            },
        ) else {
            self.rebuild_all_field_mappings(cx);
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(pairs)) = handle.await {
                let _ = this.update(cx, |this, cx| {
                    for (tbl, cols) in pairs {
                        this.table_columns_cache.insert(tbl, cols);
                    }
                    this.rebuild_all_field_mappings(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn rebuild_all_field_mappings(&mut self, _cx: &App) {
        let Some(dialect) = self.dialect.as_ref() else {
            return;
        };
        for m in &self.table_mappings {
            if !m.selected {
                continue;
            }
            let key = mapping_key(m);
            let Some(src) = self
                .discovered
                .iter()
                .find(|s| s.file_path == m.file_path && s.source_id == m.source_id)
            else {
                continue;
            };
            let target_cols = self
                .table_columns_cache
                .get(&m.target_table)
                .cloned()
                .unwrap_or_default();
            let fields = smart_match_fields(
                &src.headers,
                &src.sample_rows,
                &target_cols,
                m.is_new || target_cols.is_empty(),
                dialect.as_ref(),
            );
            self.field_mappings.insert(key, fields);
        }
    }

    fn all_selected_tables_have_match_keys(&self) -> bool {
        self.table_mappings.iter().filter(|m| m.selected).all(|m| {
            let key = mapping_key(m);
            self.field_mappings
                .get(&key)
                .is_some_and(|fs| fs.iter().any(|f| f.included && f.primary_key))
        })
    }

    fn go_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            ImportStep::Format => {
                if self.selected_format().is_some() {
                    self.step = ImportStep::Files;
                }
            }
            ImportStep::Files => {
                if self.inspect_added_files(window, cx) {
                    self.step = ImportStep::RecordFormat;
                }
            }
            ImportStep::RecordFormat => {
                // Re-inspect with latest record/tag/delimiter options from Step 3.
                if self.inspect_added_files(window, cx) {
                    self.step = ImportStep::FormatOptions;
                }
            }
            ImportStep::FormatOptions => {
                if self.inspect_added_files(window, cx) {
                    self.build_table_mappings();
                    self.step = ImportStep::MapTables;
                }
            }
            ImportStep::MapTables => {
                if self.table_mappings.iter().any(|m| m.selected) {
                    self.active_map_idx = 0;
                    self.ensure_target_columns_loaded_then_build_fields(cx);
                    self.step = ImportStep::MapFields;
                }
            }
            ImportStep::MapFields => {
                if !self.all_selected_tables_have_match_keys() && self.mode.requires_match_keys() {
                    self.mode = ImportMode::Append;
                }
                self.step = ImportStep::ImportMode;
            }
            ImportStep::ImportMode => {
                self.step = ImportStep::Execute;
            }
            ImportStep::Execute => {}
        }
        cx.notify();
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        self.step = match self.step {
            ImportStep::Format => ImportStep::Format,
            ImportStep::Files => ImportStep::Format,
            ImportStep::RecordFormat => ImportStep::Files,
            ImportStep::FormatOptions => ImportStep::RecordFormat,
            ImportStep::MapTables => ImportStep::FormatOptions,
            ImportStep::MapFields => ImportStep::MapTables,
            ImportStep::ImportMode => ImportStep::MapFields,
            ImportStep::Execute => ImportStep::ImportMode,
        };
        cx.notify();
    }

    fn request_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        if let Some(unavail) = self.unavailable_format_id(cx) {
            let msg = t!("transfer.wizard.format_unavailable", id = unavail).to_string();
            self.profile_notice = Some(msg.clone());
            self.phase = ImportRunPhase::Aborted(msg);
            cx.notify();
            return;
        }
        if self.mode == ImportMode::Copy
            && self.table_mappings.iter().any(|m| m.selected && !m.is_new)
        {
            self.phase = ImportRunPhase::ConfirmCopy;
            cx.notify();
            return;
        }
        self.execute_import(window, cx);
    }

    fn execute_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let Some(dialect) = self.dialect.clone() else {
            self.phase = ImportRunPhase::Aborted(t!("transfer.run_sql.no_connection").to_string());
            cx.notify();
            return;
        };
        let Some(fmt) = self.selected_format().map(|f| f.format.clone()) else {
            return;
        };

        let opts = self.build_format_options(cx);
        let enc = self.selected_encoding(cx).label().to_string();
        let df = self.current_data_format(cx);
        let mut adv = self.advanced.clone();
        if let Ok(kb) = self.max_kb_input.read(cx).value().trim().parse::<usize>()
            && kb > 0
        {
            adv.max_statement_kb = kb;
        }
        if dialect.import_fk_check_sql().is_none() {
            adv.ignore_fk_checks = false;
        }

        let mut jobs = Vec::new();
        for m in self.table_mappings.iter().filter(|m| m.selected) {
            let key = mapping_key(m);
            let fields = self.field_mappings.get(&key).cloned().unwrap_or_default();
            jobs.push(ImportTableJob {
                mapping: m.clone(),
                fields,
                source: Box::new(FormatImportBridge {
                    format: fmt.clone(),
                    path: PathBuf::from(&m.file_path),
                    source_id: m.source_id.clone(),
                    options: opts.clone(),
                    encoding_label: enc.clone(),
                }),
            });
        }
        if jobs.is_empty() {
            return;
        }

        let conn_id = scope.connection.clone();
        let start_gen = Sessions::global(cx).read(cx).generation(&conn_id);
        let Some(connect_handle) = Sessions::global(cx).read(cx).new_session(
            &conn_id,
            (!scope.database.is_empty()).then_some(scope.database.as_str()),
        ) else {
            self.phase = ImportRunPhase::Aborted(t!("transfer.run_sql.no_connection").to_string());
            cx.notify();
            return;
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_slot = Arc::new(Mutex::new(None));
        self.cancel_flag = cancel.clone();
        self.cancel_slot = cancel_slot.clone();
        self.logs.clear();
        self.stats = ImportStats {
            tables_total: jobs.len(),
            ..Default::default()
        };
        self.phase = ImportRunPhase::Connecting;

        let config = ImportWizardConfig {
            scope,
            jobs,
            mode: self.mode,
            advanced: adv,
            data_format: df,
        };

        let task = cx.spawn_in(window, async move |this, cx| {
            let session_box = match connect_handle.await {
                Ok(Ok(s)) => s,
                Ok(Err(err)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.phase = ImportRunPhase::Aborted(err.to_string());
                        this.task = None;
                        cx.notify();
                    });
                    return;
                }
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.phase = ImportRunPhase::Aborted(err.to_string());
                        this.task = None;
                        cx.notify();
                    });
                    return;
                }
            };
            let shared: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(session_box)));
            let _ = this.update(cx, |this, cx| {
                this.phase = ImportRunPhase::Running {
                    current_table: String::new(),
                };
                cx.notify();
            });

            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ImportWizardEvent>();
            let handle = naviduck_db::runtime::spawn(run_import_wizard(
                shared,
                dialect,
                config,
                cancel,
                cancel_slot,
                move |ev| {
                    let _ = tx.send(ev);
                },
            ));

            while let Some(ev) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.apply_event(ev);
                    cx.notify();
                });
            }

            let report = handle.await.unwrap_or_else(|e| ImportWizardReport {
                fatal_error: Some(e.to_string()),
                ..Default::default()
            });

            let _ = this.update(cx, |this, cx| {
                this.stats = report.stats.clone();
                this.phase = if report.cancelled {
                    ImportRunPhase::Cancelled
                } else if let Some(err) = report.fatal_error {
                    ImportRunPhase::Aborted(err)
                } else {
                    ImportRunPhase::Finished
                };
                this.task = None;
                if report.wrote_any_sql
                    && Sessions::global(cx).read(cx).generation(&conn_id) == start_gen
                {
                    Workspace::global(cx)
                        .update(cx, |w, cx| w.database_changed(conn_id.clone(), cx));
                }
                cx.notify();
            });
        });
        self.task = Some(task);
        cx.notify();
    }

    fn apply_event(&mut self, ev: ImportWizardEvent) {
        match ev {
            ImportWizardEvent::Progress {
                stats,
                current_table,
            } => {
                self.stats = stats;
                if matches!(
                    self.phase,
                    ImportRunPhase::Running { .. } | ImportRunPhase::Connecting
                ) {
                    self.phase = ImportRunPhase::Running { current_table };
                }
            }
            ImportWizardEvent::LogLine(line) => {
                if self.logs.len() >= 1_000 {
                    self.logs.remove(0);
                }
                self.logs.push(line.into());
            }
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.cancel_slot.lock().expect("cancel mutex").clone() {
            naviduck_db::runtime::spawn(async move {
                let _ = handle().await;
            });
        }
        cx.notify();
    }

    fn save_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = &self.scope else {
            return;
        };
        let name = self.profile_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.profile_notice = Some(t!("transfer.wizard.profile_name_required").to_string());
            cx.notify();
            return;
        }
        let field_vec: Vec<(String, Vec<FieldMapping>)> = self
            .field_mappings
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let data = ImportWizardProfileData {
            database: scope.database.clone(),
            schema: scope.schema.clone(),
            format_id: self.selected_format_id().to_string(),
            files: self
                .files
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            encoding: self.selected_encoding(cx).label().to_string(),
            options: self.build_format_options(cx),
            table_mappings: self.table_mappings.clone(),
            field_mappings: field_vec,
            mode: self.mode,
            advanced: self.advanced.clone(),
        };
        match save_import_profile(&scope.connection, &name, data) {
            Ok(_) => {
                self.saved_profiles = list_profiles(&scope.connection, ProfileSubdir::Import);
                let labels: Vec<SharedString> = self
                    .saved_profiles
                    .iter()
                    .map(|n| SharedString::from(n.clone()))
                    .collect();
                let idx = self
                    .saved_profiles
                    .iter()
                    .position(|n| n == &name)
                    .unwrap_or(0);
                self.profile_select.update(cx, |sel, cx| {
                    sel.set_items(labels, window, cx);
                    sel.set_selected_index(Some(IndexPath::default().row(idx)), window, cx);
                });
                self.profile_notice = Some(t!("transfer.wizard.profile_saved").to_string());
            }
            Err(err) => {
                self.profile_notice = Some(err.to_string());
            }
        }
        cx.notify();
    }

    fn load_selected_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = &self.scope else {
            return;
        };
        let Some(idx) = self
            .profile_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
        else {
            return;
        };
        let Some(name) = self.saved_profiles.get(idx).cloned() else {
            return;
        };
        match load_import_profile(&scope.connection, &name) {
            Ok(data) => {
                if let Some(fidx) = self
                    .formats
                    .iter()
                    .position(|f| f.id.as_ref() == data.format_id)
                {
                    self.selected_format_idx = fidx;
                    self.missing_profile_format = None;
                    let schema = self.formats[fidx].format.options_schema().to_vec();
                    self.custom_options.sync(&schema, window, cx);
                    self.profile_notice = Some(t!("transfer.wizard.profile_loaded").to_string());
                } else {
                    // Never fall back to CSV or overwrite the saved profile when its plugin format
                    // is missing, disabled, or version-incompatible.
                    self.missing_profile_format = Some(data.format_id.clone());
                    self.profile_notice = Some(
                        t!("transfer.wizard.format_unavailable", id = data.format_id).to_string(),
                    );
                }
                self.files = data.files.into_iter().map(PathBuf::from).collect();
                self.table_mappings = data.table_mappings;
                self.field_mappings = data.field_mappings.into_iter().collect();
                self.mode = data.mode;
                self.advanced = data.advanced;
                self.profile_name_input
                    .update(cx, |s, cx| s.set_value(name, window, cx));
            }
            Err(err) => {
                self.profile_notice = Some(err.to_string());
            }
        }
        cx.notify();
    }

    fn render_step_nav(&self, cx: &App) -> impl IntoElement {
        let p = palette(cx);
        h_flex()
            .w_full()
            .gap_1()
            .children(ImportStep::ALL.iter().map(|&step| {
                let active = self.step == step;
                let label = match step {
                    ImportStep::Format => t!("transfer.import_wizard.step1").to_string(),
                    ImportStep::Files => t!("transfer.import_wizard.step2").to_string(),
                    ImportStep::RecordFormat => t!("transfer.import_wizard.step3").to_string(),
                    ImportStep::FormatOptions => t!("transfer.import_wizard.step4").to_string(),
                    ImportStep::MapTables => t!("transfer.import_wizard.step5").to_string(),
                    ImportStep::MapFields => t!("transfer.import_wizard.step6").to_string(),
                    ImportStep::ImportMode => t!("transfer.import_wizard.step7").to_string(),
                    ImportStep::Execute => t!("transfer.import_wizard.step8").to_string(),
                };
                div()
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(if active { p.accent } else { p.separator })
                    .when(active, |el| el.bg(p.fill))
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .text_color(if active { p.label } else { p.label_secondary })
                    .child(truncated(
                        ("iw-step", step.number()),
                        format!("{}.{label}", step.number()),
                    ))
            }))
    }

    fn render_step1_format(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let unavailable = self.unavailable_format_id(cx);
        v_flex()
            .w_full()
            .gap_2()
            .child(heading(
                t!("transfer.export_wizard.choose_format").to_string(),
            ))
            .when_some(unavailable, |el, missing| {
                el.child(
                    div()
                        .id("iw-format-unavailable")
                        .test_support()
                        .w_full()
                        .child(Alert::error(
                            "iw-format-unavailable-alert",
                            t!("transfer.wizard.format_unavailable", id = missing).to_string(),
                        )),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .children(self.formats.iter().enumerate().map(|(idx, fmt)| {
                        let selected = self.missing_profile_format.is_none()
                            && idx == self.selected_format_idx;
                        let id_str = fmt.id.to_string();
                        h_flex()
                            .id(ElementId::Name(format!("iw-fmt-{id_str}").into()))
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .justify_between()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(if selected { p.accent } else { p.separator })
                            .when(selected, |el| el.bg(p.fill))
                            .when(!busy, |el| {
                                el.on_click(cx.listener(move |this, _, window, cx| {
                                    this.selected_format_idx = idx;
                                    this.missing_profile_format = None;
                                    this.profile_notice = None;
                                    if let Some(f) = this.formats.get(idx) {
                                        let schema = f.format.options_schema().to_vec();
                                        this.custom_options.sync(&schema, window, cx);
                                    }
                                    cx.notify();
                                }))
                            })
                            .child(truncated(("iw-fmt-label", idx), fmt.format.display_name()))
                    })),
            )
    }

    fn render_step2_files(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let supports_enc = self
            .selected_format()
            .is_none_or(|f| f.format.meta().capabilities.supports_encoding);

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                FormRow::new(
                    t!("transfer.import_wizard.source_files").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.path_input).small()),
                        )
                        .child(
                            Button::new("iw-add-path-btn")
                                .small()
                                .label(t!("transfer.import_wizard.add_path").to_string())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_typed_file(window, cx);
                                })),
                        )
                        .child(
                            Button::new("iw-add-file")
                                .small()
                                .label(t!("transfer.import_wizard.browse_files").to_string())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse_files(window, cx);
                                })),
                        ),
                )
                .hug_label(),
            )
            .child(
                FormRow::new(
                    t!("transfer.export_result.encoding").to_string(),
                    Select::new(&self.encoding_select)
                        .small()
                        .disabled(!supports_enc),
                )
                .hug_label(),
            )
            .when_some(self.inspect_error.clone(), |el, err| {
                el.child(div().text_color(p.icon_orange).child(err))
            })
            .child(
                div()
                    .w_full()
                    .h(tokens::transfer::PREVIEW_HEIGHT.rems())
                    .border_1()
                    .border_color(p.separator)
                    .rounded_md()
                    .overflow_y_scrollbar()
                    .p_2()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .children(self.files.iter().enumerate().map(|(idx, f)| {
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .justify_between()
                                    .gap_2()
                                    .child(truncated(
                                        ("iw-file-item", idx),
                                        f.to_string_lossy().into_owned(),
                                    ))
                                    .child(
                                        Button::new(("iw-remove-file", idx))
                                            .small()
                                            .ghost()
                                            .label(t!("transfer.import_wizard.remove").to_string())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if idx < this.files.len() {
                                                    this.files.remove(idx);
                                                }
                                                cx.notify();
                                            })),
                                    )
                            })),
                    ),
            )
    }

    fn render_step3_record_format(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let caps = self
            .selected_format()
            .map(|f| f.format.meta().capabilities)
            .unwrap_or_default();
        let fmt_id = self.selected_format_id();

        if caps.supports_sheet_selection {
            return v_flex()
                .w_full()
                .min_w_0()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .child(heading(
                            t!("transfer.import_wizard.choose_sheets").to_string(),
                        ))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("iw-sheets-all")
                                        .small()
                                        .label(t!("transfer.conn_export.select_all").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            for s in &mut this.discovered {
                                                s.selected = true;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("iw-sheets-none")
                                        .small()
                                        .label(t!("transfer.conn_export.deselect_all").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            for s in &mut this.discovered {
                                                s.selected = false;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("iw-sheets-invert")
                                        .small()
                                        .label(t!("transfer.import_wizard.invert").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            for s in &mut this.discovered {
                                                s.selected = !s.selected;
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(tokens::transfer::LIST_BOX_HEIGHT.rems())
                        .border_1()
                        .border_color(p.separator)
                        .rounded_md()
                        .overflow_y_scrollbar()
                        .p_2()
                        .child(v_flex().w_full().gap_1().children(
                            self.discovered.iter().enumerate().map(|(idx, src)| {
                                Checkbox::new(("iw-sheet", idx))
                                    .label(format!("{} ({})", src.display_name, src.headers.len()))
                                    .checked(src.selected)
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        if let Some(s) = this.discovered.get_mut(idx) {
                                            s.selected = *checked;
                                        }
                                        cx.notify();
                                    }))
                            }),
                        )),
                )
                .into_any_element();
        }

        if caps.supports_tagged_records {
            return v_flex()
                .w_full()
                .min_w_0()
                .gap_3()
                .child(heading(
                    t!("transfer.import_wizard.tagged_options").to_string(),
                ))
                .child(
                    FormRow::new(
                        t!("transfer.import_wizard.record_tag").to_string(),
                        Input::new(&self.tag_input).small(),
                    )
                    .hug_label(),
                )
                .when(!self.available_tags.is_empty(), |el| {
                    el.child(h_flex().gap_2().flex_wrap().children(
                        self.available_tags.iter().enumerate().map(|(i, tag)| {
                            let t_val = tag.clone();
                            Button::new(("iw-tag-chip", i))
                                .small()
                                .label(tag.clone())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.tag_input
                                        .update(cx, |s, cx| s.set_value(t_val.clone(), window, cx));
                                    cx.notify();
                                }))
                        }),
                    ))
                })
                .when(fmt_id == "xml", |el| {
                    el.child(
                        Checkbox::new("iw-xml-attrs")
                            .label(t!("transfer.import_wizard.xml_attrs_as_fields").to_string())
                            .checked(self.xml_attrs_as_fields)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.xml_attrs_as_fields = *checked;
                                cx.notify();
                            })),
                    )
                })
                .when(!self.inspect_warnings.is_empty(), |el| {
                    el.child(
                        div()
                            .id("iw-xml-nested-warning")
                            .w_full()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(p.icon_orange)
                            .text_color(p.icon_orange)
                            .child(self.inspect_warnings.join(" ")),
                    )
                })
                .into_any_element();
        }

        // Plain text / CSV record options + fixed-width breakpoint ruler
        let sample_line = self
            .discovered
            .first()
            .and_then(|s| s.sample_rows.first())
            .map(|r| {
                r.iter()
                    .filter_map(|c| c.as_deref())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .when(caps.supports_fixed_width, |el| {
                el.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("iw-txt-delimited")
                                .small()
                                .when(self.plain_mode == TextFieldMode::Delimited, |b| b.primary())
                                .label(t!("transfer.import_wizard.delimited").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.plain_mode = TextFieldMode::Delimited;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("iw-txt-fixed")
                                .small()
                                .when(self.plain_mode == TextFieldMode::FixedWidth, |b| {
                                    b.primary()
                                })
                                .label(t!("transfer.import_wizard.fixed_width").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.plain_mode = TextFieldMode::FixedWidth;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                FormRow::new(
                    t!("transfer.export_result.line_ending").to_string(),
                    Select::new(&self.eol_select).small(),
                )
                .hug_label(),
            )
            .when(
                self.plain_mode == TextFieldMode::Delimited || !caps.supports_fixed_width,
                |el| {
                    el.child(
                        FormRow::new(
                            t!("transfer.export_result.delimiter").to_string(),
                            Select::new(&self.delim_select).small(),
                        )
                        .hug_label(),
                    )
                },
            )
            .when(
                caps.supports_fixed_width && self.plain_mode == TextFieldMode::FixedWidth,
                |el| {
                    let mut breaks = self.fixed_breaks.clone();
                    breaks.sort_unstable();
                    el.child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(form_note(
                                t!("transfer.import_wizard.ruler_hint").to_string(),
                                cx,
                            ))
                            .child(
                                div()
                                    .w_full()
                                    .h(tokens::transfer::RULER_HEIGHT.rems())
                                    .border_1()
                                    .border_color(p.separator)
                                    .rounded_md()
                                    .p_2()
                                    .overflow_hidden()
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap_1()
                                            .child(h_flex().gap_1().children((1..=24).map(|col| {
                                                let pos = col * 2;
                                                let is_break = breaks.contains(&pos);
                                                Button::new(("iw-ruler-tick", col))
                                                    .xsmall()
                                                    .when(is_break, |b| b.primary())
                                                    .label(format!("{pos}"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(ix) = this
                                                            .fixed_breaks
                                                            .iter()
                                                            .position(|&b| b == pos)
                                                        {
                                                            this.fixed_breaks.remove(ix);
                                                        } else {
                                                            this.fixed_breaks.push(pos);
                                                            this.fixed_breaks.sort_unstable();
                                                        }
                                                        cx.notify();
                                                    }))
                                            })))
                                            .child(truncated("iw-ruler-sample", sample_line)),
                                    ),
                            )
                            .child(h_flex().gap_1().flex_wrap().children(
                                breaks.into_iter().enumerate().map(|(i, b)| {
                                    Button::new(("iw-break-del", i))
                                        .xsmall()
                                        .label(format!("{b} ×"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.fixed_breaks.retain(|&x| x != b);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                },
            )
            .into_any_element()
    }

    fn render_step4_format_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = format_datetime_preview(&self.current_data_format(cx));
        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(
                        Checkbox::new("iw-has-headers")
                            .label(t!("transfer.import_wizard.has_field_row").to_string())
                            .checked(self.has_headers)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.has_headers = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.import_wizard.field_name_row").to_string(),
                                Input::new(&self.header_row_input)
                                    .small()
                                    .disabled(!self.has_headers),
                            )
                            .hug_label(),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.import_wizard.first_data_row").to_string(),
                                Input::new(&self.first_row_input).small(),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.import_wizard.last_data_row").to_string(),
                                Input::new(&self.last_row_input).small(),
                            )
                            .hug_label(),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.wizard.date_order").to_string(),
                                Select::new(&self.date_order_select).small(),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.wizard.binary_encoding").to_string(),
                                Select::new(&self.binary_enc_select).small(),
                            )
                            .hug_label(),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.wizard.date_sep").to_string(),
                                Input::new(&self.date_sep_input).small(),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.wizard.time_sep").to_string(),
                                Input::new(&self.time_sep_input).small(),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            FormRow::new(
                                t!("transfer.wizard.decimal_sym").to_string(),
                                Input::new(&self.decimal_input).small(),
                            )
                            .hug_label(),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(
                        Checkbox::new("iw-zero-pad")
                            .label(t!("transfer.wizard.zero_pad_date").to_string())
                            .checked(self.data_format.zero_pad_date)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.data_format.zero_pad_date = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("iw-four-year")
                            .label(t!("transfer.wizard.four_digit_year").to_string())
                            .checked(self.data_format.four_digit_year)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.data_format.four_digit_year = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().id("iw-date-preview").child(form_note(
                t!("transfer.wizard.date_preview", sample = preview).to_string(),
                cx,
            )))
            .when_some(
                self.selected_format().and_then(|f| {
                    render_custom_options(
                        "iw-opt",
                        &self.custom_options,
                        f.format.options_schema(),
                        self.is_busy(),
                        |this, key, checked, cx| {
                            this.custom_options.set_bool(key, checked);
                            cx.notify();
                        },
                        cx,
                    )
                }),
                |el, plugin_opts| el.child(plugin_opts),
            )
    }

    fn render_step5_map_tables(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(heading(t!("transfer.import_wizard.map_tables").to_string()))
            .child(
                div()
                    .w_full()
                    .h(tokens::transfer::MAPPING_TABLE_HEIGHT.rems())
                    .border_1()
                    .border_color(p.separator)
                    .rounded_md()
                    .overflow_y_scrollbar()
                    .p_2()
                    .child(v_flex().w_full().gap_2().children(
                        self.table_mappings.iter().enumerate().map(|(idx, m)| {
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(
                                    Checkbox::new(("iw-tbl-sel", idx))
                                        .label(m.source_name.clone())
                                        .checked(m.selected)
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                if let Some(row) = this.table_mappings.get_mut(idx)
                                                {
                                                    row.selected = *checked;
                                                }
                                                cx.notify();
                                            },
                                        )),
                                )
                                .child(truncated(
                                    ("iw-tbl-target", idx),
                                    format!("-> {}", m.target_table),
                                ))
                                .child(
                                    Checkbox::new(("iw-tbl-new", idx))
                                        .label(t!("transfer.import_wizard.is_new").to_string())
                                        .checked(m.is_new)
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                if let Some(row) = this.table_mappings.get_mut(idx)
                                                {
                                                    row.is_new = *checked;
                                                }
                                                cx.notify();
                                            },
                                        )),
                                )
                        }),
                    )),
            )
    }

    fn render_step6_map_fields(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let selected_mappings: Vec<TableMapping> = self
            .table_mappings
            .iter()
            .filter(|m| m.selected)
            .cloned()
            .collect();
        if selected_mappings.is_empty() {
            return v_flex().w_full().child(form_note(
                t!("transfer.import_wizard.no_tables").to_string(),
                cx,
            ));
        }
        let active_idx = self.active_map_idx.min(selected_mappings.len() - 1);
        let active_map = &selected_mappings[active_idx];
        let map_key = mapping_key(active_map);
        let fields = self
            .field_mappings
            .get(&map_key)
            .cloned()
            .unwrap_or_default();
        let src = self
            .discovered
            .iter()
            .find(|s| s.file_path == active_map.file_path && s.source_id == active_map.source_id)
            .cloned();
        let sample_rows = src
            .as_ref()
            .map(|s| s.sample_rows.as_slice())
            .unwrap_or(&[]);
        let df = self.current_data_format(cx);
        let preview_rows = preview_parsed_rows(
            sample_rows,
            &fields,
            &df,
            self.advanced.null_for_empty_string,
            20,
        );
        let target_table_name = active_map.target_table.clone();
        let is_new = active_map.is_new;

        let map_key_smart = map_key.clone();
        let map_key_order = map_key.clone();
        let map_key_clear = map_key.clone();
        let map_key_infer = map_key.clone();

        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .gap_2()
                    .child(h_flex().gap_1().flex_wrap().children(
                        selected_mappings.iter().enumerate().map(|(ix, m)| {
                            Button::new(("iw-map-tab", ix))
                                .small()
                                .when(ix == active_idx, |b| b.primary())
                                .label(m.target_table.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.active_map_idx = ix;
                                    cx.notify();
                                }))
                        }),
                    ))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("iw-smart-match")
                                    .xsmall()
                                    .label(t!("transfer.import_wizard.smart_match").to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let (Some(dialect), Some(src)) =
                                            (this.dialect.as_ref(), src.as_ref())
                                        {
                                            let cols = this
                                                .table_columns_cache
                                                .get(&target_table_name)
                                                .cloned()
                                                .unwrap_or_default();
                                            let updated = smart_match_fields(
                                                &src.headers,
                                                &src.sample_rows,
                                                &cols,
                                                is_new || cols.is_empty(),
                                                dialect.as_ref(),
                                            );
                                            this.field_mappings
                                                .insert(map_key_smart.clone(), updated);
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("iw-match-order")
                                    .xsmall()
                                    .label(t!("transfer.import_wizard.match_order").to_string())
                                    .on_click(cx.listener({
                                        let target_tbl = active_map.target_table.clone();
                                        move |this, _, _, cx| {
                                            let cols = this
                                                .table_columns_cache
                                                .get(&target_tbl)
                                                .cloned()
                                                .unwrap_or_default();
                                            if let Some(fs) =
                                                this.field_mappings.get_mut(&map_key_order)
                                            {
                                                match_fields_by_order(
                                                    fs,
                                                    &cols,
                                                    is_new || cols.is_empty(),
                                                );
                                            }
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("iw-clear-match")
                                    .xsmall()
                                    .label(t!("transfer.import_wizard.clear_match").to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(fs) =
                                            this.field_mappings.get_mut(&map_key_clear)
                                        {
                                            clear_field_matches(fs, is_new);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("iw-reinfer")
                                    .xsmall()
                                    .label(t!("transfer.import_wizard.reinfer").to_string())
                                    .on_click(cx.listener({
                                        let file_p = active_map.file_path.clone();
                                        let src_id = active_map.source_id.clone();
                                        move |this, _, _, cx| {
                                            if let (Some(dialect), Some(s)) = (
                                                this.dialect.as_ref(),
                                                this.discovered.iter().find(|d| {
                                                    d.file_path == file_p && d.source_id == src_id
                                                }),
                                            ) {
                                                let updated = infer_field_mappings(
                                                    &s.headers,
                                                    &s.sample_rows,
                                                    dialect.as_ref(),
                                                );
                                                this.field_mappings
                                                    .insert(map_key_infer.clone(), updated);
                                                cx.notify();
                                            }
                                        }
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(tokens::transfer::PREVIEW_HEIGHT.rems())
                    .border_1()
                    .border_color(p.separator)
                    .rounded_md()
                    .overflow_y_scrollbar()
                    .p_2()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .children(fields.into_iter().enumerate().map(|(fi, f)| {
                                let mk_inc = map_key.clone();
                                let mk_pk = map_key.clone();
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_2()
                                    .justify_between()
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Checkbox::new(("iw-fld-inc", fi))
                                                .label(format!(
                                                    "{} -> {} ({})",
                                                    f.source_name, f.target_name, f.target_type
                                                ))
                                                .checked(f.included)
                                                .on_click(cx.listener(
                                                    move |this, checked: &bool, _, cx| {
                                                        if let Some(list) =
                                                            this.field_mappings.get_mut(&mk_inc)
                                                            && let Some(item) = list.get_mut(fi)
                                                        {
                                                            item.included = *checked;
                                                        }
                                                        cx.notify();
                                                    },
                                                )),
                                        ),
                                    )
                                    .child(
                                        Checkbox::new(("iw-fld-pk", fi))
                                            .label("PK")
                                            .checked(f.primary_key)
                                            .on_click(cx.listener(
                                                move |this, checked: &bool, _, cx| {
                                                    if let Some(list) =
                                                        this.field_mappings.get_mut(&mk_pk)
                                                        && let Some(item) = list.get_mut(fi)
                                                    {
                                                        item.primary_key = *checked;
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    )
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(tokens::transfer::PREVIEW_HEIGHT.rems())
                    .border_1()
                    .border_color(p.separator)
                    .rounded_md()
                    .overflow_y_scrollbar()
                    .p_2()
                    .child(v_flex().w_full().gap_1().children(
                        preview_rows.into_iter().enumerate().map(|(ri, row)| {
                            truncated(("iw-prev-row", ri), row.join(" | "))
                                .text_size(tokens::font::SIZE_SMALL.rems())
                        }),
                    )),
            )
    }

    fn render_step7_mode(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let has_keys = self.all_selected_tables_have_match_keys();
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .child(heading(
                        t!("transfer.import_wizard.choose_mode").to_string(),
                    ))
                    .child(
                        Button::new("iw-advanced-btn")
                            .small()
                            .label(t!("transfer.import_wizard.advanced").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_advanced = true;
                                cx.notify();
                            })),
                    ),
            )
            .when(!has_keys, |el| {
                el.child(
                    div()
                        .text_color(p.icon_orange)
                        .child(t!("transfer.import_wizard.missing_pk_hint").to_string()),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .children(ImportMode::ALL.iter().enumerate().map(|(mi, &mode)| {
                        let selected = self.mode == mode;
                        let disabled = mode.requires_match_keys() && !has_keys;
                        let id_str = mode.key();
                        h_flex()
                            .id(ElementId::Name(format!("iw-mode-{id_str}").into()))
                            .w_full()
                            .min_w_0()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(if selected { p.accent } else { p.separator })
                            .when(selected, |el| el.bg(p.fill))
                            .when(disabled, |el| el.opacity(0.45))
                            .when(!disabled, |el| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    this.mode = mode;
                                    cx.notify();
                                }))
                            })
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .child(truncated(("iw-mode-lbl", mi), import_mode_label(mode)))
                                    .child(
                                        truncated(("iw-mode-desc", mi), import_mode_desc(mode))
                                            .text_size(tokens::font::SIZE_SMALL.rems())
                                            .text_color(p.label_secondary),
                                    ),
                            )
                    })),
            )
    }

    fn render_step8_execute(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let pct = if self.stats.tables_total > 0 {
            ((self.stats.tables_done as f32 / self.stats.tables_total as f32) * 100.0)
                .clamp(0.0, 100.0)
        } else {
            0.0
        };
        let status_text = match &self.phase {
            ImportRunPhase::Idle => t!("transfer.run_sql.status.idle").to_string(),
            ImportRunPhase::ConfirmCopy => t!("transfer.import_wizard.confirm_copy").to_string(),
            ImportRunPhase::Connecting => t!("transfer.run_sql.status.connecting").to_string(),
            ImportRunPhase::Running { current_table } => t!(
                "transfer.import_wizard.status_running",
                table = current_table,
                done = self.stats.tables_done,
                total = self.stats.tables_total
            )
            .to_string(),
            ImportRunPhase::Finished => t!(
                "transfer.import_wizard.status_done",
                added = self.stats.added,
                updated = self.stats.updated,
                deleted = self.stats.deleted,
                errors = self.stats.errors
            )
            .to_string(),
            ImportRunPhase::Cancelled => t!("transfer.dump_sql.status.cancelled").to_string(),
            ImportRunPhase::Aborted(msg) => msg.clone(),
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .child(truncated(
                        "iw-stat-tables",
                        format!(
                            "Table: {}/{}",
                            self.stats.tables_done, self.stats.tables_total
                        ),
                    ))
                    .child(truncated(
                        "iw-stat-added",
                        format!("Added: {}", self.stats.added),
                    ))
                    .child(truncated(
                        "iw-stat-updated",
                        format!("Updated: {}", self.stats.updated),
                    ))
                    .child(truncated(
                        "iw-stat-deleted",
                        format!("Deleted: {}", self.stats.deleted),
                    ))
                    .child(truncated(
                        "iw-stat-processed",
                        format!("Processed: {}", self.stats.processed),
                    ))
                    .child(truncated(
                        "iw-stat-errors",
                        format!("Error: {}", self.stats.errors),
                    ))
                    .child(truncated(
                        "iw-stat-time",
                        format!("Time: {} ms", self.stats.elapsed_ms),
                    )),
            )
            .when(matches!(self.phase, ImportRunPhase::ConfirmCopy), |el| {
                el.child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.icon_orange)
                        .child(div().text_color(p.icon_orange).child(status_text.clone()))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("iw-copy-cancel")
                                        .small()
                                        .label(t!("transfer.export_result.cancel_btn").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.phase = ImportRunPhase::Idle;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("iw-copy-confirm")
                                        .small()
                                        .danger()
                                        .label(
                                            t!("transfer.import_wizard.copy_confirm_btn")
                                                .to_string(),
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.execute_import(window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!matches!(self.phase, ImportRunPhase::ConfirmCopy), |el| {
                el.child(truncated("iw-status-line", status_text))
            })
            .child(Progress::new("iw-progress").value(pct))
            .child(
                div()
                    .w_full()
                    .h(tokens::transfer::LOG_VIEW_HEIGHT.rems())
                    .border_1()
                    .border_color(p.separator)
                    .rounded_md()
                    .overflow_y_scrollbar()
                    .p_2()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .children(self.logs.iter().enumerate().map(|(ix, line)| {
                                truncated(("iw-log-line", ix), line.clone())
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                            })),
                    ),
            )
    }

    fn render_advanced_overlay(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let fk_supported = self
            .dialect
            .as_ref()
            .and_then(|d| d.import_fk_check_sql())
            .is_some();

        div()
            .id("iw-adv-backdrop")
            .absolute()
            .inset_0()
            .bg(p.window_bg.opacity(0.65))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation()
            })
            .child(
                v_flex()
                    .id("iw-adv-panel")
                    .w(clamped_width(
                        tokens::transfer::IMPORT_MODE_ADV_WIDTH,
                        window,
                    ))
                    .p_3()
                    .gap_2()
                    .rounded_md()
                    .bg(p.control_bg)
                    .border_1()
                    .border_color(p.separator)
                    .child(heading(t!("transfer.import_wizard.advanced").to_string()))
                    .child(
                        Checkbox::new("iw-adv-multi")
                            .label(t!("transfer.run_sql.multi_query").to_string())
                            .checked(self.advanced.multi_query)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.advanced.multi_query = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("iw-adv-ext")
                            .label(t!("transfer.dump_sql.extended_insert").to_string())
                            .checked(self.advanced.extended_insert)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.advanced.extended_insert = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        FormRow::new(
                            t!("transfer.import_wizard.max_stmt_kb").to_string(),
                            Input::new(&self.max_kb_input).small(),
                        )
                        .hug_label(),
                    )
                    .child(
                        Checkbox::new("iw-adv-null")
                            .label(t!("transfer.import_wizard.null_for_empty").to_string())
                            .checked(self.advanced.null_for_empty_string)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.advanced.null_for_empty_string = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("iw-adv-fk")
                            .label(t!("transfer.import_wizard.ignore_fk").to_string())
                            .checked(self.advanced.ignore_fk_checks && fk_supported)
                            .disabled(!fk_supported)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.advanced.ignore_fk_checks = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("iw-adv-cont")
                            .label(t!("transfer.run_sql.continue_on_error").to_string())
                            .checked(self.advanced.continue_on_error)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.advanced.continue_on_error = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex().justify_end().child(
                            Button::new("iw-adv-ok")
                                .small()
                                .primary()
                                .label(t!("transfer.import_wizard.ok").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_advanced = false;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
    }
}

fn mapping_key(m: &TableMapping) -> String {
    format!("{}::{}", m.file_path, m.source_id)
}

impl Render for ImportWizardDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let can_next = match self.step {
            ImportStep::Format => self.unavailable_format_id(cx).is_none(),
            ImportStep::Files => !self.files.is_empty(),
            ImportStep::RecordFormat => self.discovered.iter().any(|s| s.selected),
            ImportStep::FormatOptions => true,
            ImportStep::MapTables => self.table_mappings.iter().any(|m| m.selected),
            ImportStep::MapFields => true,
            ImportStep::ImportMode => true,
            ImportStep::Execute => false,
        };

        v_flex()
            .relative()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(self.render_step_nav(cx))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .h(clamped_body_height(
                        tokens::transfer::IMPORT_WIZARD_BODY_HEIGHT,
                        window,
                    ))
                    .overflow_y_scrollbar()
                    .pr_1()
                    .child(match self.step {
                        ImportStep::Format => self.render_step1_format(cx).into_any_element(),
                        ImportStep::Files => self.render_step2_files(cx).into_any_element(),
                        ImportStep::RecordFormat => {
                            self.render_step3_record_format(cx).into_any_element()
                        }
                        ImportStep::FormatOptions => {
                            self.render_step4_format_options(cx).into_any_element()
                        }
                        ImportStep::MapTables => {
                            self.render_step5_map_tables(cx).into_any_element()
                        }
                        ImportStep::MapFields => {
                            self.render_step6_map_fields(cx).into_any_element()
                        }
                        ImportStep::ImportMode => self.render_step7_mode(cx).into_any_element(),
                        ImportStep::Execute => self.render_step8_execute(cx).into_any_element(),
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .h(tokens::transfer::FOOTER_HEIGHT.to_pixels(window.rem_size()))
                    .border_t_1()
                    .border_color(p.separator)
                    .pt_2()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .w(tokens::form::FIELD_WIDTH.rems() * 0.5)
                                    .min_w_0()
                                    .child(
                                        Input::new(&self.profile_name_input).small().disabled(busy),
                                    ),
                            )
                            .child(
                                Button::new("iw-save-profile")
                                    .small()
                                    .disabled(busy)
                                    .label(t!("transfer.wizard.save_profile").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_profile(window, cx);
                                    })),
                            )
                            .when(!self.saved_profiles.is_empty(), |el| {
                                el.child(
                                    div()
                                        .w(tokens::form::FIELD_WIDTH.rems() * 0.5)
                                        .min_w_0()
                                        .child(
                                            Select::new(&self.profile_select)
                                                .small()
                                                .disabled(busy),
                                        ),
                                )
                                .child(
                                    Button::new("iw-load-profile")
                                        .small()
                                        .disabled(busy)
                                        .label(t!("transfer.wizard.load_profile").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.load_selected_profile(window, cx);
                                        })),
                                )
                            })
                            .when_some(self.profile_notice.as_ref(), |el, note| {
                                el.child(
                                    truncated("iw-profile-note", note.clone())
                                        .text_color(p.label_secondary),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .when(self.step != ImportStep::Format, |el| {
                                el.child(
                                    Button::new("iw-back")
                                        .small()
                                        .disabled(busy)
                                        .label(t!("transfer.wizard.back").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.go_back(cx);
                                        })),
                                )
                            })
                            .when(self.step != ImportStep::Execute, |el| {
                                el.child(
                                    Button::new("iw-next")
                                        .small()
                                        .primary()
                                        .disabled(!can_next || busy)
                                        .label(t!("transfer.wizard.next").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.go_next(window, cx);
                                        })),
                                )
                            })
                            .when(self.step == ImportStep::Execute && !busy, |el| {
                                let disabled = self.table_mappings.iter().all(|m| !m.selected)
                                    || self.unavailable_format_id(cx).is_some();
                                el.child(
                                    Button::new("iw-start")
                                        .small()
                                        .primary()
                                        .disabled(disabled)
                                        .label(t!("transfer.run_sql.start").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.request_start(window, cx);
                                        })),
                                )
                            })
                            .when(busy, |el| {
                                el.child(
                                    Button::new("iw-stop")
                                        .small()
                                        .danger()
                                        .label(t!("transfer.run_sql.stop").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("iw-close")
                                    .small()
                                    .disabled(busy)
                                    .label(t!("transfer.run_sql.close").to_string())
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            ),
                    ),
            )
            .when(self.show_advanced, |el| {
                el.child(self.render_advanced_overlay(window, cx))
            })
    }
}
