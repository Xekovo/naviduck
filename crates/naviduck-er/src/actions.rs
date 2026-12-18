//! Actions and global workspace notifications for `naviduck-er`.

use gpui_kit::{App, Global};

gpui_kit::actions!(
    er,
    [
        SaveWorkspace,
        SaveWorkspaceAs,
        SaveWorkspaceAsExternal,
        NewModelItem,
        NewDiagramItem,
        NewDictionaryItem,
        RenameWorkspaceItem,
        DeleteWorkspaceItem,
        ToggleProperties,
        ToggleGrid,
        TogglePageBorders,
        ToggleSnapGrid,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        AutoLayout,
        AutoLayoutOptionsDialog,
    ]
);

/// Global signal bumped whenever internal `.nmodel` files change on disk so open
/// [`crate::list::ModelListPanel`] instances reload.
#[derive(Clone, Copy, Default)]
pub struct ModelListRevision(pub u64);

impl Global for ModelListRevision {}

pub fn notify_model_list_changed(cx: &mut App) {
    let next = cx
        .try_global::<ModelListRevision>()
        .map(|r| r.0.wrapping_add(1))
        .unwrap_or(1);
    cx.set_global(ModelListRevision(next));
}
