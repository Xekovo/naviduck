//! Three-column ER diagram editor (`ModelWorkspaceDiagramDesignViewController`, 70-models-er.md §6):
//! 163pt left Objects pane + search, center 66pt toolbar + `DiagramView` canvas + inline editing,
//! and 289pt right column with property inspector + 244pt `DiagramOverview` minimap.

pub mod actions;
pub mod export;
pub mod palette;
pub mod properties;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use base64::Engine as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use naviduck_schema::table_design::{
    DesignColumn, EntryKind, TableDesign, column_properties, parse_entry, split_field_list,
};
use naviduck_session::DriverRegistry;
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::diagram::scene::{RasterFormat, Rgba};
use naviduck_ui::diagram::{
    ConnectorCap, DiagramCard, DiagramCardRow, DiagramConnector, DiagramGroup, DiagramImage,
    DiagramItem, DiagramLayer, DiagramNote, DiagramOverview, DiagramShape, DiagramView,
    DiagramViewEvent,
};
use naviduck_ui::skin::truncated;
use naviduck_ui::tokens::connection_color;
use naviduck_ui::{palette as ui_palette, tokens};
use naviduck_util::diagram::{
    Align, AutoLayoutOptions, Axis, ConnectorStyle, Point, Rect, snap_point_to_grid,
};
use rust_i18n::t;
use uuid::Uuid;

use crate::actions::{
    AutoLayout, AutoLayoutOptionsDialog, ExportDiagramJpg, ExportDiagramPdf, ExportDiagramPng,
    ExportDiagramSvg, PrintDiagram, ResetZoom, ToggleDiagramPresentation, ToggleGrid,
    TogglePageBorders, ToggleProperties, ToggleSnapGrid, ZoomIn, ZoomOut,
};
use crate::dialogs::AutoLayoutDialog;
use crate::document::WorkspaceDoc;
use crate::document::diagram::{
    ConnectorSourceKey, DiagramConnectorDoc, DiagramDoc, DiagramItemDoc, DiagramLayerDoc,
    RasterFormatDto, SymbolStyle,
};
use crate::document::infer::parse_inline_field;
use crate::document::model::{
    Cardinality, EntityAttribute, LogicalType, Model, ModelEntity, ModelKind, ModelRelationship,
    ModelRoutineKind, ModelTable, TableRole,
};
use crate::document::search::SearchFilter;
use crate::workspace_store::{WorkspaceStore, WorkspaceStoreEvent};

use actions::{
    ClipboardPayload, CtxAlignBottom, CtxAlignCenterX, CtxAlignCenterY, CtxAlignLeft,
    CtxAlignRight, CtxAlignTop, CtxBringToFront, CtxCopy, CtxCut, CtxDeleteFromModel,
    CtxDesignObject, CtxDistributeH, CtxDistributeV, CtxGoToRefTable, CtxGroup, CtxLock, CtxPaste,
    CtxRemoveFromDiagram, CtxRerouteConnector, CtxSelectAllLayers, CtxSelectAllRelationships,
    CtxSelectConnected, CtxSendToBack, CtxSizeToFit, CtxUngroup, CtxUnlock, align_selected,
    apply_auto_layout, bring_to_front, build_canvas_context_menu, copy_selection,
    distribute_selected, find_diagram_connector_endpoints, group_selected,
    model_object_ref_for_item, paste_clipboard, reroute_connectors, select_all_layers,
    select_all_relationships, select_connected, send_to_back, set_locked_selected,
    size_to_fit_selected, ungroup_selected,
};
use export::{DiagramExportFormat, print_diagram, prompt_and_export_diagram};
use palette::{PlacementTool, SelectTableRoleTool, render_shape_palette, render_toolbar};
use properties::{PropertyControls, render_property_inspector};

const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const CLIPBOARD_PREFIX: &str = "NAVIDUCK_ER_CLIPBOARD_V1:";

#[derive(Clone, Debug)]
enum InlineTarget {
    CardTitle { item_id: u64 },
    CardRow { item_id: u64, row_ix: Option<usize> },
    Note { item_id: u64 },
    Layer { layer_id: u64 },
}

#[derive(Clone, Debug)]
struct InlineEditState {
    target: InlineTarget,
    world_rect: Rect,
}

pub struct DiagramEditorView {
    pub store: Entity<WorkspaceStore>,
    pub diagram_id: Uuid,
    pub show_properties: bool,
    pub diagram_view: Entity<DiagramView>,
    pub overview: Entity<DiagramOverview>,
    active_tool: PlacementTool,
    show_shapes_palette: bool,
    pending_rel_from: Option<(u64, Uuid)>,
    objects_search_input: Entity<InputState>,
    objects_search: SearchFilter,
    props: PropertyControls,
    inline_edit: Option<InlineEditState>,
    inline_input: Entity<InputState>,
    clipboard: Option<ClipboardPayload>,
    error_banner: Option<String>,
    last_context_world: Point,
    context_target: Option<u64>,
    auto_layout_opts: AutoLayoutOptions,
    pub presentation_mode: bool,
    focus_handle: FocusHandle,
    _subs: Vec<Subscription>,
}

impl Focusable for DiagramEditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DiagramEditorView {
    pub fn new(
        store: Entity<WorkspaceStore>,
        diagram_id: Uuid,
        show_properties: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let diagram_view = cx.new(DiagramView::new);
        let overview = cx.new(|cx| DiagramOverview::new(diagram_view.clone(), window, cx));
        let objects_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("er.workspace.search_placeholder").to_string())
        });
        let inline_input = cx.new(|cx| InputState::new(window, cx));
        let focus_handle = cx.focus_handle();

        let mut subs = Vec::new();
        let props = PropertyControls::new(
            window,
            cx,
            |this: &mut Self, value, _, cx| this.on_prop_text_changed(value, cx),
            |this: &mut Self, value, _, cx| this.on_prop_url_changed(value, cx),
            &mut subs,
        );

        subs.push(cx.subscribe_in(
            &objects_search_input,
            window,
            |this, state, event, _, cx| {
                if let InputEvent::Change = event {
                    this.objects_search.query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));

        subs.push(cx.subscribe_in(
            &inline_input,
            window,
            |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    this.commit_inline_edit(window, cx);
                }
                InputEvent::Blur => {
                    this.commit_inline_edit(window, cx);
                }
                _ => {}
            },
        ));

        subs.push(
            cx.subscribe_in(&store, window, |this, _, event, window, cx| {
                if let WorkspaceStoreEvent::Changed = event {
                    this.sync_to_canvas(window, cx);
                }
            }),
        );

        subs.push(cx.subscribe_in(
            &diagram_view,
            window,
            |this, _, event: &DiagramViewEvent, window, cx| {
                this.handle_canvas_event(event, window, cx);
            },
        ));

        let mut view = Self {
            store,
            diagram_id,
            show_properties,
            diagram_view,
            overview,
            active_tool: PlacementTool::Select,
            show_shapes_palette: false,
            pending_rel_from: None,
            objects_search_input,
            objects_search: SearchFilter::default(),
            props,
            inline_edit: None,
            inline_input,
            clipboard: None,
            error_banner: None,
            last_context_world: Point::new(40.0, 40.0),
            context_target: None,
            auto_layout_opts: AutoLayoutOptions::default(),
            presentation_mode: false,
            focus_handle,
            _subs: subs,
        };
        view.sync_to_canvas(window, cx);
        view
    }

    pub fn set_show_properties(&mut self, show: bool, cx: &mut Context<Self>) {
        if self.show_properties != show {
            self.show_properties = show;
            cx.notify();
        }
    }

    pub fn set_presentation_mode(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.presentation_mode != active {
            self.presentation_mode = active;
            self.show_shapes_palette = false;
            let store = self.store.clone();
            cx.defer(move |cx| {
                store.update(cx, |st, cx| st.notify_presentation_changed(cx));
            });
            cx.notify();
        }
    }

    pub fn toggle_presentation(&mut self, cx: &mut Context<Self>) {
        let next = !self.presentation_mode;
        self.set_presentation_mode(next, cx);
    }

    pub fn export_format(
        &mut self,
        format: DiagramExportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, paper_size)) = self
            .store
            .read(cx)
            .doc
            .diagram(self.diagram_id)
            .map(|d| (d.name.clone(), d.paper.dimensions_pt()))
        else {
            return;
        };
        prompt_and_export_diagram(
            &name,
            self.diagram_view.clone(),
            paper_size,
            format,
            window,
            cx,
        );
    }

    pub fn trigger_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paper_size) = self
            .store
            .read(cx)
            .doc
            .diagram(self.diagram_id)
            .map(|d| d.paper.dimensions_pt())
        else {
            return;
        };
        print_diagram(&self.diagram_view, paper_size, window, cx);
    }

    pub fn locate_object(&mut self, object_id: Uuid, cx: &mut Context<Self>) {
        let item_id = {
            let store = self.store.read(cx);
            store.doc.diagram(self.diagram_id).and_then(|d| {
                d.items
                    .iter()
                    .find(|i| i.referenced_object_id() == Some(object_id))
                    .map(DiagramItemDoc::id)
            })
        };
        if let Some(id) = item_id {
            self.diagram_view.update(cx, |v, cx| v.focus_item(id, cx));
            cx.notify();
        }
    }

    pub fn toggle_grid(&mut self, cx: &mut Context<Self>) {
        self.mutate_diagram(
            |d| {
                d.show_grid = !d.show_grid;
                true
            },
            cx,
        );
    }

    pub fn toggle_page_borders(&mut self, cx: &mut Context<Self>) {
        self.mutate_diagram(
            |d| {
                d.show_page_borders = !d.show_page_borders;
                true
            },
            cx,
        );
    }

    pub fn toggle_snap_grid(&mut self, cx: &mut Context<Self>) {
        self.mutate_diagram(
            |d| {
                d.snap_to_grid = !d.snap_to_grid;
                true
            },
            cx,
        );
    }

    pub fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.diagram_view.update(cx, |v, cx| v.zoom_by(1.2, cx));
    }

    pub fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.diagram_view
            .update(cx, |v, cx| v.zoom_by(1.0 / 1.2, cx));
    }

    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.diagram_view.update(cx, |v, cx| v.reset_zoom(cx));
    }

    pub fn run_auto_layout_now(&mut self, cx: &mut Context<Self>) {
        let opts = self.auto_layout_opts;
        let diagram_id = self.diagram_id;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| apply_auto_layout(doc, diagram_id, &opts));
        });
    }

    pub fn open_auto_layout_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        AutoLayoutDialog::open(
            self.auto_layout_opts,
            move |opts, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.auto_layout_opts = opts;
                    this.run_auto_layout_now(cx);
                });
            },
            window,
            cx,
        );
    }

    pub fn select_tool(
        &mut self,
        tool: PlacementTool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tool == PlacementTool::Image {
            self.active_tool = PlacementTool::Select;
            self.show_shapes_palette = false;
            self.prompt_and_insert_image(window, cx);
            return;
        }
        self.active_tool = tool;
        self.pending_rel_from = None;
        if !matches!(tool, PlacementTool::Shape(_)) {
            self.show_shapes_palette = false;
        }
        self.diagram_view.update(cx, |v, cx| {
            v.tool = tool.diagram_tool();
            v.placement_active = tool.is_placement();
            cx.notify();
        });
        cx.notify();
    }

    fn prompt_and_insert_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("er.diagram.add_image").to_string().into()),
        });
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
                && let Ok(bytes) = std::fs::read(&path)
            {
                let _ = cx.update(|window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let _ = this.insert_image_bytes(&bytes, None, window, cx);
                    });
                });
            }
        })
        .detach();
    }

    pub fn insert_image_bytes(
        &mut self,
        bytes: &[u8],
        origin: Option<Point>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if bytes.len() > MAX_IMAGE_BYTES {
            let msg = t!("er.diagram.image_too_large").to_string();
            self.error_banner = Some(msg.clone());
            cx.notify();
            return Err(msg);
        }
        let Some(format) = detect_raster_format(bytes) else {
            let msg = t!("er.diagram.image_invalid").to_string();
            self.error_banner = Some(msg.clone());
            cx.notify();
            return Err(msg);
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        let pos = origin.unwrap_or_else(|| Point::new(80.0, 80.0));
        let diagram_id = self.diagram_id;
        let mut inserted_id = None;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let Some(d) = doc.diagram_mut(diagram_id) else {
                    return false;
                };
                let id = d.alloc_id();
                d.items.push(DiagramItemDoc::Image {
                    id,
                    rect: Rect::new(pos.x, pos.y, 160.0, 120.0),
                    format,
                    data_base64: encoded,
                    opacity: 1.0,
                    url: None,
                    constrain_proportions: true,
                    locked: false,
                    z_index: 0,
                });
                inserted_id = Some(id);
                true
            });
        });
        if let Some(id) = inserted_id {
            self.error_banner = None;
            self.diagram_view.update(cx, |v, cx| {
                v.selected = vec![id];
                cx.emit(DiagramViewEvent::SelectionChanged(vec![id]));
                cx.notify();
            });
        }
        Ok(())
    }

    fn mutate_diagram(
        &mut self,
        f: impl FnOnce(&mut DiagramDoc) -> bool + 'static,
        cx: &mut Context<Self>,
    ) {
        let diagram_id = self.diagram_id;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let Some(d) = doc.diagram_mut(diagram_id) else {
                    return false;
                };
                f(d)
            });
        });
    }

    fn dialect_for_model(model: &Model, cx: &App) -> Option<Arc<dyn Dialect>> {
        dialect_for_model(model, cx)
    }

    fn default_model_id(&self, cx: &App) -> Option<Uuid> {
        let doc = &self.store.read(cx).doc;
        doc.diagram(self.diagram_id)
            .and_then(|d| d.default_model_id)
            .or_else(|| doc.models.first().map(|m| m.id))
    }

    fn sync_to_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = ui_palette(cx);
        let (
            items,
            connectors,
            groups,
            paper,
            pages_x,
            pages_y,
            show_grid,
            show_page_borders,
            snap_to_grid_flag,
            monochrome,
            revision,
        ) = {
            let store = self.store.read(cx);
            let Some(diagram) = store.doc.diagram(self.diagram_id) else {
                return;
            };
            let built = build_canvas_scene(&store.doc, diagram, &p, cx);
            (
                built.items,
                built.connectors,
                built.groups,
                diagram.paper,
                diagram.pages_x,
                diagram.pages_y,
                diagram.show_grid,
                diagram.show_page_borders,
                diagram.snap_to_grid,
                diagram.monochrome,
                store.revision,
            )
        };

        let selected_snapshot = self.diagram_view.update(cx, |view, cx| {
            view.items = items;
            view.connectors = connectors;
            view.groups = groups;
            view.paper = paper;
            view.pages_x = pages_x;
            view.pages_y = pages_y;
            view.show_grid = show_grid;
            view.show_page_borders = show_page_borders;
            view.snap_to_grid = snap_to_grid_flag;
            view.monochrome = monochrome;
            view.selected.retain(|id| {
                view.items.iter().any(|i| i.id() == *id)
                    || view.connectors.iter().any(|c| c.id == *id)
            });
            let sel = view.selected.clone();
            cx.notify();
            sel
        });

        let diagram_snapshot = self.store.read(cx).doc.diagram(self.diagram_id).cloned();
        if let Some(diagram) = diagram_snapshot.as_ref() {
            self.props
                .sync_for_selection(diagram, &selected_snapshot, revision, window, cx);
        }
        self.refresh_inline_overlay(cx);
        cx.notify();
    }

    fn on_prop_text_changed(&mut self, value: String, cx: &mut Context<Self>) {
        if self.props.is_suppressed() {
            return;
        }
        let sel = self.diagram_view.read(cx).selected.clone();
        if sel.len() != 1 {
            return;
        }
        let id = sel[0];
        self.mutate_diagram(
            move |d| {
                if let Some(DiagramItemDoc::Note { text, .. }) =
                    d.items.iter_mut().find(|i| i.id() == id)
                {
                    if *text == value {
                        return false;
                    }
                    *text = value;
                    return true;
                }
                if let Some(layer) = d.layers.iter_mut().find(|l| l.id == id) {
                    if layer.title == value {
                        return false;
                    }
                    layer.title = value;
                    return true;
                }
                false
            },
            cx,
        );
    }

    fn on_prop_url_changed(&mut self, value: String, cx: &mut Context<Self>) {
        if self.props.is_suppressed() {
            return;
        }
        let sel = self.diagram_view.read(cx).selected.clone();
        if sel.len() != 1 {
            return;
        }
        let id = sel[0];
        let next = (!value.trim().is_empty()).then(|| value.trim().to_string());
        self.mutate_diagram(
            move |d| {
                let Some(item) = d.items.iter_mut().find(|i| i.id() == id) else {
                    return false;
                };
                match item {
                    DiagramItemDoc::Note { url, .. } | DiagramItemDoc::Image { url, .. } => {
                        if *url == next {
                            return false;
                        }
                        *url = next;
                        true
                    }
                    _ => false,
                }
            },
            cx,
        );
    }

    fn handle_canvas_event(
        &mut self,
        event: &DiagramViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.clone() {
            DiagramViewEvent::SelectionChanged(selected) => {
                let (revision, doc) = {
                    let s = self.store.read(cx);
                    (s.revision, s.doc.clone())
                };
                if let Some(diagram) = doc.diagram(self.diagram_id) {
                    self.props
                        .sync_for_selection(diagram, &selected, revision, window, cx);
                }
                cx.notify();
            }
            DiagramViewEvent::ItemsMoved(moves) => {
                self.mutate_diagram(
                    move |d| {
                        let mut changed = false;
                        for (id, origin) in moves {
                            if let Some(item) = d.items.iter_mut().find(|i| i.id() == id) {
                                item.set_origin(origin);
                                changed = true;
                            } else if let Some(layer) = d.layers.iter_mut().find(|l| l.id == id) {
                                layer.rect.x = origin.x;
                                layer.rect.y = origin.y;
                                changed = true;
                            }
                        }
                        changed
                    },
                    cx,
                );
            }
            DiagramViewEvent::ItemResized(id, rect) => {
                self.mutate_diagram(
                    move |d| {
                        if let Some(item) = d.items.iter_mut().find(|i| i.id() == id) {
                            item.set_rect(rect);
                            return true;
                        }
                        if let Some(layer) = d.layers.iter_mut().find(|l| l.id == id) {
                            layer.rect = rect;
                            return true;
                        }
                        false
                    },
                    cx,
                );
            }
            DiagramViewEvent::ShapeLineEdited {
                id,
                points,
                from_item,
                to_item,
            } => {
                self.mutate_diagram(
                    move |d| {
                        let Some(DiagramItemDoc::Shape {
                            points: p_ref,
                            from_item: f_ref,
                            to_item: t_ref,
                            ..
                        }) = d.items.iter_mut().find(|i| i.id() == id)
                        else {
                            return false;
                        };
                        *p_ref = points;
                        *f_ref = from_item;
                        *t_ref = to_item;
                        true
                    },
                    cx,
                );
            }
            DiagramViewEvent::ConnectorWaypointsChanged { id, waypoints } => {
                self.ensure_and_update_connector(id, waypoints, cx);
            }
            DiagramViewEvent::CanvasClicked { world, shift: _ } => {
                if self.active_tool.is_placement() {
                    self.place_item_at(self.active_tool, world, window, cx);
                    self.select_tool(PlacementTool::Select, window, cx);
                } else {
                    self.pending_rel_from = None;
                }
            }
            DiagramViewEvent::ItemDoubleClicked(id) => {
                self.handle_item_double_clicked(id, window, cx);
            }
            DiagramViewEvent::CardTitleClicked(item_id) => {
                if self.active_tool == PlacementTool::Relationship {
                    self.handle_relationship_click(item_id, window, cx);
                } else {
                    self.begin_inline_title_edit(item_id, window, cx);
                }
            }
            DiagramViewEvent::CardRowClicked { item_id, .. } => {
                if self.active_tool == PlacementTool::Relationship {
                    self.handle_relationship_click(item_id, window, cx);
                }
            }
            DiagramViewEvent::CardRowDoubleClicked { item_id, row_ix } => {
                self.begin_inline_row_edit(item_id, Some(row_ix), window, cx);
            }
            DiagramViewEvent::InlineKeyPressed { item_id, key } => match key.as_str() {
                "Insert" | "Tab" => {
                    self.begin_inline_row_edit(item_id, None, window, cx);
                }
                "Enter" => {
                    let row = self
                        .diagram_view
                        .read(cx)
                        .item(item_id)
                        .and_then(|i| match i {
                            DiagramItem::Card(c) => {
                                (!c.rows.is_empty()).then_some(c.rows.len().saturating_sub(1))
                            }
                            _ => None,
                        });
                    self.begin_inline_row_edit(item_id, row, window, cx);
                }
                _ => {}
            },
            DiagramViewEvent::ContextMenu {
                target,
                world,
                position,
            } => {
                self.open_canvas_context_menu(target, world, position, window, cx);
            }
            DiagramViewEvent::DeleteRequested { with_model } => {
                if with_model {
                    self.delete_selected_from_model(window, cx);
                } else {
                    self.remove_selected_from_diagram(cx);
                }
            }
            DiagramViewEvent::CopyRequested => {
                self.copy_selected(cx);
            }
            DiagramViewEvent::CutRequested => {
                self.cut_selected(cx);
            }
            DiagramViewEvent::PasteRequested(world) => {
                self.paste_at(Some(world), cx);
            }
            DiagramViewEvent::HoverChanged(_)
            | DiagramViewEvent::ViewportChanged(_)
            | DiagramViewEvent::CardRowCheckboxClicked { .. }
            | DiagramViewEvent::RowDragConnected { .. } => {}
            DiagramViewEvent::UrlClicked(url) => {
                cx.open_url(&url);
            }
        }
    }

    fn handle_item_double_clicked(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let item = {
            let store = self.store.read(cx);
            store.doc.diagram(self.diagram_id).and_then(|d| {
                if let Some(it) = d.items.iter().find(|i| i.id() == id) {
                    return Some(EitherItemOrLayer::Item(it.clone()));
                }
                d.layers
                    .iter()
                    .find(|l| l.id == id)
                    .cloned()
                    .map(EitherItemOrLayer::Layer)
            })
        };
        match item {
            Some(EitherItemOrLayer::Item(DiagramItemDoc::Note { id, rect, text, .. })) => {
                self.open_inline_editor(
                    InlineEditState {
                        target: InlineTarget::Note { item_id: id },
                        world_rect: rect,
                    },
                    text,
                    window,
                    cx,
                );
            }
            Some(EitherItemOrLayer::Layer(layer)) => {
                let rect = Rect::new(
                    layer.rect.x + 6.0,
                    layer.rect.y + 4.0,
                    layer.rect.width - 12.0,
                    24.0,
                );
                self.open_inline_editor(
                    InlineEditState {
                        target: InlineTarget::Layer { layer_id: layer.id },
                        world_rect: rect,
                    },
                    layer.title,
                    window,
                    cx,
                );
            }
            Some(EitherItemOrLayer::Item(it)) => {
                if let Some((model_id, obj_ref)) = model_object_ref_for_item(&it) {
                    self.store.update(cx, |st, cx| {
                        st.open_object_in_model(model_id, obj_ref, cx);
                    });
                }
            }
            None => {}
        }
    }

    fn handle_relationship_click(
        &mut self,
        item_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity_ref = {
            let store = self.store.read(cx);
            store.doc.diagram(self.diagram_id).and_then(|d| {
                d.items.iter().find_map(|i| match i {
                    DiagramItemDoc::Entity {
                        id,
                        model_id,
                        entity_id,
                        ..
                    } if *id == item_id => Some((*model_id, *entity_id)),
                    _ => None,
                })
            })
        };
        let Some((model_id, entity_id)) = entity_ref else {
            return;
        };
        let Some((first_item, first_entity)) = self.pending_rel_from else {
            self.pending_rel_from = Some((item_id, entity_id));
            return;
        };
        if first_item == item_id {
            self.pending_rel_from = None;
            return;
        }
        self.pending_rel_from = None;
        let diagram_id = self.diagram_id;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let rel_name = {
                    let Some(m) = doc.model(model_id) else {
                        return false;
                    };
                    format!("rel_{}", m.relationships.len() + 1)
                };
                let rel = ModelRelationship::new(rel_name, first_entity, entity_id);
                let rel_id = rel.id;
                if let Some(m) = doc.model_mut(model_id) {
                    m.relationships.push(rel);
                }
                if let Some(d) = doc.diagram_mut(diagram_id) {
                    let cid = d.alloc_id();
                    d.connectors.push(DiagramConnectorDoc {
                        id: cid,
                        source: ConnectorSourceKey::Relationship {
                            relationship_id: rel_id,
                        },
                        style: ConnectorStyle::Orthogonal,
                        waypoints: Vec::new(),
                        start_offset: 0.0,
                        end_offset: 0.0,
                        color: None,
                        width: 1.0,
                        dashed: false,
                        show_name: true,
                        font_size: 11.0,
                        bold: false,
                        italic: false,
                        start_cap: None,
                        end_cap: None,
                        locked: false,
                    });
                }
                true
            });
        });
        self.select_tool(PlacementTool::Select, window, cx);
    }

    fn place_item_at(
        &mut self,
        tool: PlacementTool,
        world: Point,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(default_model) = self.default_model_id(cx) else {
            return;
        };
        let diagram_id = self.diagram_id;
        let mut created_id = None;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let snap = doc
                    .diagram(diagram_id)
                    .map(|d| d.snap_to_grid)
                    .unwrap_or(false);
                let origin = if snap {
                    snap_point_to_grid(world, tokens::diagram::GRID_SIZE.0)
                } else {
                    world
                };
                match tool {
                    PlacementTool::Table(role) => {
                        let name = next_table_name_in_model(doc, default_model);
                        let tbl = ModelTable::new(name, role, TableDesign::default());
                        let tbl_id = tbl.id;
                        if let Some(m) = doc.model_mut(default_model) {
                            if m.databases.is_empty() {
                                m.databases.push(crate::document::model::ModelDatabase::new(
                                    "Database", None,
                                ));
                            }
                            if let Some(sc) = m
                                .databases
                                .first_mut()
                                .and_then(|db| db.schemas.first_mut())
                            {
                                sc.tables.push(tbl);
                            }
                        }
                        if let Some(d) = doc.diagram_mut(diagram_id) {
                            let id = d.alloc_id();
                            d.items.push(DiagramItemDoc::Table {
                                id,
                                model_id: default_model,
                                table_id: tbl_id,
                                rect: Rect::new(
                                    origin.x,
                                    origin.y,
                                    tokens::diagram::NODE_WIDTH.0,
                                    110.0,
                                ),
                                color: None,
                                bold_border: false,
                                style_override: None,
                                constrain_proportions: false,
                                locked: false,
                                z_index: 0,
                            });
                            created_id = Some(id);
                            return true;
                        }
                        false
                    }
                    PlacementTool::View => {
                        let name = next_view_name_in_model(doc, default_model);
                        let def = crate::document::model::ModelDefinition::new(
                            ModelRoutineKind::View,
                            name,
                        );
                        let view_id = def.id;
                        if let Some(sc) = doc
                            .model_mut(default_model)
                            .and_then(|m| m.databases.first_mut())
                            .and_then(|db| db.schemas.first_mut())
                        {
                            sc.views.push(def);
                        }
                        if let Some(d) = doc.diagram_mut(diagram_id) {
                            let id = d.alloc_id();
                            d.items.push(DiagramItemDoc::View {
                                id,
                                model_id: default_model,
                                view_id,
                                rect: Rect::new(
                                    origin.x,
                                    origin.y,
                                    tokens::diagram::NODE_WIDTH.0,
                                    64.0,
                                ),
                                color: None,
                                bold_border: false,
                                style_override: None,
                                constrain_proportions: false,
                                locked: false,
                                z_index: 0,
                            });
                            created_id = Some(id);
                            return true;
                        }
                        false
                    }
                    PlacementTool::Function => {
                        let name = next_routine_name_in_model(doc, default_model);
                        let def = crate::document::model::ModelDefinition::new(
                            ModelRoutineKind::Function,
                            name,
                        );
                        let routine_id = def.id;
                        if let Some(sc) = doc
                            .model_mut(default_model)
                            .and_then(|m| m.databases.first_mut())
                            .and_then(|db| db.schemas.first_mut())
                        {
                            sc.routines.push(def);
                        }
                        if let Some(d) = doc.diagram_mut(diagram_id) {
                            let id = d.alloc_id();
                            d.items.push(DiagramItemDoc::Function {
                                id,
                                model_id: default_model,
                                routine_id,
                                rect: Rect::new(
                                    origin.x,
                                    origin.y,
                                    tokens::diagram::NODE_WIDTH.0,
                                    64.0,
                                ),
                                color: None,
                                bold_border: false,
                                style_override: None,
                                constrain_proportions: false,
                                locked: false,
                                z_index: 0,
                            });
                            created_id = Some(id);
                            return true;
                        }
                        false
                    }
                    PlacementTool::Entity => {
                        let name = next_entity_name_in_model(doc, default_model);
                        let ent = ModelEntity::new(name);
                        let entity_id = ent.id;
                        if let Some(m) = doc.model_mut(default_model) {
                            m.entities.push(ent);
                        }
                        if let Some(d) = doc.diagram_mut(diagram_id) {
                            let id = d.alloc_id();
                            d.items.push(DiagramItemDoc::Entity {
                                id,
                                model_id: default_model,
                                entity_id,
                                rect: Rect::new(
                                    origin.x,
                                    origin.y,
                                    tokens::diagram::NODE_WIDTH.0,
                                    88.0,
                                ),
                                color: None,
                                bold_border: false,
                                style_override: None,
                                constrain_proportions: false,
                                locked: false,
                                z_index: 0,
                            });
                            created_id = Some(id);
                            return true;
                        }
                        false
                    }
                    PlacementTool::Note | PlacementTool::Label => {
                        let is_label = tool == PlacementTool::Label;
                        if let Some(d) = doc.diagram_mut(diagram_id) {
                            let id = d.alloc_id();
                            d.items.push(DiagramItemDoc::Note {
                                id,
                                rect: Rect::new(
                                    origin.x,
                                    origin.y,
                                    150.0,
                                    if is_label { 36.0 } else { 80.0 },
                                ),
                                is_label,
                                text: if is_label {
                                    t!("er.diagram.add_label").to_string()
                                } else {
                                    t!("er.diagram.add_note").to_string()
                                },
                                url: None,
                                font_size: 12.0,
                                bold: false,
                                italic: false,
                                color: None,
                                constrain_proportions: false,
                                locked: false,
                                z_index: 0,
                            });
                            created_id = Some(id);
                            return true;
                        }
                        false
                    }
                    PlacementTool::Layer => {
                        if let Some(d) = doc.diagram_mut(diagram_id) {
                            let id = d.alloc_id();
                            let title = format!("Layer {}", d.layers.len() + 1);
                            d.layers.push(DiagramLayerDoc {
                                id,
                                rect: Rect::new(origin.x, origin.y, 320.0, 220.0),
                                title,
                                title_top: true,
                                color: None,
                                font_size: 12.0,
                                constrain_proportions: false,
                                locked: false,
                                z_index: -1,
                            });
                            created_id = Some(id);
                            return true;
                        }
                        false
                    }
                    PlacementTool::Shape(kind) => {
                        if let Some(d) = doc.diagram_mut(diagram_id) {
                            let id = d.alloc_id();
                            let sz = kind.default_size();
                            let rect = Rect::new(origin.x, origin.y, sz.width, sz.height);
                            let points = if kind.is_line_like() {
                                vec![
                                    Point::new(rect.x, rect.bottom()),
                                    Point::new(rect.right(), rect.y),
                                ]
                            } else {
                                Vec::new()
                            };
                            d.items.push(DiagramItemDoc::Shape {
                                id,
                                rect,
                                shape: kind,
                                fill_color: None,
                                stroke_color: None,
                                stroke_width: 1.0,
                                dashed: false,
                                points,
                                from_item: None,
                                to_item: None,
                                act_as_connector: kind.is_connector_default(),
                                constrain_proportions: false,
                                locked: false,
                                z_index: 0,
                            });
                            created_id = Some(id);
                            return true;
                        }
                        false
                    }
                    _ => false,
                }
            });
        });

        if let Some(id) = created_id {
            self.diagram_view.update(cx, |v, cx| {
                v.selected = vec![id];
                cx.emit(DiagramViewEvent::SelectionChanged(vec![id]));
                cx.notify();
            });
        }
    }

    fn begin_inline_title_edit(
        &mut self,
        item_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(DiagramItem::Card(card)) = self.diagram_view.read(cx).item(item_id).cloned()
        else {
            return;
        };
        let world_rect = Rect::new(
            card.rect.x + 2.0,
            card.rect.y + 1.0,
            (card.rect.width - 4.0).max(80.0),
            tokens::diagram::NODE_HEADER_HEIGHT.0 - 2.0,
        );
        self.open_inline_editor(
            InlineEditState {
                target: InlineTarget::CardTitle { item_id },
                world_rect,
            },
            card.title,
            window,
            cx,
        );
    }

    fn begin_inline_row_edit(
        &mut self,
        item_id: u64,
        row_ix: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(DiagramItem::Card(card)) = self.diagram_view.read(cx).item(item_id).cloned()
        else {
            return;
        };
        let y_index = row_ix.unwrap_or(card.rows.len()) as f32;
        let world_rect = Rect::new(
            card.rect.x + 2.0,
            card.rect.y
                + tokens::diagram::NODE_HEADER_HEIGHT.0
                + y_index * tokens::diagram::NODE_ROW_HEIGHT.0,
            (card.rect.width - 4.0).max(96.0),
            tokens::diagram::NODE_ROW_HEIGHT.0 + 4.0,
        );
        let initial = row_ix
            .and_then(|ix| card.rows.get(ix))
            .map(|r| {
                if let Some(detail) = &r.detail {
                    format!("{}{}:{}", if r.is_pk { "*" } else { "" }, r.text, detail)
                } else {
                    format!("{}{}", if r.is_pk { "*" } else { "" }, r.text)
                }
            })
            .unwrap_or_default();
        self.open_inline_editor(
            InlineEditState {
                target: InlineTarget::CardRow { item_id, row_ix },
                world_rect,
            },
            initial,
            window,
            cx,
        );
    }

    fn open_inline_editor(
        &mut self,
        state: InlineEditState,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.inline_edit = Some(state);
        self.inline_input.update(cx, |inp, cx| {
            inp.set_value(initial, window, cx);
            inp.focus(window, cx);
        });
        self.refresh_inline_overlay(cx);
        cx.notify();
    }

    fn cancel_inline_edit(&mut self, cx: &mut Context<Self>) {
        if self.inline_edit.take().is_some() {
            self.diagram_view.update(cx, |v, cx| {
                v.set_inline_overlay(None);
                cx.notify();
            });
            cx.notify();
        }
    }

    fn commit_inline_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.inline_edit.take() else {
            return;
        };
        let raw = self.inline_input.read(cx).value().to_string();
        let trimmed = raw.trim().to_string();
        self.diagram_view.update(cx, |v, cx| {
            v.set_inline_overlay(None);
            cx.notify();
        });
        if trimmed.is_empty() {
            cx.notify();
            return;
        }

        let diagram_id = self.diagram_id;
        match state.target {
            InlineTarget::CardTitle { item_id } => {
                self.store.update(cx, |st, cx| {
                    st.mutate(cx, |doc| {
                        let Some(item) = doc
                            .diagram(diagram_id)
                            .and_then(|d| d.items.iter().find(|i| i.id() == item_id))
                            .cloned()
                        else {
                            return false;
                        };
                        match item {
                            DiagramItemDoc::Table {
                                model_id, table_id, ..
                            } => {
                                if let Some(tbl) = doc
                                    .model_mut(model_id)
                                    .and_then(|m| m.find_table_mut(table_id))
                                {
                                    tbl.design.name = trimmed;
                                    return true;
                                }
                            }
                            DiagramItemDoc::View {
                                model_id, view_id, ..
                            } => {
                                if let Some(v) = doc
                                    .model_mut(model_id)
                                    .and_then(|m| m.find_view_mut(view_id))
                                {
                                    v.name = trimmed;
                                    return true;
                                }
                            }
                            DiagramItemDoc::Function {
                                model_id,
                                routine_id,
                                ..
                            } => {
                                if let Some(r) = doc
                                    .model_mut(model_id)
                                    .and_then(|m| m.find_routine_mut(routine_id))
                                {
                                    r.name = trimmed;
                                    return true;
                                }
                            }
                            DiagramItemDoc::Entity {
                                model_id,
                                entity_id,
                                ..
                            } => {
                                if let Some(e) = doc
                                    .model_mut(model_id)
                                    .and_then(|m| m.find_entity_mut(entity_id))
                                {
                                    e.name = trimmed;
                                    return true;
                                }
                            }
                            _ => {}
                        }
                        false
                    });
                });
            }
            InlineTarget::CardRow { item_id, row_ix } => {
                let model_and_item = {
                    let store = self.store.read(cx);
                    store
                        .doc
                        .diagram(diagram_id)
                        .and_then(|d| d.items.iter().find(|i| i.id() == item_id))
                        .cloned()
                };
                if let Some(item) = model_and_item {
                    let dialect = item
                        .model_id()
                        .and_then(|mid| self.store.read(cx).doc.model(mid).cloned())
                        .and_then(|m| Self::dialect_for_model(&m, cx));
                    if let Some(spec) = parse_inline_field(&trimmed, dialect.as_deref()) {
                        self.store.update(cx, |st, cx| {
                            st.mutate(cx, |doc| match item {
                                DiagramItemDoc::Table {
                                    model_id, table_id, ..
                                } => {
                                    let Some(tbl) = doc
                                        .model_mut(model_id)
                                        .and_then(|m| m.find_table_mut(table_id))
                                    else {
                                        return false;
                                    };
                                    if let Some(ix) = row_ix
                                        && let Some(col) = tbl.design.columns.get_mut(ix)
                                    {
                                        col.name = spec.name.clone();
                                        col.definition = if spec.primary_key {
                                            format!("{} NOT NULL", spec.sql_type)
                                        } else {
                                            spec.sql_type.clone()
                                        };
                                    } else {
                                        let next_id = tbl
                                            .design
                                            .columns
                                            .iter()
                                            .map(|c| c.id)
                                            .max()
                                            .unwrap_or(0)
                                            + 1;
                                        let def = if spec.primary_key {
                                            format!("{} NOT NULL", spec.sql_type)
                                        } else {
                                            spec.sql_type.clone()
                                        };
                                        tbl.design.columns.push(DesignColumn::new(
                                            next_id,
                                            spec.name.clone(),
                                            def,
                                        ));
                                    }
                                    if spec.primary_key {
                                        add_pk_column(
                                            &mut tbl.design,
                                            &spec.name,
                                            dialect.as_deref(),
                                        );
                                    }
                                    true
                                }
                                DiagramItemDoc::Entity {
                                    model_id,
                                    entity_id,
                                    ..
                                } => {
                                    let Some(ent) = doc
                                        .model_mut(model_id)
                                        .and_then(|m| m.find_entity_mut(entity_id))
                                    else {
                                        return false;
                                    };
                                    let lt = LogicalType::parse_lossy(&spec.sql_type);
                                    if let Some(ix) = row_ix
                                        && let Some(attr) = ent.attributes.get_mut(ix)
                                    {
                                        attr.name = spec.name;
                                        attr.logical_type = lt;
                                        attr.primary_key = spec.primary_key;
                                        if spec.primary_key {
                                            attr.nullable = false;
                                        }
                                    } else {
                                        ent.attributes.push(EntityAttribute::new(
                                            spec.name,
                                            lt,
                                            spec.primary_key,
                                        ));
                                    }
                                    true
                                }
                                _ => false,
                            });
                        });
                    }
                }
            }
            InlineTarget::Note { item_id } => {
                self.mutate_diagram(
                    move |d| {
                        let Some(DiagramItemDoc::Note { text, .. }) =
                            d.items.iter_mut().find(|i| i.id() == item_id)
                        else {
                            return false;
                        };
                        *text = trimmed;
                        true
                    },
                    cx,
                );
            }
            InlineTarget::Layer { layer_id } => {
                self.mutate_diagram(
                    move |d| {
                        let Some(layer) = d.layers.iter_mut().find(|l| l.id == layer_id) else {
                            return false;
                        };
                        layer.title = trimmed;
                        true
                    },
                    cx,
                );
            }
        }
        self.sync_to_canvas(window, cx);
    }

    fn refresh_inline_overlay(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &self.inline_edit else {
            return;
        };
        let screen = self
            .diagram_view
            .read(cx)
            .viewport
            .world_rect_to_screen(state.world_rect);
        let p = ui_palette(cx);
        let overlay = div()
            .id("er-inline-edit-overlay")
            .absolute()
            // raw-px: inline overlay follows world-to-screen transformed item bounds
            .left(gpui_kit::px(screen.x))
            // raw-px: inline overlay follows world-to-screen transformed item bounds
            .top(gpui_kit::px(screen.y))
            // raw-px: inline overlay follows world-to-screen transformed item bounds
            .w(gpui_kit::px(screen.width.max(120.0)))
            .bg(p.control_bg)
            .rounded_sm()
            .shadow_sm()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.cancel_inline_edit(cx);
                    cx.stop_propagation();
                }
            }))
            .child(Input::new(&self.inline_input).small())
            .into_any_element();
        self.diagram_view
            .update(cx, |v, _| v.set_inline_overlay(Some(overlay)));
    }

    fn ensure_and_update_connector(
        &mut self,
        conn_id: u64,
        waypoints: Vec<Point>,
        cx: &mut Context<Self>,
    ) {
        self.mutate_diagram(
            move |d| {
                if let Some(conn) = d.connectors.iter_mut().find(|c| c.id == conn_id) {
                    conn.waypoints = waypoints;
                    return true;
                }
                false
            },
            cx,
        );
    }

    fn open_canvas_context_menu(
        &mut self,
        target: Option<u64>,
        world: Point,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_context_world = world;
        self.context_target = target;
        let selected = self.diagram_view.read(cx).selected.clone();
        let has_clipboard = self.clipboard.is_some()
            || cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .is_some_and(|t| t.starts_with(CLIPBOARD_PREFIX));
        let menu = {
            let store = self.store.read(cx);
            let Some(diagram) = store.doc.diagram(self.diagram_id) else {
                return;
            };
            let has_goto = target
                .and_then(|tid| {
                    find_diagram_connector_endpoints(&store.doc, diagram)
                        .into_iter()
                        .find(|(cid, _, _, _)| *cid == tid)
                        .and_then(|(_, _, _, ref_obj)| ref_obj)
                })
                .is_some();
            build_canvas_context_menu(target, diagram, &selected, has_clipboard, has_goto)
        };
        window.focus(&self.focus_handle, cx);
        menu.show(position, window, cx);
    }

    fn copy_selected(&mut self, cx: &mut Context<Self>) {
        let selected = self.diagram_view.read(cx).selected.clone();
        let payload = {
            let store = self.store.read(cx);
            store
                .doc
                .diagram(self.diagram_id)
                .and_then(|d| copy_selection(&store.doc, d, &selected, Some(cx)))
        };
        if let Some(payload) = payload {
            if let Ok(json) = serde_json::to_string(&payload) {
                let text = format!("{CLIPBOARD_PREFIX}{json}");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            self.clipboard = Some(payload);
        }
    }

    fn cut_selected(&mut self, cx: &mut Context<Self>) {
        self.copy_selected(cx);
        self.remove_selected_from_diagram(cx);
    }

    fn paste_at(&mut self, anchor: Option<Point>, cx: &mut Context<Self>) {
        let payload = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .and_then(|text| text.strip_prefix(CLIPBOARD_PREFIX).map(str::to_string))
            .and_then(|json| serde_json::from_str::<ClipboardPayload>(&json).ok())
            .or_else(|| self.clipboard.clone());
        let Some(payload) = payload else {
            return;
        };
        let diagram_id = self.diagram_id;
        let mut pasted_ids = Vec::new();
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let Some(d) = doc.diagram_mut(diagram_id) else {
                    return false;
                };
                pasted_ids = paste_clipboard(d, &payload, anchor);
                !pasted_ids.is_empty()
            });
        });
        if !pasted_ids.is_empty() {
            self.diagram_view.update(cx, |v, cx| {
                v.selected = pasted_ids.clone();
                cx.emit(DiagramViewEvent::SelectionChanged(pasted_ids));
                cx.notify();
            });
        }
    }

    fn remove_selected_from_diagram(&mut self, cx: &mut Context<Self>) {
        let selected = self.diagram_view.read(cx).selected.clone();
        if selected.is_empty() {
            return;
        }
        self.mutate_diagram(
            move |d| {
                let before = (d.items.len(), d.layers.len(), d.connectors.len());
                d.remove_canvas_ids(&selected);
                (d.items.len(), d.layers.len(), d.connectors.len()) != before
            },
            cx,
        );
    }

    fn delete_selected_from_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.diagram_view.read(cx).selected.clone();
        if selected.is_empty() {
            return;
        }
        let targets: Vec<(Uuid, Uuid, String)> = {
            let store = self.store.read(cx);
            let Some(diagram) = store.doc.diagram(self.diagram_id) else {
                return;
            };
            selected
                .iter()
                .filter_map(|id| {
                    let item = diagram.items.iter().find(|i| i.id() == *id)?;
                    let mid = item.model_id()?;
                    let oid = item.referenced_object_id()?;
                    let name = store
                        .doc
                        .model(mid)
                        .and_then(|m| m.object_name(oid))
                        .unwrap_or("")
                        .to_string();
                    Some((mid, oid, name))
                })
                .collect()
        };
        if targets.is_empty() {
            self.remove_selected_from_diagram(cx);
            return;
        }
        let names: Vec<String> = targets.iter().map(|(_, _, n)| n.clone()).collect();
        let body = t!("er.model.delete_object_body", name = names.join(", ")).to_string();
        let store = self.store.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let store = store.clone();
            let targets = targets.clone();
            alert
                .title(t!("er.model.delete_object_title").to_string())
                .description(body.clone())
                .ok_text(t!("er.workspace.delete_btn").to_string())
                .cancel_text(t!("er.workspace.cancel").to_string())
                .on_ok(move |_, _, cx| {
                    store.update(cx, |st, cx| {
                        st.mutate(cx, |doc| {
                            let mut any = false;
                            for (mid, oid, _) in &targets {
                                if doc.delete_model_object(*mid, *oid) {
                                    any = true;
                                }
                            }
                            any
                        });
                    });
                    true
                })
        });
    }

    fn place_existing_model_object(
        &mut self,
        model_id: Uuid,
        object_id: Uuid,
        kind: &str,
        cx: &mut Context<Self>,
    ) {
        let diagram_id = self.diagram_id;
        let mut created_id = None;
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| {
                let Some(d) = doc.diagram_mut(diagram_id) else {
                    return false;
                };
                if let Some(existing) = d
                    .items
                    .iter()
                    .find(|i| i.referenced_object_id() == Some(object_id))
                    .map(DiagramItemDoc::id)
                {
                    created_id = Some(existing);
                    return false;
                }
                let id = d.alloc_id();
                let offset = (d.items.len() as f32) * 32.0;
                let rect = Rect::new(
                    60.0 + offset,
                    60.0 + offset,
                    tokens::diagram::NODE_WIDTH.0,
                    96.0,
                );
                let item = match kind {
                    "table" => DiagramItemDoc::Table {
                        id,
                        model_id,
                        table_id: object_id,
                        rect,
                        color: None,
                        bold_border: false,
                        style_override: None,
                        constrain_proportions: false,
                        locked: false,
                        z_index: 0,
                    },
                    "view" => DiagramItemDoc::View {
                        id,
                        model_id,
                        view_id: object_id,
                        rect: Rect::new(rect.x, rect.y, rect.width, 64.0),
                        color: None,
                        bold_border: false,
                        style_override: None,
                        constrain_proportions: false,
                        locked: false,
                        z_index: 0,
                    },
                    "routine" => DiagramItemDoc::Function {
                        id,
                        model_id,
                        routine_id: object_id,
                        rect: Rect::new(rect.x, rect.y, rect.width, 64.0),
                        color: None,
                        bold_border: false,
                        style_override: None,
                        constrain_proportions: false,
                        locked: false,
                        z_index: 0,
                    },
                    _ => DiagramItemDoc::Entity {
                        id,
                        model_id,
                        entity_id: object_id,
                        rect,
                        color: None,
                        bold_border: false,
                        style_override: None,
                        constrain_proportions: false,
                        locked: false,
                        z_index: 0,
                    },
                };
                d.items.push(item);
                created_id = Some(id);
                true
            });
        });
        if let Some(id) = created_id {
            self.diagram_view.update(cx, |v, cx| v.focus_item(id, cx));
        }
    }

    fn render_objects_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ui_palette(cx);
        let store = self.store.read(cx);
        let diagram = store.doc.diagram(self.diagram_id);
        let selected = self.diagram_view.read(cx).selected.clone();

        let mut placed_rows: Vec<(u64, &'static str, String)> = Vec::new();
        let mut unplaced_rows: Vec<(Uuid, Uuid, &'static str, String)> = Vec::new();
        let mut placed_obj_ids = HashSet::new();

        if let Some(d) = diagram {
            for item in &d.items {
                if let Some(oid) = item.referenced_object_id() {
                    placed_obj_ids.insert(oid);
                }
                let (icon, label) = describe_diagram_item(&store.doc, item);
                if self.objects_search.matches(&label) {
                    placed_rows.push((item.id(), icon, label));
                }
            }
            for layer in &d.layers {
                if self.objects_search.matches(&layer.title) {
                    placed_rows.push((layer.id, "layers", layer.title.clone()));
                }
            }

            if let Some(mid) = d.default_model_id
                && let Some(model) = store.doc.model(mid)
            {
                match &model.kind {
                    ModelKind::Conceptual | ModelKind::Logical => {
                        for e in &model.entities {
                            if !placed_obj_ids.contains(&e.id)
                                && self.objects_search.matches(&e.name)
                            {
                                unplaced_rows.push((mid, e.id, "entity", e.name.clone()));
                            }
                        }
                    }
                    ModelKind::Physical(_) => {
                        for db in &model.databases {
                            for sc in &db.schemas {
                                for tbl in &sc.tables {
                                    if !placed_obj_ids.contains(&tbl.id)
                                        && self.objects_search.matches(tbl.name())
                                    {
                                        let display = match tbl.role.badge() {
                                            Some(badge) => format!("[{badge}] {}", tbl.name()),
                                            None => tbl.name().to_string(),
                                        };
                                        unplaced_rows.push((mid, tbl.id, "table", display));
                                    }
                                }
                                for v in &sc.views {
                                    if !placed_obj_ids.contains(&v.id)
                                        && self.objects_search.matches(&v.name)
                                    {
                                        unplaced_rows.push((mid, v.id, "view", v.name.clone()));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        v_flex()
            .id("er-diagram-objects-sidebar")
            .w(tokens::model::DIAGRAM_SIDEBAR_WIDTH.rems())
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(p.separator)
            .bg(p.control_bg)
            .child(
                h_flex()
                    .h(tokens::info::HEADER_HEIGHT.rems())
                    .px_2()
                    .items_center()
                    .border_b_1()
                    .border_color(p.separator)
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.label_secondary)
                            .child(truncated(
                                "er-diag-objects-title",
                                t!("er.diagram.objects_pane").to_string(),
                            )),
                    ),
            )
            .child(
                div()
                    .px_1p5()
                    .py_1()
                    .border_b_1()
                    .border_color(p.separator)
                    .child(Input::new(&self.objects_search_input).small()),
            )
            .child(
                v_flex()
                    .id("er-diagram-objects-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_1()
                    .gap_0p5()
                    .when(placed_rows.is_empty(), |col| {
                        col.child(
                            div()
                                .py_4()
                                .text_center()
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(t!("er.diagram.no_items").to_string()),
                        )
                    })
                    .children(placed_rows.into_iter().map(|(id, icon, label)| {
                        let is_sel = selected.contains(&id);
                        h_flex()
                            .id(("er-diag-obj-row", id))
                            .h(tokens::model::WORKSPACE_LIST_ROW_HEIGHT.rems())
                            .px_1p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_sm()
                            .bg(if is_sel { p.row_selected } else { p.control_bg })
                            .hover(|s| if is_sel { s } else { s.bg(p.fill) })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.diagram_view.update(cx, |v, cx| v.focus_item(id, cx));
                            }))
                            .child(
                                lucide(icon)
                                    .size(tokens::Pt(13.).rems())
                                    .text_color(if is_sel { p.accent } else { p.label_secondary }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                    .child(truncated(("er-diag-obj-lbl", id), label)),
                            )
                    }))
                    .when(!unplaced_rows.is_empty(), |col| {
                        col.child(div().h(tokens::Pt(1.).rems()).my_1().bg(p.separator))
                            .children(unplaced_rows.into_iter().enumerate().map(
                                |(ix, (mid, oid, kind_str, name))| {
                                    let icon = match kind_str {
                                        "table" => "table",
                                        "view" => "eye",
                                        "routine" => "square-function",
                                        _ => "box",
                                    };
                                    h_flex()
                                        .id(("er-diag-unplaced", ix))
                                        .h(tokens::model::WORKSPACE_LIST_ROW_HEIGHT.rems())
                                        .px_1p5()
                                        .gap_1p5()
                                        .items_center()
                                        .rounded_sm()
                                        .text_color(p.label_secondary)
                                        .hover(|s| s.bg(p.fill))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.place_existing_model_object(
                                                mid, oid, kind_str, cx,
                                            );
                                        }))
                                        .child(lucide("plus").size(tokens::Pt(11.).rems()))
                                        .child(lucide(icon).size(tokens::Pt(12.).rems()))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .child(truncated(
                                                    ("er-diag-unplaced-lbl", ix),
                                                    name,
                                                )),
                                        )
                                },
                            ))
                    }),
            )
    }
}

enum EitherItemOrLayer {
    Item(DiagramItemDoc),
    Layer(DiagramLayerDoc),
}

impl Render for DiagramEditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ui_palette(cx);
        let doc = self.store.read(cx).doc.clone();
        let Some(diagram) = doc.diagram(self.diagram_id).cloned() else {
            return div().size_full().into_any_element();
        };
        let default_model_kind = diagram
            .default_model_id
            .and_then(|mid| doc.model(mid))
            .map(|m| m.kind.clone());
        let selected = self.diagram_view.read(cx).selected.clone();

        v_flex()
            .id("er-diagram-editor")
            .track_focus(&self.focus_handle)
            .key_context("DiagramView")
            .size_full()
            .bg(p.window_bg)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.presentation_mode && ev.keystroke.key == "escape" {
                    this.set_presentation_mode(false, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleGrid, _, cx| this.toggle_grid(cx)))
            .on_action(
                cx.listener(|this, _: &TogglePageBorders, _, cx| this.toggle_page_borders(cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSnapGrid, _, cx| this.toggle_snap_grid(cx)))
            .on_action(cx.listener(|this, _: &ToggleProperties, _, cx| {
                this.set_show_properties(!this.show_properties, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_in(cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_out(cx)))
            .on_action(cx.listener(|this, _: &ResetZoom, _, cx| this.reset_zoom(cx)))
            .on_action(cx.listener(|this, _: &AutoLayout, _, cx| this.run_auto_layout_now(cx)))
            .on_action(
                cx.listener(|this, _: &AutoLayoutOptionsDialog, window, cx| {
                    this.open_auto_layout_dialog(window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &ExportDiagramPng, window, cx| {
                this.export_format(DiagramExportFormat::Png, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportDiagramSvg, window, cx| {
                this.export_format(DiagramExportFormat::Svg, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportDiagramJpg, window, cx| {
                this.export_format(DiagramExportFormat::Jpg, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportDiagramPdf, window, cx| {
                this.export_format(DiagramExportFormat::Pdf, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleDiagramPresentation, _, cx| {
                this.toggle_presentation(cx);
            }))
            .on_action(cx.listener(|this, _: &PrintDiagram, window, cx| {
                this.trigger_print(window, cx);
            }))
            .on_action(cx.listener(|this, act: &SelectTableRoleTool, window, cx| {
                let role = parse_table_role_key(&act.role);
                this.select_tool(PlacementTool::Table(role), window, cx);
            }))
            .on_action(cx.listener(|this, _: &CtxCut, _, cx| this.cut_selected(cx)))
            .on_action(cx.listener(|this, _: &CtxCopy, _, cx| this.copy_selected(cx)))
            .on_action(cx.listener(|this, _: &CtxPaste, _, cx| {
                let anchor = this.last_context_world;
                this.paste_at(Some(anchor), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxRemoveFromDiagram, _, cx| {
                this.remove_selected_from_diagram(cx);
            }))
            .on_action(cx.listener(|this, _: &CtxDeleteFromModel, window, cx| {
                this.delete_selected_from_model(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CtxAlignLeft, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| align_selected(d, &sel, Align::Left), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxAlignCenterX, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| align_selected(d, &sel, Align::CenterX), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxAlignRight, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| align_selected(d, &sel, Align::Right), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxAlignTop, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| align_selected(d, &sel, Align::Top), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxAlignCenterY, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| align_selected(d, &sel, Align::CenterY), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxAlignBottom, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| align_selected(d, &sel, Align::Bottom), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxDistributeH, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| distribute_selected(d, &sel, Axis::Horizontal), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxDistributeV, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| distribute_selected(d, &sel, Axis::Vertical), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxBringToFront, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| bring_to_front(d, &sel), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxSendToBack, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| send_to_back(d, &sel), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxGroup, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| group_selected(d, &sel), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxUngroup, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| ungroup_selected(d, &sel), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxLock, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| set_locked_selected(d, &sel, true), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxUnlock, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| set_locked_selected(d, &sel, false), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxSizeToFit, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                let diagram_id = this.diagram_id;
                this.store.update(cx, |st, cx| {
                    st.mutate(cx, |doc| size_to_fit_selected(doc, diagram_id, &sel));
                });
            }))
            .on_action(cx.listener(|this, _: &CtxRerouteConnector, _, cx| {
                let sel = this.diagram_view.read(cx).selected.clone();
                this.mutate_diagram(move |d| reroute_connectors(d, &sel), cx);
            }))
            .on_action(cx.listener(|this, _: &CtxGoToRefTable, _, cx| {
                let target = this.context_target;
                let ref_item = target.and_then(|cid| {
                    let store = this.store.read(cx);
                    let diagram = store.doc.diagram(this.diagram_id)?;
                    let (_, _, _, to_obj) = find_diagram_connector_endpoints(&store.doc, diagram)
                        .into_iter()
                        .find(|(id, _, _, _)| *id == cid)?;
                    let obj = to_obj?;
                    diagram
                        .items
                        .iter()
                        .find(|i| i.referenced_object_id() == Some(obj))
                        .map(DiagramItemDoc::id)
                });
                if let Some(id) = ref_item {
                    this.diagram_view.update(cx, |v, cx| v.focus_item(id, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &CtxSelectConnected, _, cx| {
                let Some(seed) = this
                    .context_target
                    .or_else(|| this.diagram_view.read(cx).selected.first().copied())
                else {
                    return;
                };
                let next = {
                    let store = this.store.read(cx);
                    store
                        .doc
                        .diagram(this.diagram_id)
                        .map(|d| select_connected(&store.doc, d, seed))
                        .unwrap_or_default()
                };
                this.diagram_view.update(cx, |v, cx| {
                    v.selected = next.clone();
                    cx.emit(DiagramViewEvent::SelectionChanged(next));
                    cx.notify();
                });
            }))
            .on_action(cx.listener(|this, _: &CtxSelectAllRelationships, _, cx| {
                let next = {
                    let store = this.store.read(cx);
                    store
                        .doc
                        .diagram(this.diagram_id)
                        .map(select_all_relationships)
                        .unwrap_or_default()
                };
                this.diagram_view.update(cx, |v, cx| {
                    v.selected = next.clone();
                    cx.emit(DiagramViewEvent::SelectionChanged(next));
                    cx.notify();
                });
            }))
            .on_action(cx.listener(|this, _: &CtxSelectAllLayers, _, cx| {
                let next = {
                    let store = this.store.read(cx);
                    store
                        .doc
                        .diagram(this.diagram_id)
                        .map(select_all_layers)
                        .unwrap_or_default()
                };
                this.diagram_view.update(cx, |v, cx| {
                    v.selected = next.clone();
                    cx.emit(DiagramViewEvent::SelectionChanged(next));
                    cx.notify();
                });
            }))
            .on_action(cx.listener(|this, _: &CtxDesignObject, _, cx| {
                let target = this
                    .context_target
                    .or_else(|| this.diagram_view.read(cx).selected.first().copied());
                let Some(item_id) = target else {
                    return;
                };
                let found = this
                    .store
                    .read(cx)
                    .doc
                    .diagram(this.diagram_id)
                    .and_then(|d| d.items.iter().find(|i| i.id() == item_id))
                    .and_then(model_object_ref_for_item);
                if let Some((mid, obj)) = found {
                    this.store.update(cx, |st, cx| {
                        st.open_object_in_model(mid, obj, cx);
                    });
                }
            }))
            .when(!self.presentation_mode, |col| {
                col.child(render_toolbar(
                    self.active_tool,
                    default_model_kind.as_ref(),
                    &diagram,
                    self.show_shapes_palette,
                    |this, tool, window, cx| this.select_tool(tool, window, cx),
                    |this, _, cx| {
                        this.show_shapes_palette = !this.show_shapes_palette;
                        cx.notify();
                    },
                    |this, open_opts, window, cx| {
                        if open_opts {
                            this.open_auto_layout_dialog(window, cx);
                        } else {
                            this.run_auto_layout_now(cx);
                        }
                    },
                    |this, _, cx| this.toggle_grid(cx),
                    |this, _, cx| this.toggle_page_borders(cx),
                    |this, _, cx| this.toggle_snap_grid(cx),
                    cx,
                ))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(!self.presentation_mode, |row| {
                        row.child(self.render_objects_sidebar(cx))
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .relative()
                            .when_some(self.error_banner.clone(), |col, msg| {
                                col.child(
                                    h_flex()
                                        .px_3()
                                        .py_1()
                                        .bg(p.grid_deleted)
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .text_color(p.danger)
                                                .child(msg),
                                        )
                                        .child(
                                            Button::new("er-diagram-dismiss-err")
                                                .xsmall()
                                                .ghost()
                                                .icon(lucide("x"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.error_banner = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .relative()
                                    .child(self.diagram_view.clone())
                                    .when(
                                        self.show_shapes_palette && !self.presentation_mode,
                                        |layer| {
                                            layer.child(
                                                div()
                                                    .absolute()
                                                    .top(tokens::Pt(6.).rems())
                                                    .left(tokens::Pt(8.).rems())
                                                    .child(render_shape_palette(
                                                        self.active_tool,
                                                        |this, kind, window, cx| {
                                                            this.select_tool(
                                                                PlacementTool::Shape(kind),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                        cx,
                                                    )),
                                            )
                                        },
                                    )
                                    .when(self.presentation_mode, |layer| {
                                        layer.child(
                                            h_flex()
                                                .id("er-presentation-bar")
                                                .absolute()
                                                .top(tokens::model::PRESENTATION_BAR_INSET.rems())
                                                .right(tokens::model::PRESENTATION_BAR_INSET.rems())
                                                .px_2()
                                                .py_1()
                                                .gap_2()
                                                .items_center()
                                                .rounded_md()
                                                .border_1()
                                                .border_color(p.separator)
                                                .bg(p.control_bg)
                                                .shadow_md()
                                                .child(
                                                    div()
                                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                                        .text_color(p.label_secondary)
                                                        .child(
                                                            t!("er.diagram.presentation_hint")
                                                                .to_string(),
                                                        ),
                                                )
                                                .child(
                                                    Button::new("er-presentation-exit")
                                                        .xsmall()
                                                        .outline()
                                                        .icon(lucide("minimize-2"))
                                                        .label(
                                                            t!("er.diagram.exit_preview")
                                                                .to_string(),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.set_presentation_mode(false, cx);
                                                        })),
                                                ),
                                        )
                                    }),
                            ),
                    )
                    .when(self.show_properties && !self.presentation_mode, |root| {
                        root.child(
                            v_flex()
                                .w(tokens::model::DIAGRAM_PROPERTY_WIDTH.rems())
                                .flex_shrink_0()
                                .h_full()
                                .border_l_1()
                                .border_color(p.separator)
                                .bg(p.control_bg)
                                .child(render_property_inspector(
                                    &doc,
                                    &diagram,
                                    &selected,
                                    &self.props,
                                    |this, f, cx| this.mutate_diagram(f, cx),
                                    cx,
                                ))
                                .child(
                                    v_flex()
                                        .h(tokens::model::DIAGRAM_OVERVIEW_HEIGHT.rems())
                                        .flex_shrink_0()
                                        .child(self.overview.clone()),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn dialect_for_model(model: &Model, cx: &App) -> Option<Arc<dyn Dialect>> {
    model
        .kind
        .target_driver()
        .and_then(|id| DriverRegistry::dialect(cx, id))
}

fn any_dialect(model: &Model, cx: &App) -> Option<Arc<dyn Dialect>> {
    dialect_for_model(model, cx).or_else(|| {
        DriverRegistry::all(cx)
            .first()
            .and_then(|d| d.info().dialect.clone())
    })
}

struct BuiltScene {
    items: Vec<DiagramItem>,
    connectors: Vec<DiagramConnector>,
    groups: Vec<DiagramGroup>,
}

fn resolve_color(name: Option<&str>, monochrome: bool, cx: &App) -> Option<Rgba> {
    if monochrome {
        return None;
    }
    name.and_then(|n| connection_color(n, cx))
        .map(Rgba::from_hsla)
}

fn build_canvas_scene(
    doc: &WorkspaceDoc,
    diagram: &DiagramDoc,
    p: &tokens::Palette,
    cx: &App,
) -> BuiltScene {
    let mut items = Vec::with_capacity(diagram.items.len() + diagram.layers.len());
    let mut table_item_id: HashMap<Uuid, u64> = HashMap::new();
    let mut entity_item_id: HashMap<Uuid, u64> = HashMap::new();
    let default_card_color = Rgba::from_hsla(p.accent);

    let effective_compact = |style_override: Option<SymbolStyle>| match style_override
        .unwrap_or(diagram.symbol_style)
    {
        SymbolStyle::Compact => true,
        SymbolStyle::Auto | SymbolStyle::Standard => false,
    };

    for item in &diagram.items {
        match item {
            DiagramItemDoc::Table {
                id,
                model_id,
                table_id,
                rect,
                color,
                bold_border,
                style_override,
                constrain_proportions,
                locked,
                z_index,
            } => {
                table_item_id.insert(*table_id, *id);
                let (title, badge, role_color, rows) = if let Some(model) = doc.model(*model_id)
                    && let Some((_, _, table)) = model.find_table(*table_id)
                {
                    let compact = effective_compact(*style_override);
                    let dialect = any_dialect(model, cx);
                    let rows = if compact {
                        Vec::new()
                    } else {
                        let (pk_cols, fk_cols, mut idx_cols) =
                            table_column_roles(&table.design, dialect.as_deref());
                        if let Some(d) = dialect.as_deref() {
                            for idx_sql in &table.design.indexes {
                                if let Some(parsed) = parse_entry(idx_sql, d)
                                    && let Ok(fields) = split_field_list(&parsed.fields, d)
                                {
                                    for field in fields {
                                        idx_cols.insert(field.to_ascii_lowercase());
                                    }
                                }
                            }
                        }
                        table
                            .design
                            .columns
                            .iter()
                            .map(|col| {
                                let lower = col.name.to_ascii_lowercase();
                                let col_type = dialect
                                    .as_deref()
                                    .map(|d| column_properties(&col.definition, d).data_type)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| {
                                        col.definition
                                            .split_whitespace()
                                            .next()
                                            .unwrap_or(&col.definition)
                                            .to_string()
                                    });
                                let detail =
                                    if diagram.show_column_comments && !col.comment.is_empty() {
                                        format!("{} // {}", col_type, col.comment)
                                    } else {
                                        col_type
                                    };
                                DiagramCardRow {
                                    checkbox: None,
                                    text: col.name.clone(),
                                    detail: Some(detail),
                                    is_pk: pk_cols.contains(&lower),
                                    is_fk: fk_cols.contains(&lower),
                                    is_index: idx_cols.contains(&lower),
                                    highlighted: false,
                                }
                            })
                            .collect()
                    };
                    (
                        table.name().to_string(),
                        table.role.badge().map(str::to_string),
                        default_role_color(table.role, p),
                        rows,
                    )
                } else {
                    (
                        "Missing Table".to_string(),
                        None,
                        default_card_color,
                        Vec::new(),
                    )
                };
                items.push(DiagramItem::Card(DiagramCard {
                    id: *id,
                    rect: *rect,
                    title,
                    badge,
                    header_color: resolve_color(color.as_deref(), diagram.monochrome, cx)
                        .or_else(|| (!diagram.monochrome).then_some(role_color)),
                    bold_border: *bold_border,
                    compact: effective_compact(*style_override),
                    icon: Some("table".to_string()),
                    rows,
                    locked: *locked,
                    constrain_proportions: *constrain_proportions,
                    z_index: *z_index,
                }));
            }
            DiagramItemDoc::View {
                id,
                model_id,
                view_id,
                rect,
                color,
                bold_border,
                style_override,
                constrain_proportions,
                locked,
                z_index,
            } => {
                let title = doc
                    .model(*model_id)
                    .and_then(|m| m.find_view(*view_id))
                    .map(|(_, _, v)| v.name.clone())
                    .unwrap_or_else(|| "Missing View".to_string());
                items.push(DiagramItem::Card(DiagramCard {
                    id: *id,
                    rect: *rect,
                    title,
                    badge: Some("VIEW".to_string()),
                    header_color: resolve_color(color.as_deref(), diagram.monochrome, cx)
                        .or_else(|| (!diagram.monochrome).then(|| Rgba::from_hsla(p.icon_teal))),
                    bold_border: *bold_border,
                    compact: effective_compact(*style_override),
                    icon: Some("eye".to_string()),
                    rows: Vec::new(),
                    locked: *locked,
                    constrain_proportions: *constrain_proportions,
                    z_index: *z_index,
                }));
            }
            DiagramItemDoc::Function {
                id,
                model_id,
                routine_id,
                rect,
                color,
                bold_border,
                style_override,
                constrain_proportions,
                locked,
                z_index,
            } => {
                let title = doc
                    .model(*model_id)
                    .and_then(|m| m.find_routine(*routine_id))
                    .map(|(_, _, r)| r.name.clone())
                    .unwrap_or_else(|| "Missing Function".to_string());
                items.push(DiagramItem::Card(DiagramCard {
                    id: *id,
                    rect: *rect,
                    title,
                    badge: Some("FN".to_string()),
                    header_color: resolve_color(color.as_deref(), diagram.monochrome, cx)
                        .or_else(|| (!diagram.monochrome).then(|| Rgba::from_hsla(p.icon_orange))),
                    bold_border: *bold_border,
                    compact: effective_compact(*style_override),
                    icon: Some("square-function".to_string()),
                    rows: Vec::new(),
                    locked: *locked,
                    constrain_proportions: *constrain_proportions,
                    z_index: *z_index,
                }));
            }
            DiagramItemDoc::Entity {
                id,
                model_id,
                entity_id,
                rect,
                color,
                bold_border,
                style_override,
                constrain_proportions,
                locked,
                z_index,
            } => {
                entity_item_id.insert(*entity_id, *id);
                let (title, rows) = if let Some(model) = doc.model(*model_id)
                    && let Some(ent) = model.find_entity(*entity_id)
                {
                    let compact = effective_compact(*style_override);
                    let rows = if compact {
                        Vec::new()
                    } else {
                        ent.attributes
                            .iter()
                            .map(|a| DiagramCardRow {
                                checkbox: None,
                                text: a.name.clone(),
                                detail: Some(a.logical_type.to_string()),
                                is_pk: a.primary_key,
                                is_fk: false,
                                is_index: a.indexed,
                                highlighted: false,
                            })
                            .collect()
                    };
                    (ent.name.clone(), rows)
                } else {
                    ("Missing Entity".to_string(), Vec::new())
                };
                items.push(DiagramItem::Card(DiagramCard {
                    id: *id,
                    rect: *rect,
                    title,
                    badge: None,
                    header_color: resolve_color(color.as_deref(), diagram.monochrome, cx)
                        .or_else(|| (!diagram.monochrome).then(|| Rgba::from_hsla(p.icon_purple))),
                    bold_border: *bold_border,
                    compact: effective_compact(*style_override),
                    icon: Some("box".to_string()),
                    rows,
                    locked: *locked,
                    constrain_proportions: *constrain_proportions,
                    z_index: *z_index,
                }));
            }
            DiagramItemDoc::Note {
                id,
                rect,
                is_label,
                text,
                url,
                font_size,
                bold,
                italic,
                color,
                constrain_proportions,
                locked,
                z_index,
            } => {
                items.push(DiagramItem::Note(DiagramNote {
                    id: *id,
                    rect: *rect,
                    is_label: *is_label,
                    text: text.clone(),
                    url: url.clone(),
                    font_size: *font_size,
                    bold: *bold,
                    italic: *italic,
                    fill: resolve_color(color.as_deref(), diagram.monochrome, cx),
                    locked: *locked,
                    constrain_proportions: *constrain_proportions,
                    z_index: *z_index,
                }));
            }
            DiagramItemDoc::Image {
                id,
                rect,
                format,
                data_base64,
                opacity,
                url,
                constrain_proportions,
                locked,
                z_index,
            } => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data_base64)
                    .unwrap_or_default();
                let fmt = match format {
                    RasterFormatDto::Png => RasterFormat::Png,
                    RasterFormatDto::Jpeg => RasterFormat::Jpeg,
                    RasterFormatDto::Bmp => RasterFormat::Bmp,
                };
                items.push(DiagramItem::Image(DiagramImage {
                    id: *id,
                    rect: *rect,
                    format: fmt,
                    bytes: Arc::from(bytes),
                    opacity: *opacity,
                    url: url.clone(),
                    constrain_proportions: *constrain_proportions,
                    locked: *locked,
                    z_index: *z_index,
                }));
            }
            DiagramItemDoc::Shape {
                id,
                rect,
                shape,
                fill_color,
                stroke_color,
                stroke_width,
                dashed,
                points,
                from_item,
                to_item,
                act_as_connector,
                constrain_proportions,
                locked,
                z_index,
            } => {
                items.push(DiagramItem::Shape(DiagramShape {
                    id: *id,
                    rect: *rect,
                    kind: *shape,
                    fill: resolve_color(fill_color.as_deref(), diagram.monochrome, cx),
                    stroke: resolve_color(stroke_color.as_deref(), diagram.monochrome, cx),
                    stroke_width: *stroke_width,
                    dash: dashed.then_some([6.0, 4.0]),
                    points: points.clone(),
                    from_item: *from_item,
                    to_item: *to_item,
                    act_as_connector: *act_as_connector,
                    constrain_proportions: *constrain_proportions,
                    locked: *locked,
                    z_index: *z_index,
                }));
            }
        }
    }

    for layer in &diagram.layers {
        items.push(DiagramItem::Layer(DiagramLayer {
            id: layer.id,
            rect: layer.rect,
            title: layer.title.clone(),
            title_top: layer.title_top,
            fill: resolve_color(layer.color.as_deref(), diagram.monochrome, cx),
            font_size: layer.font_size,
            locked: layer.locked,
            constrain_proportions: layer.constrain_proportions,
            z_index: layer.z_index,
        }));
    }

    // Build persisted connectors plus synthesized edges from placed FKs and relationships.
    let mut connectors = Vec::new();
    let mut seen_keys: HashSet<ConnectorSourceKey> = HashSet::new();
    for conn in &diagram.connectors {
        seen_keys.insert(conn.source.clone());
        match &conn.source {
            ConnectorSourceKey::ForeignKey {
                from_table,
                to_table,
                constraint_text,
            } => {
                if let (Some(&from_item), Some(&to_item)) =
                    (table_item_id.get(from_table), table_item_id.get(to_table))
                {
                    connectors.push(DiagramConnector {
                        id: conn.id,
                        from_item,
                        to_item,
                        style: conn.style,
                        waypoints: conn.waypoints.clone(),
                        start_offset: conn.start_offset,
                        end_offset: conn.end_offset,
                        color: resolve_color(conn.color.as_deref(), diagram.monochrome, cx),
                        width: conn.width,
                        dash: conn.dashed.then_some([6.0, 4.0]),
                        label: conn.show_name.then(|| constraint_text.clone()),
                        start_label: None,
                        end_label: None,
                        bold: conn.bold,
                        italic: conn.italic,
                        font_size: conn.font_size,
                        start_cap: conn.start_cap.unwrap_or(ConnectorCap::CrowZeroOrMany),
                        end_cap: conn.end_cap.unwrap_or(ConnectorCap::CrowOne),
                        locked: conn.locked,
                        z_index: 0,
                    });
                }
            }
            ConnectorSourceKey::Relationship { relationship_id } => {
                for model in &doc.models {
                    if let Some(rel) = model.find_relationship(*relationship_id)
                        && let (Some(&from_item), Some(&to_item)) = (
                            entity_item_id.get(&rel.from_entity),
                            entity_item_id.get(&rel.to_entity),
                        )
                    {
                        connectors.push(DiagramConnector {
                            id: conn.id,
                            from_item,
                            to_item,
                            style: conn.style,
                            waypoints: conn.waypoints.clone(),
                            start_offset: conn.start_offset,
                            end_offset: conn.end_offset,
                            color: resolve_color(conn.color.as_deref(), diagram.monochrome, cx),
                            width: conn.width,
                            dash: (conn.dashed || !rel.identifying).then_some([6.0, 4.0]),
                            label: conn.show_name.then(|| rel.name.clone()),
                            start_label: Some(rel.from_cardinality.label().to_string()),
                            end_label: Some(rel.to_cardinality.label().to_string()),
                            bold: conn.bold,
                            italic: conn.italic,
                            font_size: conn.font_size,
                            start_cap: conn
                                .start_cap
                                .unwrap_or_else(|| cap_for_cardinality(rel.from_cardinality)),
                            end_cap: conn
                                .end_cap
                                .unwrap_or_else(|| cap_for_cardinality(rel.to_cardinality)),
                            locked: conn.locked,
                            z_index: 0,
                        });
                        break;
                    }
                }
            }
        }
    }

    // Automatically render model relationships/FKs connecting placed items even if no
    // DiagramConnectorDoc customization entry exists yet.
    let mut synthetic_id: u64 = 1_000_000_000;
    for model in &doc.models {
        for rel in &model.relationships {
            let key = ConnectorSourceKey::Relationship {
                relationship_id: rel.id,
            };
            if seen_keys.contains(&key) {
                continue;
            }
            if let (Some(&from_item), Some(&to_item)) = (
                entity_item_id.get(&rel.from_entity),
                entity_item_id.get(&rel.to_entity),
            ) {
                synthetic_id += 1;
                connectors.push(DiagramConnector {
                    id: synthetic_id,
                    from_item,
                    to_item,
                    style: ConnectorStyle::Orthogonal,
                    waypoints: Vec::new(),
                    start_offset: 0.0,
                    end_offset: 0.0,
                    color: None,
                    width: 1.0,
                    dash: (!rel.identifying).then_some([6.0, 4.0]),
                    label: Some(rel.name.clone()),
                    start_label: Some(rel.from_cardinality.label().to_string()),
                    end_label: Some(rel.to_cardinality.label().to_string()),
                    bold: false,
                    italic: false,
                    font_size: 11.0,
                    start_cap: cap_for_cardinality(rel.from_cardinality),
                    end_cap: cap_for_cardinality(rel.to_cardinality),
                    locked: false,
                    z_index: 0,
                });
            }
        }

        let model_dialect = any_dialect(model, cx);
        for db in &model.databases {
            for sc in &db.schemas {
                for tbl in &sc.tables {
                    let Some(&from_item) = table_item_id.get(&tbl.id) else {
                        continue;
                    };
                    for constraint_sql in &tbl.design.constraints {
                        let parsed = model_dialect
                            .as_deref()
                            .and_then(|d| parse_entry(constraint_sql, d));
                        if let Some(parsed) = parsed
                            && parsed.kind == EntryKind::ForeignKey
                            && !parsed.reference_table.is_empty()
                            && let Some(target_tbl) = sc.tables.iter().find(|candidate| {
                                candidate
                                    .name()
                                    .eq_ignore_ascii_case(&parsed.reference_table)
                            })
                            && let Some(&to_item) = table_item_id.get(&target_tbl.id)
                        {
                            let fk_name = if parsed.name.is_empty() {
                                format!("fk_{}_{}", tbl.name(), target_tbl.name())
                            } else {
                                parsed.name.clone()
                            };
                            let key = ConnectorSourceKey::ForeignKey {
                                from_table: tbl.id,
                                to_table: target_tbl.id,
                                constraint_text: fk_name.clone(),
                            };
                            if seen_keys.contains(&key) {
                                continue;
                            }
                            synthetic_id += 1;
                            connectors.push(DiagramConnector {
                                id: synthetic_id,
                                from_item,
                                to_item,
                                style: ConnectorStyle::Orthogonal,
                                waypoints: Vec::new(),
                                start_offset: 0.0,
                                end_offset: 0.0,
                                color: None,
                                width: 1.0,
                                dash: None,
                                label: Some(fk_name),
                                start_label: None,
                                end_label: None,
                                bold: false,
                                italic: false,
                                font_size: 11.0,
                                start_cap: ConnectorCap::CrowZeroOrMany,
                                end_cap: ConnectorCap::CrowOne,
                                locked: false,
                                z_index: 0,
                            });
                        }
                    }
                }
            }
        }
    }

    let groups = diagram
        .groups
        .iter()
        .map(|g| DiagramGroup {
            id: g.id,
            members: g.member_ids.clone(),
        })
        .collect();

    BuiltScene {
        items,
        connectors,
        groups,
    }
}

fn cap_for_cardinality(card: Cardinality) -> ConnectorCap {
    match card {
        Cardinality::One => ConnectorCap::CrowOne,
        Cardinality::ZeroOrOne => ConnectorCap::CrowZeroOrOne,
        Cardinality::OneOrMany => ConnectorCap::CrowOneOrMany,
        Cardinality::ZeroOrMany => ConnectorCap::CrowZeroOrMany,
    }
}

fn detect_raster_format(bytes: &[u8]) -> Option<RasterFormatDto> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(RasterFormatDto::Png);
    }
    if bytes.len() >= 3 && &bytes[0..3] == b"\xff\xd8\xff" {
        return Some(RasterFormatDto::Jpeg);
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return Some(RasterFormatDto::Bmp);
    }
    None
}

fn parse_table_role_key(key: &str) -> TableRole {
    match key {
        "fact" => TableRole::Fact,
        "dimension" => TableRole::Dimension,
        "bridge" => TableRole::Bridge,
        "outrigger" => TableRole::Outrigger,
        "hub" => TableRole::Hub,
        "link" => TableRole::Link,
        "satellite" => TableRole::Satellite,
        "point_in_time" => TableRole::PointInTime,
        "reference" => TableRole::Reference,
        _ => TableRole::Normal,
    }
}

fn default_role_color(role: TableRole, p: &tokens::Palette) -> Rgba {
    let hsla = match role {
        TableRole::Normal | TableRole::Hub => p.accent,
        TableRole::Fact => p.icon_blue,
        TableRole::Dimension | TableRole::Link => p.icon_green,
        TableRole::Bridge | TableRole::PointInTime => p.icon_orange,
        TableRole::Outrigger => p.icon_teal,
        TableRole::Satellite => p.icon_purple,
        TableRole::Reference => p.icon_yellow,
    };
    Rgba::from_hsla(hsla)
}

fn describe_diagram_item(doc: &WorkspaceDoc, item: &DiagramItemDoc) -> (&'static str, String) {
    match item {
        DiagramItemDoc::Table {
            model_id, table_id, ..
        } => (
            "table",
            doc.model(*model_id)
                .and_then(|m| m.find_table(*table_id))
                .map(|(_, _, t)| t.name().to_string())
                .unwrap_or_else(|| "Table".to_string()),
        ),
        DiagramItemDoc::View {
            model_id, view_id, ..
        } => (
            "eye",
            doc.model(*model_id)
                .and_then(|m| m.find_view(*view_id))
                .map(|(_, _, v)| v.name.clone())
                .unwrap_or_else(|| "View".to_string()),
        ),
        DiagramItemDoc::Function {
            model_id,
            routine_id,
            ..
        } => (
            "square-function",
            doc.model(*model_id)
                .and_then(|m| m.find_routine(*routine_id))
                .map(|(_, _, r)| r.name.clone())
                .unwrap_or_else(|| "Function".to_string()),
        ),
        DiagramItemDoc::Entity {
            model_id,
            entity_id,
            ..
        } => (
            "box",
            doc.model(*model_id)
                .and_then(|m| m.find_entity(*entity_id))
                .map(|e| e.name.clone())
                .unwrap_or_else(|| "Entity".to_string()),
        ),
        DiagramItemDoc::Note { is_label, text, .. } => {
            (if *is_label { "tag" } else { "sticky-note" }, text.clone())
        }
        DiagramItemDoc::Image { .. } => ("image", t!("er.diagram.add_image").to_string()),
        DiagramItemDoc::Shape { shape, .. } => ("shapes", palette::shape_label(*shape)),
    }
}

fn next_table_name_in_model(doc: &WorkspaceDoc, model_id: Uuid) -> String {
    let count = doc
        .model(model_id)
        .map(|m| {
            m.databases
                .iter()
                .flat_map(|db| db.schemas.iter())
                .map(|s| s.tables.len())
                .sum::<usize>()
        })
        .unwrap_or(0);
    format!("table_{}", count + 1)
}

fn next_view_name_in_model(doc: &WorkspaceDoc, model_id: Uuid) -> String {
    let count = doc
        .model(model_id)
        .map(|m| {
            m.databases
                .iter()
                .flat_map(|db| db.schemas.iter())
                .map(|s| s.views.len())
                .sum::<usize>()
        })
        .unwrap_or(0);
    format!("view_{}", count + 1)
}

fn next_routine_name_in_model(doc: &WorkspaceDoc, model_id: Uuid) -> String {
    let count = doc
        .model(model_id)
        .map(|m| {
            m.databases
                .iter()
                .flat_map(|db| db.schemas.iter())
                .map(|s| s.routines.len())
                .sum::<usize>()
        })
        .unwrap_or(0);
    format!("func_{}", count + 1)
}

fn next_entity_name_in_model(doc: &WorkspaceDoc, model_id: Uuid) -> String {
    let count = doc.model(model_id).map(|m| m.entities.len()).unwrap_or(0);
    format!("Entity_{}", count + 1)
}

fn table_column_roles(
    design: &TableDesign,
    dialect: Option<&dyn Dialect>,
) -> (HashSet<String>, HashSet<String>, HashSet<String>) {
    let mut pk = HashSet::new();
    let mut fk = HashSet::new();
    let mut idx = HashSet::new();
    for c in &design.constraints {
        let Some(d) = dialect else {
            continue;
        };
        let Some(parsed) = parse_entry(c, d) else {
            continue;
        };
        let Ok(fields) = split_field_list(&parsed.fields, d) else {
            continue;
        };
        match parsed.kind {
            EntryKind::Primary => {
                for f in fields {
                    pk.insert(f.to_ascii_lowercase());
                }
            }
            EntryKind::ForeignKey => {
                for f in fields {
                    fk.insert(f.to_ascii_lowercase());
                }
            }
            EntryKind::Unique | EntryKind::Index => {
                for f in fields {
                    idx.insert(f.to_ascii_lowercase());
                }
            }
            _ => {}
        }
    }
    (pk, fk, idx)
}

fn add_pk_column(design: &mut TableDesign, col_name: &str, dialect: Option<&dyn Dialect>) {
    let target = col_name.trim().to_ascii_lowercase();
    if let Some(d) = dialect {
        for constraint in &mut design.constraints {
            if let Some(parsed) = parse_entry(constraint, d)
                && parsed.kind == EntryKind::Primary
                && let Ok(mut fields) = split_field_list(&parsed.fields, d)
            {
                if !fields.iter().any(|f| f.eq_ignore_ascii_case(&target)) {
                    fields.push(col_name.to_string());
                    *constraint = format!("PRIMARY KEY ({})", fields.join(", "));
                }
                return;
            }
        }
    }
    design
        .constraints
        .push(format!("PRIMARY KEY ({})", col_name.trim()));
}
