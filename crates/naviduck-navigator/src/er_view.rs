//! Database ER Diagram View inside the Objects tab (`F-OBJ-003`, 70-models-er.md §13).

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, Window, div,
};
use naviduck_app_state::actions::{DesignField, OpenObject};
use naviduck_app_state::settings::Settings;
use naviduck_app_state::store::ConnectionStore;
use naviduck_app_state::workspace::Workspace;
use naviduck_db::driver::Family;
use naviduck_db::{ColumnInfo, DbError, ForeignKey, ObjectInfo};
use naviduck_model::object::{ObjectKind, ObjectRef, Scope};
use naviduck_schema::table_design::{
    self, DesignEntry, EntryKind, TableDesign, TableSnapshot, parse_entry, split_field_list,
};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::{Sessions, prepare_database};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::diagram::export::{EXPORT_SCALE, to_png};
use naviduck_ui::diagram::sample::SceneTheme;
use naviduck_ui::diagram::{
    ConnectorCap, DiagramCard, DiagramCardRow, DiagramConnector, DiagramItem, DiagramTool,
    DiagramView, DiagramViewEvent,
};
use naviduck_ui::skin::heading;
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::{
    AutoLayoutOptions, ConnectorStyle, LayoutEdge, LayoutNode, PaperOrientation, PaperSize,
    PaperSpec, Point, Rect, Size, auto_layout,
};
use rust_i18n::t;
use std::collections::{HashMap, HashSet};

use crate::catalog::{Catalog, Load, Requirement};
use crate::errors::database_message;
use crate::ops::show_error;

const CARD_GAP_X: f32 = 48.0;
const CARD_GAP_Y: f32 = 44.0;
const MARGIN_ORIGIN: f32 = 36.0;
const MAX_FK_NAME_LEN: usize = 60;

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = objects, no_json)]
struct ErDeleteFk {
    connector_id: u64,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = objects, no_json)]
struct ErSetPaper {
    size: SharedString,
    landscape: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErDisabledReason {
    NoConnection,
    NonRelational,
    NotConnected,
    NoScope,
}

impl ErDisabledReason {
    pub fn tooltip(&self) -> String {
        match self {
            Self::NoConnection => t!("obj.er_disabled_no_connection").to_string(),
            Self::NonRelational => t!("obj.er_disabled_non_relational").to_string(),
            Self::NotConnected => t!("obj.er_disabled_not_connected").to_string(),
            Self::NoScope => t!("obj.er_disabled_no_scope").to_string(),
        }
    }
}

/// Checks whether the Objects tab ER Diagram view is enabled for the active selection.
pub fn er_scope_status(cx: &App) -> Result<Scope, ErDisabledReason> {
    let selection = Workspace::global(cx).read(cx).selection().clone();
    let Some(conn_id) = selection.connection_id() else {
        return Err(ErDisabledReason::NoConnection);
    };
    let conn_store = ConnectionStore::global(cx).read(cx);
    let Some(conn) = conn_store.get(conn_id) else {
        return Err(ErDisabledReason::NoConnection);
    };
    let Some(driver) = DriverRegistry::get(cx, &conn.driver) else {
        return Err(ErDisabledReason::NonRelational);
    };
    if driver.info().family != Family::Relational {
        return Err(ErDisabledReason::NonRelational);
    }
    let sessions = Sessions::global(cx).read(cx);
    if !sessions.state(conn_id).is_open() {
        return Err(ErDisabledReason::NotConnected);
    }
    let Some(dialect) = sessions.dialect(conn_id) else {
        return Err(ErDisabledReason::NonRelational);
    };
    let Some(scope) = selection.scope() else {
        return Err(ErDisabledReason::NoScope);
    };
    if dialect.features().has_schemas && scope.schema.is_none() {
        return Err(ErDisabledReason::NoScope);
    }
    Ok(scope)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FkEdgeMeta {
    pub connector_id: u64,
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub constraint_name: Option<String>,
}

/// Database ER diagram canvas and toolbar rendered when ObjectsPanel is in ER Diagram mode.
pub struct ErDiagramView {
    focus_handle: FocusHandle,
    scope: Scope,
    canvas: Entity<DiagramView>,
    positions: HashMap<(Scope, String), Point>,
    paper: PaperSpec,
    show_types: bool,
    show_comments: bool,
    skip_fk_confirm: bool,
    hovered_connector: Option<u64>,
    table_id_map: HashMap<u64, String>,
    id_by_table: HashMap<String, u64>,
    table_columns: HashMap<String, Vec<String>>,
    edges: Vec<FkEdgeMeta>,
    last_revision: Option<u64>,
    last_scope: Option<Scope>,
    last_show_system: bool,
    loading: bool,
    error: Option<SharedString>,
    fk_task: Option<Task<()>>,
    export_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ErDiagramView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ErDiagramView {
    pub fn new(scope: Scope, window: &Window, cx: &mut Context<Self>) -> Self {
        let paper = PaperSpec::default();
        let canvas = cx.new(|cx| {
            let mut view = DiagramView::new(cx);
            view.row_drag_connect = true;
            view.show_grid = true;
            view.show_page_borders = true;
            view.paper = paper;
            view
        });
        let canvas_sub = cx.subscribe_in(&canvas, window, |this, _, event, window, cx| {
            this.handle_canvas_event(event.clone(), window, cx);
        });
        let show_system = Settings::global(cx).show_system_objects;
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            scope,
            canvas,
            positions: HashMap::new(),
            paper,
            show_types: true,
            show_comments: false,
            skip_fk_confirm: false,
            hovered_connector: None,
            table_id_map: HashMap::new(),
            id_by_table: HashMap::new(),
            table_columns: HashMap::new(),
            edges: Vec::new(),
            last_revision: None,
            last_scope: None,
            last_show_system: show_system,
            loading: false,
            error: None,
            fk_task: None,
            export_task: None,
            _subscriptions: vec![canvas_sub],
        };
        view.ensure_loaded(cx);
        view
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    pub fn canvas(&self) -> &Entity<DiagramView> {
        &self.canvas
    }

    pub fn edges(&self) -> &[FkEdgeMeta] {
        &self.edges
    }

    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.scope != scope {
            self.scope = scope;
            self.hovered_connector = None;
            self.last_revision = None;
            self.ensure_loaded(cx);
            cx.notify();
        }
    }

    pub fn set_paper(&mut self, paper: PaperSpec, cx: &mut Context<Self>) {
        self.paper = paper;
        self.canvas.update(cx, |canvas, cx| {
            canvas.paper = paper;
            Self::update_page_counts(canvas);
            cx.notify();
        });
        cx.notify();
    }

    pub fn auto_layout(&mut self, cx: &mut Context<Self>) {
        let mut nodes = Vec::new();
        let canvas_read = self.canvas.read(cx);
        for item in &canvas_read.items {
            if let DiagramItem::Card(card) = item {
                nodes.push(LayoutNode {
                    id: card.id,
                    size: card.rect.size(),
                });
            }
        }
        if nodes.is_empty() {
            return;
        }
        let edges: Vec<LayoutEdge> = canvas_read
            .connectors
            .iter()
            .map(|c| LayoutEdge {
                from: c.from_item,
                to: c.to_item,
            })
            .collect();
        let placed = auto_layout(&nodes, &edges, &AutoLayoutOptions::default());
        let scope = self.scope.clone();
        self.canvas.update(cx, |canvas, cx| {
            for (id, pt) in placed {
                if let Some(table_name) = self.table_id_map.get(&id) {
                    self.positions
                        .insert((scope.clone(), table_name.clone()), pt);
                }
                if let Some(item) = canvas.item_mut(id) {
                    item.set_origin(pt);
                }
            }
            for conn in &mut canvas.connectors {
                conn.waypoints.clear();
            }
            Self::update_page_counts(canvas);
            cx.notify();
        });
    }

    pub fn export_png_bytes(&self, window: &Window, cx: &App) -> Result<Vec<u8>, String> {
        let scene = self.canvas.read(cx).to_scene(window, &SceneTheme::export());
        to_png(&scene, EXPORT_SCALE).map_err(|e| e.to_string())
    }

    /// Requests any missing metadata from `Catalog` (never called from `render`).
    pub fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let scope = self.scope.clone();
        let show_system = Settings::global(cx).show_system_objects;
        let dialect = Sessions::global(cx).read(cx).dialect(&scope.connection);
        let mut reqs = vec![Requirement::Objects {
            scope: scope.clone(),
            kind: ObjectKind::Table,
        }];
        let table_names: Vec<String> = {
            let catalog = Catalog::global(cx).read(cx);
            match catalog.objects(&scope, ObjectKind::Table) {
                Some(Load::Ready(list)) => list
                    .iter()
                    .filter(|obj| {
                        show_system
                            || !dialect
                                .as_ref()
                                .is_some_and(|d| d.is_system_object(&obj.name))
                    })
                    .map(|obj| obj.name.clone())
                    .collect(),
                _ => Vec::new(),
            }
        };
        for name in table_names {
            reqs.push(Requirement::Columns {
                scope: scope.clone(),
                table: name.clone(),
            });
            reqs.push(Requirement::ForeignKeys {
                scope: scope.clone(),
                table: name,
            });
        }
        Catalog::global(cx).update(cx, |cat, cx| cat.require_all(reqs, cx));
        self.rebuild_scene(cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let scope = self.scope.clone();
        Catalog::global(cx).update(cx, |cat, cx| {
            cat.refresh_scope(&scope, cx);
        });
        self.ensure_loaded(cx);
    }

    /// Rebuilds canvas cards & connectors if `Catalog` revision, scope, or display toggles changed.
    pub fn sync_if_needed(&mut self, cx: &mut Context<Self>) {
        let rev = Catalog::global(cx).read(cx).revision();
        let show_system = Settings::global(cx).show_system_objects;
        if self.last_revision == Some(rev)
            && self.last_scope.as_ref() == Some(&self.scope)
            && self.last_show_system == show_system
        {
            return;
        }
        self.rebuild_scene(cx);
    }

    fn rebuild_scene(&mut self, cx: &mut Context<Self>) {
        let catalog_entity = Catalog::global(cx);
        let rev = catalog_entity.read(cx).revision();
        let show_system = Settings::global(cx).show_system_objects;
        self.last_revision = Some(rev);
        self.last_scope = Some(self.scope.clone());
        self.last_show_system = show_system;

        let dialect = Sessions::global(cx)
            .read(cx)
            .dialect(&self.scope.connection);

        let catalog = catalog_entity.read(cx);
        let tables: Vec<ObjectInfo> = match catalog.objects(&self.scope, ObjectKind::Table) {
            None | Some(Load::Loading) => {
                self.loading = true;
                self.error = None;
                self.canvas.update(cx, |c, cx| {
                    c.items.clear();
                    c.connectors.clear();
                    cx.notify();
                });
                return;
            }
            Some(Load::Failed(err)) => {
                self.loading = false;
                self.error = Some(err.clone());
                return;
            }
            Some(Load::Ready(list)) => list
                .iter()
                .filter(|obj| {
                    show_system
                        || !dialect
                            .as_ref()
                            .is_some_and(|d| d.is_system_object(&obj.name))
                })
                .cloned()
                .collect(),
        };

        // Check if any table columns or foreign keys are missing from cache so we schedule loading.
        let mut missing = Vec::new();
        let mut any_loading = false;
        let mut first_error: Option<SharedString> = None;

        let mut cols_by_table: HashMap<String, Vec<ColumnInfo>> = HashMap::new();
        let mut fks_by_table: HashMap<String, Vec<ForeignKey>> = HashMap::new();

        for tbl in &tables {
            match catalog.columns(&self.scope, &tbl.name) {
                None => {
                    any_loading = true;
                    missing.push(Requirement::Columns {
                        scope: self.scope.clone(),
                        table: tbl.name.clone(),
                    });
                }
                Some(Load::Loading) => {
                    any_loading = true;
                }
                Some(Load::Failed(err)) => {
                    if first_error.is_none() {
                        first_error = Some(err.clone());
                    }
                }
                Some(Load::Ready(cols)) => {
                    cols_by_table.insert(tbl.name.clone(), cols.clone());
                }
            }
            match catalog.foreign_keys(&self.scope, &tbl.name) {
                None => {
                    any_loading = true;
                    missing.push(Requirement::ForeignKeys {
                        scope: self.scope.clone(),
                        table: tbl.name.clone(),
                    });
                }
                Some(Load::Loading) => {
                    any_loading = true;
                }
                Some(Load::Failed(err)) => {
                    if first_error.is_none() {
                        first_error = Some(err.clone());
                    }
                }
                Some(Load::Ready(fks)) => {
                    fks_by_table.insert(tbl.name.clone(), fks.clone());
                }
            }
        }
        if !missing.is_empty() {
            let scope_view = cx.entity().downgrade();
            cx.defer(move |cx| {
                Catalog::global(cx).update(cx, |cat, cx| cat.require_all(missing, cx));
                if let Some(v) = scope_view.upgrade() {
                    v.update(cx, |_, cx| cx.notify());
                }
            });
        }

        if let Some(err) = first_error {
            self.loading = false;
            self.error = Some(err);
            return;
        }
        if any_loading && cols_by_table.len() < tables.len() {
            self.loading = true;
            self.error = None;
            return;
        }

        self.loading = false;
        self.error = None;
        self.table_id_map.clear();
        self.id_by_table.clear();
        self.table_columns.clear();
        self.edges.clear();

        let mut fk_columns_by_table: HashMap<String, HashSet<String>> = HashMap::new();
        for (table_name, fks) in &fks_by_table {
            let entry = fk_columns_by_table.entry(table_name.clone()).or_default();
            for fk in fks {
                entry.insert(fk.column.clone());
            }
        }

        let mut pending_cards: Vec<(String, DiagramCard)> = Vec::with_capacity(tables.len());
        for (id, tbl) in (1_u64..).zip(tables.iter()) {
            self.table_id_map.insert(id, tbl.name.clone());
            self.id_by_table.insert(tbl.name.clone(), id);

            let cols = cols_by_table.get(&tbl.name).cloned().unwrap_or_default();
            let fk_cols = fk_columns_by_table.get(&tbl.name);
            let mut col_names = Vec::with_capacity(cols.len());
            let rows: Vec<DiagramCardRow> = cols
                .iter()
                .map(|col| {
                    col_names.push(col.name.clone());
                    let detail = format_column_detail(col, self.show_types, self.show_comments);
                    DiagramCardRow {
                        checkbox: None,
                        text: col.name.clone(),
                        detail,
                        is_pk: col.primary_key,
                        is_fk: fk_cols.is_some_and(|set| set.contains(&col.name)),
                        is_index: false,
                        highlighted: false,
                    }
                })
                .collect();
            self.table_columns.insert(tbl.name.clone(), col_names);

            let size = fitted_table_card_size(&tbl.name, &rows);
            pending_cards.push((
                tbl.name.clone(),
                DiagramCard {
                    id,
                    rect: Rect::new(0.0, 0.0, size.width, size.height),
                    title: tbl.name.clone(),
                    badge: None,
                    header_color: None,
                    bold_border: false,
                    compact: false,
                    icon: Some("table".to_string()),
                    rows,
                    locked: false,
                    constrain_proportions: false,
                    z_index: 0,
                },
            ));
        }

        // Build FK connectors between known tables in this scope.
        let mut connectors = Vec::new();
        let mut conn_id = 100_000_u64;
        for tbl in &tables {
            let Some(fks) = fks_by_table.get(&tbl.name) else {
                continue;
            };
            let Some(&from_id) = self.id_by_table.get(&tbl.name) else {
                continue;
            };
            for fk in fks {
                let Some(&to_id) = self.find_table_id(&fk.table, dialect.as_deref()) else {
                    continue;
                };
                let to_table_actual = self
                    .table_id_map
                    .get(&to_id)
                    .cloned()
                    .unwrap_or_else(|| fk.table.clone());
                let id = conn_id;
                conn_id += 1;
                self.edges.push(FkEdgeMeta {
                    connector_id: id,
                    from_table: tbl.name.clone(),
                    from_column: fk.column.clone(),
                    to_table: to_table_actual,
                    to_column: fk.referenced.clone(),
                    constraint_name: None,
                });
                connectors.push(DiagramConnector {
                    id,
                    from_item: from_id,
                    to_item: to_id,
                    style: ConnectorStyle::Orthogonal,
                    waypoints: Vec::new(),
                    start_offset: 0.0,
                    end_offset: 0.0,
                    color: None,
                    width: 1.0,
                    dash: None,
                    label: None,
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

        // Place cards: preserve saved positions; lay out all cards if none saved yet, otherwise
        // place newly appearing tables incrementally after existing cards without disturbing them.
        let mut any_saved = false;
        let mut max_bottom = MARGIN_ORIGIN;
        let mut unplaced_indices = Vec::new();
        for (ix, (name, card)) in pending_cards.iter_mut().enumerate() {
            if let Some(pos) = self.positions.get(&(self.scope.clone(), name.clone())) {
                any_saved = true;
                card.rect.x = pos.x;
                card.rect.y = pos.y;
                max_bottom = max_bottom.max(card.rect.bottom() + CARD_GAP_Y);
            } else {
                unplaced_indices.push(ix);
            }
        }

        if !any_saved && !pending_cards.is_empty() {
            let nodes: Vec<LayoutNode> = pending_cards
                .iter()
                .map(|(_, card)| LayoutNode {
                    id: card.id,
                    size: card.rect.size(),
                })
                .collect();
            let layout_edges: Vec<LayoutEdge> = connectors
                .iter()
                .map(|c| LayoutEdge {
                    from: c.from_item,
                    to: c.to_item,
                })
                .collect();
            let placed: HashMap<u64, Point> =
                auto_layout(&nodes, &layout_edges, &AutoLayoutOptions::default())
                    .into_iter()
                    .collect();
            for (name, card) in &mut pending_cards {
                if let Some(pt) = placed.get(&card.id).copied() {
                    card.rect.x = pt.x;
                    card.rect.y = pt.y;
                    self.positions
                        .insert((self.scope.clone(), name.clone()), pt);
                }
            }
        } else if !unplaced_indices.is_empty() {
            let mut cursor_x = MARGIN_ORIGIN;
            let mut cursor_y = max_bottom;
            let mut row_height = 0.0_f32;
            let max_row_w = 1000.0_f32;
            for ix in unplaced_indices {
                let (name, card) = &mut pending_cards[ix];
                if cursor_x > MARGIN_ORIGIN && cursor_x + card.rect.width > max_row_w {
                    cursor_x = MARGIN_ORIGIN;
                    cursor_y += row_height + CARD_GAP_Y;
                    row_height = 0.0;
                }
                let pt = Point::new(cursor_x, cursor_y);
                card.rect.x = pt.x;
                card.rect.y = pt.y;
                self.positions
                    .insert((self.scope.clone(), name.clone()), pt);
                cursor_x += card.rect.width + CARD_GAP_X;
                row_height = row_height.max(card.rect.height);
            }
        }

        let items: Vec<DiagramItem> = pending_cards
            .into_iter()
            .map(|(_, card)| DiagramItem::Card(card))
            .collect();

        let hovered = self
            .hovered_connector
            .filter(|id| self.edges.iter().any(|e| e.connector_id == *id));
        self.hovered_connector = hovered;

        self.canvas.update(cx, |canvas, cx| {
            canvas.paper = self.paper;
            canvas.items = items;
            canvas.connectors = connectors;
            canvas.hovered = hovered;
            Self::apply_hover_highlights(canvas, hovered, &self.edges, &self.id_by_table);
            Self::update_page_counts(canvas);
            cx.notify();
        });
    }

    fn find_table_id(&self, name: &str, dialect: Option<&dyn Dialect>) -> Option<&u64> {
        if let Some(id) = self.id_by_table.get(name) {
            return Some(id);
        }
        let fold = dialect.is_some_and(|d| {
            let f = d.features();
            f.folds_unquoted || f.folds_unquoted_upper
        });
        if fold {
            return self
                .id_by_table
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v);
        }
        None
    }

    fn update_page_counts(canvas: &mut DiagramView) {
        let mut max_x = 0.0_f32;
        let mut max_y = 0.0_f32;
        for item in &canvas.items {
            let r = item.rect();
            max_x = max_x.max(r.right() + 40.0);
            max_y = max_y.max(r.bottom() + 40.0);
        }
        let (px, py) =
            canvas
                .paper
                .required_pages(Rect::new(0.0, 0.0, max_x.max(1.0), max_y.max(1.0)));
        canvas.pages_x = px.clamp(1, 20);
        canvas.pages_y = py.clamp(1, 20);
    }

    fn apply_hover_highlights(
        canvas: &mut DiagramView,
        hovered_conn: Option<u64>,
        edges: &[FkEdgeMeta],
        id_by_table: &HashMap<String, u64>,
    ) {
        let active_edge = hovered_conn.and_then(|id| edges.iter().find(|e| e.connector_id == id));
        let target_rows: Option<(u64, &str, u64, &str)> = active_edge.and_then(|e| {
            let from_id = *id_by_table.get(&e.from_table)?;
            let to_id = *id_by_table.get(&e.to_table)?;
            Some((from_id, e.from_column.as_str(), to_id, e.to_column.as_str()))
        });

        for item in &mut canvas.items {
            let DiagramItem::Card(card) = item else {
                continue;
            };
            for row in &mut card.rows {
                let highlighted = target_rows.is_some_and(|(fid, fcol, tid, tcol)| {
                    (card.id == fid && row.text.eq_ignore_ascii_case(fcol))
                        || (card.id == tid && row.text.eq_ignore_ascii_case(tcol))
                });
                row.highlighted = highlighted;
            }
        }
    }

    fn handle_canvas_event(
        &mut self,
        event: DiagramViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DiagramViewEvent::ItemsMoved(moved) => {
                let scope = self.scope.clone();
                for (id, pt) in moved {
                    if let Some(table_name) = self.table_id_map.get(&id) {
                        self.positions
                            .insert((scope.clone(), table_name.clone()), pt);
                    }
                }
                let canvas = self.canvas.clone();
                cx.defer(move |cx| {
                    canvas.update(cx, |canvas, cx| {
                        Self::update_page_counts(canvas);
                        cx.notify();
                    });
                });
            }
            DiagramViewEvent::HoverChanged(hovered) => {
                let next = hovered.filter(|id| self.edges.iter().any(|e| e.connector_id == *id));
                if next != self.hovered_connector {
                    self.hovered_connector = next;
                    let canvas = self.canvas.clone();
                    let edges = self.edges.clone();
                    let id_by_table = self.id_by_table.clone();
                    cx.defer(move |cx| {
                        canvas.update(cx, |canvas, cx| {
                            Self::apply_hover_highlights(canvas, next, &edges, &id_by_table);
                            cx.notify();
                        });
                    });
                }
            }
            DiagramViewEvent::ItemDoubleClicked(id) => {
                let Some(table) = self.table_id_map.get(&id).cloned() else {
                    return;
                };
                window.dispatch_action(
                    Box::new(OpenObject {
                        object: ObjectRef {
                            scope: self.scope.clone(),
                            kind: ObjectKind::Table,
                            name: table,
                        },
                    }),
                    cx,
                );
            }
            DiagramViewEvent::CardRowDoubleClicked { item_id, row_ix } => {
                let Some(table) = self.table_id_map.get(&item_id).cloned() else {
                    return;
                };
                let Some(col) = self
                    .table_columns
                    .get(&table)
                    .and_then(|cols| cols.get(row_ix))
                    .cloned()
                else {
                    return;
                };
                window.dispatch_action(
                    Box::new(DesignField {
                        object: ObjectRef {
                            scope: self.scope.clone(),
                            kind: ObjectKind::Table,
                            name: table,
                        },
                        column: col.into(),
                    }),
                    cx,
                );
            }
            DiagramViewEvent::ContextMenu {
                target: Some(id),
                position,
                ..
            } => {
                if self.edges.iter().any(|e| e.connector_id == id) {
                    let rebuilds_tables = Sessions::global(cx)
                        .read(cx)
                        .dialect(&self.scope.connection)
                        .is_some_and(|d| d.features().rebuilds_tables);
                    window.focus(&self.focus_handle, cx);
                    NativeMenu::new()
                        .menu_with_disabled(
                            t!("obj.er_delete_fk").to_string(),
                            rebuilds_tables,
                            Box::new(ErDeleteFk { connector_id: id }),
                        )
                        .show(position, window, cx);
                }
            }
            DiagramViewEvent::RowDragConnected {
                from_item,
                from_row,
                to_item,
                to_row,
            } => {
                self.begin_create_fk(from_item, from_row, to_item, to_row, window, cx);
            }
            _ => {}
        }
    }

    fn begin_create_fk(
        &mut self,
        from_item: u64,
        from_row: usize,
        to_item: u64,
        to_row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = Sessions::global(cx)
            .read(cx)
            .dialect(&self.scope.connection)
        else {
            return;
        };
        if dialect.features().rebuilds_tables {
            let msg = t!("obj.er_sqlite_fk_disabled").to_string();
            window.open_alert_dialog(cx, move |alert, _, _| {
                alert
                    .icon(lucide("triangle-alert"))
                    .title(t!("obj.er_fk_unsupported_title").to_string())
                    .description(msg.clone())
            });
            return;
        }
        let Some(child_table) = self.table_id_map.get(&from_item).cloned() else {
            return;
        };
        let Some(parent_table) = self.table_id_map.get(&to_item).cloned() else {
            return;
        };
        let Some(child_col) = self
            .table_columns
            .get(&child_table)
            .and_then(|c| c.get(from_row))
            .cloned()
        else {
            return;
        };
        let Some(parent_col) = self
            .table_columns
            .get(&parent_table)
            .and_then(|c| c.get(to_row))
            .cloned()
        else {
            return;
        };

        let scope = self.scope.clone();
        let generation = Sessions::global(cx).read(cx).generation(&scope.connection);
        let load_scope = scope.clone();
        let load_child = child_table.clone();
        let load_dialect = dialect.clone();
        let Some(job) = Sessions::global(cx).read(cx).run_rel(
            &scope.connection,
            Some(&scope.database),
            move |r| {
                Box::pin(async move {
                    prepare_database(r, load_dialect.as_ref(), &load_scope.database).await?;
                    table_design::load(r, &load_scope, &load_child).await
                })
            },
        ) else {
            return;
        };

        let view = cx.entity().downgrade();
        let skip_confirm = self.skip_fk_confirm;
        self.fk_task = Some(window.spawn(cx, async move |cx| {
            let result = match job.await {
                Ok(r) => r,
                Err(e) => Err(DbError::msg(e.to_string())),
            };
            let _ = cx.update(|window, cx| {
                if Sessions::global(cx).read(cx).generation(&scope.connection) != generation {
                    return;
                }
                let snapshot = match result {
                    Ok(snap) => snap,
                    Err(err) => {
                        show_error(database_message(&err), window, cx);
                        return;
                    }
                };
                let fk_plan = build_add_fk_plan(
                    dialect.as_ref(),
                    &scope,
                    &snapshot,
                    &child_table,
                    &child_col,
                    &parent_table,
                    &parent_col,
                );
                let (after, sql_preview) = match fk_plan {
                    Ok(v) => v,
                    Err(err) => {
                        show_error(database_message(&err), window, cx);
                        return;
                    }
                };

                let Some(this) = view.upgrade() else {
                    return;
                };
                if skip_confirm {
                    this.update(cx, |this, cx| {
                        this.execute_fk_apply(scope, snapshot, after, window, cx);
                    });
                } else {
                    open_fk_confirm_dialog(
                        t!("obj.er_add_fk_title").to_string(),
                        sql_preview,
                        true,
                        move |skip_future, window, cx| {
                            if let Some(this) = view.upgrade() {
                                this.update(cx, |this, cx| {
                                    if skip_future {
                                        this.skip_fk_confirm = true;
                                    }
                                    this.execute_fk_apply(
                                        scope.clone(),
                                        snapshot.clone(),
                                        after.clone(),
                                        window,
                                        cx,
                                    );
                                });
                            }
                        },
                        window,
                        cx,
                    );
                }
            });
        }));
    }

    fn begin_delete_fk(&mut self, connector_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edge) = self
            .edges
            .iter()
            .find(|e| e.connector_id == connector_id)
            .cloned()
        else {
            return;
        };
        let Some(dialect) = Sessions::global(cx)
            .read(cx)
            .dialect(&self.scope.connection)
        else {
            return;
        };
        if dialect.features().rebuilds_tables {
            let msg = t!("obj.er_sqlite_fk_disabled").to_string();
            window.open_alert_dialog(cx, move |alert, _, _| {
                alert
                    .icon(lucide("triangle-alert"))
                    .title(t!("obj.er_fk_unsupported_title").to_string())
                    .description(msg.clone())
            });
            return;
        }

        let scope = self.scope.clone();
        let generation = Sessions::global(cx).read(cx).generation(&scope.connection);
        let load_scope = scope.clone();
        let load_table = edge.from_table.clone();
        let load_dialect = dialect.clone();
        let Some(job) = Sessions::global(cx).read(cx).run_rel(
            &scope.connection,
            Some(&scope.database),
            move |r| {
                Box::pin(async move {
                    prepare_database(r, load_dialect.as_ref(), &load_scope.database).await?;
                    table_design::load(r, &load_scope, &load_table).await
                })
            },
        ) else {
            return;
        };

        let view = cx.entity().downgrade();
        self.fk_task = Some(window.spawn(cx, async move |cx| {
            let result = match job.await {
                Ok(r) => r,
                Err(e) => Err(DbError::msg(e.to_string())),
            };
            let _ = cx.update(|window, cx| {
                if Sessions::global(cx).read(cx).generation(&scope.connection) != generation {
                    return;
                }
                let snapshot = match result {
                    Ok(snap) => snap,
                    Err(err) => {
                        show_error(database_message(&err), window, cx);
                        return;
                    }
                };
                let fk_plan = build_drop_fk_plan(dialect.as_ref(), &scope, &snapshot, &edge);
                let (after, sql_preview) = match fk_plan {
                    Ok(v) => v,
                    Err(err) => {
                        show_error(database_message(&err), window, cx);
                        return;
                    }
                };

                open_fk_confirm_dialog(
                    t!("obj.er_delete_fk_title").to_string(),
                    sql_preview,
                    false,
                    move |_, window, cx| {
                        if let Some(this) = view.upgrade() {
                            this.update(cx, |this, cx| {
                                this.execute_fk_apply(
                                    scope.clone(),
                                    snapshot.clone(),
                                    after.clone(),
                                    window,
                                    cx,
                                );
                            });
                        }
                    },
                    window,
                    cx,
                );
            });
        }));
    }

    fn execute_fk_apply(
        &mut self,
        scope: Scope,
        snapshot: TableSnapshot,
        after: TableDesign,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = Sessions::global(cx).read(cx).dialect(&scope.connection) else {
            return;
        };
        let generation = Sessions::global(cx).read(cx).generation(&scope.connection);
        let run_scope = scope.clone();
        let Some(job) = Sessions::global(cx).read(cx).run_operation_rel(
            &scope.connection,
            Some(&scope.database),
            move |r| {
                Box::pin(async move {
                    prepare_database(r, dialect.as_ref(), &run_scope.database).await?;
                    table_design::apply(r, &run_scope, Some(&snapshot), &after).await?;
                    Ok(())
                })
            },
        ) else {
            return;
        };

        let view = cx.entity().downgrade();
        self.fk_task = Some(window.spawn(cx, async move |cx| {
            let result = match job.await {
                Ok(r) => r,
                Err(e) => Err(DbError::msg(e.to_string())),
            };
            let _ = cx.update(|window, cx| {
                if Sessions::global(cx).read(cx).generation(&scope.connection) != generation {
                    return;
                }
                match result {
                    Ok(()) => {
                        Catalog::global(cx).update(cx, |cat, cx| cat.refresh_scope(&scope, cx));
                        Workspace::global(cx).update(cx, |w, cx| {
                            w.database_changed(scope.connection.clone(), cx);
                        });
                        if let Some(this) = view.upgrade() {
                            this.update(cx, |this, cx| {
                                this.ensure_loaded(cx);
                            });
                        }
                    }
                    Err(err) => {
                        show_error(database_message(&err), window, cx);
                    }
                }
            });
        }));
    }

    fn export_png(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bytes = match self.export_png_bytes(window, cx) {
            Ok(b) => b,
            Err(err) => {
                show_error(err, window, cx);
                return;
            }
        };
        let suggested = format!(
            "{}.png",
            self.scope
                .schema
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&self.scope.database)
        );
        let dir = naviduck_model::paths::config_dir();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        self.export_task = Some(window.spawn(cx, async move |cx| {
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().and_then(|e| e.to_str()) != Some("png") {
                path.set_extension("png");
            }
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(err) = std::fs::write(&path, &bytes) {
                let _ = cx.update(|window, cx| {
                    show_error(err.to_string(), window, cx);
                });
            }
        }));
    }

    fn paper_menu(&self) -> NativeMenu {
        let entries = [
            ("a4", "A4", false),
            ("a4", "A4", true),
            ("letter", "Letter", false),
            ("letter", "Letter", true),
            ("a3", "A3", false),
            ("a3", "A3", true),
            ("a5", "A5", false),
            ("a5", "A5", true),
        ];
        entries
            .into_iter()
            .fold(NativeMenu::new(), |menu, (key, name, landscape)| {
                let orient = if landscape {
                    t!("obj.er_paper_landscape").to_string()
                } else {
                    t!("obj.er_paper_portrait").to_string()
                };
                let checked = paper_size_key(self.paper.size) == key
                    && (self.paper.orientation == PaperOrientation::Landscape) == landscape;
                menu.menu_with_check(
                    format!("{name} ({orient})"),
                    checked,
                    Box::new(ErSetPaper {
                        size: key.into(),
                        landscape,
                    }),
                )
            })
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let canvas = self.canvas.read(cx);
        let tool = canvas.tool;
        let zoom_pct = format!("{}%", (canvas.viewport.zoom() * 100.0).round() as i32);
        let paper_label = match self.paper.size {
            PaperSize::A4 => "A4",
            PaperSize::Letter => "Letter",
            PaperSize::A3 => "A3",
            PaperSize::A5 => "A5",
            PaperSize::Custom => "Custom",
        };

        h_flex()
            .w_full()
            .h(tokens::er::TOOLBAR_HEIGHT.rems())
            .px_2()
            .gap_1()
            .items_center()
            .flex_none()
            .border_b_1()
            .border_color(p.separator)
            .child(
                Button::new("er-tool-select")
                    .ghost()
                    .small()
                    .icon(lucide("mouse-pointer"))
                    .tooltip(t!("obj.er_tool_select").to_string())
                    .selected(tool == DiagramTool::Select)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.canvas.update(cx, |c, cx| {
                            c.tool = DiagramTool::Select;
                            cx.notify();
                        });
                    })),
            )
            .child(
                Button::new("er-tool-pan")
                    .ghost()
                    .small()
                    .icon(lucide("hand"))
                    .tooltip(t!("obj.er_tool_pan").to_string())
                    .selected(tool == DiagramTool::Pan)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.canvas.update(cx, |c, cx| {
                            c.tool = DiagramTool::Pan;
                            cx.notify();
                        });
                    })),
            )
            .child(
                div()
                    .w(tokens::pane::DIVIDER.rems())
                    .h_4()
                    .bg(p.separator)
                    .mx_1(),
            )
            .child(
                Button::new("er-zoom-out")
                    .ghost()
                    .small()
                    .icon(lucide("zoom-out"))
                    .tooltip(t!("obj.er_zoom_out").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.canvas.update(cx, |c, cx| c.zoom_by(1.0 / 1.2, cx));
                    })),
            )
            .child(
                Button::new("er-zoom-reset")
                    .ghost()
                    .xsmall()
                    .label(zoom_pct)
                    .tooltip(t!("obj.er_zoom_reset").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.canvas.update(cx, |c, cx| c.reset_zoom(cx));
                    })),
            )
            .child(
                Button::new("er-zoom-in")
                    .ghost()
                    .small()
                    .icon(lucide("zoom-in"))
                    .tooltip(t!("obj.er_zoom_in").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.canvas.update(cx, |c, cx| c.zoom_by(1.2, cx));
                    })),
            )
            .child(
                div()
                    .w(tokens::pane::DIVIDER.rems())
                    .h_4()
                    .bg(p.separator)
                    .mx_1(),
            )
            .child(
                Button::new("er-auto-layout")
                    .ghost()
                    .small()
                    .icon(lucide("layout-grid"))
                    .label(t!("obj.er_auto_layout").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.auto_layout(cx);
                    })),
            )
            .child(
                Button::new("er-paper-size")
                    .ghost()
                    .small()
                    .icon(lucide("scroll-text"))
                    .label(paper_label)
                    .tooltip(t!("obj.er_paper_size").to_string())
                    .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.paper_menu().show(e.position(), window, cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("er-toggle-types")
                    .ghost()
                    .small()
                    .icon(lucide("tag"))
                    .label(t!("obj.er_show_types").to_string())
                    .selected(self.show_types)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_types = !this.show_types;
                        this.rebuild_scene(cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("er-toggle-comments")
                    .ghost()
                    .small()
                    .icon(lucide("info"))
                    .label(t!("obj.er_show_comments").to_string())
                    .selected(self.show_comments)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_comments = !this.show_comments;
                        this.rebuild_scene(cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("er-export-png")
                    .ghost()
                    .small()
                    .icon(lucide("image"))
                    .label(t!("obj.er_export_png").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.export_png(window, cx);
                    })),
            )
    }
}

impl Render for ErDiagramView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_if_needed(cx);
        let p = palette(cx);

        v_flex()
            .id("er-diagram-view")
            .track_focus(&self.focus_handle)
            .size_full()
            .min_h_0()
            .on_action(cx.listener(|this, a: &ErDeleteFk, window, cx| {
                this.begin_delete_fk(a.connector_id, window, cx);
            }))
            .on_action(cx.listener(|this, a: &ErSetPaper, _, cx| {
                let size = match a.size.as_ref() {
                    "letter" => PaperSize::Letter,
                    "a3" => PaperSize::A3,
                    "a5" => PaperSize::A5,
                    _ => PaperSize::A4,
                };
                let orientation = if a.landscape {
                    PaperOrientation::Landscape
                } else {
                    PaperOrientation::Portrait
                };
                this.set_paper(
                    PaperSpec {
                        size,
                        orientation,
                        ..PaperSpec::default()
                    },
                    cx,
                );
            }))
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .relative()
                    .when(self.loading, |el| {
                        el.child(
                            v_flex()
                                .size_full()
                                .items_center()
                                .justify_center()
                                .text_color(p.label_secondary)
                                .child(t!("obj.er_loading").to_string()),
                        )
                    })
                    .when_some(self.error.clone().filter(|_| !self.loading), |el, err| {
                        el.child(
                            v_flex()
                                .size_full()
                                .items_center()
                                .justify_center()
                                .gap_3()
                                .px_4()
                                .child(Alert::error("er-load-error", err))
                                .child(
                                    Button::new("er-retry")
                                        .small()
                                        .outline()
                                        .icon(lucide("refresh-cw"))
                                        .label(t!("obj.retry").to_string())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh(cx);
                                        })),
                                ),
                        )
                    })
                    .when(!self.loading && self.error.is_none(), |el| {
                        el.child(self.canvas.clone())
                    }),
            )
    }
}

fn paper_size_key(size: PaperSize) -> &'static str {
    match size {
        PaperSize::A4 => "a4",
        PaperSize::Letter => "letter",
        PaperSize::A3 => "a3",
        PaperSize::A5 => "a5",
        PaperSize::Custom => "custom",
    }
}

fn format_column_detail(col: &ColumnInfo, show_types: bool, show_comments: bool) -> Option<String> {
    let mut parts = Vec::new();
    if show_types && !col.type_name.is_empty() {
        parts.push(col.type_name.clone());
    }
    if show_comments
        && let Some(comment) = col.comment.as_deref()
        && !comment.is_empty()
    {
        parts.push(format!("// {comment}"));
    }
    (!parts.is_empty()).then(|| parts.join("  "))
}

fn fitted_table_card_size(title: &str, rows: &[DiagramCardRow]) -> Size {
    let header_h = tokens::diagram::NODE_HEADER_HEIGHT.0;
    let row_h = tokens::diagram::NODE_ROW_HEIGHT.0;
    let min_w = tokens::diagram::NODE_MIN_WIDTH.0;
    let min_h = tokens::diagram::NODE_MIN_HEIGHT.0;
    let max_chars = rows.iter().fold(title.len(), |acc, r| {
        let detail_len = r.detail.as_ref().map_or(0, |d| d.len() + 2);
        acc.max(r.text.len() + detail_len)
    });
    let w = ((max_chars as f32) * 7.2 + 54.0).clamp(min_w, 360.0);
    let h = (header_h + (rows.len() as f32) * row_h + 10.0).max(min_h);
    Size::new(w, h)
}

pub(crate) fn normalized_fk_name(
    child_table: &str,
    child_col: &str,
    existing_names: &HashSet<String>,
) -> String {
    let sanitize = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let mut base = format!("fk_{}_{}", sanitize(child_table), sanitize(child_col));
    if base.len() > MAX_FK_NAME_LEN {
        base.truncate(MAX_FK_NAME_LEN);
    }
    if !existing_names.iter().any(|n| n.eq_ignore_ascii_case(&base)) {
        return base;
    }
    for idx in 2.. {
        let suffix = format!("_{idx}");
        let max_prefix = MAX_FK_NAME_LEN.saturating_sub(suffix.len());
        let prefix = if base.len() > max_prefix {
            &base[..max_prefix]
        } else {
            &base
        };
        let candidate = format!("{prefix}{suffix}");
        if !existing_names
            .iter()
            .any(|n| n.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    base
}

fn unquote_ident(s: &str) -> String {
    let t = s.trim();
    for (open, close) in [('`', '`'), ('"', '"'), ('[', ']')] {
        if let Some(inner) = t.strip_prefix(open).and_then(|r| r.strip_suffix(close)) {
            return inner.to_string();
        }
    }
    t.to_string()
}

pub fn build_add_fk_plan(
    dialect: &dyn Dialect,
    scope: &Scope,
    snapshot: &TableSnapshot,
    child_table: &str,
    child_col: &str,
    parent_table: &str,
    parent_col: &str,
) -> Result<(TableDesign, String), DbError> {
    let existing_names: HashSet<String> = snapshot
        .design
        .constraints
        .iter()
        .filter_map(|sql| parse_entry(sql, dialect).map(|e| e.name))
        .filter(|name| !name.is_empty())
        .collect();
    let fk_name = normalized_fk_name(child_table, child_col, &existing_names);

    let mut entry = DesignEntry::new(EntryKind::ForeignKey);
    entry.name = fk_name;
    entry.fields = dialect.quote_ident(child_col);
    if dialect.features().has_schemas
        && let Some(schema) = &scope.schema
    {
        entry.reference_schema = schema.clone();
    }
    entry.reference_table = parent_table.to_string();
    entry.reference_fields = dialect.quote_ident(parent_col);

    let fk_sql = entry.sql(dialect, scope, child_table, false)?;
    let mut after = snapshot.design.clone();
    after.constraints.push(fk_sql);

    let stmts = table_design::plan(dialect, scope, Some(snapshot), &after)?;
    if stmts.is_empty() {
        return Err(DbError::msg(t!("obj.er_fk_no_sql").to_string()));
    }
    Ok((after, stmts.join(";\n")))
}

pub fn build_drop_fk_plan(
    dialect: &dyn Dialect,
    scope: &Scope,
    snapshot: &TableSnapshot,
    edge: &FkEdgeMeta,
) -> Result<(TableDesign, String), DbError> {
    let mut removed = false;
    let mut next_constraints = Vec::with_capacity(snapshot.design.constraints.len());
    for sql in &snapshot.design.constraints {
        if !removed
            && let Some(entry) = parse_entry(sql, dialect)
            && entry.kind == EntryKind::ForeignKey
        {
            let name_match = edge
                .constraint_name
                .as_deref()
                .is_some_and(|n| !n.is_empty() && entry.name.eq_ignore_ascii_case(n));
            let local_cols = split_field_list(&entry.fields, dialect).unwrap_or_default();
            let ref_cols = split_field_list(&entry.reference_fields, dialect).unwrap_or_default();
            let cols_match = local_cols.len() == 1
                && ref_cols.len() == 1
                && unquote_ident(&local_cols[0]).eq_ignore_ascii_case(&edge.from_column)
                && entry.reference_table.eq_ignore_ascii_case(&edge.to_table)
                && unquote_ident(&ref_cols[0]).eq_ignore_ascii_case(&edge.to_column);
            if name_match || cols_match {
                removed = true;
                continue;
            }
        }
        next_constraints.push(sql.clone());
    }
    if !removed {
        return Err(DbError::msg(t!("obj.er_fk_not_found").to_string()));
    }
    let mut after = snapshot.design.clone();
    after.constraints = next_constraints;
    let stmts = table_design::plan(dialect, scope, Some(snapshot), &after)?;
    if stmts.is_empty() {
        return Err(DbError::msg(t!("obj.er_fk_no_sql").to_string()));
    }
    Ok((after, stmts.join(";\n")))
}

type FkConfirmCallback = Box<dyn FnOnce(bool, &mut Window, &mut App)>;

struct FkConfirmBody {
    title: String,
    sql_preview: String,
    show_continue_checkbox: bool,
    continue_checked: bool,
    on_confirm: Option<FkConfirmCallback>,
}

impl Render for FkConfirmBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .id("er-fk-confirm-dialog")
            .w_full()
            .gap(tokens::form::ROW_GAP.rems())
            .child(heading(self.title.clone()))
            .child(
                div()
                    .w_full()
                    .h(tokens::er::SQL_PREVIEW_HEIGHT.rems())
                    .p_2()
                    .border_1()
                    .border_color(p.separator)
                    .rounded_sm()
                    .bg(p.window_bg)
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .font_family("monospace")
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label)
                            .child(self.sql_preview.clone()),
                    ),
            )
            .when(self.show_continue_checkbox, |el| {
                el.child(
                    Checkbox::new("er-fk-continue-checkbox")
                        .checked(self.continue_checked)
                        .label(t!("obj.er_continue_fk_confirm").to_string())
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.continue_checked = *checked;
                            cx.notify();
                        })),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("er-fk-cancel")
                            .outline()
                            .small()
                            .label(t!("obj.cancel").to_string())
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("er-fk-confirm")
                            .primary()
                            .small()
                            .label(t!("obj.ok").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                let checked = this.continue_checked;
                                let cb = this.on_confirm.take();
                                window.close_dialog(cx);
                                if let Some(cb) = cb {
                                    cb(checked, window, cx);
                                }
                            })),
                    ),
            )
    }
}

fn open_fk_confirm_dialog(
    title: String,
    sql_preview: String,
    show_continue_checkbox: bool,
    on_confirm: impl FnOnce(bool, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let body = cx.new(|_| FkConfirmBody {
        title,
        sql_preview,
        show_continue_checkbox,
        continue_checked: false,
        on_confirm: Some(Box::new(on_confirm)),
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(tokens::dialog::SMALL_WIDTH.to_pixels(window.rem_size()))
            .close_button(false)
            .child(body.clone())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_mysql::MysqlDialect;
    use naviduck_postgres::PostgresDialect;
    use naviduck_schema::table_design::DesignColumn;

    fn sample_snapshot(
        table: &str,
        cols: &[(&str, &str)],
        constraints: Vec<String>,
    ) -> TableSnapshot {
        let mut design = TableDesign::default();
        design.name = table.into();
        for (i, (n, def)) in cols.iter().enumerate() {
            let mut c = DesignColumn::new((i + 1) as u64, *n, *def);
            c.original = Some((*n).into());
            design.columns.push(c);
        }
        design.constraints = constraints;
        serde_json::from_value(serde_json::json!({
            "design": design,
            "ddl": "",
            "triggers": []
        }))
        .unwrap()
    }

    fn snap_with_design(mut snap: TableSnapshot, design: TableDesign) -> TableSnapshot {
        snap.design = design;
        snap
    }

    #[test]
    fn normalized_fk_name_deduplicates_and_respects_max_length() {
        let mut existing = HashSet::new();
        let n1 = normalized_fk_name("orders", "user_id", &existing);
        assert_eq!(n1, "fk_orders_user_id");
        existing.insert(n1.clone());
        let n2 = normalized_fk_name("orders", "user_id", &existing);
        assert_eq!(n2, "fk_orders_user_id_2");
        existing.insert(n2);
        let n3 = normalized_fk_name("orders", "user_id", &existing);
        assert_eq!(n3, "fk_orders_user_id_3");

        let long_table = "a_very_long_table_name_for_exceeding_identifier_limit";
        let long_col = "and_a_very_long_column_name";
        let capped = normalized_fk_name(long_table, long_col, &HashSet::new());
        assert!(capped.len() <= MAX_FK_NAME_LEN);
        let capped_dup = normalized_fk_name(long_table, long_col, &HashSet::from([capped]));
        assert!(capped_dup.len() <= MAX_FK_NAME_LEN);
        assert!(capped_dup.ends_with("_2"));
    }

    #[test]
    fn fk_add_and_drop_plans_generate_dialect_sql_and_round_trip() {
        let mysql = MysqlDialect;
        let my_scope = Scope::new("c", "shop", None);
        let snap = sample_snapshot(
            "orders",
            &[("id", "INT NOT NULL"), ("user_id", "INT")],
            vec!["PRIMARY KEY (`id`)".into()],
        );
        let (after_add, add_sql) =
            build_add_fk_plan(&mysql, &my_scope, &snap, "orders", "user_id", "users", "id")
                .unwrap();
        assert!(add_sql.contains("ALTER TABLE"));
        assert!(add_sql.contains("fk_orders_user_id"));
        assert!(add_sql.contains("FOREIGN KEY"));
        assert!(add_sql.contains("`users`"));

        let added_snap = snap_with_design(snap, after_add);
        let edge = FkEdgeMeta {
            connector_id: 1,
            from_table: "orders".into(),
            from_column: "user_id".into(),
            to_table: "users".into(),
            to_column: "id".into(),
            constraint_name: Some("fk_orders_user_id".into()),
        };
        let (_after_drop, drop_sql) =
            build_drop_fk_plan(&mysql, &my_scope, &added_snap, &edge).unwrap();
        assert!(drop_sql.contains("DROP FOREIGN KEY"));
        assert!(drop_sql.contains("fk_orders_user_id"));

        let pg = PostgresDialect;
        let pg_scope = Scope::new("c", "shop", Some("public".into()));
        let pg_snap = sample_snapshot(
            "orders",
            &[("id", "integer NOT NULL"), ("user_id", "integer")],
            vec!["PRIMARY KEY (\"id\")".into()],
        );
        let (pg_after, pg_add_sql) =
            build_add_fk_plan(&pg, &pg_scope, &pg_snap, "orders", "user_id", "users", "id")
                .unwrap();
        assert!(pg_add_sql.contains("\"public\".\"users\""));
        let pg_added_snap = snap_with_design(pg_snap, pg_after);
        let (_, pg_drop_sql) = build_drop_fk_plan(&pg, &pg_scope, &pg_added_snap, &edge).unwrap();
        assert!(pg_drop_sql.contains("DROP CONSTRAINT"));
    }
}
