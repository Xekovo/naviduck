//! Editor tabs popped out into windows of their own (20-objects.md §5). Closing such a window
//! puts the editor back into the main window, so open sessions and pending edits survive.

use std::sync::Arc;

use gpui_kit::component::dock::{BasePanelView, PanelHandle};
use gpui_kit::component::{TitleBar, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, WeakEntity, Window, div,
};
use naviduck_ui::palette;

use crate::main_window::MainWindow;
use crate::state::AppState;

struct PoppedOut {
    panel: Arc<dyn BasePanelView>,
}

impl Render for PoppedOut {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = PanelHandle::of(&self.panel).map(|h| h.title(window, cx));
        let menu = naviduck_ui::tabs::active_menu(cx);
        let presentation = menu.surface == naviduck_ui::tabs::MenuSurface::ModelWorkspace
            && menu.model.presentation
            && naviduck_ui::tabs::active(cx) == Some(self.panel.panel_id(cx));
        v_flex()
            .size_full()
            .bg(palette(cx).window_bg)
            .on_action(|a: &naviduck_app_state::actions::RunSqlFile, window, cx| {
                naviduck_transfer::open_run_sql_dialog(a.scope.clone(), a.path.clone(), window, cx);
            })
            .on_action(
                |a: &naviduck_app_state::actions::ExportResultSet, window, cx| {
                    naviduck_transfer::open_export_result_dialog(a.clone(), window, cx);
                },
            )
            .on_action(
                |a: &naviduck_app_state::actions::OpenExportWizard, window, cx| {
                    naviduck_transfer::open_export_wizard(a.clone(), window, cx);
                },
            )
            .on_action(
                |a: &naviduck_app_state::actions::OpenImportWizard, window, cx| {
                    naviduck_transfer::open_import_wizard(a.clone(), window, cx);
                },
            )
            .on_action(|a: &naviduck_app_state::actions::OpenDataTransfer, _, cx| {
                cx.stop_propagation();
                naviduck_transfer::open_data_transfer_window(a.clone(), cx);
            })
            .on_action(
                |a: &naviduck_app_state::actions::OpenDataDictionary, _, cx| {
                    cx.stop_propagation();
                    naviduck_transfer::open_data_dictionary_window(a.clone(), cx);
                },
            )
            .on_action(|a: &naviduck_app_state::actions::OpenDataSync, _, cx| {
                cx.stop_propagation();
                naviduck_transfer::open_data_sync_window(a.clone(), cx);
            })
            .on_action(
                |a: &naviduck_app_state::actions::OpenStructureSync, _, cx| {
                    cx.stop_propagation();
                    naviduck_transfer::open_structure_sync_window(a.clone(), cx);
                },
            )
            .on_action(|a: &naviduck_app_state::actions::OpenBackupWindow, _, cx| {
                cx.stop_propagation();
                naviduck_automation::open_backup_window(a.clone(), cx);
            })
            .on_action(
                |a: &naviduck_app_state::actions::OpenRestoreWindow, _, cx| {
                    cx.stop_propagation();
                    naviduck_automation::open_restore_window(a.clone(), cx);
                },
            )
            .on_action(
                |a: &naviduck_app_state::actions::OpenExtractSqlDialog, _, cx| {
                    cx.stop_propagation();
                    naviduck_automation::open_extract_sql_dialog(a.clone(), cx);
                },
            )
            .on_action(
                |a: &naviduck_app_state::actions::OpenDataGeneration, _, cx| {
                    cx.stop_propagation();
                    naviduck_automation::open_data_generation_window(a.clone(), cx);
                },
            )
            .when(!presentation, |root| {
                root.child(
                    TitleBar::new().child(div().flex_1().flex().justify_center().children(title)),
                )
            })
            .child(div().flex_1().min_h_0().child(self.panel.view()))
    }
}

/// Opens `panel` (already detached from the main dock) in a new window and returns its handle.
pub(crate) fn open(
    panel: Arc<dyn BasePanelView>,
    main: WeakEntity<MainWindow>,
    main_window: AnyWindowHandle,
    cx: &mut App,
) -> gpui_kit::Task<Option<AnyWindowHandle>> {
    let mut options = crate::main_window_options(&AppState::default(), cx);
    options.window_bounds = None;
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let back = panel.clone();
        window.on_window_should_close(cx, move |_, cx| {
            let panel = back.clone();
            let main = main.clone();
            cx.defer(move |cx| {
                let _ = main_window.update(cx, |_, window, cx| {
                    let _ = main.update(cx, |this, cx| this.restore_tab(panel, window, cx));
                });
            });
            true
        });
        cx.new(|_| PoppedOut { panel })
    });
    cx.spawn(async move |_| opening.await.ok().map(|(handle, _)| handle))
}
