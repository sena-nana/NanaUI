//! Mesh, stroke capsule, and retained path GPU pipelines.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use bytemuck::{Pod, Zeroable};
use nana_gpu::{__framework, LogicalBinding, LogicalBindingType, ResourceTable, ShaderStage};
use nana_ui_core::sort::CompactSort as _;
use nana_ui_scene::StrokeCap;

use super::{
    clip::{FragmentClip, LogicalRect},
    color::{orthographic_scaled, pack_linear, pack_paint_color, with_opacity},
    retained_buffer::RetainedBuffer,
    row_hash::RowMap,
    util::{BufferKind, CapacityPolicy, IdleDecay, Realloc, Resize, ShadowUniform, Slack},
};
use crate::{PhysicalRect, gpu_work::ManagedBuffer};

use crate::scene_paint;

const MESH_VERTEX: &[ShaderStage] = &[ShaderStage::Vertex];
const MESH_FRAGMENT: &[ShaderStage] = &[ShaderStage::Fragment];
/// What the precompiled mesh stages must have been compiled from: the
/// program and its resource layout key.
#[cfg(test)]
pub(super) fn precompiled_inputs() -> (String, u64) {
    (
        scene_paint::wgsl::joined(&[
            scene_paint::wgsl::TRIANGLE,
            scene_paint::wgsl::MOTION,
            scene_paint::wgsl::TRIANGLE_SOLID,
            scene_paint::wgsl::PATH,
            scene_paint::wgsl::COLOR,
        ]),
        mesh_layout_key(),
    )
}

fn pattern_layout_key() -> u64 {
    ResourceTable::new(vec![
        LogicalBinding::new(0, LogicalBindingType::SampledTexture, MESH_FRAGMENT),
        LogicalBinding::new(1, LogicalBindingType::Sampler, MESH_FRAGMENT),
    ])
    .expect("pattern table")
    .layout_key()
}

fn mesh_layout_key() -> u64 {
    ResourceTable::new(vec![
        LogicalBinding::new(0, LogicalBindingType::UniformBuffer, MESH_VERTEX)
            .min_size(std::mem::size_of::<Uniforms>() as u64),
        LogicalBinding::new(
            1,
            LogicalBindingType::StorageBuffer { read_only: true },
            MESH_FRAGMENT,
        ),
        LogicalBinding::new(
            2,
            LogicalBindingType::StorageBuffer { read_only: true },
            MESH_FRAGMENT,
        ),
        LogicalBinding::new(
            3,
            LogicalBindingType::StorageBuffer { read_only: true },
            MESH_FRAGMENT,
        ),
        LogicalBinding::new(
            4,
            LogicalBindingType::StorageBuffer { read_only: true },
            MESH_FRAGMENT,
        ),
        LogicalBinding::new(
            5,
            LogicalBindingType::StorageBuffer { read_only: true },
            MESH_FRAGMENT,
        )
        .min_size(std::mem::size_of::<[[f32; 4]; 2]>() as u64),
        LogicalBinding::new(
            6,
            LogicalBindingType::StorageBuffer { read_only: true },
            MESH_VERTEX,
        )
        .min_size(std::mem::size_of::<[f32; 4]>() as u64),
        LogicalBinding::new(
            7,
            LogicalBindingType::StorageBuffer { read_only: true },
            MESH_VERTEX,
        )
        .min_size(std::mem::size_of::<stroke::GpuStrokeTransform>() as u64),
        LogicalBinding::new(
            8,
            LogicalBindingType::StorageBuffer { read_only: true },
            MESH_VERTEX,
        )
        .min_size(std::mem::size_of::<stroke::GpuStrokeMotion>() as u64),
    ])
    .expect("mesh table")
    .layout_key()
        ^ scene_paint::motion::motion_layout_key().rotate_left(19)
        ^ pattern_layout_key().rotate_left(29)
}

/// Inline clip record used by the chart uniform.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct GpuClip {
    rect: [f32; 4],
    inv_abcd: [f32; 4],
    /// `xyz` = clip inverse e/f + corner radius; `w` = polygon vertex count.
    inv_ef_radius: [f32; 4],
    poly0: [f32; 4],
    poly1: [f32; 4],
    poly2: [f32; 4],
    poly3: [f32; 4],
    clip_meta: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuClip>() == 128);

impl GpuClip {
    #[cfg_attr(not(feature = "charts"), allow(dead_code))]
    pub(super) fn from_fragment(clip: FragmentClip) -> Self {
        let polygon = if clip.polygon_count >= 3 {
            super::clip::pack_polygon(&clip.polygon, clip.polygon_count)
        } else {
            [[0.0; 4]; 4]
        };
        Self {
            rect: clip.rect,
            inv_abcd: clip.inv_abcd,
            inv_ef_radius: [
                clip.inv_ef[0],
                clip.inv_ef[1],
                clip.corner_radius,
                f32::from(clip.polygon_count),
            ],
            poly0: polygon[0],
            poly1: polygon[1],
            poly2: polygon[2],
            poly3: polygon[3],
            clip_meta: [clip.motion_id, 0, 0, 0],
        }
    }
}

/// Retained mesh clip header. Matches `GpuClip` in `triangle_solid.wgsl`;
/// polygon vertices live in a separate table because rectangles, rounded
/// clips and ellipses never read them.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct GpuClipHeader {
    rect: [f32; 4],
    inv_abcd: [f32; 4],
    /// `xyz` = clip inverse e/f + corner radius; `w` = polygon vertex count.
    inv_ef_radius: [f32; 4],
    /// `x` = clip motion id; `y` = first polygon row for polygon clips.
    clip_meta: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuClipHeader>() == 64);
#[cfg(test)]
pub(super) const GPU_CLIP_BYTES: usize = std::mem::size_of::<GpuClipHeader>();

/// A clip before storage-slot assignment. Its 128-byte exact layout remains
/// the interning key, including the polygon data for polygonal clips.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct PackedClip {
    pub(super) header: GpuClipHeader,
    pub(super) polygon: [[f32; 4]; 4],
}

const _: () = assert!(std::mem::size_of::<PackedClip>() == 128);

/// Bit-exact intern key: every `PackedClip` float as native `to_bits` (128
/// bytes).
/// `PartialEq` would collapse `-0.0` with `0.0` and treat NaNs as never-equal.
pub(super) type ClipInternKey = [u32; 32];

impl PackedClip {
    pub(super) fn from_fragment(clip: FragmentClip) -> Self {
        let polygon = if clip.polygon_count >= 3 {
            super::clip::pack_polygon(&clip.polygon, clip.polygon_count)
        } else {
            [[0.0; 4]; 4]
        };
        Self {
            header: GpuClipHeader {
                rect: clip.rect,
                inv_abcd: clip.inv_abcd,
                inv_ef_radius: [
                    clip.inv_ef[0],
                    clip.inv_ef[1],
                    clip.corner_radius,
                    f32::from(clip.polygon_count),
                ],
                clip_meta: [
                    clip.motion_id,
                    if clip.polygon_count >= 3 { 0 } else { u32::MAX },
                    0,
                    0,
                ],
            },
            polygon,
        }
    }

    pub(super) fn has_polygon(&self) -> bool {
        self.header.inv_ef_radius[3] >= 3.0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Uniforms {
    transform: [f32; 16],
    viewport_scale: f32,
    /// The scene's corner curve exponent ([`nana_ui_core::CornerShape::exponent`]).
    corner_exponent: f32,
    _pad: [f32; 2],
}

#[derive(Clone, Copy)]
pub(super) struct MeshRange {
    pub first_instance: u32,
    pub instance_count: u32,
}

mod arena;
mod gradient;
mod pipeline;
mod stroke;

#[cfg(test)]
mod tests;

pub(super) use arena::{PathBuffers, PathRange};
pub(super) use gradient::PackedGradient;
#[cfg(test)]
pub(super) use pipeline::bind_pattern_for_test;
pub(super) use pipeline::{MeshBucketSpan, MeshPipeline, MeshPipelineTarget};
pub(super) use stroke::{MeshInstance, StrokeStyle};
