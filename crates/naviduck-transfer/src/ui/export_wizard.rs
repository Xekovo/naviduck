//! 5-Step Export Wizard modal dialog (`F-IO-002`, `720 × 620`, 60-import-export.md §4.6.1).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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
use naviduck_app_state::actions::OpenExportWizard;
use naviduck_app_state::registry::FormatRegistry;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::{CancelHandle, ColumnInfo};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::queries;
use naviduck_model::transfer::{
    BinaryEncoding, CsvOptions, DataFormatOptions, DateOrder, ExcelOptions, ExportObjectKind,
    ExportSourceObject, ExportWizardProfileData, FormatOptions, HtmlOptions, JsonOptions,
    LineEnding, MarkdownOptions, SqlInsertOptions, TextFieldMode, TxtOptions, XmlOptions,
};
use naviduck_session::sessions::{Sessions, SessionsEvent, SharedSession};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::skin::{FormRow, form_note, heading, truncated};
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::codec::OwnedDialectSqlSyntax;
use crate::encoding::TextEncoding;
use crate::pipeline::ExporterOpener;
use crate::pipeline::export::{
    ExportWizardConfig, ExportWizardEvent, ExportWizardReport, PauseController,
    apply_timestamp_filename, run_export_wizard,
};
use crate::profile::{ProfileSubdir, list_profiles, load_export_profile, save_export_profile};
use crate::ui::bridge::{
    StreamExporterBridge, WizardFormatItem, binary_encoding_label, clamped_body_height,
    clamped_width, date_order_label, default_export_dir, list_wizard_formats, resolve_wizard_scope,
};
use crate::ui::custom_options::{CustomOptionsState, render_custom_options};
use crate::ui::encoding_display_name;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportStep {
    Format = 0,
    SavingPath = 1,
    Columns = 2,
    Options = 3,
    Execute = 4,
}

impl ExportStep {
    const ALL: &'static [Self] = &[
        Self::Format,
        Self::SavingPath,
        Self::Columns,
        Self::Options,
        Self::Execute,
    ];

    fn number(self) -> usize {
        self as usize + 1
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WizardRunPhase {
    Idle,
    ConfirmOverwrite(Vec<PathBuf>),
    Connecting,
    Running {
        objects_done: usize,
        objects_total: usize,
        rows_written: u64,
        current_object: String,
    },
    Paused {
        objects_done: usize,
        objects_total: usize,
        rows_written: u64,
    },
    Finished {
        objects_done: usize,
        rows_written: u64,
        bytes_written: u64,
        errors: u64,
        outputs: Vec<PathBuf>,
    },
    Cancelled,
    Failed(String),
}

const TS_FORMATS: &[&str] = &["YYYYMMDD_HHMMSS", "YYYYMMDD", "YYYY-MM-DD"];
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

/// Opens the 5-step Export Wizard (`720 × 620`).
pub fn open_export_wizard(action: OpenExportWizard, window: &mut Window, cx: &mut App) {
    let scope = resolve_wizard_scope(action.scope.clone(), cx);
    let dialect = scope
        .as_ref()
        .and_then(|s| Sessions::global(cx).read(cx).dialect(&s.connection));
    let has_dialect = dialect.is_some();
    let formats = list_wizard_formats(cx, false, has_dialect);
    let view = cx.new(|cx| ExportWizardDialog::new(action, scope, dialect, formats, window, cx));
    let watch = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let busy = watch.read(cx).is_busy();
        dialog
            .w(clamped_width(tokens::transfer::EXPORT_WIZARD_WIDTH, window))
            .title(t!("transfer.export_wizard.title").to_string())
            .close_button(!busy)
            .keyboard(!busy)
            .child(view.clone())
    });
}

pub(crate) struct ExportWizardDialog {
    scope: Option<Scope>,
    connection_name: String,
    dialect: Option<Arc<dyn Dialect>>,
    formats: Vec<WizardFormatItem>,
    selected_format_idx: usize,
    step: ExportStep,

    // Step 2: Saving path & object list
    dir_input: Entity<InputState>,
    same_file: bool,
    same_file_input: Entity<InputState>,
    encoding_select: Entity<SelectState<Vec<SharedString>>>,
    add_timestamp: bool,
    ts_select: Entity<SelectState<Vec<SharedString>>>,
    objects: Vec<ExportSourceObject>,
    objects_loaded: bool,
    objects_error: Option<String>,

    // Step 3: Columns per object
    column_cache: HashMap<String, Vec<ColumnInfo>>,
    active_col_obj_idx: usize,

    // Step 4: Format + data format options
    append_file: bool,
    continue_on_error: bool,
    include_headers: bool,
    json_legacy: bool,
    xml_attrs: bool,
    sql_columns: bool,
    sql_tx: bool,
    sql_extended: bool,
    md_align: bool,
    delim_select: Entity<SelectState<Vec<SharedString>>>,
    eol_select: Entity<SelectState<Vec<SharedString>>>,
    data_format: DataFormatOptions,
    date_order_select: Entity<SelectState<Vec<SharedString>>>,
    binary_enc_select: Entity<SelectState<Vec<SharedString>>>,
    date_sep_input: Entity<InputState>,
    time_sep_input: Entity<InputState>,
    decimal_input: Entity<InputState>,
    custom_options: CustomOptionsState,

    // Profile save / load
    profile_name_input: Entity<InputState>,
    saved_profiles: Vec<String>,
    profile_select: Entity<SelectState<Vec<SharedString>>>,
    profile_notice: Option<String>,
    missing_profile_format: Option<String>,

    // Step 5: Execution state
    phase: WizardRunPhase,
    logs: Vec<SharedString>,
    cancel_flag: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    pause_ctrl: Arc<PauseController>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl ExportWizardDialog {
    fn new(
        action: OpenExportWizard,
        scope: Option<Scope>,
        dialect: Option<Arc<dyn Dialect>>,
        formats: Vec<WizardFormatItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let connection_name = scope
            .as_ref()
            .and_then(|s| ConnectionStore::global(cx).read(cx).get(&s.connection))
            .map(|c| c.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                scope
                    .as_ref()
                    .map(|s| s.connection.clone())
                    .unwrap_or_default()
            });

        let dir_default = default_export_dir().to_string_lossy().into_owned();
        let dir_input = cx.new(|cx| InputState::new(window, cx).default_value(dir_default));
        let default_ext = formats
            .first()
            .map(|f| f.extension.as_str())
            .unwrap_or("csv");
        let same_file_input =
            cx.new(|cx| InputState::new(window, cx).default_value(format!("export.{default_ext}")));

        let encodings: Vec<SharedString> = TextEncoding::EXPORT_CHOICES
            .iter()
            .copied()
            .map(encoding_display_name)
            .collect();
        let encoding_select =
            cx.new(|cx| SelectState::new(encodings, Some(IndexPath::default().row(0)), window, cx));

        let ts_labels: Vec<SharedString> = TS_FORMATS.iter().map(|s| (*s).into()).collect();
        let ts_select =
            cx.new(|cx| SelectState::new(ts_labels, Some(IndexPath::default().row(0)), window, cx));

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

        let df = DataFormatOptions::default();
        let date_sep_input =
            cx.new(|cx| InputState::new(window, cx).default_value(df.date_separator.clone()));
        let time_sep_input =
            cx.new(|cx| InputState::new(window, cx).default_value(df.time_separator.clone()));
        let decimal_input =
            cx.new(|cx| InputState::new(window, cx).default_value(df.decimal_symbol.clone()));

        let profile_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("transfer.wizard.profile_placeholder").to_string())
        });
        let saved_profiles = scope
            .as_ref()
            .map(|s| list_profiles(&s.connection, ProfileSubdir::Export))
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
                            WizardRunPhase::Failed(t!("transfer.wizard.session_lost").to_string());
                        cx.notify();
                    }
                },
            )]
        } else {
            Vec::new()
        };

        let mut custom_options = CustomOptionsState::default();
        if let Some(first) = formats.first() {
            custom_options.sync(first.format.options_schema(), window, cx);
        }

        let mut this = Self {
            scope: scope.clone(),
            connection_name,
            dialect,
            formats,
            selected_format_idx: 0,
            step: ExportStep::Format,
            dir_input,
            same_file: false,
            same_file_input,
            encoding_select,
            add_timestamp: false,
            ts_select,
            objects: Vec::new(),
            objects_loaded: false,
            objects_error: None,
            column_cache: HashMap::new(),
            active_col_obj_idx: 0,
            append_file: false,
            continue_on_error: false,
            include_headers: true,
            json_legacy: false,
            xml_attrs: false,
            sql_columns: true,
            sql_tx: true,
            sql_extended: true,
            md_align: false,
            delim_select,
            eol_select,
            data_format: df,
            date_order_select,
            binary_enc_select,
            date_sep_input,
            time_sep_input,
            decimal_input,
            custom_options,
            profile_name_input,
            saved_profiles,
            profile_select,
            profile_notice: None,
            missing_profile_format: None,
            phase: WizardRunPhase::Idle,
            logs: Vec::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_slot: Arc::new(Mutex::new(None)),
            pause_ctrl: PauseController::new(),
            task: None,
            _subs: subs,
        };
        if let Some(sc) = scope {
            this.load_objects(sc, action, window, cx);
        }
        this
    }

    fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            WizardRunPhase::Connecting
                | WizardRunPhase::Running { .. }
                | WizardRunPhase::Paused { .. }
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

    fn selected_ext(&self) -> &str {
        self.selected_format()
            .map(|f| f.extension.as_str())
            .unwrap_or("csv")
    }

    fn sync_extensions_for_format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ext = self.selected_ext().to_string();
        for obj in &mut self.objects {
            obj.output_filename = format!("{}.{ext}", obj.name);
        }
        let sf = self.same_file_input.read(cx).value().to_string();
        let stem = Path::new(&sf)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("export");
        let new_sf = format!("{stem}.{ext}");
        self.same_file_input
            .update(cx, |s, cx| s.set_value(new_sf, window, cx));
        if let Some(fmt) = self.selected_format()
            && !fmt.format.meta().capabilities.supports_encoding
        {
            self.encoding_select.update(cx, |s, cx| {
                s.set_selected_index(Some(IndexPath::default().row(0)), window, cx)
            });
        }
        if let Some(fmt) = self.selected_format()
            && !fmt.format.meta().capabilities.multi_object_same_file
        {
            self.same_file = false;
        }
        if let Some(fmt) = self.selected_format()
            && !fmt.format.meta().capabilities.supports_append
        {
            self.append_file = false;
        }
    }

    fn load_objects(
        &mut self,
        scope: Scope,
        action: OpenExportWizard,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pre_tables: HashSet<String> = action.tables.iter().map(|s| s.to_string()).collect();
        let pre_views: HashSet<String> = action.views.iter().map(|s| s.to_string()).collect();
        let pre_queries: HashSet<String> = action.queries.iter().map(|s| s.to_string()).collect();
        let has_preselect =
            !pre_tables.is_empty() || !pre_views.is_empty() || !pre_queries.is_empty();
        let ext = self.selected_ext().to_string();

        // Always load saved queries directly from disk (no untitled/unsaved queries).
        let saved_queries = queries::list(&scope);
        let dialect_c = self.dialect.clone();

        let conn = scope.connection.clone();
        let db = scope.database.clone();
        let Some(handle) = Sessions::global(cx).read(cx).run_rel(
            &conn,
            (!db.is_empty()).then_some(db.as_str()),
            move |rel| {
                Box::pin(async move {
                    let mut tables = Vec::new();
                    for info in rel.list_objects(&scope, ObjectKind::Table).await? {
                        if !dialect_c
                            .as_ref()
                            .is_some_and(|d| d.is_system_object(&info.name))
                        {
                            tables.push(info.name);
                        }
                    }
                    let views = rel
                        .list_objects(&scope, ObjectKind::View)
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .map(|v| v.name)
                        .collect::<Vec<_>>();
                    Ok((tables, views))
                })
            },
        ) else {
            // Even without an open session, expose saved queries if any.
            self.objects = saved_queries
                .into_iter()
                .map(|q| {
                    let selected = pre_queries.contains(&q.name);
                    ExportSourceObject {
                        kind: ExportObjectKind::SavedQuery,
                        output_filename: format!("{}.{ext}", q.name),
                        name: q.name,
                        selected,
                        all_fields: true,
                        selected_columns: Vec::new(),
                    }
                })
                .collect();
            self.objects_loaded = true;
            return;
        };

        cx.spawn(async move |this, cx| {
            let res = handle.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok((tables, views))) => {
                        let mut list = Vec::new();
                        for (idx, name) in tables.into_iter().enumerate() {
                            let selected = if has_preselect {
                                pre_tables.contains(&name)
                            } else {
                                idx == 0
                            };
                            list.push(ExportSourceObject {
                                kind: ExportObjectKind::Table,
                                output_filename: format!("{name}.{ext}"),
                                name,
                                selected,
                                all_fields: true,
                                selected_columns: Vec::new(),
                            });
                        }
                        for name in views {
                            let selected = pre_views.contains(&name);
                            list.push(ExportSourceObject {
                                kind: ExportObjectKind::View,
                                output_filename: format!("{name}.{ext}"),
                                name,
                                selected,
                                all_fields: true,
                                selected_columns: Vec::new(),
                            });
                        }
                        for q in saved_queries {
                            let selected = pre_queries.contains(&q.name);
                            list.push(ExportSourceObject {
                                kind: ExportObjectKind::SavedQuery,
                                output_filename: format!("{}.{ext}", q.name),
                                name: q.name,
                                selected,
                                all_fields: true,
                                selected_columns: Vec::new(),
                            });
                        }
                        this.objects = list;
                        this.objects_loaded = true;
                        this.objects_error = None;
                    }
                    Ok(Err(err)) => {
                        this.objects_error = Some(err.to_string());
                        this.objects_loaded = true;
                    }
                    Err(err) => {
                        this.objects_error = Some(err.to_string());
                        this.objects_loaded = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn selected_objects_have_tables(&self) -> bool {
        self.objects
            .iter()
            .any(|o| o.selected && o.kind != ExportObjectKind::SavedQuery)
    }

    fn ensure_columns_loaded_for_selected(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let to_load: Vec<String> = self
            .objects
            .iter()
            .filter(|o| {
                o.selected
                    && o.kind != ExportObjectKind::SavedQuery
                    && !self.column_cache.contains_key(&o.name)
            })
            .map(|o| o.name.clone())
            .collect();
        if to_load.is_empty() {
            return;
        }
        let conn = scope.connection.clone();
        let db = scope.database.clone();
        let Some(handle) = Sessions::global(cx).read(cx).run_rel(
            &conn,
            (!db.is_empty()).then_some(db.as_str()),
            move |rel| {
                Box::pin(async move {
                    let mut out = Vec::with_capacity(to_load.len());
                    for tbl in to_load {
                        let cols = rel.table_columns(&scope, &tbl).await.unwrap_or_default();
                        out.push((tbl, cols));
                    }
                    Ok(out)
                })
            },
        ) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(pairs)) = handle.await {
                let _ = this.update(cx, |this, cx| {
                    for (tbl, cols) in pairs {
                        if let Some(obj) = this.objects.iter_mut().find(|o| o.name == tbl)
                            && obj.selected_columns.is_empty()
                        {
                            obj.selected_columns = cols.iter().map(|c| c.name.clone()).collect();
                        }
                        this.column_cache.insert(tbl, cols);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn go_next(&mut self, cx: &mut Context<Self>) {
        match self.step {
            ExportStep::Format => {
                if self.selected_format().is_some() {
                    self.step = ExportStep::SavingPath;
                }
            }
            ExportStep::SavingPath => {
                if self.objects.iter().any(|o| o.selected) {
                    if self.selected_objects_have_tables() {
                        self.active_col_obj_idx = 0;
                        self.ensure_columns_loaded_for_selected(cx);
                        self.step = ExportStep::Columns;
                    } else {
                        // Saved queries only: auto-skip Step 3 per 60-import-export.md §4.6.1
                        self.step = ExportStep::Options;
                    }
                }
            }
            ExportStep::Columns => {
                self.step = ExportStep::Options;
            }
            ExportStep::Options => {
                self.step = ExportStep::Execute;
            }
            ExportStep::Execute => {}
        }
        cx.notify();
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        match self.step {
            ExportStep::Format => {}
            ExportStep::SavingPath => self.step = ExportStep::Format,
            ExportStep::Columns => self.step = ExportStep::SavingPath,
            ExportStep::Options => {
                if self.selected_objects_have_tables() {
                    self.step = ExportStep::Columns;
                } else {
                    self.step = ExportStep::SavingPath;
                }
            }
            ExportStep::Execute => self.step = ExportStep::Options,
        }
        cx.notify();
    }

    fn browse_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("transfer.export_wizard.choose_dir").to_string().into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    let s = dir.to_string_lossy().into_owned();
                    this.dir_input
                        .update(cx, |inp, cx| inp.set_value(s, window, cx));
                    cx.notify();
                });
            }
        })
        .detach();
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
        TextEncoding::EXPORT_CHOICES
            .get(idx)
            .copied()
            .unwrap_or(TextEncoding::Utf8)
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
        let id = self.selected_format_id();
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
        let utf8_bom = matches!(self.selected_encoding(cx), TextEncoding::Utf8Bom);
        let df = self.current_data_format(cx);
        match id {
            "txt" => FormatOptions::Txt(TxtOptions {
                mode: TextFieldMode::Delimited,
                delimiter: if delim == b',' { b'\t' } else { delim },
                line_ending: eol,
                include_headers: self.include_headers,
                utf8_bom,
                append: self.append_file,
                data_format: df,
                ..Default::default()
            }),
            "csv" => FormatOptions::Csv(CsvOptions {
                delimiter: delim,
                line_ending: eol,
                include_headers: self.include_headers,
                utf8_bom,
                append: self.append_file,
                data_format: df,
                ..Default::default()
            }),
            "xlsx" => FormatOptions::Excel(ExcelOptions {
                include_headers: self.include_headers,
                data_format: df,
                ..Default::default()
            }),
            "json" => FormatOptions::Json(JsonOptions {
                legacy_records_wrapper: self.json_legacy,
                pretty: true,
                data_format: df,
                ..Default::default()
            }),
            "xml" => FormatOptions::Xml(XmlOptions {
                use_attributes: self.xml_attrs,
                data_format: df,
                ..Default::default()
            }),
            "html" => FormatOptions::Html(HtmlOptions {
                include_headers: self.include_headers,
                utf8_bom,
                data_format: df,
                ..Default::default()
            }),
            "markdown" => FormatOptions::Markdown(MarkdownOptions {
                include_headers: self.include_headers,
                align_columns: self.md_align,
                data_format: df,
                ..Default::default()
            }),
            "sql" => FormatOptions::SqlInsert(SqlInsertOptions {
                schema_name: self.scope.as_ref().and_then(|s| s.schema.clone()),
                include_column_list: self.sql_columns,
                wrap_transaction: self.sql_tx,
                extended_insert: self.sql_extended,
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

    fn effective_output_objects(&self, cx: &App) -> Vec<ExportSourceObject> {
        let ts_fmt = self
            .ts_select
            .read(cx)
            .selected_index(cx)
            .and_then(|i| TS_FORMATS.get(i.row).copied())
            .unwrap_or("YYYYMMDD_HHMMSS");
        let ext = self.selected_ext();
        self.objects
            .iter()
            .filter(|o| o.selected)
            .cloned()
            .map(|mut o| {
                let raw = if o.output_filename.trim().is_empty() {
                    format!("{}.{ext}", o.name)
                } else {
                    o.output_filename.clone()
                };
                o.output_filename = apply_timestamp_filename(&raw, self.add_timestamp, ts_fmt);
                o
            })
            .collect()
    }

    fn request_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        if let Some(unavail) = self.unavailable_format_id(cx) {
            let msg = t!("transfer.wizard.format_unavailable", id = unavail).to_string();
            self.profile_notice = Some(msg.clone());
            self.phase = WizardRunPhase::Failed(msg);
            cx.notify();
            return;
        }
        let dir = PathBuf::from(self.dir_input.read(cx).value().trim());
        let same_name = self.same_file_input.read(cx).value().trim().to_string();
        let ts_fmt = self
            .ts_select
            .read(cx)
            .selected_index(cx)
            .and_then(|i| TS_FORMATS.get(i.row).copied())
            .unwrap_or("YYYYMMDD_HHMMSS");
        let same_path = dir.join(apply_timestamp_filename(
            if same_name.is_empty() {
                "export.out"
            } else {
                &same_name
            },
            self.add_timestamp,
            ts_fmt,
        ));
        let eff_objs = self.effective_output_objects(cx);
        if eff_objs.is_empty() {
            return;
        }

        if !self.append_file {
            let mut existing = Vec::new();
            if self.same_file {
                if same_path.exists() {
                    existing.push(same_path.clone());
                }
            } else {
                for obj in &eff_objs {
                    let p = dir.join(&obj.output_filename);
                    if p.exists() {
                        existing.push(p);
                    }
                }
            }
            if !existing.is_empty() {
                self.phase = WizardRunPhase::ConfirmOverwrite(existing);
                cx.notify();
                return;
            }
        }
        self.execute_export(dir, same_path, eff_objs, window, cx);
    }

    fn confirm_overwrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = PathBuf::from(self.dir_input.read(cx).value().trim());
        let same_name = self.same_file_input.read(cx).value().trim().to_string();
        let ts_fmt = self
            .ts_select
            .read(cx)
            .selected_index(cx)
            .and_then(|i| TS_FORMATS.get(i.row).copied())
            .unwrap_or("YYYYMMDD_HHMMSS");
        let same_path = dir.join(apply_timestamp_filename(
            if same_name.is_empty() {
                "export.out"
            } else {
                &same_name
            },
            self.add_timestamp,
            ts_fmt,
        ));
        let eff_objs = self.effective_output_objects(cx);
        self.execute_export(dir, same_path, eff_objs, window, cx);
    }

    fn execute_export(
        &mut self,
        dir: PathBuf,
        same_path: PathBuf,
        objects: Vec<ExportSourceObject>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let Some(dialect) = self.dialect.clone() else {
            self.phase = WizardRunPhase::Failed(t!("transfer.run_sql.no_connection").to_string());
            cx.notify();
            return;
        };
        let Some(fmt) = self.selected_format().map(|f| f.format.clone()) else {
            return;
        };

        let opts = self.build_format_options(cx);
        let encoding = self.selected_encoding(cx).label().to_string();
        let syntax: Arc<dyn naviduck_model::transfer::SqlSyntax> =
            Arc::new(OwnedDialectSqlSyntax {
                dialect: dialect.clone(),
            });
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_slot = Arc::new(Mutex::new(None));
        let pause = PauseController::new();
        self.cancel_flag = cancel.clone();
        self.cancel_slot = cancel_slot.clone();
        self.pause_ctrl = pause.clone();
        self.logs.clear();
        self.phase = WizardRunPhase::Connecting;

        let Some(connect_handle) = Sessions::global(cx).read(cx).new_session(
            &scope.connection,
            (!scope.database.is_empty()).then_some(scope.database.as_str()),
        ) else {
            self.phase = WizardRunPhase::Failed(t!("transfer.run_sql.no_connection").to_string());
            cx.notify();
            return;
        };

        let cancel_for_open = cancel.clone();
        let opener: ExporterOpener = Arc::new(move |path: &Path| {
            let exporter = fmt.begin_export_file(
                path,
                &opts,
                &encoding,
                Some(syntax.clone()),
                &cancel_for_open,
            )?;
            Ok(Box::new(StreamExporterBridge { inner: exporter }))
        });

        let config = ExportWizardConfig {
            scope,
            objects,
            output_dir: dir,
            same_file: self.same_file,
            same_file_path: same_path,
            continue_on_error: self.continue_on_error,
            batch_rows: 1_000,
        };

        let task = cx.spawn_in(window, async move |this, cx| {
            let session_box = match connect_handle.await {
                Ok(Ok(s)) => s,
                Ok(Err(err)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.phase = WizardRunPhase::Failed(err.to_string());
                        this.task = None;
                        cx.notify();
                    });
                    return;
                }
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.phase = WizardRunPhase::Failed(err.to_string());
                        this.task = None;
                        cx.notify();
                    });
                    return;
                }
            };
            let shared: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(session_box)));
            let total = config.objects.len();
            let _ = this.update(cx, |this, cx| {
                this.phase = WizardRunPhase::Running {
                    objects_done: 0,
                    objects_total: total,
                    rows_written: 0,
                    current_object: String::new(),
                };
                cx.notify();
            });

            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ExportWizardEvent>();
            let handle = naviduck_db::runtime::spawn(run_export_wizard(
                shared,
                dialect,
                config,
                opener,
                cancel,
                cancel_slot,
                pause,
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

            let report = handle.await.unwrap_or_else(|e| ExportWizardReport {
                fatal_error: Some(e.to_string()),
                ..Default::default()
            });
            let _ = this.update(cx, |this, cx| {
                this.phase = if report.cancelled {
                    WizardRunPhase::Cancelled
                } else if let Some(err) = report.fatal_error {
                    WizardRunPhase::Failed(err)
                } else {
                    WizardRunPhase::Finished {
                        objects_done: report.objects_done,
                        rows_written: report.rows_written,
                        bytes_written: report.bytes_written,
                        errors: report.errors,
                        outputs: report.output_paths,
                    }
                };
                this.task = None;
                cx.notify();
            });
        });
        self.task = Some(task);
        cx.notify();
    }

    fn apply_event(&mut self, ev: ExportWizardEvent) {
        match ev {
            ExportWizardEvent::Progress {
                objects_done,
                objects_total,
                rows_written,
                current_object,
                ..
            } => {
                if !matches!(self.phase, WizardRunPhase::Paused { .. }) {
                    self.phase = WizardRunPhase::Running {
                        objects_done: objects_done.max(match &self.phase {
                            WizardRunPhase::Running {
                                objects_done: d, ..
                            } => *d,
                            _ => 0,
                        }),
                        objects_total: objects_total.max(match &self.phase {
                            WizardRunPhase::Running {
                                objects_total: tot, ..
                            } => *tot,
                            _ => 0,
                        }),
                        rows_written,
                        current_object,
                    };
                }
            }
            ExportWizardEvent::LogLine(line) => {
                if self.logs.len() >= 1_000 {
                    self.logs.remove(0);
                }
                self.logs.push(line.into());
            }
        }
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let now_paused = !self.pause_ctrl.is_paused();
        self.pause_ctrl.set_paused(now_paused);
        match (&self.phase, now_paused) {
            (
                WizardRunPhase::Running {
                    objects_done,
                    objects_total,
                    rows_written,
                    ..
                },
                true,
            ) => {
                self.phase = WizardRunPhase::Paused {
                    objects_done: *objects_done,
                    objects_total: *objects_total,
                    rows_written: *rows_written,
                };
            }
            (
                WizardRunPhase::Paused {
                    objects_done,
                    objects_total,
                    rows_written,
                },
                false,
            ) => {
                self.phase = WizardRunPhase::Running {
                    objects_done: *objects_done,
                    objects_total: *objects_total,
                    rows_written: *rows_written,
                    current_object: String::new(),
                };
            }
            _ => {}
        }
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        self.pause_ctrl.set_paused(false);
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
        let ts_fmt = self
            .ts_select
            .read(cx)
            .selected_index(cx)
            .and_then(|i| TS_FORMATS.get(i.row).copied())
            .unwrap_or("YYYYMMDD_HHMMSS")
            .to_string();
        let data = ExportWizardProfileData {
            database: scope.database.clone(),
            schema: scope.schema.clone(),
            format_id: self.selected_format_id().to_string(),
            output_dir: self.dir_input.read(cx).value().trim().to_string(),
            same_file: self.same_file,
            same_file_name: self.same_file_input.read(cx).value().trim().to_string(),
            encoding: self.selected_encoding(cx).label().to_string(),
            add_timestamp: self.add_timestamp,
            timestamp_format: ts_fmt,
            continue_on_error: self.continue_on_error,
            options: self.build_format_options(cx),
            objects: self.objects.clone(),
        };
        match save_export_profile(&scope.connection, &name, data) {
            Ok(_) => {
                self.saved_profiles = list_profiles(&scope.connection, ProfileSubdir::Export);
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
        match load_export_profile(&scope.connection, &name) {
            Ok(data) => {
                let saved_opts = data.options.clone();
                if let Some(fidx) = self
                    .formats
                    .iter()
                    .position(|f| f.id.as_ref() == data.format_id)
                {
                    self.selected_format_idx = fidx;
                    self.missing_profile_format = None;
                    let schema = self.formats[fidx].format.options_schema().to_vec();
                    self.custom_options.sync(&schema, window, cx);
                    if let FormatOptions::CustomJson(raw) = &saved_opts {
                        self.custom_options.apply_json(raw, &schema, window, cx);
                    }
                    self.profile_notice = Some(t!("transfer.wizard.profile_loaded").to_string());
                } else {
                    // Never fall back to CSV or overwrite the saved profile when its plugin format
                    // is missing, disabled, or version-incompatible.
                    self.missing_profile_format = Some(data.format_id.clone());
                    self.profile_notice = Some(
                        t!("transfer.wizard.format_unavailable", id = data.format_id).to_string(),
                    );
                }
                self.dir_input
                    .update(cx, |s, cx| s.set_value(data.output_dir, window, cx));
                self.same_file = data.same_file;
                self.same_file_input
                    .update(cx, |s, cx| s.set_value(data.same_file_name, window, cx));
                self.add_timestamp = data.add_timestamp;
                self.continue_on_error = data.continue_on_error;
                if let Some(enc_idx) = TextEncoding::EXPORT_CHOICES
                    .iter()
                    .position(|e| e.label().eq_ignore_ascii_case(&data.encoding))
                {
                    self.encoding_select.update(cx, |sel, cx| {
                        sel.set_selected_index(Some(IndexPath::default().row(enc_idx)), window, cx)
                    });
                }
                if !data.objects.is_empty() {
                    for obj in &mut self.objects {
                        if let Some(saved) = data
                            .objects
                            .iter()
                            .find(|s| s.name == obj.name && s.kind == obj.kind)
                        {
                            *obj = saved.clone();
                        } else {
                            obj.selected = false;
                        }
                    }
                }
                self.apply_loaded_format_options(data.options, window, cx);
                self.profile_name_input
                    .update(cx, |s, cx| s.set_value(name, window, cx));
            }
            Err(err) => {
                self.profile_notice = Some(err.to_string());
            }
        }
        cx.notify();
    }

    fn apply_loaded_format_options(
        &mut self,
        opts: FormatOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let df = match opts {
            FormatOptions::Csv(c) => {
                self.append_file = c.append;
                self.include_headers = c.include_headers;
                c.data_format
            }
            FormatOptions::Txt(t) => {
                self.append_file = t.append;
                self.include_headers = t.include_headers;
                t.data_format
            }
            FormatOptions::Excel(e) => {
                self.include_headers = e.include_headers;
                e.data_format
            }
            FormatOptions::Json(j) => {
                self.json_legacy = j.legacy_records_wrapper;
                j.data_format
            }
            FormatOptions::Xml(x) => {
                self.xml_attrs = x.use_attributes;
                x.data_format
            }
            FormatOptions::Html(h) => {
                self.include_headers = h.include_headers;
                h.data_format
            }
            FormatOptions::Markdown(m) => {
                self.include_headers = m.include_headers;
                self.md_align = m.align_columns;
                m.data_format
            }
            FormatOptions::SqlInsert(s) => {
                self.sql_columns = s.include_column_list;
                self.sql_tx = s.wrap_transaction;
                self.sql_extended = s.extended_insert;
                s.data_format
            }
            FormatOptions::CustomJson(_) => DataFormatOptions::default(),
        };
        self.date_sep_input.update(cx, |s, cx| {
            s.set_value(df.date_separator.clone(), window, cx)
        });
        self.time_sep_input.update(cx, |s, cx| {
            s.set_value(df.time_separator.clone(), window, cx)
        });
        self.decimal_input.update(cx, |s, cx| {
            s.set_value(df.decimal_symbol.clone(), window, cx)
        });
        if let Some(o_idx) = DATE_ORDERS.iter().position(|o| *o == df.date_order) {
            self.date_order_select.update(cx, |sel, cx| {
                sel.set_selected_index(Some(IndexPath::default().row(o_idx)), window, cx)
            });
        }
        if let Some(b_idx) = BINARY_ENCODINGS
            .iter()
            .position(|b| *b == df.binary_encoding)
        {
            self.binary_enc_select.update(cx, |sel, cx| {
                sel.set_selected_index(Some(IndexPath::default().row(b_idx)), window, cx)
            });
        }
        self.data_format = df;
    }

    fn render_step_nav(&self, cx: &App) -> impl IntoElement {
        let p = palette(cx);
        let skip_cols = !self.selected_objects_have_tables();
        h_flex()
            .w_full()
            .gap_2()
            .children(ExportStep::ALL.iter().map(|&step| {
                let active = self.step == step;
                let skipped = step == ExportStep::Columns && skip_cols;
                let label = match step {
                    ExportStep::Format => t!("transfer.export_wizard.step1").to_string(),
                    ExportStep::SavingPath => t!("transfer.export_wizard.step2").to_string(),
                    ExportStep::Columns => t!("transfer.export_wizard.step3").to_string(),
                    ExportStep::Options => t!("transfer.export_wizard.step4").to_string(),
                    ExportStep::Execute => t!("transfer.export_wizard.step5").to_string(),
                };
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(if active { p.accent } else { p.separator })
                    .when(active, |el| el.bg(p.fill))
                    .text_color(if skipped {
                        p.disabled_text
                    } else if active {
                        p.label
                    } else {
                        p.label_secondary
                    })
                    .child(truncated(
                        ("ew-step", step.number()),
                        format!("{}. {label}", step.number()),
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
                        .id("ew-format-unavailable")
                        .test_support()
                        .w_full()
                        .child(Alert::error(
                            "ew-format-unavailable-alert",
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
                        let caps = fmt.format.meta().capabilities;
                        let id_str = fmt.id.to_string();
                        h_flex()
                            .id(ElementId::Name(format!("ew-fmt-{id_str}").into()))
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
                                    this.sync_extensions_for_format(window, cx);
                                    cx.notify();
                                }))
                            })
                            .child(truncated(("ew-fmt-label", idx), fmt.format.display_name()))
                            .when(caps.multi_object_same_file, |el| {
                                el.child(
                                    div()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(p.label_secondary)
                                        .child(
                                            t!("transfer.wizard.multi_object_badge").to_string(),
                                        ),
                                )
                            })
                    })),
            )
    }

    fn render_step2_saving_path(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let caps = self
            .selected_format()
            .map(|f| f.format.meta().capabilities)
            .unwrap_or_default();
        let selected_count = self.objects.iter().filter(|o| o.selected).count();

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                FormRow::new(
                    t!("transfer.export_wizard.output_folder").to_string(),
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.dir_input).small()),
                        )
                        .child(
                            Button::new("ew-browse-dir")
                                .small()
                                .label(t!("transfer.export_result.choose_file").to_string())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse_dir(window, cx);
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
                                t!("transfer.export_result.encoding").to_string(),
                                Select::new(&self.encoding_select)
                                    .small()
                                    .disabled(!caps.supports_encoding),
                            )
                            .hug_label(),
                        ),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                Checkbox::new("ew-add-ts")
                                    .label(t!("transfer.export_wizard.add_timestamp").to_string())
                                    .checked(self.add_timestamp)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.add_timestamp = *checked;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    Select::new(&self.ts_select)
                                        .small()
                                        .disabled(!self.add_timestamp),
                                ),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .items_center()
                    .child(
                        Checkbox::new("ew-same-file")
                            .label(t!("transfer.export_wizard.same_file").to_string())
                            .checked(self.same_file)
                            .disabled(!caps.multi_object_same_file)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.same_file = *checked;
                                cx.notify();
                            })),
                    )
                    .when(self.same_file && caps.multi_object_same_file, |el| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.same_file_input).small()),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .child(heading(
                        t!(
                            "transfer.export_wizard.objects_header",
                            count = selected_count
                        )
                        .to_string(),
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("ew-obj-all")
                                    .small()
                                    .label(t!("transfer.conn_export.select_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        for o in &mut this.objects {
                                            o.selected = true;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ew-obj-none")
                                    .small()
                                    .label(t!("transfer.conn_export.deselect_all").to_string())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        for o in &mut this.objects {
                                            o.selected = false;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when_some(self.objects_error.clone(), |el, err| {
                el.child(div().text_color(p.icon_orange).child(err))
            })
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
                        self.objects.iter().enumerate().map(|(idx, obj)| {
                            let kind_tag = match obj.kind {
                                ExportObjectKind::Table => {
                                    t!("transfer.export_wizard.kind_table").to_string()
                                }
                                ExportObjectKind::View => {
                                    t!("transfer.export_wizard.kind_view").to_string()
                                }
                                ExportObjectKind::SavedQuery => {
                                    t!("transfer.export_wizard.kind_query").to_string()
                                }
                            };
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Checkbox::new(("ew-obj", idx))
                                            .label(format!("[{kind_tag}] {}", obj.name))
                                            .checked(obj.selected)
                                            .on_click(cx.listener(
                                                move |this, checked: &bool, _, cx| {
                                                    if let Some(item) = this.objects.get_mut(idx) {
                                                        item.selected = *checked;
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    ),
                                )
                                .when(!self.same_file, |el| {
                                    el.child(
                                        truncated(
                                            ("ew-obj-file", idx),
                                            obj.output_filename.clone(),
                                        )
                                        .text_color(p.label_secondary),
                                    )
                                })
                        }),
                    )),
            )
    }

    fn render_step3_columns(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let table_indices: Vec<usize> = self
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.selected && o.kind != ExportObjectKind::SavedQuery)
            .map(|(idx, _)| idx)
            .collect();
        if table_indices.is_empty() {
            return v_flex().w_full().child(form_note(
                t!("transfer.export_wizard.no_table_cols").to_string(),
                cx,
            ));
        }
        let active_pos = self.active_col_obj_idx.min(table_indices.len() - 1);
        let obj_idx = table_indices[active_pos];
        let obj_name = self.objects[obj_idx].name.clone();
        let all_fields = self.objects[obj_idx].all_fields;
        let selected_cols = self.objects[obj_idx].selected_columns.clone();
        let cols = self
            .column_cache
            .get(&obj_name)
            .cloned()
            .unwrap_or_default();

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(h_flex().w_full().gap_2().flex_wrap().children(
                table_indices.iter().enumerate().map(|(pos, &idx)| {
                    let name = self.objects[idx].name.clone();
                    Button::new(("ew-col-tab", pos))
                        .small()
                        .when(pos == active_pos, |b| b.primary())
                        .label(name)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_col_obj_idx = pos;
                            cx.notify();
                        }))
                }),
            ))
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .child(
                        Checkbox::new("ew-all-fields")
                            .label(t!("transfer.export_wizard.all_fields").to_string())
                            .checked(all_fields)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(obj) = this.objects.get_mut(obj_idx) {
                                    obj.all_fields = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("ew-col-all")
                                    .small()
                                    .disabled(all_fields)
                                    .label(t!("transfer.conn_export.select_all").to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(cols) = this.column_cache.get(&obj_name)
                                            && let Some(obj) = this.objects.get_mut(obj_idx)
                                        {
                                            obj.selected_columns =
                                                cols.iter().map(|c| c.name.clone()).collect();
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ew-col-none")
                                    .small()
                                    .disabled(all_fields)
                                    .label(t!("transfer.conn_export.deselect_all").to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(obj) = this.objects.get_mut(obj_idx) {
                                            obj.selected_columns.clear();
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
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .children(cols.into_iter().enumerate().map(|(ci, col)| {
                                let is_checked = all_fields || selected_cols.contains(&col.name);
                                let col_name = col.name.clone();
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .justify_between()
                                    .child(
                                        Checkbox::new(("ew-col", ci))
                                            .label(col.name.clone())
                                            .checked(is_checked)
                                            .disabled(all_fields)
                                            .on_click(cx.listener(
                                                move |this, checked: &bool, _, cx| {
                                                    if let Some(obj) = this.objects.get_mut(obj_idx)
                                                    {
                                                        if *checked {
                                                            if !obj
                                                                .selected_columns
                                                                .contains(&col_name)
                                                            {
                                                                obj.selected_columns
                                                                    .push(col_name.clone());
                                                            }
                                                        } else {
                                                            obj.selected_columns
                                                                .retain(|c| c != &col_name);
                                                        }
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        truncated(("ew-col-ty", ci), col.type_name)
                                            .text_color(p.label_secondary),
                                    )
                            })),
                    ),
            )
    }

    fn render_step4_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let caps = self
            .selected_format()
            .map(|f| f.format.meta().capabilities)
            .unwrap_or_default();
        let fmt_id = self.selected_format_id().to_string();
        let df_preview =
            crate::codec::value_format::format_datetime_preview(&self.current_data_format(cx));

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(heading(
                t!("transfer.export_wizard.file_options").to_string(),
            ))
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .child(
                        Checkbox::new("ew-append")
                            .label(t!("transfer.export_wizard.append").to_string())
                            .checked(self.append_file)
                            .disabled(!caps.supports_append)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.append_file = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("ew-continue-err")
                            .label(t!("transfer.run_sql.continue_on_error").to_string())
                            .checked(self.continue_on_error)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.continue_on_error = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("ew-headers")
                            .label(t!("transfer.export_result.include_headers").to_string())
                            .checked(self.include_headers)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.include_headers = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .when(matches!(fmt_id.as_str(), "csv" | "txt"), |el| {
                el.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_4()
                        .child(
                            div().flex_1().min_w_0().child(
                                FormRow::new(
                                    t!("transfer.export_result.delimiter").to_string(),
                                    Select::new(&self.delim_select).small(),
                                )
                                .hug_label(),
                            ),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                FormRow::new(
                                    t!("transfer.export_result.line_ending").to_string(),
                                    Select::new(&self.eol_select).small(),
                                )
                                .hug_label(),
                            ),
                        ),
                )
            })
            .when(fmt_id == "json", |el| {
                el.child(
                    Checkbox::new("ew-json-legacy")
                        .label(t!("transfer.wizard.json_legacy").to_string())
                        .checked(self.json_legacy)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.json_legacy = *checked;
                            cx.notify();
                        })),
                )
            })
            .when(fmt_id == "xml", |el| {
                el.child(
                    Checkbox::new("ew-xml-attrs")
                        .label(t!("transfer.wizard.xml_use_attrs").to_string())
                        .checked(self.xml_attrs)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.xml_attrs = *checked;
                            cx.notify();
                        })),
                )
            })
            .when(fmt_id == "markdown", |el| {
                el.child(
                    Checkbox::new("ew-md-align")
                        .label(t!("transfer.wizard.md_align").to_string())
                        .checked(self.md_align)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.md_align = *checked;
                            cx.notify();
                        })),
                )
            })
            .when(fmt_id == "sql", |el| {
                el.child(
                    h_flex()
                        .gap_4()
                        .child(
                            Checkbox::new("ew-sql-cols")
                                .label(t!("transfer.export_result.include_column_list").to_string())
                                .checked(self.sql_columns)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.sql_columns = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("ew-sql-tx")
                                .label(t!("transfer.export_result.wrap_transaction").to_string())
                                .checked(self.sql_tx)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.sql_tx = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("ew-sql-ext")
                                .label(t!("transfer.dump_sql.extended_insert").to_string())
                                .checked(self.sql_extended)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.sql_extended = *checked;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(heading(
                t!("transfer.wizard.data_format_section").to_string(),
            ))
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .child(
                        Checkbox::new("ew-blank-zero")
                            .label(t!("transfer.wizard.blank_on_zero").to_string())
                            .checked(self.data_format.blank_on_zero)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.data_format.blank_on_zero = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("ew-zero-pad")
                            .label(t!("transfer.wizard.zero_pad_date").to_string())
                            .checked(self.data_format.zero_pad_date)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.data_format.zero_pad_date = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("ew-four-year")
                            .label(t!("transfer.wizard.four_digit_year").to_string())
                            .checked(self.data_format.four_digit_year)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.data_format.four_digit_year = *checked;
                                cx.notify();
                            })),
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
            .child(form_note(
                t!("transfer.wizard.date_preview", sample = df_preview).to_string(),
                cx,
            ))
            .when_some(
                self.selected_format().and_then(|f| {
                    render_custom_options(
                        "ew-opt",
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

    fn render_step5_execute(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let pct = match &self.phase {
            WizardRunPhase::Running {
                objects_done,
                objects_total,
                ..
            }
            | WizardRunPhase::Paused {
                objects_done,
                objects_total,
                ..
            } if *objects_total > 0 => {
                ((*objects_done as f32 / *objects_total as f32) * 100.0).clamp(0.0, 100.0)
            }
            WizardRunPhase::Finished { .. } => 100.0,
            _ => 0.0,
        };
        let status_line = match &self.phase {
            WizardRunPhase::Idle => t!("transfer.run_sql.status.idle").to_string(),
            WizardRunPhase::ConfirmOverwrite(paths) => t!(
                "transfer.export_result.overwrite_body",
                path = paths
                    .first()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            )
            .to_string(),
            WizardRunPhase::Connecting => t!("transfer.run_sql.status.connecting").to_string(),
            WizardRunPhase::Running {
                objects_done,
                objects_total,
                rows_written,
                current_object,
            } => t!(
                "transfer.export_wizard.status_running",
                done = objects_done,
                total = objects_total,
                rows = rows_written,
                object = current_object
            )
            .to_string(),
            WizardRunPhase::Paused {
                objects_done,
                objects_total,
                rows_written,
            } => t!(
                "transfer.export_wizard.status_paused",
                done = objects_done,
                total = objects_total,
                rows = rows_written
            )
            .to_string(),
            WizardRunPhase::Finished {
                objects_done,
                rows_written,
                errors,
                ..
            } => t!(
                "transfer.export_wizard.status_done",
                objects = objects_done,
                rows = rows_written,
                errors = errors
            )
            .to_string(),
            WizardRunPhase::Cancelled => t!("transfer.dump_sql.status.cancelled").to_string(),
            WizardRunPhase::Failed(err) => err.clone(),
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(truncated(
                        "ew-conn-name",
                        format!("Connection: {}", self.connection_name),
                    ))
                    .child(truncated(
                        "ew-fmt-id",
                        format!("Format: {}", self.selected_format_id()),
                    )),
            )
            .when(
                matches!(self.phase, WizardRunPhase::ConfirmOverwrite(_)),
                |el| {
                    el.child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(p.icon_orange)
                            .child(div().text_color(p.icon_orange).child(status_line.clone()))
                            .child(
                                h_flex()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        Button::new("ew-overwrite-cancel")
                                            .small()
                                            .label(
                                                t!("transfer.export_result.cancel_btn").to_string(),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.phase = WizardRunPhase::Idle;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("ew-overwrite-confirm")
                                            .small()
                                            .danger()
                                            .label(
                                                t!("transfer.export_result.overwrite_confirm")
                                                    .to_string(),
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_overwrite(window, cx);
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when(
                !matches!(self.phase, WizardRunPhase::ConfirmOverwrite(_)),
                |el| el.child(div().text_color(p.label).child(status_line)),
            )
            .child(Progress::new("ew-progress").value(pct))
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
                                truncated(("ew-log-line", ix), line.clone())
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                            })),
                    ),
            )
    }
}

impl Render for ExportWizardDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let busy = self.is_busy();
        let can_next = match self.step {
            ExportStep::Format => self.unavailable_format_id(cx).is_none(),
            ExportStep::SavingPath => self.objects.iter().any(|o| o.selected),
            ExportStep::Columns => self
                .objects
                .iter()
                .filter(|o| o.selected && o.kind != ExportObjectKind::SavedQuery)
                .all(|o| o.all_fields || !o.selected_columns.is_empty()),
            ExportStep::Options => true,
            ExportStep::Execute => false,
        };
        let finished_outputs = match &self.phase {
            WizardRunPhase::Finished { outputs, .. } => outputs.clone(),
            _ => Vec::new(),
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(self.render_step_nav(cx))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .h(clamped_body_height(
                        tokens::transfer::EXPORT_WIZARD_BODY_HEIGHT,
                        window,
                    ))
                    .overflow_y_scrollbar()
                    .pr_1()
                    .child(match self.step {
                        ExportStep::Format => self.render_step1_format(cx).into_any_element(),
                        ExportStep::SavingPath => {
                            self.render_step2_saving_path(cx).into_any_element()
                        }
                        ExportStep::Columns => self.render_step3_columns(cx).into_any_element(),
                        ExportStep::Options => self.render_step4_options(cx).into_any_element(),
                        ExportStep::Execute => self.render_step5_execute(cx).into_any_element(),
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
                                Button::new("ew-save-profile")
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
                                    Button::new("ew-load-profile")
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
                                    truncated("ew-profile-note", note.clone())
                                        .text_color(p.label_secondary),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .when(self.step != ExportStep::Format, |el| {
                                el.child(
                                    Button::new("ew-back")
                                        .small()
                                        .disabled(busy)
                                        .label(t!("transfer.wizard.back").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.go_back(cx);
                                        })),
                                )
                            })
                            .when(self.step != ExportStep::Execute, |el| {
                                el.child(
                                    Button::new("ew-next")
                                        .small()
                                        .primary()
                                        .disabled(!can_next || busy)
                                        .label(t!("transfer.wizard.next").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.go_next(cx);
                                        })),
                                )
                            })
                            .when(self.step == ExportStep::Execute && !busy, |el| {
                                let disabled = self.objects.iter().all(|o| !o.selected)
                                    || self.unavailable_format_id(cx).is_some();
                                el.child(
                                    Button::new("ew-start")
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
                                let paused = self.pause_ctrl.is_paused();
                                el.child(
                                    Button::new("ew-pause")
                                        .small()
                                        .label(if paused {
                                            t!("transfer.wizard.resume").to_string()
                                        } else {
                                            t!("transfer.wizard.pause").to_string()
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_pause(cx);
                                        })),
                                )
                                .child(
                                    Button::new("ew-stop")
                                        .small()
                                        .danger()
                                        .label(t!("transfer.run_sql.stop").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop(cx);
                                        })),
                                )
                            })
                            .when_some(finished_outputs.first().cloned(), |el, path| {
                                el.child(
                                    Button::new("ew-reveal")
                                        .small()
                                        .label(t!("transfer.export_result.reveal_file").to_string())
                                        .on_click(move |_, _, cx| {
                                            cx.reveal_path(&path);
                                        }),
                                )
                            })
                            .child(
                                Button::new("ew-close")
                                    .small()
                                    .disabled(busy)
                                    .label(t!("transfer.run_sql.close").to_string())
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            ),
                    ),
            )
    }
}
