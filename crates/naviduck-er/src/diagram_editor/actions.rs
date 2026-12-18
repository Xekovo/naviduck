//! Canvas manipulation commands, clipboard serialization, align/distribute, auto-layout
//! integration, and context menus for `DiagramEditorView` (`70-models-er.md` §6).

use std::collections::{HashMap, HashSet};

use gpui_kit::component::native_menu::NativeMenu;
use naviduck_session::DriverRegistry;
use naviduck_ui::tokens;
use naviduck_util::diagram::{
    Align, AutoLayoutOptions, Axis, LayoutEdge, LayoutNode, Point, Rect, Size, align, auto_layout,
    distribute, snap_to_grid,
};
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::document::WorkspaceDoc;
use crate::document::ddl::{definition_ddl_preview, entity_summary_preview, table_ddl_preview};
use crate::document::diagram::{
    ConnectorSourceKey, DiagramDoc, DiagramGroupDoc, DiagramItemDoc, DiagramLayerDoc, SymbolStyle,
};
use crate::document::model::ModelObjectRef;

gpui_kit::actions!(
    er_diagram,
    [
        CtxCut,
        CtxCopy,
        CtxPaste,
        CtxRemoveFromDiagram,
        CtxDeleteFromModel,
        CtxAlignLeft,
        CtxAlignCenterX,
        CtxAlignRight,
        CtxAlignTop,
        CtxAlignCenterY,
        CtxAlignBottom,
        CtxDistributeH,
        CtxDistributeV,
        CtxBringToFront,
        CtxSendToBack,
        CtxGroup,
        CtxUngroup,
        CtxLock,
        CtxUnlock,
        CtxSizeToFit,
        CtxGoToRefTable,
        CtxRerouteConnector,
        CtxSelectConnected,
        CtxSelectAllRelationships,
        CtxSelectAllLayers,
        CtxDesignObject,
    ]
);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClipboardPayload {
    pub origin: Point,
    pub items: Vec<DiagramItemDoc>,
    pub layers: Vec<DiagramLayerDoc>,
    pub ddl_text: String,
}

fn unlocked_movable_rect(diagram: &DiagramDoc, id: u64) -> Option<Rect> {
    if let Some(item) = diagram.items.iter().find(|i| i.id() == id)
        && !item.locked()
    {
        return Some(item.rect());
    }
    if let Some(layer) = diagram.layers.iter().find(|l| l.id == id)
        && !layer.locked
    {
        return Some(layer.rect);
    }
    None
}

fn set_movable_origin(diagram: &mut DiagramDoc, id: u64, origin: Point) -> bool {
    if let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) {
        if item.locked() {
            return false;
        }
        item.set_origin(origin);
        return true;
    }
    if let Some(layer) = diagram.layers.iter_mut().find(|l| l.id == id) {
        if layer.locked {
            return false;
        }
        layer.rect.x = origin.x;
        layer.rect.y = origin.y;
        return true;
    }
    false
}

pub fn align_selected(diagram: &mut DiagramDoc, selected: &[u64], kind: Align) -> bool {
    let mut ids = Vec::new();
    let mut rects = Vec::new();
    for &id in selected {
        if let Some(r) = unlocked_movable_rect(diagram, id) {
            ids.push(id);
            rects.push(r);
        }
    }
    if ids.len() < 2 {
        return false;
    }
    let origins = align(&rects, kind);
    let mut changed = false;
    for (id, origin) in ids.into_iter().zip(origins) {
        let snapped = if diagram.snap_to_grid {
            Point::new(
                snap_to_grid(origin.x, tokens::diagram::GRID_SIZE.0),
                snap_to_grid(origin.y, tokens::diagram::GRID_SIZE.0),
            )
        } else {
            origin
        };
        if set_movable_origin(diagram, id, snapped) {
            changed = true;
        }
    }
    changed
}

pub fn distribute_selected(diagram: &mut DiagramDoc, selected: &[u64], axis: Axis) -> bool {
    let mut entries: Vec<(u64, Rect)> = selected
        .iter()
        .copied()
        .filter_map(|id| unlocked_movable_rect(diagram, id).map(|r| (id, r)))
        .collect();
    if entries.len() < 3 {
        return false;
    }
    entries.sort_by(|a, b| match axis {
        Axis::Horizontal => a.1.x.total_cmp(&b.1.x),
        Axis::Vertical => a.1.y.total_cmp(&b.1.y),
    });
    let rects: Vec<Rect> = entries.iter().map(|(_, r)| *r).collect();
    let origins = distribute(&rects, axis);
    let mut changed = false;
    for ((id, _), origin) in entries.into_iter().zip(origins) {
        if set_movable_origin(diagram, id, origin) {
            changed = true;
        }
    }
    changed
}

pub fn bring_to_front(diagram: &mut DiagramDoc, selected: &[u64]) -> bool {
    let max_z = diagram
        .items
        .iter()
        .map(DiagramItemDoc::z_index)
        .chain(diagram.layers.iter().map(|l| l.z_index))
        .max()
        .unwrap_or(0);
    let mut next_z = max_z + 1;
    let mut changed = false;
    for &id in selected {
        if let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) {
            item.set_z_index(next_z);
            next_z += 1;
            changed = true;
        } else if let Some(layer) = diagram.layers.iter_mut().find(|l| l.id == id) {
            layer.z_index = next_z;
            next_z += 1;
            changed = true;
        }
    }
    changed
}

pub fn send_to_back(diagram: &mut DiagramDoc, selected: &[u64]) -> bool {
    let min_z = diagram
        .items
        .iter()
        .map(DiagramItemDoc::z_index)
        .chain(diagram.layers.iter().map(|l| l.z_index))
        .min()
        .unwrap_or(0);
    let mut next_z = min_z - (selected.len() as i32).max(1);
    let mut changed = false;
    for &id in selected {
        if let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) {
            item.set_z_index(next_z);
            next_z += 1;
            changed = true;
        } else if let Some(layer) = diagram.layers.iter_mut().find(|l| l.id == id) {
            layer.z_index = next_z;
            next_z += 1;
            changed = true;
        }
    }
    changed
}

pub fn group_selected(diagram: &mut DiagramDoc, selected: &[u64]) -> bool {
    let members: Vec<u64> = selected
        .iter()
        .copied()
        .filter(|id| {
            diagram.items.iter().any(|i| i.id() == *id)
                || diagram.layers.iter().any(|l| l.id == *id)
        })
        .collect();
    if members.len() < 2 {
        return false;
    }
    for g in &mut diagram.groups {
        g.member_ids.retain(|m| !members.contains(m));
    }
    diagram.groups.retain(|g| g.member_ids.len() >= 2);
    let id = diagram.alloc_id();
    diagram.groups.push(DiagramGroupDoc {
        id,
        member_ids: members,
    });
    true
}

pub fn ungroup_selected(diagram: &mut DiagramDoc, selected: &[u64]) -> bool {
    let before = diagram.groups.len();
    diagram
        .groups
        .retain(|g| !g.member_ids.iter().any(|m| selected.contains(m)));
    diagram.groups.len() != before
}

pub fn set_locked_selected(diagram: &mut DiagramDoc, selected: &[u64], locked: bool) -> bool {
    let mut changed = false;
    for &id in selected {
        if let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id)
            && item.locked() != locked
        {
            item.set_locked(locked);
            changed = true;
        } else if let Some(layer) = diagram.layers.iter_mut().find(|l| l.id == id)
            && layer.locked != locked
        {
            layer.locked = locked;
            changed = true;
        } else if let Some(conn) = diagram.connectors.iter_mut().find(|c| c.id == id)
            && conn.locked != locked
        {
            conn.locked = locked;
            changed = true;
        }
    }
    changed
}

pub fn fitted_card_size(
    doc: &WorkspaceDoc,
    diagram: &DiagramDoc,
    item: &DiagramItemDoc,
) -> Option<Size> {
    let header_h = tokens::diagram::NODE_HEADER_HEIGHT.0;
    let row_h = tokens::diagram::NODE_ROW_HEIGHT.0;
    let min_w = tokens::diagram::NODE_MIN_WIDTH.0;
    let min_h = tokens::diagram::NODE_MIN_HEIGHT.0;

    let style_for = |ov: Option<SymbolStyle>| match ov.unwrap_or(diagram.symbol_style) {
        SymbolStyle::Compact => true,
        SymbolStyle::Auto | SymbolStyle::Standard => false,
    };

    match item {
        DiagramItemDoc::Table {
            model_id,
            table_id,
            style_override,
            ..
        } => {
            let model = doc.model(*model_id)?;
            let (_, _, table) = model.find_table(*table_id)?;
            let compact = style_for(*style_override);
            let rows = if compact {
                0
            } else {
                table.design.columns.len()
            };
            let max_chars = table
                .design
                .columns
                .iter()
                .fold(table.name().len(), |acc, c| {
                    acc.max(c.name.len() + c.definition.len() + 3)
                });
            let w = ((max_chars as f32) * 7.2 + 48.0).clamp(min_w, 340.0);
            let h = (header_h + (rows as f32) * row_h + 10.0).max(min_h);
            Some(Size::new(w, h))
        }
        DiagramItemDoc::View {
            model_id, view_id, ..
        } => {
            let model = doc.model(*model_id)?;
            let (_, _, view) = model.find_view(*view_id)?;
            let w = ((view.name.len() as f32) * 7.5 + 56.0).clamp(min_w, 280.0);
            Some(Size::new(w, header_h + row_h + 12.0))
        }
        DiagramItemDoc::Function {
            model_id,
            routine_id,
            ..
        } => {
            let model = doc.model(*model_id)?;
            let (_, _, routine) = model.find_routine(*routine_id)?;
            let w = ((routine.name.len() as f32) * 7.5 + 56.0).clamp(min_w, 280.0);
            Some(Size::new(w, header_h + row_h + 12.0))
        }
        DiagramItemDoc::Entity {
            model_id,
            entity_id,
            style_override,
            ..
        } => {
            let model = doc.model(*model_id)?;
            let ent = model.find_entity(*entity_id)?;
            let compact = style_for(*style_override);
            let rows = if compact { 0 } else { ent.attributes.len() };
            let max_chars = ent.attributes.iter().fold(ent.name.len(), |acc, a| {
                acc.max(a.name.len() + a.logical_type.to_string().len() + 3)
            });
            let w = ((max_chars as f32) * 7.2 + 48.0).clamp(min_w, 340.0);
            let h = (header_h + (rows as f32) * row_h + 10.0).max(min_h);
            Some(Size::new(w, h))
        }
        DiagramItemDoc::Note {
            text, font_size, ..
        } => {
            let longest = text.lines().map(|l| l.len()).max().unwrap_or(6);
            let lines = text.lines().count().max(1);
            let w = ((longest as f32) * (*font_size * 0.62) + 28.0).clamp(min_w, 360.0);
            let h = ((lines as f32) * (*font_size * 1.4) + 20.0).max(min_h);
            Some(Size::new(w, h))
        }
        _ => None,
    }
}

pub fn size_to_fit_selected(doc: &mut WorkspaceDoc, diagram_id: Uuid, selected: &[u64]) -> bool {
    let sizes: Vec<(u64, Size)> = {
        let Some(diagram) = doc.diagram(diagram_id) else {
            return false;
        };
        selected
            .iter()
            .copied()
            .filter_map(|id| {
                let item = diagram.items.iter().find(|i| i.id() == id)?;
                if item.locked() {
                    return None;
                }
                fitted_card_size(doc, diagram, item).map(|sz| (id, sz))
            })
            .collect()
    };
    if sizes.is_empty() {
        return false;
    }
    let Some(diagram) = doc.diagram_mut(diagram_id) else {
        return false;
    };
    let mut changed = false;
    for (id, sz) in sizes {
        if let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) {
            let mut r = item.rect();
            r.width = sz.width;
            r.height = sz.height;
            item.set_rect(r);
            changed = true;
        }
    }
    changed
}

pub fn reroute_connectors(diagram: &mut DiagramDoc, selected: &[u64]) -> bool {
    let mut changed = false;
    for conn in &mut diagram.connectors {
        if (selected.is_empty() || selected.contains(&conn.id))
            && !conn.locked
            && (!conn.waypoints.is_empty() || conn.start_offset != 0.0 || conn.end_offset != 0.0)
        {
            conn.waypoints.clear();
            conn.start_offset = 0.0;
            conn.end_offset = 0.0;
            changed = true;
        }
    }
    changed
}

pub fn find_diagram_connector_endpoints(
    doc: &WorkspaceDoc,
    diagram: &DiagramDoc,
) -> Vec<(u64, u64, u64, Option<Uuid>)> {
    let mut table_item_id: HashMap<Uuid, u64> = HashMap::new();
    let mut entity_item_id: HashMap<Uuid, u64> = HashMap::new();
    for item in &diagram.items {
        match item {
            DiagramItemDoc::Table { id, table_id, .. } => {
                table_item_id.insert(*table_id, *id);
            }
            DiagramItemDoc::Entity { id, entity_id, .. } => {
                entity_item_id.insert(*entity_id, *id);
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    for conn in &diagram.connectors {
        match &conn.source {
            ConnectorSourceKey::ForeignKey {
                from_table,
                to_table,
                ..
            } => {
                if let (Some(&a), Some(&b)) =
                    (table_item_id.get(from_table), table_item_id.get(to_table))
                {
                    out.push((conn.id, a, b, Some(*to_table)));
                }
            }
            ConnectorSourceKey::Relationship { relationship_id } => {
                for model in &doc.models {
                    if let Some(rel) = model.find_relationship(*relationship_id)
                        && let (Some(&a), Some(&b)) = (
                            entity_item_id.get(&rel.from_entity),
                            entity_item_id.get(&rel.to_entity),
                        )
                    {
                        out.push((conn.id, a, b, Some(rel.to_entity)));
                        break;
                    }
                }
            }
        }
    }
    out
}

pub fn select_connected(doc: &WorkspaceDoc, diagram: &DiagramDoc, seed: u64) -> Vec<u64> {
    let mut out = HashSet::new();
    out.insert(seed);
    for (_, a, b, _) in find_diagram_connector_endpoints(doc, diagram) {
        if a == seed || b == seed {
            out.insert(a);
            out.insert(b);
        }
    }
    for item in &diagram.items {
        if let DiagramItemDoc::Shape {
            act_as_connector: true,
            from_item,
            to_item,
            ..
        } = item
            && (*from_item == Some(seed) || *to_item == Some(seed))
        {
            if let Some(f) = from_item {
                out.insert(*f);
            }
            if let Some(t) = to_item {
                out.insert(*t);
            }
        }
    }
    out.into_iter().collect()
}

pub fn select_all_relationships(diagram: &DiagramDoc) -> Vec<u64> {
    diagram.connectors.iter().map(|c| c.id).collect()
}

pub fn select_all_layers(diagram: &DiagramDoc) -> Vec<u64> {
    diagram.layers.iter().map(|l| l.id).collect()
}

pub fn apply_auto_layout(
    doc: &mut WorkspaceDoc,
    diagram_id: Uuid,
    options: &AutoLayoutOptions,
) -> bool {
    let (nodes, edges, fitted) = {
        let Some(diagram) = doc.diagram(diagram_id) else {
            return false;
        };
        if diagram.items.is_empty() {
            return false;
        }
        let mut fitted_sizes: HashMap<u64, Size> = HashMap::new();
        if options.auto_size_to_fit {
            for item in &diagram.items {
                if !item.locked()
                    && let Some(sz) = fitted_card_size(doc, diagram, item)
                {
                    fitted_sizes.insert(item.id(), sz);
                }
            }
        }
        let nodes: Vec<LayoutNode> = diagram
            .items
            .iter()
            .filter(|i| !i.locked())
            .map(|i| {
                let sz = fitted_sizes
                    .get(&i.id())
                    .copied()
                    .unwrap_or_else(|| i.rect().size());
                LayoutNode {
                    id: i.id(),
                    size: sz,
                }
            })
            .collect();
        let node_ids: HashSet<u64> = nodes.iter().map(|n| n.id).collect();
        let mut edges: Vec<LayoutEdge> = find_diagram_connector_endpoints(doc, diagram)
            .into_iter()
            .filter(|(_, a, b, _)| node_ids.contains(a) && node_ids.contains(b))
            .map(|(_, from, to, _)| LayoutEdge { from, to })
            .collect();
        for item in &diagram.items {
            if let DiagramItemDoc::Shape {
                from_item: Some(f),
                to_item: Some(t),
                act_as_connector: true,
                ..
            } = item
                && node_ids.contains(f)
                && node_ids.contains(t)
            {
                edges.push(LayoutEdge { from: *f, to: *t });
            }
        }
        (nodes, edges, fitted_sizes)
    };

    if nodes.is_empty() {
        return false;
    }

    let placed = auto_layout(&nodes, &edges, options);
    let Some(diagram) = doc.diagram_mut(diagram_id) else {
        return false;
    };

    for (id, sz) in fitted {
        if let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) {
            let mut r = item.rect();
            r.width = sz.width;
            r.height = sz.height;
            item.set_rect(r);
        }
    }

    let grid = tokens::diagram::GRID_SIZE.0;
    for (id, pt) in placed {
        let pt = if diagram.snap_to_grid {
            Point::new(snap_to_grid(pt.x, grid), snap_to_grid(pt.y, grid))
        } else {
            pt
        };
        if let Some(item) = diagram.items.iter_mut().find(|i| i.id() == id) {
            item.set_origin(pt);
        }
    }

    for conn in &mut diagram.connectors {
        conn.waypoints.clear();
    }

    if options.auto_dimension {
        let mut max_x = 0.0_f32;
        let mut max_y = 0.0_f32;
        for item in &diagram.items {
            let r = item.rect();
            max_x = max_x.max(r.right() + 40.0);
            max_y = max_y.max(r.bottom() + 40.0);
        }
        let page = diagram.paper.dimensions_pt();
        if page.width > 0.0 && page.height > 0.0 {
            diagram.pages_x = ((max_x / page.width).ceil() as u32).clamp(1, 20);
            diagram.pages_y = ((max_y / page.height).ceil() as u32).clamp(1, 20);
        }
    }
    true
}

pub fn copy_selection(
    doc: &WorkspaceDoc,
    diagram: &DiagramDoc,
    selected: &[u64],
    app: Option<&gpui_kit::App>,
) -> Option<ClipboardPayload> {
    let items: Vec<DiagramItemDoc> = diagram
        .items
        .iter()
        .filter(|i| selected.contains(&i.id()))
        .cloned()
        .collect();
    let layers: Vec<DiagramLayerDoc> = diagram
        .layers
        .iter()
        .filter(|l| selected.contains(&l.id))
        .cloned()
        .collect();
    if items.is_empty() && layers.is_empty() {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut ddl_chunks = Vec::new();
    for item in &items {
        let r = item.rect();
        min_x = min_x.min(r.x);
        min_y = min_y.min(r.y);
        match item {
            DiagramItemDoc::Table {
                model_id, table_id, ..
            } => {
                if let Some(m) = doc.model(*model_id)
                    && let Some((db, sc, tbl)) = m.find_table(*table_id)
                {
                    let sc_name = (!sc.name.is_empty()).then_some(sc.name.as_str());
                    if let Some(cx) = app
                        && let Some(d) = m
                            .kind
                            .target_driver()
                            .and_then(|id| DriverRegistry::dialect(cx, id))
                    {
                        ddl_chunks.push(table_ddl_preview(tbl, &db.name, sc_name, d.as_ref()));
                    } else {
                        ddl_chunks.push(format!("-- Table {}", tbl.name()));
                    }
                }
            }
            DiagramItemDoc::View {
                model_id, view_id, ..
            } => {
                if let Some(m) = doc.model(*model_id)
                    && let Some((db, sc, view)) = m.find_view(*view_id)
                {
                    let sc_name = (!sc.name.is_empty()).then_some(sc.name.as_str());
                    if let Some(cx) = app
                        && let Some(d) = m
                            .kind
                            .target_driver()
                            .and_then(|id| DriverRegistry::dialect(cx, id))
                    {
                        ddl_chunks.push(definition_ddl_preview(
                            view,
                            &db.name,
                            sc_name,
                            d.as_ref(),
                        ));
                    } else {
                        ddl_chunks.push(format!("-- View {}\n{}", view.name, view.body));
                    }
                }
            }
            DiagramItemDoc::Function {
                model_id,
                routine_id,
                ..
            } => {
                if let Some(m) = doc.model(*model_id)
                    && let Some((db, sc, r)) = m.find_routine(*routine_id)
                {
                    let sc_name = (!sc.name.is_empty()).then_some(sc.name.as_str());
                    if let Some(cx) = app
                        && let Some(d) = m
                            .kind
                            .target_driver()
                            .and_then(|id| DriverRegistry::dialect(cx, id))
                    {
                        ddl_chunks.push(definition_ddl_preview(r, &db.name, sc_name, d.as_ref()));
                    } else {
                        ddl_chunks.push(format!("-- Function {}\n{}", r.name, r.body));
                    }
                }
            }
            DiagramItemDoc::Entity {
                model_id,
                entity_id,
                ..
            } => {
                if let Some(m) = doc.model(*model_id)
                    && let Some(ent) = m.find_entity(*entity_id)
                {
                    ddl_chunks.push(entity_summary_preview(ent, m));
                }
            }
            DiagramItemDoc::Note { text, .. } => ddl_chunks.push(text.clone()),
            _ => {}
        }
    }
    for layer in &layers {
        min_x = min_x.min(layer.rect.x);
        min_y = min_y.min(layer.rect.y);
    }

    Some(ClipboardPayload {
        origin: Point::new(min_x, min_y),
        items,
        layers,
        ddl_text: ddl_chunks.join("\n\n"),
    })
}

pub fn paste_clipboard(
    diagram: &mut DiagramDoc,
    payload: &ClipboardPayload,
    anchor: Option<Point>,
) -> Vec<u64> {
    let target_origin =
        anchor.unwrap_or_else(|| Point::new(payload.origin.x + 24.0, payload.origin.y + 24.0));
    let dx = target_origin.x - payload.origin.x;
    let dy = target_origin.y - payload.origin.y;

    let mut id_map: HashMap<u64, u64> = HashMap::new();
    for item in &payload.items {
        id_map.insert(item.id(), diagram.alloc_id());
    }
    for layer in &payload.layers {
        id_map.insert(layer.id, diagram.alloc_id());
    }

    let mut new_ids = Vec::new();
    for mut item in payload.items.iter().cloned() {
        let new_id = id_map[&item.id()];
        item.set_id(new_id);
        let cur = item.rect().origin();
        item.set_origin(Point::new(cur.x + dx, cur.y + dy));
        if let DiagramItemDoc::Shape {
            from_item, to_item, ..
        } = &mut item
        {
            *from_item = from_item.and_then(|old| id_map.get(&old).copied());
            *to_item = to_item.and_then(|old| id_map.get(&old).copied());
        }
        diagram.items.push(item);
        new_ids.push(new_id);
    }
    for mut layer in payload.layers.iter().cloned() {
        let new_id = id_map[&layer.id];
        layer.id = new_id;
        layer.rect.x += dx;
        layer.rect.y += dy;
        diagram.layers.push(layer);
        new_ids.push(new_id);
    }
    new_ids
}

pub fn build_canvas_context_menu(
    target: Option<u64>,
    diagram: &DiagramDoc,
    selected: &[u64],
    has_clipboard: bool,
    has_goto_ref: bool,
) -> NativeMenu {
    let mut menu = NativeMenu::new();

    if let Some(id) = target {
        let is_connector = diagram.connectors.iter().any(|c| c.id == id);
        let is_card = diagram
            .items
            .iter()
            .any(|i| i.id() == id && i.referenced_object_id().is_some());
        let any_locked = selected.iter().any(|sid| {
            diagram.items.iter().any(|i| i.id() == *sid && i.locked())
                || diagram.layers.iter().any(|l| l.id == *sid && l.locked)
                || diagram.connectors.iter().any(|c| c.id == *sid && c.locked)
        });
        let any_unlocked = selected.iter().any(|sid| {
            diagram.items.iter().any(|i| i.id() == *sid && !i.locked())
                || diagram.layers.iter().any(|l| l.id == *sid && !l.locked)
                || diagram.connectors.iter().any(|c| c.id == *sid && !c.locked)
        });
        let in_group = diagram
            .groups
            .iter()
            .any(|g| g.member_ids.iter().any(|m| selected.contains(m)));

        if is_card {
            menu = menu
                .menu(t!("er.model.design").to_string(), Box::new(CtxDesignObject))
                .menu(
                    t!("er.diagram.ctx_select_connected").to_string(),
                    Box::new(CtxSelectConnected),
                )
                .menu(
                    t!("er.diagram.ctx_size_to_fit").to_string(),
                    Box::new(CtxSizeToFit),
                )
                .separator();
        }
        if is_connector {
            if has_goto_ref {
                menu = menu.menu(
                    t!("er.diagram.ctx_goto").to_string(),
                    Box::new(CtxGoToRefTable),
                );
            }
            menu = menu
                .menu(
                    t!("er.diagram.ctx_reroute").to_string(),
                    Box::new(CtxRerouteConnector),
                )
                .separator();
        }

        if !is_connector {
            menu = menu
                .menu(t!("er.diagram.ctx_cut").to_string(), Box::new(CtxCut))
                .menu(t!("er.diagram.ctx_copy").to_string(), Box::new(CtxCopy))
                .menu(
                    t!("er.diagram.ctx_remove_diagram").to_string(),
                    Box::new(CtxRemoveFromDiagram),
                );
            if is_card {
                menu = menu.menu(
                    t!("er.diagram.ctx_delete_model").to_string(),
                    Box::new(CtxDeleteFromModel),
                );
            }
            menu = menu.separator();

            if selected.len() >= 2 {
                let align_sub = NativeMenu::new()
                    .menu(
                        t!("er.diagram.ctx_align_left").to_string(),
                        Box::new(CtxAlignLeft),
                    )
                    .menu(
                        t!("er.diagram.ctx_align_center_x").to_string(),
                        Box::new(CtxAlignCenterX),
                    )
                    .menu(
                        t!("er.diagram.ctx_align_right").to_string(),
                        Box::new(CtxAlignRight),
                    )
                    .separator()
                    .menu(
                        t!("er.diagram.ctx_align_top").to_string(),
                        Box::new(CtxAlignTop),
                    )
                    .menu(
                        t!("er.diagram.ctx_align_center_y").to_string(),
                        Box::new(CtxAlignCenterY),
                    )
                    .menu(
                        t!("er.diagram.ctx_align_bottom").to_string(),
                        Box::new(CtxAlignBottom),
                    );
                menu = menu.submenu(t!("er.diagram.ctx_align").to_string(), align_sub);
            }
            if selected.len() >= 3 {
                let dist_sub = NativeMenu::new()
                    .menu(
                        t!("er.diagram.ctx_distribute_h").to_string(),
                        Box::new(CtxDistributeH),
                    )
                    .menu(
                        t!("er.diagram.ctx_distribute_v").to_string(),
                        Box::new(CtxDistributeV),
                    );
                menu = menu.submenu(t!("er.diagram.ctx_distribute").to_string(), dist_sub);
            }
            menu = menu
                .menu(
                    t!("er.diagram.ctx_bring_front").to_string(),
                    Box::new(CtxBringToFront),
                )
                .menu(
                    t!("er.diagram.ctx_send_back").to_string(),
                    Box::new(CtxSendToBack),
                );
            if selected.len() >= 2 {
                menu = menu.menu(t!("er.diagram.ctx_group").to_string(), Box::new(CtxGroup));
            }
            if in_group {
                menu = menu.menu(
                    t!("er.diagram.ctx_ungroup").to_string(),
                    Box::new(CtxUngroup),
                );
            }
        }

        if any_unlocked {
            menu = menu.menu(t!("er.diagram.ctx_lock").to_string(), Box::new(CtxLock));
        }
        if any_locked {
            menu = menu.menu(t!("er.diagram.ctx_unlock").to_string(), Box::new(CtxUnlock));
        }
    } else {
        if has_clipboard {
            menu = menu
                .menu(t!("er.diagram.ctx_paste").to_string(), Box::new(CtxPaste))
                .separator();
        }
        menu = menu
            .menu(
                t!("er.diagram.ctx_select_relationships").to_string(),
                Box::new(CtxSelectAllRelationships),
            )
            .menu(
                t!("er.diagram.ctx_select_layers").to_string(),
                Box::new(CtxSelectAllLayers),
            );
    }

    menu
}

pub fn model_object_ref_for_item(item: &DiagramItemDoc) -> Option<(Uuid, ModelObjectRef)> {
    match item {
        DiagramItemDoc::Table {
            model_id, table_id, ..
        } => Some((*model_id, ModelObjectRef::Table(*table_id))),
        DiagramItemDoc::View {
            model_id, view_id, ..
        } => Some((*model_id, ModelObjectRef::View(*view_id))),
        DiagramItemDoc::Function {
            model_id,
            routine_id,
            ..
        } => Some((*model_id, ModelObjectRef::Routine(*routine_id))),
        DiagramItemDoc::Entity {
            model_id,
            entity_id,
            ..
        } => Some((*model_id, ModelObjectRef::Entity(*entity_id))),
        _ => None,
    }
}
