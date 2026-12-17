//! Shared diagram canvas primitives (70-models-er.md §2): the scene description, text
//! measuring/fitting, offscreen export and the slice 0 sample view.
//!
//! The pure geometry lives in `naviduck_util::diagram`; this module renders the same
//! [`scene::Scene`] on screen and exports it to SVG/PNG/JPEG/PDF.

pub mod export;
pub mod measure;
pub mod sample;
pub mod scene;
