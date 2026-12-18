use naviduck_ui::diagram::{ConnectorCap, ShapeKind};
use naviduck_util::diagram::{ConnectorStyle, PaperSpec, Point, Rect};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolStyle {
    #[default]
    Auto,
    Standard,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RasterFormatDto {
    Png,
    Jpeg,
    Bmp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiagramItemDoc {
    Table {
        id: u64,
        model_id: Uuid,
        table_id: Uuid,
        rect: Rect,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        bold_border: bool,
        #[serde(default)]
        style_override: Option<SymbolStyle>,
        #[serde(default)]
        constrain_proportions: bool,
        #[serde(default)]
        locked: bool,
        #[serde(default)]
        z_index: i32,
    },
    View {
        id: u64,
        model_id: Uuid,
        view_id: Uuid,
        rect: Rect,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        bold_border: bool,
        #[serde(default)]
        style_override: Option<SymbolStyle>,
        #[serde(default)]
        constrain_proportions: bool,
        #[serde(default)]
        locked: bool,
        #[serde(default)]
        z_index: i32,
    },
    Function {
        id: u64,
        model_id: Uuid,
        routine_id: Uuid,
        rect: Rect,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        bold_border: bool,
        #[serde(default)]
        style_override: Option<SymbolStyle>,
        #[serde(default)]
        constrain_proportions: bool,
        #[serde(default)]
        locked: bool,
        #[serde(default)]
        z_index: i32,
    },
    Entity {
        id: u64,
        model_id: Uuid,
        entity_id: Uuid,
        rect: Rect,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        bold_border: bool,
        #[serde(default)]
        style_override: Option<SymbolStyle>,
        #[serde(default)]
        constrain_proportions: bool,
        #[serde(default)]
        locked: bool,
        #[serde(default)]
        z_index: i32,
    },
    Note {
        id: u64,
        rect: Rect,
        #[serde(default)]
        is_label: bool,
        text: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default = "default_note_font")]
        font_size: f32,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        italic: bool,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        constrain_proportions: bool,
        #[serde(default)]
        locked: bool,
        #[serde(default)]
        z_index: i32,
    },
    Image {
        id: u64,
        rect: Rect,
        format: RasterFormatDto,
        data_base64: String,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        constrain_proportions: bool,
        #[serde(default)]
        locked: bool,
        #[serde(default)]
        z_index: i32,
    },
    Shape {
        id: u64,
        rect: Rect,
        shape: ShapeKind,
        #[serde(default)]
        fill_color: Option<String>,
        #[serde(default)]
        stroke_color: Option<String>,
        #[serde(default = "default_stroke_width")]
        stroke_width: f32,
        #[serde(default)]
        dashed: bool,
        #[serde(default)]
        points: Vec<Point>,
        #[serde(default)]
        from_item: Option<u64>,
        #[serde(default)]
        to_item: Option<u64>,
        #[serde(default)]
        act_as_connector: bool,
        #[serde(default)]
        constrain_proportions: bool,
        #[serde(default)]
        locked: bool,
        #[serde(default)]
        z_index: i32,
    },
}

fn default_note_font() -> f32 {
    12.0
}

fn default_opacity() -> f32 {
    1.0
}

fn default_stroke_width() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
}

fn default_one() -> u32 {
    1
}

impl DiagramItemDoc {
    pub fn id(&self) -> u64 {
        match self {
            Self::Table { id, .. }
            | Self::View { id, .. }
            | Self::Function { id, .. }
            | Self::Entity { id, .. }
            | Self::Note { id, .. }
            | Self::Image { id, .. }
            | Self::Shape { id, .. } => *id,
        }
    }

    pub fn set_id(&mut self, next: u64) {
        match self {
            Self::Table { id, .. }
            | Self::View { id, .. }
            | Self::Function { id, .. }
            | Self::Entity { id, .. }
            | Self::Note { id, .. }
            | Self::Image { id, .. }
            | Self::Shape { id, .. } => *id = next,
        }
    }

    pub fn rect(&self) -> Rect {
        match self {
            Self::Table { rect, .. }
            | Self::View { rect, .. }
            | Self::Function { rect, .. }
            | Self::Entity { rect, .. }
            | Self::Note { rect, .. }
            | Self::Image { rect, .. }
            | Self::Shape { rect, .. } => *rect,
        }
    }

    pub fn set_rect(&mut self, next: Rect) {
        match self {
            Self::Table { rect, .. }
            | Self::View { rect, .. }
            | Self::Function { rect, .. }
            | Self::Entity { rect, .. }
            | Self::Note { rect, .. }
            | Self::Image { rect, .. }
            | Self::Shape { rect, .. } => *rect = next,
        }
    }

    pub fn set_origin(&mut self, origin: Point) {
        let mut r = self.rect();
        let dx = origin.x - r.x;
        let dy = origin.y - r.y;
        r.x = origin.x;
        r.y = origin.y;
        self.set_rect(r);
        if let Self::Shape { points, .. } = self {
            for pt in points {
                pt.x += dx;
                pt.y += dy;
            }
        }
    }

    pub fn z_index(&self) -> i32 {
        match self {
            Self::Table { z_index, .. }
            | Self::View { z_index, .. }
            | Self::Function { z_index, .. }
            | Self::Entity { z_index, .. }
            | Self::Note { z_index, .. }
            | Self::Image { z_index, .. }
            | Self::Shape { z_index, .. } => *z_index,
        }
    }

    pub fn set_z_index(&mut self, next: i32) {
        match self {
            Self::Table { z_index, .. }
            | Self::View { z_index, .. }
            | Self::Function { z_index, .. }
            | Self::Entity { z_index, .. }
            | Self::Note { z_index, .. }
            | Self::Image { z_index, .. }
            | Self::Shape { z_index, .. } => *z_index = next,
        }
    }

    pub fn locked(&self) -> bool {
        match self {
            Self::Table { locked, .. }
            | Self::View { locked, .. }
            | Self::Function { locked, .. }
            | Self::Entity { locked, .. }
            | Self::Note { locked, .. }
            | Self::Image { locked, .. }
            | Self::Shape { locked, .. } => *locked,
        }
    }

    pub fn set_locked(&mut self, next: bool) {
        match self {
            Self::Table { locked, .. }
            | Self::View { locked, .. }
            | Self::Function { locked, .. }
            | Self::Entity { locked, .. }
            | Self::Note { locked, .. }
            | Self::Image { locked, .. }
            | Self::Shape { locked, .. } => *locked = next,
        }
    }

    pub fn referenced_object_id(&self) -> Option<Uuid> {
        match self {
            Self::Table { table_id, .. } => Some(*table_id),
            Self::View { view_id, .. } => Some(*view_id),
            Self::Function { routine_id, .. } => Some(*routine_id),
            Self::Entity { entity_id, .. } => Some(*entity_id),
            _ => None,
        }
    }

    pub fn model_id(&self) -> Option<Uuid> {
        match self {
            Self::Table { model_id, .. }
            | Self::View { model_id, .. }
            | Self::Function { model_id, .. }
            | Self::Entity { model_id, .. } => Some(*model_id),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiagramLayerDoc {
    pub id: u64,
    pub rect: Rect,
    pub title: String,
    #[serde(default = "default_true")]
    pub title_top: bool,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default = "default_note_font")]
    pub font_size: f32,
    #[serde(default)]
    pub constrain_proportions: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub z_index: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagramGroupDoc {
    pub id: u64,
    pub member_ids: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectorSourceKey {
    ForeignKey {
        from_table: Uuid,
        to_table: Uuid,
        constraint_text: String,
    },
    Relationship {
        relationship_id: Uuid,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiagramConnectorDoc {
    pub id: u64,
    pub source: ConnectorSourceKey,
    #[serde(default)]
    pub style: ConnectorStyle,
    #[serde(default)]
    pub waypoints: Vec<Point>,
    #[serde(default)]
    pub start_offset: f32,
    #[serde(default)]
    pub end_offset: f32,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default = "default_stroke_width")]
    pub width: f32,
    #[serde(default)]
    pub dashed: bool,
    #[serde(default = "default_true")]
    pub show_name: bool,
    #[serde(default = "default_note_font")]
    pub font_size: f32,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub start_cap: Option<ConnectorCap>,
    #[serde(default)]
    pub end_cap: Option<ConnectorCap>,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiagramDoc {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub default_model_id: Option<Uuid>,
    #[serde(default)]
    pub symbol_style: SymbolStyle,
    #[serde(default)]
    pub font_family: String,
    #[serde(default = "default_note_font")]
    pub font_size: f32,
    #[serde(default)]
    pub monochrome: bool,
    #[serde(default = "default_true")]
    pub show_object_comments: bool,
    #[serde(default = "default_true")]
    pub show_column_comments: bool,
    #[serde(default)]
    pub show_database_name: bool,
    #[serde(default = "default_true")]
    pub show_grid: bool,
    #[serde(default = "default_true")]
    pub show_page_borders: bool,
    #[serde(default = "default_true")]
    pub snap_to_grid: bool,
    #[serde(default)]
    pub paper: PaperSpec,
    #[serde(default = "default_one")]
    pub pages_x: u32,
    #[serde(default = "default_one")]
    pub pages_y: u32,
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub items: Vec<DiagramItemDoc>,
    #[serde(default)]
    pub connectors: Vec<DiagramConnectorDoc>,
    #[serde(default)]
    pub layers: Vec<DiagramLayerDoc>,
    #[serde(default)]
    pub groups: Vec<DiagramGroupDoc>,
}

impl DiagramDoc {
    pub fn new(name: impl Into<String>, default_model_id: Option<Uuid>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            default_model_id,
            symbol_style: SymbolStyle::Auto,
            font_family: String::new(),
            font_size: 12.0,
            monochrome: false,
            show_object_comments: true,
            show_column_comments: true,
            show_database_name: false,
            show_grid: true,
            show_page_borders: true,
            snap_to_grid: true,
            paper: PaperSpec::default(),
            pages_x: 1,
            pages_y: 1,
            next_id: 1,
            items: Vec::new(),
            connectors: Vec::new(),
            layers: Vec::new(),
            groups: Vec::new(),
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let mut max_used = self.next_id;
        for item in &self.items {
            max_used = max_used.max(item.id() + 1);
        }
        for layer in &self.layers {
            max_used = max_used.max(layer.id + 1);
        }
        for conn in &self.connectors {
            max_used = max_used.max(conn.id + 1);
        }
        for group in &self.groups {
            max_used = max_used.max(group.id + 1);
        }
        self.next_id = max_used + 1;
        max_used
    }

    pub fn remove_items_for_object(&mut self, object_id: Uuid) {
        let removed_item_ids: Vec<u64> = self
            .items
            .iter()
            .filter(|i| i.referenced_object_id() == Some(object_id))
            .map(DiagramItemDoc::id)
            .collect();
        self.remove_canvas_ids(&removed_item_ids);
        self.connectors.retain(|c| match &c.source {
            ConnectorSourceKey::ForeignKey {
                from_table,
                to_table,
                ..
            } => *from_table != object_id && *to_table != object_id,
            ConnectorSourceKey::Relationship { relationship_id } => *relationship_id != object_id,
        });
    }

    pub fn remove_canvas_ids(&mut self, ids: &[u64]) {
        self.items.retain(|i| !ids.contains(&i.id()));
        self.layers.retain(|l| !ids.contains(&l.id));
        self.connectors.retain(|c| !ids.contains(&c.id));
        for item in &mut self.items {
            if let DiagramItemDoc::Shape {
                from_item, to_item, ..
            } = item
            {
                if from_item.is_some_and(|fid| ids.contains(&fid)) {
                    *from_item = None;
                }
                if to_item.is_some_and(|tid| ids.contains(&tid)) {
                    *to_item = None;
                }
            }
        }
        self.items.retain(|item| match item {
            DiagramItemDoc::Shape {
                from_item,
                to_item,
                act_as_connector: true,
                ..
            } => {
                !(from_item.is_some_and(|f| ids.contains(&f))
                    || to_item.is_some_and(|t| ids.contains(&t)))
            }
            _ => true,
        });
        for group in &mut self.groups {
            group.member_ids.retain(|m| !ids.contains(m));
        }
        self.groups.retain(|g| g.member_ids.len() >= 2);
    }
}
