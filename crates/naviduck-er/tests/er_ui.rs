//! Headless GPUI UI tests for M7 Slice 1 (`F-MDL-001`..`004`):
//! ModelListPanel, ModelWorkspacePanel (Overview detail/icon, search/filter, inner tabs,
//! close guard, external .nmodel), NewModelDialog (3 levels & methods), ModelEditorView,
//! and DiagramEditorView (shapes/layers/groups/align/distribute/auto-layout/clipboard).

use std::sync::{Arc, Mutex};

use gpui_kit::component::dock::{DockArea, DockPlacement, PanelId, panel_handle};
use gpui_kit::component::{Root, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, IntoElement, Styled as _, TestAppContext,
    Window, div,
};
use naviduck_er::actions::{NewDiagramItem, NewModelItem, ToggleProperties};
use naviduck_er::diagram_editor::actions::{
    align_selected, apply_auto_layout, bring_to_front, copy_selection, distribute_selected,
    group_selected, paste_clipboard, send_to_back, set_locked_selected, ungroup_selected,
};
use naviduck_er::document::diagram::{DiagramDoc, DiagramItemDoc, DiagramLayerDoc};
use naviduck_er::document::model::{
    Model, ModelEntity, ModelRelationship, ModelRoutineKind, ModelTable, ModelingMethod,
    PhysicalSpec, TableRole,
};
use naviduck_er::document::store::{
    internal_workspace_path, list_internal_workspaces, load_workspace, save_workspace,
};
use naviduck_er::document::{DataDictionaryDoc, WorkspaceDoc};
use naviduck_er::{
    DiagramEditorView, ModelEditorView, ModelListPanel, ModelWorkspacePanel, NewModelDialog,
    PlacementTool, WorkspaceItemRef, WorkspaceStore,
};
use naviduck_schema::table_design::{DesignColumn, TableDesign};
use naviduck_ui::diagram::{DiagramItem, ShapeKind};
use naviduck_ui::tabs;
use naviduck_util::diagram::{Align, AutoLayoutOptions, Axis, Point, Rect};

fn setup_app(
    test_name: &str,
    cx: &mut TestAppContext,
) -> (std::sync::MutexGuard<'static, ()>, std::path::PathBuf) {
    static ENV_LOCK: Mutex<()> = Mutex::new(());
    let guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let home =
        std::env::temp_dir().join(format!("naviduck-er-ui-{test_name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: guarded by ENV_LOCK across tests in this integration binary.
    unsafe { std::env::set_var("NAVIDUCK_HOME", &home) };

    cx.update(|cx| {
        cx.set_reduce_motion(true);
        gpui_kit::init(cx);
        naviduck_app_state::init(cx);
        naviduck_ui::theme::init(cx);
        tabs::init(cx);
        naviduck_session::init(cx);
        naviduck_er::init(cx);
        rust_i18n::set_locale("en");
    });
    (guard, home)
}

fn open_root_window<V: gpui_kit::Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (AnyWindowHandle, Entity<V>) {
    let mut inner_out: Option<Entity<V>> = None;
    let handle = cx.add_window(|window, cx| {
        let inner = build(window, cx);
        inner_out = Some(inner.clone());
        Root::new(inner, window, cx)
    });
    (*handle, inner_out.unwrap())
}

#[gpui_kit::test]
fn model_list_loads_saved_workspaces_and_refreshes_on_save(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("list", cx);

    let mut ws = WorkspaceDoc::new("Retail ER");
    ws.models.push(Model::new_conceptual("Domain"));
    let path = internal_workspace_path(ws.id);
    save_workspace(&path, &mut ws).unwrap();

    let (handle, panel) = open_root_window(cx, ModelListPanel::shared);
    cx.run_until_parked();

    let entries = list_internal_workspaces();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "Retail ER");

    cx.update(|cx| {
        naviduck_er::actions::notify_model_list_changed(cx);
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let _ = panel;
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn new_model_dialog_validates_and_creates_conceptual_logical_and_physical(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("new-model-dlg", cx);
    let created: Arc<Mutex<Vec<Model>>> = Arc::new(Mutex::new(Vec::new()));
    let created_cb = created.clone();

    let (handle, _) = open_root_window(cx, |_, cx| cx.new(|_| DummyView));
    cx.update_window(handle, |_, window, cx| {
        NewModelDialog::open(
            "Model 1".into(),
            |name| !name.trim().is_empty() && name != "ExistingModel",
            move |model, _, _| {
                created_cb.lock().unwrap().push(model);
            },
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    // Switch to Conceptual and confirm.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("new-model-type-conceptual", cx);
        window.click("new-model-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    {
        let guard = created.lock().unwrap();
        assert_eq!(guard.len(), 1);
        assert!(guard[0].kind.is_conceptual());
        assert_eq!(guard[0].name, "Model 1");
    }

    // Open again as Logical.
    let created_cb = created.clone();
    cx.update_window(handle, |_, window, cx| {
        NewModelDialog::open(
            "Logical 1".into(),
            |name| !name.trim().is_empty(),
            move |model, _, _| {
                created_cb.lock().unwrap().push(model);
            },
            window,
            cx,
        );
        window.render_frame(cx);
        window.click("new-model-type-logical", cx);
        window.click("new-model-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    {
        let guard = created.lock().unwrap();
        assert_eq!(guard.len(), 2);
        assert!(guard[1].kind.is_logical());
    }

    // Physical default (Relational + first registered relational driver)
    let created_cb = created.clone();
    cx.update_window(handle, |_, window, cx| {
        NewModelDialog::open(
            "Physical 1".into(),
            |name| !name.trim().is_empty(),
            move |model, _, _| {
                created_cb.lock().unwrap().push(model);
            },
            window,
            cx,
        );
        window.render_frame(cx);
        window.click("new-model-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    {
        let guard = created.lock().unwrap();
        assert_eq!(guard.len(), 3);
        assert!(guard[2].kind.is_physical());
        assert!(!guard[2].databases.is_empty());
    }

    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn workspace_overview_filters_switches_views_opens_tabs_and_guards_dirty_close(
    cx: &mut TestAppContext,
) {
    let (_guard, home) = setup_app("workspace", cx);

    let mut doc = WorkspaceDoc::new("Shop Workspace");
    let model = Model::new_physical(
        "SalesDB",
        PhysicalSpec {
            method: ModelingMethod::Dimensional,
            target_driver: "mysql".into(),
            target_version: "8.4".into(),
        },
        None,
    );
    let model_id = model.id;
    let diagram = DiagramDoc::new("Orders ER", Some(model_id));
    let diagram_id = diagram.id;
    let dict = DataDictionaryDoc::new("Retail Dict");
    doc.models.push(model);
    doc.diagrams.push(diagram);
    doc.dictionaries.push(dict);

    let ext_path = home.join("external_ws.nmodel");
    save_workspace(&ext_path, &mut doc).unwrap();
    let loaded = load_workspace(&ext_path).unwrap();
    let store =
        cx.update(|cx| cx.new(|_| WorkspaceStore::new(loaded, Some(ext_path.clone()), true)));

    let ws_ref: Arc<Mutex<Option<Entity<ModelWorkspacePanel>>>> = Arc::new(Mutex::new(None));
    let ws_capture = ws_ref.clone();
    let (handle, dock) = open_root_window(cx, |window, cx| {
        let ws = ModelWorkspacePanel::with_store(store.clone(), window, cx);
        *ws_capture.lock().unwrap() = Some(ws.clone());
        let dock = cx.new(|cx| DockArea::new("test-dock", None, window, cx));
        dock.update(cx, |area, cx| {
            area.add_panel_view(panel_handle(ws), DockPlacement::Center, None, window, cx);
        });
        dock
    });
    let ws = ws_ref.lock().unwrap().clone().unwrap();
    cx.run_until_parked();

    // Category filter & Detail <-> Icon view toggle
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("er-ws-cat-diagram", cx);
        window.click("er-ws-view-icon", cx);
        window.render_frame(cx);
        assert!(window.try_find(("er-ws-icon-tile", 0usize)).is_some());
        window.click("er-ws-cat-all", cx);
        window.click("er-ws-view-detail", cx);
        window.render_frame(cx);
    })
    .unwrap();

    // Open both Model & Diagram inner tabs programmatically and toggle properties
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |w, cx| {
            w.open_item(WorkspaceItemRef::Model(model_id), window, cx);
            w.open_item(WorkspaceItemRef::Diagram(diagram_id), window, cx);
            assert!(w.active_diagram_editor().is_some());
        });
        window.dispatch_action(Box::new(ToggleProperties), cx);
        window.dispatch_action(Box::new(NewDiagramItem), cx);
        window.dispatch_action(Box::new(NewModelItem), cx);
        window.close_all_dialogs(cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Mark dirty -> panel refuses immediate close & dispatches CloseGuard prompt
    cx.update(|cx| {
        store.update(cx, |st, cx| {
            st.mutate(cx, |d| {
                d.diagrams[0].show_grid = false;
                true
            });
        });
        let closable = <ModelWorkspacePanel as gpui_kit::component::dock::BasePanel>::closable(
            ws.read(cx),
            cx,
        );
        assert!(!closable, "dirty workspace must block immediate close");
    });

    cx.update_window(handle, |_, window, cx| {
        let pid = PanelId::from(ws.entity_id());
        window.dispatch_action(
            Box::new(tabs::CloseTabs {
                panel: Some(pid),
                which: tabs::Close::This,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    // Dialog is open with Save / Don't Save / Cancel
    cx.update_window(handle, |_, window, cx| {
        assert!(window.has_active_dialog(cx), "dirty close must show prompt");
        window.click("er-close-cancel", cx);
        assert!(store.read(cx).dirty, "Cancel keeps workspace dirty & open");
    })
    .unwrap();
    cx.run_until_parked();

    // Saving clears dirty and makes panel closable again
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |w, cx| w.save(window, cx));
    })
    .unwrap();
    cx.update(|cx| {
        assert!(!store.read(cx).dirty);
        assert!(
            <ModelWorkspacePanel as gpui_kit::component::dock::BasePanel>::closable(
                ws.read(cx),
                cx
            )
        );
    });

    let _ = dock;
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn model_editor_supports_logical_entities_and_cascading_deletes(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("model-editor", cx);

    let mut doc = WorkspaceDoc::new("Logical ER");
    let mut model = Model::new_logical("Domain");
    let cust = ModelEntity::new("Customer");
    let cust_id = cust.id;
    let ord = ModelEntity::new("Order");
    let ord_id = ord.id;
    let rel = ModelRelationship::new("places", cust_id, ord_id);
    let rel_id = rel.id;
    model.entities.push(cust);
    model.entities.push(ord);
    model.relationships.push(rel);
    let model_id = model.id;
    doc.models.push(model);

    let mut diag = DiagramDoc::new("ER 1", Some(model_id));
    diag.items.push(DiagramItemDoc::Entity {
        id: 1,
        model_id,
        entity_id: cust_id,
        rect: Rect::new(40.0, 40.0, 180.0, 80.0),
        color: None,
        bold_border: false,
        style_override: None,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    diag.items.push(DiagramItemDoc::Entity {
        id: 2,
        model_id,
        entity_id: ord_id,
        rect: Rect::new(300.0, 40.0, 180.0, 80.0),
        color: None,
        bold_border: false,
        style_override: None,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    doc.diagrams.push(diag);

    let store = cx.update(|cx| cx.new(|_| WorkspaceStore::new(doc, None, false)));
    let (handle, editor) = open_root_window(cx, |window, cx| {
        cx.new(|cx| ModelEditorView::new(store.clone(), model_id, true, window, cx))
    });
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |ed, cx| {
            ed.open_object(
                naviduck_er::document::model::ModelObjectRef::Entity(cust_id),
                window,
                cx,
            );
            ed.open_object(
                naviduck_er::document::model::ModelObjectRef::Relationship(rel_id),
                window,
                cx,
            );
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        store.update(cx, |st, cx| {
            st.mutate(cx, |d| d.delete_model_object(model_id, cust_id));
        });
        let doc = &store.read(cx).doc;
        assert_eq!(doc.models[0].entities.len(), 1);
        assert!(doc.models[0].relationships.is_empty());
        assert_eq!(
            doc.diagrams[0].items.len(),
            1,
            "entity removed from referencing diagram"
        );
    });

    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn diagram_editor_places_items_aligns_auto_layouts_clips_and_rejects_large_images(
    cx: &mut TestAppContext,
) {
    let (_guard, home) = setup_app("diagram-editor", cx);

    let mut doc = WorkspaceDoc::new("Canvas Spec");
    let mut model = Model::new_physical(
        "Core",
        PhysicalSpec {
            method: ModelingMethod::Relational,
            target_driver: "mysql".into(),
            target_version: "8.4".into(),
        },
        None,
    );
    let mut t1 = ModelTable::new("orders", TableRole::Normal, TableDesign::new());
    t1.design
        .columns
        .push(DesignColumn::new(2, "user_id", "INT NOT NULL"));
    t1.design
        .constraints
        .push("CONSTRAINT fk_orders_user FOREIGN KEY (user_id) REFERENCES users (id)".into());
    let mut t2 = ModelTable::new("users", TableRole::Normal, TableDesign::new());
    t2.design
        .columns
        .push(DesignColumn::new(2, "email", "VARCHAR(255)"));
    let t1_id = t1.id;
    let t2_id = t2.id;
    model.databases[0].schemas[0].tables.push(t1);
    model.databases[0].schemas[0].tables.push(t2);
    let def_v =
        naviduck_er::document::model::ModelDefinition::new(ModelRoutineKind::View, "active_orders");
    model.databases[0].schemas[0].views.push(def_v);
    let model_id = model.id;
    doc.models.push(model);

    let mut diag = DiagramDoc::new("ER Main", Some(model_id));
    let id1 = diag.alloc_id();
    let id2 = diag.alloc_id();
    let id3 = diag.alloc_id();
    let layer_id = diag.alloc_id();
    let shape_id = diag.alloc_id();
    diag.items.push(DiagramItemDoc::Table {
        id: id1,
        model_id,
        table_id: t1_id,
        rect: Rect::new(40.0, 60.0, 180.0, 100.0),
        color: None,
        bold_border: false,
        style_override: None,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    diag.items.push(DiagramItemDoc::Table {
        id: id2,
        model_id,
        table_id: t2_id,
        rect: Rect::new(120.0, 120.0, 180.0, 100.0),
        color: Some("blue".into()),
        bold_border: false,
        style_override: None,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    diag.items.push(DiagramItemDoc::Note {
        id: id3,
        rect: Rect::new(260.0, 40.0, 140.0, 70.0),
        is_label: false,
        text: "Order flow".into(),
        url: Some("https://example.com".into()),
        font_size: 12.0,
        bold: false,
        italic: false,
        color: Some("yellow".into()),
        constrain_proportions: false,
        locked: false,
        z_index: 1,
    });
    diag.items.push(DiagramItemDoc::Shape {
        id: shape_id,
        rect: Rect::new(360.0, 200.0, 80.0, 64.0),
        shape: ShapeKind::Database,
        fill_color: Some("green".into()),
        stroke_color: None,
        stroke_width: 1.0,
        dashed: false,
        points: Vec::new(),
        from_item: None,
        to_item: None,
        act_as_connector: false,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    diag.layers.push(DiagramLayerDoc {
        id: layer_id,
        rect: Rect::new(20.0, 20.0, 460.0, 280.0),
        title: "Core Layer".into(),
        title_top: true,
        color: Some("gray".into()),
        font_size: 12.0,
        constrain_proportions: false,
        locked: false,
        z_index: -1,
    });
    let diag_id = diag.id;
    doc.diagrams.push(diag);

    let store = cx.update(|cx| cx.new(|_| WorkspaceStore::new(doc, None, false)));
    let (handle, editor) = open_root_window(cx, |window, cx| {
        cx.new(|cx| DiagramEditorView::new(store.clone(), diag_id, true, window, cx))
    });
    cx.run_until_parked();

    // FK edge is automatically synthesized on canvas!
    cx.update(|cx| {
        let view = editor.read(cx).diagram_view.read(cx);
        assert_eq!(
            view.connectors.len(),
            1,
            "FK edge between orders and users synthesized"
        );
        assert!(
            view.items
                .iter()
                .any(|i| matches!(i, DiagramItem::Layer(_)))
        );
    });

    // Reject oversized image (> 10 MiB), accept valid tiny PNG
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |ed, cx| {
            let huge = vec![0u8; 10 * 1024 * 1024 + 1];
            assert!(ed.insert_image_bytes(&huge, None, window, cx).is_err());
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            png.extend_from_slice(&[0u8; 24]);
            assert!(
                ed.insert_image_bytes(&png, Some(Point::new(100.0, 320.0)), window, cx)
                    .is_ok()
            );
            ed.select_tool(PlacementTool::Note, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Align, Distribute, Group, Ungroup, Lock, Z-order, Clipboard, Auto-Layout
    cx.update(|cx| {
        store.update(cx, |st, cx| {
            st.mutate(cx, |d| {
                let diag = d.diagram_mut(diag_id).unwrap();
                assert!(align_selected(diag, &[id1, id2, id3], Align::Top));
                assert_eq!(diag.items[0].rect().y, diag.items[1].rect().y);

                assert!(distribute_selected(
                    diag,
                    &[id1, id2, id3],
                    Axis::Horizontal
                ));
                assert!(group_selected(diag, &[id1, id2]));
                assert_eq!(diag.groups.len(), 1);
                assert!(set_locked_selected(diag, &[id1], true));
                assert!(diag.items[0].locked());
                assert!(set_locked_selected(diag, &[id1], false));
                assert!(bring_to_front(diag, &[id1]));
                assert!(send_to_back(diag, &[id2]));
                assert!(ungroup_selected(diag, &[id1]));
                assert!(diag.groups.is_empty());
                true
            });
        });

        let copied = {
            let d = &store.read(cx).doc;
            let diag = d.diagram(diag_id).unwrap();
            copy_selection(d, diag, &[id1, id3], Some(cx)).unwrap()
        };

        store.update(cx, |st, cx| {
            st.mutate(cx, |d| {
                let diag = d.diagram_mut(diag_id).unwrap();
                let pasted = paste_clipboard(diag, &copied, Some(Point::new(500.0, 500.0)));
                assert_eq!(pasted.len(), 2);

                assert!(apply_auto_layout(
                    d,
                    diag_id,
                    &AutoLayoutOptions {
                        quality: 4,
                        distance: 4,
                        auto_dimension: true,
                        auto_size_to_fit: true,
                    },
                ));
                true
            });
        });
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let diag = store.read(cx).doc.diagram(diag_id).unwrap();
        let r1 = diag.items.iter().find(|i| i.id() == id1).unwrap().rect();
        let r2 = diag.items.iter().find(|i| i.id() == id2).unwrap().rect();
        assert!(
            !r1.intersects(&r2),
            "auto-layout separates connected tables: {r1:?} vs {r2:?}"
        );
    })
    .unwrap();

    let _ = std::fs::remove_dir_all(&home);
}

struct DummyView;
impl gpui_kit::Render for DummyView {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}
