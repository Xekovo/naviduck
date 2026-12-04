//! Shared UI helpers bridging `FormatRegistry` (`TransferFormat`) with pure `pipeline` traits,
//! viewport clamping for narrow windows, and static localized labels (`F-IO-001` .. `F-IO-004`).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, Pixels, SharedString, Window};
use naviduck_app_state::registry::{FormatRegistry, StreamExporter, TransferFormat};
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    BinaryEncoding, CancelFlag, DateOrder, ExportColumn, ExportValue, FormatOptions, ImportMode,
    TransferError, TransferStats,
};
use naviduck_session::sessions::Sessions;
use naviduck_ui::tokens::{self, Pt};
use rust_i18n::t;

use crate::pipeline::{PipelineExporter, PipelineImportSource};

pub(crate) struct StreamExporterBridge {
    pub inner: Box<dyn StreamExporter>,
}

impl PipelineExporter for StreamExporterBridge {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        self.inner.begin_object(name, columns)
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        self.inner.write_rows(rows)
    }

    fn end_object(&mut self) -> Result<(), TransferError> {
        self.inner.end_object()
    }

    fn finish(self: Box<Self>) -> Result<TransferStats, TransferError> {
        self.inner.finish()
    }
}

pub(crate) struct FormatImportBridge {
    pub format: Arc<dyn TransferFormat>,
    pub path: PathBuf,
    pub source_id: String,
    pub options: FormatOptions,
    pub encoding_label: String,
}

impl PipelineImportSource for FormatImportBridge {
    fn stream_rows(
        &mut self,
        chunk_size: usize,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
    ) -> Result<u64, TransferError> {
        self.format.stream_import_source(
            &self.path,
            &self.source_id,
            &self.options,
            &self.encoding_label,
            chunk_size,
            cancel,
            on_chunk,
        )
    }
}

#[derive(Clone)]
pub(crate) struct WizardFormatItem {
    pub id: SharedString,
    pub extension: String,
    pub format: Arc<dyn TransferFormat>,
}

pub(crate) fn list_wizard_formats(
    cx: &App,
    for_import: bool,
    has_dialect: bool,
) -> Vec<WizardFormatItem> {
    let mut out = Vec::new();
    for (_, _, entry) in cx.global::<FormatRegistry>().iter() {
        let fmt = entry.format().clone();
        let caps = fmt.meta().capabilities;
        let ok = if for_import {
            caps.import
        } else {
            caps.export && (!caps.requires_dialect || has_dialect)
        };
        if ok {
            let ext = fmt
                .meta()
                .extensions
                .first()
                .cloned()
                .unwrap_or_else(|| "txt".into());
            out.push(WizardFormatItem {
                id: fmt.meta().id.clone().into(),
                extension: ext,
                format: fmt,
            });
        }
    }
    out
}

pub(crate) fn resolve_wizard_scope(explicit: Option<Scope>, cx: &App) -> Option<Scope> {
    let mut scope = explicit.or_else(|| {
        let sel = Workspace::global(cx).read(cx).selection();
        sel.scope().or_else(|| {
            sel.connection_id()
                .map(|cid| Scope::new(cid.clone(), String::new(), None))
        })
    })?;
    if scope.database.is_empty()
        && let Some(conn) = ConnectionStore::global(cx).read(cx).get(&scope.connection)
        && let Some(db) = conn.general.database.clone()
    {
        scope.database = db;
    }
    if scope.schema.is_none()
        && let Some(dialect) = Sessions::global(cx).read(cx).dialect(&scope.connection)
        && dialect.features().has_schemas
    {
        scope.schema = dialect.default_schema().map(ToOwned::to_owned);
    }
    Some(scope)
}

/// Clamps ideal wizard dialog width safely inside `window.viewport_size()` so narrow
/// windows (e.g. 800 × 500) never overflow onto the dialog backdrop.
pub(crate) fn clamped_width(ideal: Pt, window: &Window) -> Pixels {
    let rem = window.rem_size();
    let max_w = window.viewport_size().width - tokens::transfer::WIZARD_MARGIN.to_pixels(rem);
    ideal
        .to_pixels(rem)
        .min(max_w.max(tokens::form::FIELD_WIDTH.to_pixels(rem)))
}

/// Clamps scrollable body container height cleanly inside the current viewport height so the
/// dialog's header, step strip, and footer remain visible even at the minimum `800 × 500` size.
pub(crate) fn clamped_body_height(ideal_body: Pt, window: &Window) -> Pixels {
    let rem = window.rem_size();
    let chrome = tokens::transfer::FOOTER_HEIGHT.to_pixels(rem) * 4.
        + tokens::transfer::WIZARD_MARGIN.to_pixels(rem) * 3.;
    let max_body = (window.viewport_size().height - chrome)
        .max(tokens::transfer::PREVIEW_HEIGHT.to_pixels(rem));
    ideal_body.to_pixels(rem).min(max_body)
}

pub(crate) fn default_export_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| {
            let desktop = home.join("Desktop");
            if desktop.is_dir() { desktop } else { home }
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn date_order_label(order: DateOrder) -> &'static str {
    match order {
        DateOrder::Mdy => "MDY",
        DateOrder::Dmy => "DMY",
        DateOrder::Ymd => "YMD",
        DateOrder::Ydm => "YDM",
        DateOrder::Dym => "DYM",
        DateOrder::Myd => "MYD",
    }
}

pub(crate) fn binary_encoding_label(enc: BinaryEncoding) -> SharedString {
    match enc {
        BinaryEncoding::HexPrefix => t!("transfer.wizard.bin_hex").to_string().into(),
        BinaryEncoding::Base64 => t!("transfer.wizard.bin_base64").to_string().into(),
        BinaryEncoding::None => t!("transfer.wizard.bin_none").to_string().into(),
    }
}

pub(crate) fn import_mode_label(mode: ImportMode) -> SharedString {
    match mode {
        ImportMode::Append => t!("transfer.wizard.mode_append").to_string().into(),
        ImportMode::Update => t!("transfer.wizard.mode_update").to_string().into(),
        ImportMode::AppendOrUpdate => t!("transfer.wizard.mode_append_update").to_string().into(),
        ImportMode::AppendWithoutUpdate => t!("transfer.wizard.mode_append_no_update")
            .to_string()
            .into(),
        ImportMode::Delete => t!("transfer.wizard.mode_delete").to_string().into(),
        ImportMode::Copy => t!("transfer.wizard.mode_copy").to_string().into(),
    }
}

pub(crate) fn import_mode_desc(mode: ImportMode) -> SharedString {
    match mode {
        ImportMode::Append => t!("transfer.wizard.mode_append_desc").to_string().into(),
        ImportMode::Update => t!("transfer.wizard.mode_update_desc").to_string().into(),
        ImportMode::AppendOrUpdate => t!("transfer.wizard.mode_append_update_desc")
            .to_string()
            .into(),
        ImportMode::AppendWithoutUpdate => t!("transfer.wizard.mode_append_no_update_desc")
            .to_string()
            .into(),
        ImportMode::Delete => t!("transfer.wizard.mode_delete_desc").to_string().into(),
        ImportMode::Copy => t!("transfer.wizard.mode_copy_desc").to_string().into(),
    }
}
