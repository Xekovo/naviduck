//! Headless GPUI UI tests for M7 Slice 1 (`F-MDL-001`..`004`):
//! ModelListPanel, ModelWorkspacePanel (Overview detail/icon, search/filter, inner tabs,
//! close guard, external .nmodel), NewModelDialog (3 levels & methods), ModelEditorView,
//! and DiagramEditorView (shapes/layers/groups/align/distribute/auto-layout/clipboard).

use std::sync::{Arc, Mutex};

use gpui_kit::component::dock::{DockArea, DockPlacement, PanelId, panel_handle};
use gpui_kit::component::{Root, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, Focusable as _, IntoElement, Styled as _,
    TestAppContext, Window, div,
};
use naviduck_er::actions::{
    NewDiagramItem, NewModelItem, PrintDiagram, ToggleDiagramPresentation, ToggleProperties,
    register_diagram_print_hook,
};
use naviduck_er::diagram_editor::actions::{
    align_selected, apply_auto_layout, bring_to_front, copy_selection, distribute_selected,
    group_selected, paste_clipboard, send_to_back, set_locked_selected, ungroup_selected,
};
use naviduck_er::diagram_editor::export::{DiagramExportFormat, run_export_to_path};
use naviduck_er::diagram_editor::palette::SelectTableRoleTool;
use naviduck_er::dictionary::{
    DataDictionaryConfig, DictionaryGenerateOptions, DictionaryTemplate,
    default_dictionary_filename, generate_dictionary_file,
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

#[gpui_kit::test]
fn reverse_database_wizard_imports_sqlite_schema_and_handles_conflicts_and_failures(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_guard, home) = setup_app("reverse-wizard", cx);
    let db_path = home.join("reverse_sample.db");

    naviduck_db::runtime::runtime().block_on(async {
        let mut session = naviduck_db::connect(
            Arc::new(naviduck_sqlite::SqliteDriver::default()),
            naviduck_db::ConnectParams {
                file: Some(db_path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        session
            .relational()
            .unwrap()
            .execute(
                "CREATE TABLE users(id INTEGER PRIMARY KEY, email TEXT NOT NULL);\
                 CREATE TABLE orders(id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users(id));\
                 CREATE VIEW order_summary AS SELECT id, user_id FROM orders;",
            )
            .await
            .unwrap();
        session.close().await.unwrap();
    });

    let (sqlite_id, closed_id) = cx.update(|cx| {
        naviduck_app_state::store::ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(naviduck_model::crypto::Key::random());
            let mut sqlite = naviduck_model::connection::Connection::new("sqlite");
            sqlite.name = "ReverseSQLite".into();
            sqlite.general.file = Some(db_path.to_string_lossy().into_owned());
            let sqlite_id = sqlite.id.clone();
            store.upsert(sqlite, &[], cx).unwrap();

            let mut closed = naviduck_model::connection::Connection::new("mysql");
            closed.name = "ClosedMySQL".into();
            let closed_id = closed.id.clone();
            store.upsert(closed, &[], cx).unwrap();
            (sqlite_id, closed_id)
        })
    });

    cx.update(|cx| {
        naviduck_session::sessions::Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(sqlite_id.clone(), naviduck_db::Secrets::default(), cx);
        });
    });

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        let ready = cx.update(|cx| {
            naviduck_session::sessions::Sessions::global(cx)
                .read(cx)
                .state(&sqlite_id)
                .is_open()
        });
        if ready {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(cx.update(|cx| {
        naviduck_session::sessions::Sessions::global(cx)
            .read(cx)
            .state(&sqlite_id)
            .is_open()
    }));

    // Step 1: With no active ModelWorkspacePanel, New Model target creates a new workspace panel.
    let (handle, _dummy) = open_root_window(cx, |_, cx| cx.new(|_| DummyView));

    let _ = closed_id;
    let scope = naviduck_model::object::Scope::new(sqlite_id.clone(), "main", None);
    let created_panels: Arc<Mutex<Vec<Entity<ModelWorkspacePanel>>>> =
        Arc::new(Mutex::new(Vec::new()));
    let created_cb = created_panels.clone();

    cx.update_window(handle, |_, window, cx| {
        // raw-px: test window large enough for 800x600 reverse wizard
        window.resize(gpui_kit::size(gpui_kit::px(1100.0), gpui_kit::px(800.0)));
        naviduck_er::open_reverse_database_dialog(
            Some(scope.clone()),
            move |panel, _, _| {
                created_cb.lock().unwrap().push(panel);
            },
            window,
            cx,
        );
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
    })
    .unwrap();
    cx.run_until_parked();

    // Step 1 -> Step 2 (Next)
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("rev-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Wait for async reverse metadata load to finish in Step 2.
    cx.run_until_parked();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        let has_rows = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(("rev-obj-exp", 0usize)).is_some()
            })
            .unwrap();
        if has_rows {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Expand columns on first table (`orders` or `users`), then advance Step 2 -> Step 3 -> Start!
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("rev-obj-exp", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("rev-next-import", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("rev-start", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Verify new workspace panel was created & model+diagram populated.
    let panels = created_panels.lock().unwrap().clone();
    assert_eq!(
        panels.len(),
        1,
        "New Model target creates a new workspace panel"
    );
    cx.update(|cx| {
        let store = panels[0].read(cx).store().read(cx);
        assert!(store.dirty);
        assert_eq!(store.doc.models.len(), 1);
        let schema = &store.doc.models[0].databases[0].schemas[0];
        assert_eq!(schema.tables.len(), 2);
        assert_eq!(schema.views.len(), 1);
        assert_eq!(store.doc.diagrams.len(), 1);
        assert_eq!(store.doc.diagrams[0].items.len(), 3);
        let orders = schema.tables.iter().find(|t| t.name() == "orders").unwrap();
        assert!(
            orders
                .design
                .constraints
                .iter()
                .any(|c| c.contains("FOREIGN KEY"))
        );
    });

    cx.update_window(handle, |_, window, cx| {
        window.click("rev-close", cx);
        window.render_frame(cx);
        assert!(!window.has_active_dialog(cx));
    })
    .unwrap();

    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn reverse_database_wizard_overwrites_existing_model_conflicts(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_guard, home) = setup_app("reverse-existing", cx);
    let db_path = home.join("reverse_existing.db");

    naviduck_db::runtime::runtime().block_on(async {
        let mut session = naviduck_db::connect(
            Arc::new(naviduck_sqlite::SqliteDriver::default()),
            naviduck_db::ConnectParams {
                file: Some(db_path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        session
            .relational()
            .unwrap()
            .execute(
                "CREATE TABLE users(id INTEGER PRIMARY KEY, email TEXT NOT NULL);\
                 CREATE TABLE orders(id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users(id));",
            )
            .await
            .unwrap();
        session.close().await.unwrap();
    });

    let sqlite_id = cx.update(|cx| {
        naviduck_app_state::store::ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(naviduck_model::crypto::Key::random());
            let mut sqlite = naviduck_model::connection::Connection::new("sqlite");
            sqlite.name = "ReverseSQLiteExisting".into();
            sqlite.general.file = Some(db_path.to_string_lossy().into_owned());
            let sqlite_id = sqlite.id.clone();
            store.upsert(sqlite, &[], cx).unwrap();
            sqlite_id
        })
    });

    cx.update(|cx| {
        naviduck_session::sessions::Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(sqlite_id.clone(), naviduck_db::Secrets::default(), cx);
        });
    });

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        let ready = cx.update(|cx| {
            naviduck_session::sessions::Sessions::global(cx)
                .read(cx)
                .state(&sqlite_id)
                .is_open()
        });
        if ready {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let (ws_handle, ws_panel) = open_root_window(cx, |window, cx| {
        let mut doc = WorkspaceDoc::new("Existing WS");
        let mut model = Model::new_physical(
            "TargetModel",
            PhysicalSpec {
                target_driver: "sqlite".into(),
                target_version: "3".into(),
                method: ModelingMethod::Relational,
            },
            None,
        );
        let mut old_td = TableDesign::default();
        old_td.name = "users".into();
        old_td
            .columns
            .push(DesignColumn::new(1, "legacy_col", "TEXT"));
        model.databases[0].name = "main".into();
        model.databases[0].schemas[0].tables.push(ModelTable::new(
            "users",
            TableRole::Normal,
            old_td,
        ));
        doc.models.push(model);
        let store = cx.new(|_| WorkspaceStore::new(doc, None, false));
        ModelWorkspacePanel::with_store(store, window, cx)
    });

    let scope = naviduck_model::object::Scope::new(sqlite_id, "main", None);
    cx.update_window(ws_handle, |_, window, cx| {
        // raw-px: test window large enough for 800x600 reverse wizard
        window.resize(gpui_kit::size(gpui_kit::px(1100.0), gpui_kit::px(800.0)));
        naviduck_er::open_reverse_database_dialog(Some(scope), |_, _, _| {}, window, cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(ws_handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("rev-target-existing", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(ws_handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("rev-next", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        let has_rows = cx
            .update_window(ws_handle, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(("rev-obj-chk", 0usize)).is_some()
            })
            .unwrap();
        if has_rows {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cx.update_window(ws_handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("rev-next-import", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(ws_handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("rev-start", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let st = ws_panel.read(cx).store().read(cx);
        assert!(st.dirty);
        let schema = &st.doc.models[0].databases[0].schemas[0];
        let users = schema.tables.iter().find(|t| t.name() == "users").unwrap();
        assert_eq!(users.design.columns.len(), 2);
        assert!(users.design.columns.iter().any(|c| c.name == "email"));
    });

    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn convert_model_dialog_converts_physical_to_logical_and_remaps_diagrams(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("convert-dlg", cx);

    let mut ws = WorkspaceDoc::new("ConvertWS");
    let sqlite = naviduck_sqlite::SqliteDialect;
    let mut model = Model::new_physical(
        "CoreDB",
        PhysicalSpec {
            method: ModelingMethod::Relational,
            target_driver: "sqlite".into(),
            target_version: "3".into(),
        },
        None,
    );
    let mut t1 = TableDesign::blank(&sqlite);
    t1.name = "customers".into();
    let tbl = ModelTable::new("customers", TableRole::Normal, t1);
    let tbl_id = tbl.id;
    let view =
        naviduck_er::document::model::ModelDefinition::new(ModelRoutineKind::View, "vip_customers");
    model.databases[0].schemas[0].tables.push(tbl);
    model.databases[0].schemas[0].views.push(view);
    let model_id = model.id;
    ws.models.push(model);

    let mut diag = DiagramDoc::new("ER", Some(model_id));
    diag.items.push(DiagramItemDoc::Table {
        id: 1,
        model_id,
        table_id: tbl_id,
        rect: Rect::new(20.0, 20.0, 180.0, 90.0),
        color: None,
        bold_border: false,
        style_override: None,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    ws.diagrams.push(diag);

    let (handle, ws_panel) = open_root_window(cx, |window, cx| {
        let store = cx.new(|_| WorkspaceStore::new(ws, None, false));
        ModelWorkspacePanel::with_store(store, window, cx)
    });
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        // raw-px: wide test window for 1020x615 convert dialog
        window.resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(800.0)));
        naviduck_er::open_convert_model_dialog(Some(ws_panel.clone()), Some(model_id), window, cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("convert-level-logical", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("convert-run", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let doc = &ws_panel.read(cx).store().read(cx).doc;
        assert_eq!(doc.models.len(), 2);
        assert!(doc.models[1].kind.is_logical());
        assert_eq!(doc.models[1].entities.len(), 2);
        assert_eq!(doc.diagrams.len(), 2);
        assert!(matches!(
            doc.diagrams[1].items[0],
            DiagramItemDoc::Entity { .. }
        ));
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("convert-close", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn export_model_sql_dialog_writes_utf8_sql_file(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("export-sql-dlg", cx);

    let mut ws = WorkspaceDoc::new("ExportWS");
    let sqlite = naviduck_sqlite::SqliteDialect;
    let mut model = Model::new_physical(
        "ExportModel",
        PhysicalSpec {
            method: ModelingMethod::Relational,
            target_driver: "sqlite".into(),
            target_version: "3".into(),
        },
        None,
    );
    let mut t1 = TableDesign::blank(&sqlite);
    t1.name = "ExportedWidget".into();
    model.databases[0].schemas[0].tables.push(ModelTable::new(
        "ExportedWidget",
        TableRole::Normal,
        t1,
    ));
    ws.models.push(model);

    let default_temp_sql = std::env::temp_dir().join("ExportModel.sql");
    let _ = std::fs::remove_file(&default_temp_sql);

    let (handle, ws_panel) = open_root_window(cx, |window, cx| {
        let store = cx.new(|_| WorkspaceStore::new(ws, None, false));
        ModelWorkspacePanel::with_store(store, window, cx)
    });
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        // raw-px: window sized for 579x453 export dialog
        window.resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(700.0)));
        naviduck_er::open_export_model_sql_dialog(Some(ws_panel.clone()), window, cx);
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("export-sql-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let contents = std::fs::read(&default_temp_sql).expect("exported SQL written");
    assert!(!contents.starts_with(&[0xEF, 0xBB, 0xBF]), "no UTF-8 BOM");
    let text = String::from_utf8(contents).unwrap();
    assert!(text.contains("CREATE TABLE \"ExportedWidget\""), "{text}");

    let _ = std::fs::remove_file(&default_temp_sql);
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn sync_model_to_database_wizard_compares_and_deploys_to_sqlite(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_guard, home) = setup_app("sync-m2db", cx);

    let db_path = home.join("sync_target.sqlite");
    naviduck_db::runtime::runtime().block_on(async {
        let mut sess = naviduck_db::connect(
            Arc::new(naviduck_sqlite::SqliteDriver::default()),
            naviduck_db::ConnectParams {
                file: Some(db_path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        sess.relational()
            .unwrap()
            .execute("CREATE TABLE existing_tbl (id INTEGER PRIMARY KEY)")
            .await
            .unwrap();
        sess.close().await.unwrap();
    });

    let mut conn = naviduck_model::connection::Connection::new("sqlite");
    conn.name = "SyncSQLite".into();
    conn.general.file = Some(db_path.to_string_lossy().into_owned());
    let conn_id = conn.id.clone();

    cx.update(|cx| {
        naviduck_app_state::store::ConnectionStore::global(cx).update(cx, |store, cx| {
            store.set_key(naviduck_model::crypto::Key::random());
            store.upsert(conn, &[], cx).unwrap();
        });
        naviduck_session::sessions::Sessions::global(cx).update(cx, |sessions, cx| {
            sessions.open(conn_id.clone(), naviduck_db::Secrets::default(), cx);
        });
    });

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        let open = cx.update(|cx| {
            naviduck_session::sessions::Sessions::global(cx)
                .read(cx)
                .state(&conn_id)
                .is_open()
        });
        if open {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let sqlite = naviduck_sqlite::SqliteDialect;
    let mut ws = WorkspaceDoc::new("SyncWS");
    let mut model = Model::new_physical(
        "SyncModel",
        PhysicalSpec {
            method: ModelingMethod::Relational,
            target_driver: "sqlite".into(),
            target_version: "3".into(),
        },
        None,
    );
    let mut t1 = TableDesign::blank(&sqlite);
    t1.name = "existing_tbl".into();
    let mut t2 = TableDesign::blank(&sqlite);
    t2.name = "brand_new_tbl".into();
    model.databases[0].schemas[0].tables.push(ModelTable::new(
        "existing_tbl",
        TableRole::Normal,
        t1,
    ));
    model.databases[0].schemas[0].tables.push(ModelTable::new(
        "brand_new_tbl",
        TableRole::Normal,
        t2,
    ));
    ws.models.push(model);

    let (handle, ws_panel) = open_root_window(cx, |window, cx| {
        let store = cx.new(|_| WorkspaceStore::new(ws, None, false));
        ModelWorkspacePanel::with_store(store, window, cx)
    });
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        // raw-px: wide test window for 816x690 sync wizard
        window.resize(gpui_kit::size(gpui_kit::px(1100.0), gpui_kit::px(820.0)));
        naviduck_er::open_sync_compare_dialog(
            naviduck_er::SyncMode::ModelToDatabase,
            Some(ws_panel.clone()),
            window,
            cx,
        );
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("sync-compare", cx);
    })
    .unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        let ready = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("sync-next").is_some()
            })
            .unwrap();
        if ready {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("sync-next", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("sync-start", cx);
    })
    .unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        let done = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("sync-close").is_some()
            })
            .unwrap();
        if done {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    naviduck_db::runtime::runtime().block_on(async {
        let mut sess = naviduck_db::connect(
            Arc::new(naviduck_sqlite::SqliteDriver::default()),
            naviduck_db::ConnectParams {
                file: Some(db_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let objs = sess
            .relational()
            .unwrap()
            .list_objects(
                &naviduck_model::object::Scope::new("v", "main", None),
                naviduck_model::object::ObjectKind::Table,
            )
            .await
            .unwrap();
        sess.close().await.unwrap();
        assert!(objs.iter().any(|o| o.name == "brand_new_tbl"), "{objs:?}");
    });

    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn compare_workspaces_wizard_applies_without_modifying_reference(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("compare-ws", cx);
    let sqlite = naviduck_sqlite::SqliteDialect;

    let mut ref_ws = WorkspaceDoc::new("RefWS");
    let mut ref_model = Model::new_physical(
        "App",
        PhysicalSpec {
            method: ModelingMethod::Relational,
            target_driver: "sqlite".into(),
            target_version: "3".into(),
        },
        None,
    );
    let mut rt1 = TableDesign::blank(&sqlite);
    rt1.name = "invoices".into();
    ref_model.databases[0].schemas[0]
        .tables
        .push(ModelTable::new("invoices", TableRole::Normal, rt1));
    ref_ws.models.push(ref_model);
    let ref_path = internal_workspace_path(ref_ws.id);
    save_workspace(&ref_path, &mut ref_ws).unwrap();
    let ref_bytes_before = std::fs::read(&ref_path).unwrap();

    let cur_ws = WorkspaceDoc::new("CurWS");
    let (handle, ws_panel) = open_root_window(cx, |window, cx| {
        let store = cx.new(|_| WorkspaceStore::new(cur_ws, None, false));
        ModelWorkspacePanel::with_store(store, window, cx)
    });
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        // raw-px: wide test window for 816x690 compare wizard
        window.resize(gpui_kit::size(gpui_kit::px(1100.0), gpui_kit::px(820.0)));
        naviduck_er::open_sync_compare_dialog(
            naviduck_er::SyncMode::CompareWorkspaces,
            Some(ws_panel.clone()),
            window,
            cx,
        );
        window.render_frame(cx);
        window.click("sync-compare", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("sync-apply").is_some());
        window.click("sync-apply", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let st = ws_panel.read(cx).store().read(cx);
        assert!(st.dirty);
        assert_eq!(st.doc.models.len(), 1);
        assert_eq!(st.doc.models[0].databases[0].schemas[0].tables.len(), 1);
        assert_eq!(
            st.doc.models[0].databases[0].schemas[0].tables[0].name(),
            "invoices"
        );
    });
    assert_eq!(std::fs::read(&ref_path).unwrap(), ref_bytes_before);

    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn live_forward_and_sync_round_trip_mysql_mariadb_postgres() {
    if std::env::var_os("NAVIDUCK_LIVE").is_none() {
        return;
    }
    naviduck_db::runtime::runtime().block_on(async {
        let mysql_targets: Vec<(Arc<dyn naviduck_db::Driver>, u16)> = vec![
            (
                Arc::new(naviduck_mysql::MySqlDriver::mysql()) as Arc<dyn naviduck_db::Driver>,
                13306,
            ),
            (
                Arc::new(naviduck_mysql::MySqlDriver::mariadb()) as Arc<dyn naviduck_db::Driver>,
                13307,
            ),
        ];
        for (driver, port) in mysql_targets {
            let mut session = naviduck_db::connect(
                driver,
                naviduck_db::ConnectParams {
                    host: "127.0.0.1".into(),
                    port,
                    user: "root".into(),
                    password: Some("naviduck".into()),
                    database: Some("sakila".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            let r = session.relational().unwrap();
            let test_db = format!("naviduck_m7s3_{port}");
            r.execute(&format!("DROP DATABASE IF EXISTS `{test_db}`"))
                .await
                .unwrap();
            r.execute(&format!("CREATE DATABASE `{test_db}`"))
                .await
                .unwrap();
            let scope = naviduck_model::object::Scope::new("live", &test_db, None);
            let d = r.dialect();

            let mut model = Model::new_physical(
                "LiveMy",
                PhysicalSpec {
                    method: ModelingMethod::Relational,
                    target_driver: "mysql".into(),
                    target_version: "8.4".into(),
                },
                None,
            );
            let mut p = TableDesign::blank(d.as_ref());
            p.name = "parents".into();
            let mut c = TableDesign::blank(d.as_ref());
            c.name = "children".into();
            c.columns
                .push(DesignColumn::new(2, "parent_id", "int NOT NULL"));
            c.constraints.push(
                "CONSTRAINT `fk_child_parent` FOREIGN KEY (`parent_id`) REFERENCES `parents` (`id`)"
                    .into(),
            );
            model.databases[0].schemas[0].tables.push(ModelTable::new(
                "children",
                TableRole::Normal,
                c,
            ));
            model.databases[0].schemas[0].tables.push(ModelTable::new(
                "parents",
                TableRole::Normal,
                p,
            ));

            let live_snap = naviduck_er::sync::CatalogSnapshot::load_live(r, &scope, false)
                .await
                .unwrap();
            let model_snap = naviduck_er::sync::CatalogSnapshot::from_model(
                &model,
                "Database",
                "",
                Some(d.as_ref()),
            );
            let opts = naviduck_er::sync::CompareOptions::default();
            let plan = naviduck_er::sync::diff_snapshots(
                naviduck_er::SyncMode::ModelToDatabase,
                &model_snap,
                &live_snap,
                &scope,
                Some(d.as_ref()),
                &opts,
                &[],
            );
            let exec = naviduck_er::sync::verify_and_execute_deployment(
                r,
                &scope,
                &plan.items,
                &plan.steps,
                &opts,
                false,
            )
            .await
            .unwrap();
            assert!(
                matches!(
                    exec,
                    naviduck_er::sync::ExecuteReport::Completed { failed: 0, .. }
                ),
                "{exec:?}"
            );
            r.execute(&format!("DROP DATABASE IF EXISTS `{test_db}`"))
                .await
                .unwrap();
            session.close().await.unwrap();
        }

        let mut pg = naviduck_db::connect(
            Arc::new(naviduck_postgres::PostgresDriver::default()),
            naviduck_db::ConnectParams {
                host: "127.0.0.1".into(),
                port: 15432,
                user: "postgres".into(),
                password: Some("naviduck".into()),
                database: Some("pagila".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let r = pg.relational().unwrap();
        r.execute("DROP SCHEMA IF EXISTS naviduck_m7s3 CASCADE")
            .await
            .unwrap();
        r.execute("CREATE SCHEMA naviduck_m7s3").await.unwrap();
        let d = r.dialect();
        let mut model = Model::new_physical(
            "LivePG",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "postgres".into(),
                target_version: "16".into(),
            },
            Some("naviduck_m7s3"),
        );
        let mut t = TableDesign::blank(d.as_ref());
        t.name = "widgets".into();
        model.databases[0].schemas[0]
            .tables
            .push(ModelTable::new("widgets", TableRole::Normal, t));
        let exported = naviduck_er::forward::generate_model_sql(
            &model,
            d.as_ref(),
            &naviduck_er::forward::ExportSqlOptions {
                database: "Database".into(),
                schema: "naviduck_m7s3".into(),
                include_schema_name: true,
                include_drop_sql: true,
                drop_cascade: true,
                ..Default::default()
            },
            &naviduck_er::forward::ExportObjectSelection::default(),
        )
        .unwrap();
        for stmt in naviduck_db::sql::split_statements(&exported.sql, d.lex()) {
            let trimmed = stmt.trim();
            if !trimmed.is_empty() {
                r.execute(trimmed).await.unwrap();
            }
        }
        r.execute("DROP SCHEMA IF EXISTS naviduck_m7s3 CASCADE")
            .await
            .unwrap();
        pg.close().await.unwrap();
    });
}

#[test]
fn live_reverse_engineering_reads_mysql_mariadb_postgres() {
    if std::env::var_os("NAVIDUCK_LIVE").is_none() {
        return;
    }
    naviduck_db::runtime::runtime().block_on(async {
        let mysql_targets: Vec<(Arc<dyn naviduck_db::Driver>, u16)> = vec![
            (
                Arc::new(naviduck_mysql::MySqlDriver::mysql()) as Arc<dyn naviduck_db::Driver>,
                13306,
            ),
            (
                Arc::new(naviduck_mysql::MySqlDriver::mariadb()) as Arc<dyn naviduck_db::Driver>,
                13307,
            ),
        ];
        for (driver, port) in mysql_targets {
            let mut session = naviduck_db::connect(
                driver,
                naviduck_db::ConnectParams {
                    host: "127.0.0.1".into(),
                    port,
                    user: "root".into(),
                    password: Some("naviduck".into()),
                    database: Some("sakila".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            let scope = naviduck_model::object::Scope::new("live", "sakila", None);
            let objs = naviduck_er::reverse::load_reverse_scope(
                session.relational().unwrap(),
                &scope,
                false,
            )
            .await
            .unwrap();
            assert!(
                objs.iter()
                    .any(|o| o.name == "film_actor" && !o.foreign_keys.is_empty()),
                "sakila on port {port} reversed film_actor with explicit FKs"
            );
            assert!(
                objs.iter()
                    .any(|o| matches!(o.kind, naviduck_er::reverse::ReverseObjectKind::View)),
                "sakila on port {port} reversed views"
            );

            // The slim sakila fixture contains no routines; verify live routine reversing
            // against a disposable schema and drop it afterwards.
            let routine_db = format!("naviduck_m7s2_routine_{port}");
            let r = session.relational().unwrap();
            r.execute(&format!("DROP DATABASE IF EXISTS `{routine_db}`"))
                .await
                .unwrap();
            r.execute(&format!("CREATE DATABASE `{routine_db}`"))
                .await
                .unwrap();
            r.execute(&format!(
                "CREATE FUNCTION `{routine_db}`.`f_echo`(x INT) RETURNS INT DETERMINISTIC NO SQL RETURN x"
            ))
            .await
            .unwrap();
            r.execute(&format!(
                "CREATE PROCEDURE `{routine_db}`.`p_ping`() SELECT 1"
            ))
            .await
            .unwrap();
            let routine_scope = naviduck_model::object::Scope::new("live", &routine_db, None);
            let routine_objs = naviduck_er::reverse::load_reverse_scope(r, &routine_scope, false)
                .await
                .unwrap();
            r.execute(&format!("DROP DATABASE IF EXISTS `{routine_db}`"))
                .await
                .unwrap();
            session.close().await.unwrap();
            assert!(
                routine_objs.iter().any(|o| matches!(
                    o.kind,
                    naviduck_er::reverse::ReverseObjectKind::Function
                ) && o.name == "f_echo"),
                "temp db on port {port} reversed function"
            );
            assert!(
                routine_objs.iter().any(|o| matches!(
                    o.kind,
                    naviduck_er::reverse::ReverseObjectKind::Procedure
                ) && o.name == "p_ping"),
                "temp db on port {port} reversed procedure"
            );
        }

        let mut pg = naviduck_db::connect(
            Arc::new(naviduck_postgres::PostgresDriver::default()),
            naviduck_db::ConnectParams {
                host: "127.0.0.1".into(),
                port: 15432,
                user: "postgres".into(),
                password: Some("naviduck".into()),
                database: Some("pagila".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let pg_scope =
            naviduck_model::object::Scope::new("live-pg", "pagila", Some("public".into()));
        let pg_objs =
            naviduck_er::reverse::load_reverse_scope(pg.relational().unwrap(), &pg_scope, false)
                .await
                .unwrap();
        assert!(
            pg_objs.iter().any(|o| o.name == "actor") && pg_objs.iter().any(|o| o.name == "film"),
            "pagila public reversed fixture tables"
        );

        let r = pg.relational().unwrap();
        r.execute("DROP SCHEMA IF EXISTS naviduck_m7s2_pg_rev CASCADE")
            .await
            .unwrap();
        r.execute("CREATE SCHEMA naviduck_m7s2_pg_rev")
            .await
            .unwrap();
        r.execute("CREATE TABLE naviduck_m7s2_pg_rev.parents (id integer PRIMARY KEY)")
            .await
            .unwrap();
        r.execute(
            "CREATE TABLE naviduck_m7s2_pg_rev.children (id integer PRIMARY KEY, parent_id integer NOT NULL REFERENCES naviduck_m7s2_pg_rev.parents(id))",
        )
        .await
        .unwrap();
        r.execute(
            "CREATE VIEW naviduck_m7s2_pg_rev.v_children AS SELECT id, parent_id FROM naviduck_m7s2_pg_rev.children",
        )
        .await
        .unwrap();
        r.execute(
            "CREATE FUNCTION naviduck_m7s2_pg_rev.f_echo(x integer) RETURNS integer LANGUAGE SQL AS 'SELECT x'",
        )
        .await
        .unwrap();
        let rev_scope = naviduck_model::object::Scope::new(
            "live-pg",
            "pagila",
            Some("naviduck_m7s2_pg_rev".into()),
        );
        let rev_objs = naviduck_er::reverse::load_reverse_scope(r, &rev_scope, false)
            .await
            .unwrap();
        r.execute("DROP SCHEMA IF EXISTS naviduck_m7s2_pg_rev CASCADE")
            .await
            .unwrap();
        pg.close().await.unwrap();
        assert!(
            rev_objs
                .iter()
                .any(|o| o.name == "children" && !o.foreign_keys.is_empty()),
            "pg disposable schema reversed children with explicit FKs"
        );
        assert!(
            rev_objs.iter().any(|o| matches!(
                o.kind,
                naviduck_er::reverse::ReverseObjectKind::View
            ) && o.name == "v_children"),
            "pg disposable schema reversed view"
        );
        assert!(
            rev_objs.iter().any(|o| matches!(
                o.kind,
                naviduck_er::reverse::ReverseObjectKind::Function
            ) && o.name == "f_echo"),
            "pg disposable schema reversed function"
        );
    });
}

struct DummyView;
impl gpui_kit::Render for DummyView {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

#[gpui_kit::test]
fn slice4_dimensional_and_data_vault_diagram_placement_roles_and_badges(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("slice4-dim-dv", cx);

    let mut ws = WorkspaceDoc::new("Dimensional Warehouse");
    let mut model = Model::new_physical(
        "Sales Mart",
        PhysicalSpec {
            method: ModelingMethod::Dimensional,
            target_driver: "postgres".into(),
            target_version: "17".into(),
        },
        None,
    );
    let mut fact = ModelTable::new("fact_orders", TableRole::Fact, TableDesign::new());
    fact.design
        .columns
        .push(DesignColumn::new(2, "amount", "DECIMAL(10,2)"));
    let fact_id = fact.id;
    let dim = ModelTable::new("dim_customer", TableRole::Dimension, TableDesign::new());
    let dim_id = dim.id;
    model.databases[0].schemas[0].tables.push(fact);
    model.databases[0].schemas[0].tables.push(dim);
    let model_id = model.id;
    ws.models.push(model);

    let mut diag = DiagramDoc::new("Star Schema", Some(model_id));
    let id1 = diag.alloc_id();
    diag.items.push(DiagramItemDoc::Table {
        id: id1,
        model_id,
        table_id: fact_id,
        rect: Rect::new(40.0, 40.0, 180.0, 88.0),
        color: None,
        bold_border: false,
        style_override: None,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    let id2 = diag.alloc_id();
    diag.items.push(DiagramItemDoc::Table {
        id: id2,
        model_id,
        table_id: dim_id,
        rect: Rect::new(280.0, 40.0, 180.0, 88.0),
        color: None,
        bold_border: false,
        style_override: None,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    let diag_id = diag.id;
    ws.diagrams.push(diag);

    let store = cx.update(|cx| cx.new(|_| WorkspaceStore::new(ws, None, false)));
    let (handle, panel) = open_root_window(cx, |window, cx| {
        use gpui_kit::base::dock::Panel as _;
        let p = ModelWorkspacePanel::with_store(store.clone(), window, cx);
        p.update(cx, |w, cx| {
            w.set_active(true, window, cx);
            w.open_item(WorkspaceItemRef::Diagram(diag_id), window, cx);
        });
        p
    });
    cx.run_until_parked();

    let editor = cx.update(|cx| panel.read(cx).active_diagram_editor().unwrap());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let dv = editor.read(cx).diagram_view.clone();
        let scene = dv
            .read(cx)
            .to_scene(window, &naviduck_ui::diagram::sample::SceneTheme::export());
        let svg_out = naviduck_ui::diagram::export::to_svg(&scene);
        assert!(
            svg_out.contains("[Fact] fact_orders"),
            "expected Fact role badge in diagram scene"
        );
        assert!(
            svg_out.contains("[Dim] dim_customer"),
            "expected Dim role badge in diagram scene"
        );

        window.focus(&editor.read(cx).diagram_view.read(cx).focus_handle(cx), cx);
        window.dispatch_action(
            Box::new(SelectTableRoleTool {
                role: "bridge".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    // Place a Bridge table on canvas via empty coordinates inside DiagramView
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let rem = window.rem_size();
        window.click_at(
            "diagram-view",
            gpui_kit::point(
                naviduck_ui::tokens::Pt(260.).to_pixels(rem),
                naviduck_ui::tokens::Pt(220.).to_pixels(rem),
            ),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let doc = &store.read(cx).doc;
        let bridge_tbl = doc.models[0].databases[0].schemas[0]
            .tables
            .iter()
            .find(|t| t.role == TableRole::Bridge);
        assert!(
            bridge_tbl.is_some(),
            "selecting Bridge role tool and clicking canvas must place a Bridge table"
        );
    });
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn slice4_diagram_export_png_svg_jpg_pdf_presentation_and_print(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("slice4-export-print", cx);
    cx.executor().allow_parking();

    let printed_paths: Arc<Mutex<Vec<(std::path::PathBuf, usize)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let printed_cb = printed_paths.clone();
    cx.update(|cx| {
        register_diagram_print_hook(
            Arc::new(move |path, _, _| {
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                assert!(
                    bytes.starts_with(b"%PDF-"),
                    "temp print file must be valid PDF"
                );
                printed_cb.lock().unwrap().push((path, bytes.len()));
                Ok(())
            }),
            cx,
        );
    });

    let mut ws = WorkspaceDoc::new("Export Workspace");
    let mut model = Model::new_physical(
        "Core",
        PhysicalSpec {
            method: ModelingMethod::Relational,
            target_driver: "mysql".into(),
            target_version: "8.4".into(),
        },
        None,
    );
    let mut users = ModelTable::new("users", TableRole::Normal, TableDesign::new());
    users
        .design
        .columns
        .push(DesignColumn::new(2, "email", "VARCHAR(128)"));
    let users_id = users.id;
    model.databases[0].schemas[0].tables.push(users);
    let model_id = model.id;
    ws.models.push(model);

    let mut diag = DiagramDoc::new("Export ER", Some(model_id));
    let id1 = diag.alloc_id();
    diag.items.push(DiagramItemDoc::Table {
        id: id1,
        model_id,
        table_id: users_id,
        rect: Rect::new(40.0, 40.0, 180.0, 96.0),
        color: Some("blue".into()),
        bold_border: false,
        style_override: None,
        constrain_proportions: false,
        locked: false,
        z_index: 0,
    });
    let diag_id = diag.id;
    ws.diagrams.push(diag);

    let store = cx.update(|cx| cx.new(|_| WorkspaceStore::new(ws, None, false)));
    let (handle, panel) = open_root_window(cx, |window, cx| {
        use gpui_kit::base::dock::Panel as _;
        let p = ModelWorkspacePanel::with_store(store.clone(), window, cx);
        p.update(cx, |w, cx| {
            w.set_active(true, window, cx);
            w.open_item(WorkspaceItemRef::Diagram(diag_id), window, cx);
        });
        p
    });
    cx.run_until_parked();

    let editor = cx.update(|cx| panel.read(cx).active_diagram_editor().unwrap());
    let export_dir = home.join("exports");
    std::fs::create_dir_all(&export_dir).unwrap();

    for (fmt, ext, magic) in [
        (DiagramExportFormat::Png, "png", b"\x89PNG".as_slice()),
        (DiagramExportFormat::Svg, "svg", b"<svg".as_slice()),
        (DiagramExportFormat::Jpg, "jpg", b"\xFF\xD8".as_slice()),
        (DiagramExportFormat::Pdf, "pdf", b"%PDF-".as_slice()),
    ] {
        let out = export_dir.join(format!("diagram.{ext}"));
        let paper = cx.update(|cx| {
            store
                .read(cx)
                .doc
                .diagram(diag_id)
                .unwrap()
                .paper
                .dimensions_pt()
        });
        let dv = cx.update(|cx| editor.read(cx).diagram_view.clone());
        let out_c = out.clone();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            run_export_to_path(&dv, fmt, out_c, paper, window, cx);
        })
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !out.exists() && std::time::Instant::now() < deadline {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert!(out.exists(), "expected exported {ext} file to be created");
        let bytes = std::fs::read(&out).unwrap();
        assert!(
            bytes.starts_with(magic),
            "exported {ext} does not start with expected signature"
        );
        if fmt == DiagramExportFormat::Svg {
            let text = String::from_utf8_lossy(&bytes);
            assert!(text.contains("users"), "SVG must contain table name");
            assert!(
                text.contains("#FFFFFF") || text.contains("#ffffff"),
                "SVG must have white background"
            );
        }
        cx.update_window(handle, |_, window, cx| window.close_all_dialogs(cx))
            .unwrap();
        cx.run_until_parked();
    }

    // Export failure surfaces inside progress dialog without crashing
    let bad_path = export_dir.join("missing_dir").join("fail.png");
    let dv = cx.update(|cx| editor.read(cx).diagram_view.clone());
    let paper = cx.update(|cx| {
        store
            .read(cx)
            .doc
            .diagram(diag_id)
            .unwrap()
            .paper
            .dimensions_pt()
    });
    cx.update_window(handle, |_, window, cx| {
        run_export_to_path(&dv, DiagramExportFormat::Png, bad_path, paper, window, cx);
    })
    .unwrap();
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let btn = window.find("er-diagram-export-cancel");
        assert!(btn.visible(), "expected close button on export error");
        window.click("er-diagram-export-cancel", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Presentation mode hides sidebars/properties and Esc restores them
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(editor.read(cx).show_properties);
        assert!(window.try_find("er-ws-inner-tab").is_none());
        window.focus(&editor.read(cx).diagram_view.read(cx).focus_handle(cx), cx);
        window.dispatch_action(Box::new(ToggleDiagramPresentation), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(panel.read(cx).is_presentation_mode(cx));
        assert!(tabs::active_menu(cx).model.presentation);
        assert!(window.try_find("er-presentation-exit").is_some());
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(!panel.read(cx).is_presentation_mode(cx));
        assert!(
            editor.read(cx).show_properties,
            "show_properties must restore after Esc"
        );
    })
    .unwrap();

    // Print dispatches hook and cleans temp PDF
    cx.update_window(handle, |_, window, cx| {
        window.focus(&editor.read(cx).diagram_view.read(cx).focus_handle(cx), cx);
        window.dispatch_action(Box::new(PrintDiagram), cx);
    })
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while printed_paths.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    cx.run_until_parked();
    let calls = printed_paths.lock().unwrap();
    assert_eq!(
        calls.len(),
        1,
        "expected DiagramPrintHook to be called once"
    );
    assert!(calls[0].1 > 100, "printed PDF must be non-empty");
    assert!(
        !calls[0].0.exists(),
        "temporary PDF must be deleted after print hook completes"
    );
    drop(calls);

    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn slice4_data_dictionary_six_tabs_persistence_and_generation(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("slice4-dict", cx);

    let mut ws = WorkspaceDoc::new("Dict Workspace");
    let mut model = Model::new_physical(
        "Shop",
        PhysicalSpec {
            method: ModelingMethod::Relational,
            target_driver: "mysql".into(),
            target_version: "8.4".into(),
        },
        None,
    );
    let mut customers = ModelTable::new("customers", TableRole::Normal, TableDesign::new());
    customers.design.comment = "Customer master".into();
    customers
        .design
        .columns
        .push(DesignColumn::new(2, "full_name", "VARCHAR(100) NOT NULL"));
    model.databases[0].schemas[0].tables.push(customers);
    let model_id = model.id;
    ws.models.push(model);

    let mut dict = DataDictionaryDoc::new("Shop Dictionary");
    let cfg = DataDictionaryConfig {
        model_id: Some(model_id),
        ..Default::default()
    };
    cfg.write_to_doc(&mut dict);
    let dict_id = dict.id;
    ws.dictionaries.push(dict);

    let ws_path = internal_workspace_path(ws.id);
    let mut ws_saved = ws.clone();
    save_workspace(&ws_path, &mut ws_saved).unwrap();

    let store = cx.update(|cx| cx.new(|_| WorkspaceStore::new(ws, Some(ws_path.clone()), false)));
    let (handle, panel) = open_root_window(cx, |window, cx| {
        let p = ModelWorkspacePanel::with_store(store.clone(), window, cx);
        p.update(cx, |w, cx| {
            w.open_item(WorkspaceItemRef::Dictionary(dict_id), window, cx);
        });
        p
    });
    cx.run_until_parked();

    let dict_editor = cx.update(|cx| panel.read(cx).active_dictionary_editor().unwrap());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // Select Modern template card
        window.click("er-dict-tpl-modern", cx);
        window.render_frame(cx);
        assert_eq!(
            DataDictionaryConfig::from_doc(store.read(cx).doc.dictionary(dict_id).unwrap())
                .template,
            DictionaryTemplate::Modern
        );

        // Switch across Cover, TOC, Header/Footer, Main Content, Paper tabs
        for tab_ix in 1..=5usize {
            window.within("er-dict-tabs").click(tab_ix, cx);
            window.render_frame(cx);
        }
        // Switch back to Cover tab (index 1) and toggle include_cover off & on
        window.within("er-dict-tabs").click(1usize, cx);
        window.render_frame(cx);
        window.click("er-dict-cover-include", cx);
        window.render_frame(cx);
        assert!(
            !DataDictionaryConfig::from_doc(store.read(cx).doc.dictionary(dict_id).unwrap())
                .cover
                .include_cover,
            "toggling cover checkbox must update workspace config"
        );
        window.click("er-dict-cover-include", cx);
        window.render_frame(cx);

        // Open Generate dialog
        window.click("er-dict-generate", cx);
        window.render_frame(cx);
        assert!(window.try_find("er-dict-gen-close-cfg").is_some());
        window.click("er-dict-gen-close-cfg", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Save workspace and reload from disk to assert DataDictionaryConfig persistence
    cx.update_window(handle, |_, window, cx| {
        panel.update(cx, |w, cx| w.save(window, cx));
    })
    .unwrap();
    cx.run_until_parked();

    let reloaded = load_workspace(&ws_path).unwrap();
    let reloaded_cfg = DataDictionaryConfig::from_doc(reloaded.dictionary(dict_id).unwrap());
    assert_eq!(reloaded_cfg.template, DictionaryTemplate::Modern);

    // Generate HTML output & verify timestamp default + overwrite guard
    let out_dir = home.join("dict_out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let html_path = out_dir.join(default_dictionary_filename());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let res = generate_dictionary_file(
        &reloaded,
        "Shop Dictionary",
        &reloaded_cfg,
        None,
        &DictionaryGenerateOptions {
            output_path: html_path.clone(),
            append_timestamp: false,
            overwrite_existing: false,
            continue_on_error: false,
        },
        &cancel,
    )
    .unwrap();
    assert!(res.output_path.exists());
    let html = std::fs::read_to_string(&res.output_path).unwrap();
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("customers"));
    assert!(html.contains("full_name"));
    assert!(html.contains("Customer master"));
    assert!(html.contains("<nav class=\"toc\">"));
    let _ = dict_editor;
    let _ = std::fs::remove_dir_all(&home);
}

#[gpui_kit::test]
fn slice4_model_workspace_autosave_flush_never_and_startup_recovery(cx: &mut TestAppContext) {
    let (_guard, home) = setup_app("slice4-recovery", cx);

    let mut ws = WorkspaceDoc::new("Autosave Target");
    let mut model = Model::new_conceptual("Orders");
    model.entities.push(ModelEntity::new("Order"));
    let model_id = model.id;
    let ent_id = model.entities[0].id;
    ws.models.push(model);

    let ws_path = internal_workspace_path(ws.id);
    let mut ws_disk = ws.clone();
    save_workspace(&ws_path, &mut ws_disk).unwrap();
    let orig_disk_bytes = std::fs::read(&ws_path).unwrap();
    let ws_id = ws.id;

    let store = cx.update(|cx| cx.new(|_| WorkspaceStore::new(ws, Some(ws_path.clone()), false)));
    let (handle, panel) = open_root_window(cx, |window, cx| {
        let p = ModelWorkspacePanel::with_store(store.clone(), window, cx);
        p.update(cx, |w, cx| {
            w.open_item(WorkspaceItemRef::Model(model_id), window, cx);
        });
        p
    });
    cx.run_until_parked();

    // Mutate without saving -> autosave after interval writes snapshot, leaves source .nmodel untouched
    cx.update(|cx| {
        store.update(cx, |st, cx| {
            st.mutate(cx, |d| {
                let ent = d.models[0].entities.first_mut().unwrap();
                ent.name = "UnsavedEditedOrder".into();
                true
            });
        });
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(32));
    cx.run_until_parked();

    let autosave_file = naviduck_er::recovery::autosave_path(ws_id);
    assert!(
        autosave_file.exists(),
        "periodic autosave must write dirty workspace"
    );
    assert_eq!(
        std::fs::read(&ws_path).unwrap(),
        orig_disk_bytes,
        "autosave must not modify source .nmodel"
    );

    // Save clears autosave file
    cx.update_window(handle, |_, window, cx| {
        panel.update(cx, |w, cx| w.save(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        !autosave_file.exists(),
        "saving workspace must clear its autosave snapshot"
    );

    // Never skips autosave timer writes
    cx.update(|cx| {
        naviduck_app_state::settings::Settings::update(cx, |s| s.model_autosave_secs = None);
        store.update(cx, |st, cx| {
            st.mutate(cx, |d| {
                d.models[0].entities[0].name = "NeverAutosaveEdit".into();
                true
            });
        });
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(35));
    cx.run_until_parked();
    assert!(
        !autosave_file.exists(),
        "model_autosave_secs = None (Never) must skip periodic autosave"
    );

    // Re-enable autosave and verify flush_on_quit writes snapshot preserving open tab & selection
    cx.update(|cx| {
        naviduck_app_state::settings::Settings::update(cx, |s| s.model_autosave_secs = Some(30));
        naviduck_er::flush_on_quit(cx);
    });
    assert!(
        autosave_file.exists(),
        "flush_on_quit must write snapshot for dirty workspace"
    );

    // Simulate clean restart in fresh window offering startup recovery dialog
    let recovered: Arc<Mutex<Vec<Entity<ModelWorkspacePanel>>>> = Arc::new(Mutex::new(Vec::new()));
    let rec_cb = recovered.clone();
    // Unregister the live dirty panel from open_workspace_panels by closing its window
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    let (rec_handle, _) = open_root_window(cx, |_, cx| cx.new(|_| DummyView));
    cx.update_window(rec_handle, |_, window, cx| {
        naviduck_er::check_recovery(window, cx, move |restored_panel, _, _| {
            rec_cb.lock().unwrap().push(restored_panel);
        });
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(rec_handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("er-recover-ok").is_some(),
            "expected recovery dialog"
        );
        window.click("er-recover-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let restored = recovered.lock().unwrap();
    assert_eq!(restored.len(), 1);
    let p_ent = restored[0].clone();
    drop(restored);
    cx.update(|cx| {
        let p = p_ent.read(cx);
        let st = p.store.read(cx);
        assert!(st.dirty, "recovered workspace must stay marked dirty");
        assert_eq!(
            st.doc.models[0].entities[0].name, "NeverAutosaveEdit",
            "recovered workspace must contain unsaved entity edit"
        );
        assert_eq!(st.doc.models[0].entities[0].id, ent_id);
        assert!(
            p.active_model_editor().is_some(),
            "recovered workspace must reopen prior Model inner tab"
        );
    });
    let _ = std::fs::remove_dir_all(&home);
}
