//! Backend-neutral render scene and frame plan for NanaUI.
//!
//! The crate consumes Scene IR extraction deltas. It owns no application state,
//! window, GPU device, or renderer objects. Product paint is `SceneWgpuPainter`
//! in `nana-ui`, which consumes this crate's `UiScene`.

mod icon;
mod plan;
mod scene;

pub use icon::{IconGeometry, IconPathCommand, IconShape, icon_geometry};
pub use nana_ui_scene_ir::{
    CustomPassNode, HostTextureNode, InlineGpuNode, InlineGpuPayload, SceneGpuNode,
};
pub use plan::{FramePlanError, RenderOperation};
pub use scene::VisibleDraws;
pub use scene::{
    AffineTransform, ClipRegion, ClipShape, CompositorLayer, CompositorLayerId,
    CompositorLayerKind, CompositorMotionBinding, CompositorPaintEncode, DashPattern, DrawCursor,
    DrawStamp, DrawStamps, EdgeFadeMask, FallbackTextSpec, FilterGroup, FramePlan,
    InsetShadowOverlay, LAYER_DEMOTE_HOLD, LAYER_PROMOTE_HOLD, LayerMask, LayerMaskMode, NodeMask,
    OpacityGroup, PathMesh, PathVertex, PrimitiveHandle, PrimitiveId, QuadSurfacePaint,
    SceneChangeMark, SceneChangeStamp, SceneChanges, SceneDelta, SceneDeltaStats, SceneDraw,
    SceneGlyphPresentation, SceneHostTexture, ScenePrimitive, ScenePrimitiveKind, SceneRect,
    SceneRichPaint, SceneRichRun, SceneTextEffects, SceneTextOpenType, SceneTextSpan, StrokeCap,
    StrokePattern, UiScene, css_text_effects, dash_phase_at, normalize_dash_pattern,
    retained_text_layout_matches_box, rich_fill_spans, walk_dashed_segment,
};

pub use nana_ui_core::{
    MOTION_GPU_DESCRIPTOR_SIZE, MOTION_GPU_KEYFRAME_SIZE, MOTION_GPU_TIME_SIZE,
    MotionGpuDescriptor, MotionGpuKeyframe, MotionGpuTime, MotionGpuValue,
};

#[cfg(feature = "test-counters")]
#[doc(hidden)]
pub use crate::scene::custom_paint::{
    WIDGET_VECTOR_BLOCK as __WIDGET_VECTOR_BLOCK, WIDGET_VECTOR_PAINT as __WIDGET_VECTOR_PAINT,
};

#[cfg(feature = "test-counters")]
#[doc(hidden)]
pub mod __derived_counts {
    pub use crate::scene::derived_counts::{
        CullingFate, CullingWrites, DerivedCounts, Fate, LazyProjection, PassCounts,
        ProjectionFate, take,
    };
}
