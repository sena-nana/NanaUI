//! Backend-neutral render scene and frame plan for NanaUI.
//!
//! The crate consumes Runtime extraction deltas. It owns no application state,
//! window, GPU device, or renderer objects. Product paint is `SceneWgpuPainter`
//! in `nana-ui`, which consumes this crate's `UiScene`.

mod document_access;
pub use document_access::DocumentAccessError;
mod icon;
mod plan;
mod runtime_document;
mod scene;

pub use icon::{IconGeometry, IconPathCommand, IconShape, icon_geometry};
pub use plan::{FramePlanError, RenderOperation};
pub use runtime_document::{RuntimeDocument, RuntimeFrameUpdate};
pub use scene::{
    AffineTransform, ClipRegion, ClipShape, CompositorLayer, CompositorLayerId,
    CompositorLayerKind, CompositorMotionBinding, CompositorPaintEncode, DashPattern, EdgeFadeMask,
    FallbackTextSpec, FilterGroup, FramePlan, InsetShadowOverlay, LAYER_DEMOTE_HOLD,
    LAYER_PROMOTE_HOLD, LayerMask, LayerMaskMode, NodeMask, OpacityGroup, PathMesh, PathVertex,
    PrimitiveId, QuadSurfacePaint, SceneChangeMark, SceneChangeStamp, SceneChanges, SceneDelta,
    SceneDeltaStats, SceneDraw, SceneGlyphPresentation, SceneHostTexture, ScenePrimitive,
    ScenePrimitiveKind, SceneRect, SceneRichPaint, SceneRichRun, SceneTextEffects,
    SceneTextOpenType, SceneTextSpan, StrokeCap, StrokePattern, UiScene, css_text_effects,
    dash_phase_at, normalize_dash_pattern, retained_text_layout_matches_box, rich_fill_spans,
    walk_dashed_segment,
};

pub use nana_ui_core::{
    MOTION_GPU_DESCRIPTOR_SIZE, MOTION_GPU_KEYFRAME_SIZE, MOTION_GPU_TIME_SIZE,
    MotionGpuDescriptor, MotionGpuKeyframe, MotionGpuTime, MotionGpuValue,
};
