//! Backend-neutral retained scene IR shared by `nana-ui-runtime`, `nana-ui-scene`, and `nana-ui`.
//!
//! This crate carries zero `wgpu` and zero `nana-ui-css` dependencies. It defines
//! the canonical extraction contract ([`ExtractedNode`], [`ExtractedMove`]),
//! typed GPU content nodes ([`SceneGpuNode`]), retained vector recordings
//! ([`PaintRecording`]), node-local widget visuals ([`WidgetPaintOutput`]),
//! and shared sticky/text/geometry primitives.

pub mod extracted;
pub mod geometry;
pub mod gpu;
pub mod id;
pub mod paint;
pub mod style;
pub mod widget_visual;

pub use extracted::*;
pub use geometry::*;
pub use gpu::*;
pub use id::*;
pub use paint::*;
pub use style::*;
pub use widget_visual::*;
