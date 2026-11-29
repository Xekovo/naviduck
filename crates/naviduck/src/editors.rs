//! Picks the editor that opens an object in the object pane (the shell only composes feature panels).

use std::sync::Arc;

use gpui_kit::component::dock::{BasePanelView, panel_handle};
use gpui_kit::{App, Window};
use naviduck_designer::ObjectDesigner;
use naviduck_grid::TableViewer;
use naviduck_model::object::{ObjectKind, ObjectRef};
use naviduck_query::QueryEditor;

pub(crate) fn dialect(connection: &str, cx: &App) -> Option<Arc<dyn naviduck_sql::Dialect>> {
    naviduck_session::sessions::Sessions::global(cx)
        .read(cx)
        .dialect(connection)
        .or_else(|| {
            let store = naviduck_app_state::store::ConnectionStore::global(cx).read(cx);
            let connection = store.get(connection)?;
            naviduck_session::DriverRegistry::dialect(cx, &connection.driver)
        })
}

pub fn open(object: ObjectRef, window: &mut Window, cx: &mut App) -> Arc<dyn BasePanelView> {
    match object.kind {
        ObjectKind::Table => panel_handle(TableViewer::new(object, window, cx)),
        ObjectKind::Query => panel_handle(QueryEditor::open_saved(object, window, cx)),
        kind => {
            let designs =
                dialect(&object.scope.connection, cx).is_some_and(|d| d.designs_object(kind));
            if designs {
                panel_handle(ObjectDesigner::open(object, window, cx))
            } else {
                panel_handle(naviduck_navigator::DdlPanel::new(object, window, cx))
            }
        }
    }
}
