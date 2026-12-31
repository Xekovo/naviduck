//! Pure streaming import/export pipelines and column mapping logic (`F-IO-001`, `F-IO-002`).
//!
//! Zero GPUI or `naviduck-app-state` dependencies. The UI layer supplies concrete
//! [`PipelineExporter`] and [`PipelineImportSource`] adapters over `FormatRegistry`.

use std::path::Path;
use std::sync::Arc;

use naviduck_model::transfer::{
    CancelFlag, ExportColumn, ExportValue, TransferError, TransferStats,
};

pub mod data_sync;
pub mod deploy;
pub mod dictionary;
pub mod export;
pub mod import;
pub mod mapping;
pub mod recordset;
pub mod row_writer;
pub mod structure_sync;
pub mod transfer;
pub mod type_map_ddl;
pub mod value_cmp;

/// Streaming file output abstraction used by [`export::run_export_wizard`].
pub trait PipelineExporter: Send {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError>;
    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError>;
    fn end_object(&mut self) -> Result<(), TransferError> {
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<TransferStats, TransferError>;
}

/// Factory opening a [`PipelineExporter`] targeting `path`.
pub type ExporterOpener =
    Arc<dyn Fn(&Path) -> Result<Box<dyn PipelineExporter>, TransferError> + Send + Sync>;

/// Streaming row reader abstraction used by [`import::run_import_wizard`].
pub trait PipelineImportSource: Send {
    #[allow(clippy::type_complexity)]
    fn stream_rows(
        &mut self,
        chunk_size: usize,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
    ) -> Result<u64, TransferError>;
}
