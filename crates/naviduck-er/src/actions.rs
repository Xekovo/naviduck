//! Actions and global workspace notifications for `naviduck-er`.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, Global, Window};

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
        ExportDiagramPng,
        ExportDiagramSvg,
        ExportDiagramJpg,
        ExportDiagramPdf,
        ToggleDiagramPresentation,
        PrintDiagram,
    ]
);

/// Platform print callback registered by the app shell (macOS `NSPrintOperation` on a temporary PDF).
/// The handler receives the temporary PDF path and must remove the file once printing finishes,
/// cancels, or fails.
pub type PrintPdfFn = Arc<dyn Fn(PathBuf, &mut Window, &mut App) -> Result<(), String>>;

#[derive(Clone)]
pub struct DiagramPrintHook(pub PrintPdfFn);

impl Global for DiagramPrintHook {}

pub fn register_diagram_print_hook(hook: PrintPdfFn, cx: &mut App) {
    cx.set_global(DiagramPrintHook(hook));
}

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
