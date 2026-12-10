//! What a frame plan is made of: the operations a backend runs in scene
//! order, and the one way a scene can refuse to be planned.

use std::fmt;

use crate::PrimitiveId;

/// One step of a frame, in paint order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderOperation {
    /// Draw an ordinary primitive.
    Draw(PrimitiveId),
    /// Hand the frame to the custom renderer of this primitive.
    InvokeCustom(PrimitiveId),
}

/// Why a scene has no frame plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FramePlanError {
    /// Two custom nodes claim this resource with different revisions or
    /// renderers ([`crate::UiScene::conflicting_external_resource`]).
    ConflictingExternalResource(String),
}

impl fmt::Display for FramePlanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConflictingExternalResource(resource) => write!(
                formatter,
                "external render resource `{resource}` has conflicting scene revisions"
            ),
        }
    }
}

impl std::error::Error for FramePlanError {}
