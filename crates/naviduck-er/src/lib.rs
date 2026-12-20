//! Model workspace, conceptual/logical/physical model editors, and ER diagram editor (70-models-er.md).

// The Action derive macro emits `gpui::` paths
extern crate gpui_kit as gpui;

rust_i18n::i18n!("locales", fallback = "en");

pub mod actions;
pub mod convert;
pub mod diagram_editor;
pub mod dialogs;
pub mod dictionary;
pub mod document;
pub mod forward;
pub mod list;
pub mod model_editor;
pub mod recovery;
pub mod reverse;
pub mod sync;
pub mod workspace;
pub mod workspace_store;

pub use convert::open_convert_model_dialog;
pub use forward::open_export_model_sql_dialog;
pub use reverse::open_reverse_database_dialog;
pub use sync::{SyncMode, open_sync_compare_dialog};

use std::sync::Arc;

use gpui_kit::App;
use naviduck_session::DriverRegistry;
use naviduck_sql::dialect::Dialect;

pub use diagram_editor::DiagramEditorView;
pub use diagram_editor::palette::PlacementTool;
pub use dialogs::NewModelDialog;
pub use dictionary::DictionaryEditorView;
pub use list::{MODEL_LIST_PANEL, ModelListPanel, OpenWorkspaceFile};
pub use model_editor::ModelEditorView;
pub use recovery::{check as check_recovery, flush_on_quit};
pub use workspace::{
    MODEL_WORKSPACE_PANEL, ModelWorkspacePanel, OverviewViewMode, WorkspaceCategory,
    WorkspaceItemRef,
};
pub use workspace_store::WorkspaceStore;

pub fn init(cx: &mut App) {
    list::init(cx);
    workspace::init(cx);
    recovery::init(cx);
}

pub fn dialect_for_driver(cx: &App, driver_id: &str) -> Option<Arc<dyn Dialect>> {
    DriverRegistry::dialect(cx, driver_id)
}

#[cfg(test)]
mod tests {
    #[test]
    fn locale_loads_and_document_module_links() {
        rust_i18n::set_locale("zh-CN");
        assert_eq!(rust_i18n::t!("er.list.tab_title"), "模型");
        rust_i18n::set_locale("en");
        assert_eq!(rust_i18n::t!("er.list.tab_title"), "Models");
    }
}
