//! Shared diagram canvas primitives (70-models-er.md §2): the scene description, text
//! measuring/fitting, offscreen export, 17 predefined shapes, interactive `DiagramView`,
//! minimap `DiagramOverview`, and the slice 0 sample view.
//!
//! The pure geometry lives in `naviduck_util::diagram`; this module renders the same
//! [`scene::Scene`] on screen and exports it to SVG/PNG/JPEG/PDF.

pub mod export;
pub mod measure;
pub mod overview;
pub mod sample;
pub mod scene;
pub mod shapes;
pub mod view;

pub use overview::DiagramOverview;
pub use shapes::ShapeKind;
pub use view::{
    ConnectorCap, DiagramCard, DiagramCardRow, DiagramConnector, DiagramGroup, DiagramImage,
    DiagramItem, DiagramLayer, DiagramNote, DiagramShape, DiagramTool, DiagramView,
    DiagramViewEvent,
};
