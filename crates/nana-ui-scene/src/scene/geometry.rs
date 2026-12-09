//! Scene geometry: rectangles, affine transforms and clip regions.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SceneRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AffineTransform(pub [f32; 6], pub [f32; 2]);

impl AffineTransform {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], [0.0, 0.0]);

    pub const fn from_matrix(matrix: [f32; 6]) -> Self {
        Self(matrix, [0.0, 0.0])
    }

    pub fn is_projective(self) -> bool {
        self.1[0].abs() > 1e-8 || self.1[1].abs() > 1e-8
    }

    pub fn then(self, rhs: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [g, h] = self.1;
        let [ra, rb, rc, rd, re, rf] = rhs.0;
        let [rg, rh] = rhs.1;
        let na = a * ra + c * rb + e * rg;
        let nb = b * ra + d * rb + f * rg;
        let nc = a * rc + c * rd + e * rh;
        let nd = b * rc + d * rd + f * rh;
        let ne = a * re + c * rf + e;
        let nf = b * re + d * rf + f;
        let ng = g * ra + h * rb + rg;
        let nh = g * rc + h * rd + rh;
        let ni = g * re + h * rf + 1.0;
        // Keep the CPU contract wide enough to match WGSL f32/FMA rounding.
        if !ni.is_finite() || ni.abs() < 1e-6 {
            return Self::IDENTITY;
        }
        let inv = 1.0 / ni;
        Self(
            [na * inv, nb * inv, nc * inv, nd * inv, ne * inv, nf * inv],
            [ng * inv, nh * inv],
        )
    }
}

impl From<[f32; 6]> for AffineTransform {
    fn from(matrix: [f32; 6]) -> Self {
        Self::from_matrix(matrix)
    }
}

impl Default for AffineTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum ClipShape {
    /// Axis-aligned (or transformed) rectangle.
    #[default]
    Rect,
    /// Rounded inset clip radius (px in border-box space).
    Rounded(f32),
    /// Ellipse filling [`ClipRegion::bounds`].
    Ellipse,
    /// `clip-path: polygon(...)` vertices in [`ClipRegion::bounds`] local space (px).
    Polygon(Vec<[f32; 2]>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClipRegion {
    pub bounds: SceneRect,
    pub transform: AffineTransform,
    pub shape: ClipShape,
    /// Non-zero GPU `MotionGpuDescriptor` ID (1-based) when an active
    /// `MOTION_GPU_KIND_CLIP` track animates this clip's bounds and corner
    /// radii on the GPU without rebuilding batches per frame.
    pub motion_id: u32,
}

impl ClipRegion {
    pub fn axis_aligned(bounds: SceneRect, transform: AffineTransform) -> Self {
        Self {
            bounds,
            transform,
            shape: ClipShape::Rect,
            motion_id: 0,
        }
    }

    pub fn rounded(bounds: SceneRect, transform: AffineTransform, corner_radius: f32) -> Self {
        let shape = if corner_radius > 0.0 {
            ClipShape::Rounded(corner_radius)
        } else {
            ClipShape::Rect
        };
        Self {
            bounds,
            transform,
            shape,
            motion_id: 0,
        }
    }

    /// Rounded-rect clip region driven on the GPU by `motion_id`.
    /// `bounds` holds the node's resting local rect (fixed across steady
    /// animation frames so cached projection tables and draw batches remain
    /// valid).
    pub fn animated_rounded(
        bounds: SceneRect,
        transform: AffineTransform,
        corner_radius: f32,
        motion_id: u32,
    ) -> Self {
        let shape = if corner_radius > 0.0 {
            ClipShape::Rounded(corner_radius)
        } else {
            ClipShape::Rect
        };
        Self {
            bounds,
            transform,
            shape,
            motion_id,
        }
    }

    /// Ellipse filling `bounds` (`clip-path: circle()` / `ellipse()`).
    pub fn ellipse(bounds: SceneRect, transform: AffineTransform) -> Self {
        Self {
            bounds,
            transform,
            shape: ClipShape::Ellipse,
            motion_id: 0,
        }
    }

    pub fn polygon(bounds: SceneRect, transform: AffineTransform, points: Vec<[f32; 2]>) -> Self {
        Self {
            bounds,
            transform,
            shape: ClipShape::Polygon(points),
            motion_id: 0,
        }
    }

    pub fn corner_radius(&self) -> f32 {
        match self.shape {
            ClipShape::Rounded(radius) => radius,
            _ => 0.0,
        }
    }

    pub fn polygon_points(&self) -> Option<&[[f32; 2]]> {
        match &self.shape {
            ClipShape::Polygon(points) => Some(points),
            _ => None,
        }
    }

    pub fn is_ellipse(&self) -> bool {
        matches!(self.shape, ClipShape::Ellipse)
    }

    pub fn is_complex(&self) -> bool {
        self.motion_id != 0 || !matches!(self.shape, ClipShape::Rect)
    }
}

pub(super) fn scene_rect(bounds: LayoutBox) -> SceneRect {
    SceneRect {
        x: bounds.x,
        y: bounds.y,
        width: bounds.width.max(0.0),
        height: bounds.height.max(0.0),
    }
}
