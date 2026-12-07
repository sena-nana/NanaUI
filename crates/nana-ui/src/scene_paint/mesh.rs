use std::collections::HashMap;
use std::sync::{Arc, Weak};

use bytemuck::{Pod, Zeroable};
use nana_gpu::{__framework, LogicalBinding, LogicalBindingType, ResourceTable, ShaderStage};
use nana_ui_scene::StrokeCap;

use super::{
    clip::{FragmentClip, LogicalRect},
    color::{orthographic_scaled, pack_linear, pack_paint_color, with_opacity},
    util::{BufferKind, CapacityPolicy, IdleDecay, Realloc, Resize, ShadowUniform, Slack},
};
use crate::{PhysicalRect, gpu_work::ManagedBuffer};

const INITIAL_INSTANCES: usize = 256;
/// Unique `FragmentClip` slots interned per frame. The storage buffer grows
/// to the next power of two past this; strokes are never dropped.
const INITIAL_CLIPS: usize = 16;
const INSTANCES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.triangle.instances",
    std::mem::size_of::<MeshInstance>() as u64,
);
const CLIPS: BufferKind = BufferKind::storage(
    "nana-ui.scene.triangle.clips",
    std::mem::size_of::<GpuClip>() as u64,
);
/// The two share one shrink window, counted while either is at least four
/// times its fit; when it elapses only a buffer that is itself that large
/// shrinks.
const INSTANCE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_INSTANCES,
    slack: Slack::AtLeast(4),
};
const CLIP_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_CLIPS,
    slack: Slack::AtLeast(4),
};
const ROUND_CAP: f32 = 0.0;
const BUTT_CAP: f32 = 1.0;
const MIN_SEGMENT_LEN_SQ: f32 = f32::EPSILON * f32::EPSILON;
const MESH_VERTEX: &[ShaderStage] = &[ShaderStage::Vertex];
const MESH_FRAGMENT: &[ShaderStage] = &[ShaderStage::Fragment];
/// What the precompiled mesh stages must have been compiled from: the
/// program and its resource layout key.
#[cfg(test)]
pub(super) fn precompiled_inputs() -> (String, u64) {
    (
        super::wgsl::joined(&[
            super::wgsl::TRIANGLE,
            super::wgsl::MOTION,
            super::wgsl::TRIANGLE_SOLID,
            super::wgsl::PATH,
            super::wgsl::COLOR,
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
    ])
    .expect("mesh table")
    .layout_key()
        ^ super::motion::motion_layout_key().rotate_left(19)
        ^ pattern_layout_key().rotate_left(29)
}

pub(super) struct StrokeStyle<'a> {
    pub width: f32,
    pub widths: &'a [f32],
    pub cap: StrokeCap,
    pub dash: &'a [f32],
    pub dash_offset: f32,
    pub colors: &'a [[f32; 4]],
}

/// Per-segment instance. Clip is a palette index, not an inline 88-byte clip.
/// Color stays on the instance so per-point strokes can differ in one draw.
/// Endpoints/radii stay pre-affine; `affine` maps the covering quad and inverts
/// in the fragment SDF so a vanilla disc becomes an ellipse under non-uniform scale.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct MeshInstance {
    color: [f32; 4],
    p0: [f32; 2],
    p1: [f32; 2],
    radii: [f32; 2],
    clip_index: u32,
    packed_caps: f32,
    affine: [f32; 6],
    motion_origin: [f32; 2],
    motion_ids: [u32; 2],
}

const _: () = assert!(std::mem::size_of::<MeshInstance>() == 88);

/// GPU clip record. Matches `GpuClip` in `triangle_solid.wgsl`.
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
}

pub(super) const GPU_CLIP_BYTES: usize = std::mem::size_of::<GpuClip>();
const _: () = assert!(GPU_CLIP_BYTES == 112);

/// Bit-exact intern key: every `GpuClip` float as native `to_bits` (112 bytes).
/// `PartialEq` would collapse `-0.0` with `0.0` and treat NaNs as never-equal.
type ClipInternKey = [u32; 28];

impl GpuClip {
    pub(super) fn from_fragment(clip: FragmentClip) -> Self {
        let polys = super::clip::pack_polygon(&clip.polygon, clip.polygon_count);
        Self {
            rect: clip.rect,
            inv_abcd: clip.inv_abcd,
            inv_ef_radius: [
                clip.inv_ef[0],
                clip.inv_ef[1],
                clip.corner_radius,
                f32::from(clip.polygon_count),
            ],
            poly0: polys[0],
            poly1: polys[1],
            poly2: polys[2],
            poly3: polys[3],
        }
    }
}

impl MeshInstance {
    fn segment(
        color: [f32; 4],
        p0: [f32; 2],
        p1: [f32; 2],
        r0: f32,
        r1: f32,
        start_cap: StrokeCap,
        end_cap: StrokeCap,
    ) -> Self {
        Self {
            color,
            p0,
            p1,
            radii: [r0, r1],
            clip_index: 0,
            packed_caps: pack_caps(start_cap, end_cap),
            affine: super::clip::IDENTITY_AFFINE,
            motion_origin: [0.0, 0.0],
            motion_ids: [0, 0],
        }
    }
}

fn cap_code(cap: StrokeCap) -> f32 {
    match cap {
        StrokeCap::Round => ROUND_CAP,
        StrokeCap::Butt | StrokeCap::Square => BUTT_CAP,
    }
}

fn pack_caps(start: StrokeCap, end: StrokeCap) -> f32 {
    cap_code(start) + 2.0 * cap_code(end)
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

pub(super) struct MeshRange {
    pub first_instance: u32,
    pub instance_count: u32,
}

/// One custom-paint path vertex (Issue #217), retained on the GPU as the
/// mesh was built: node-local, before any transform. Matches
/// `PathVertexInput` in `path.wgsl`. What a frame changes (where the node
/// is, its opacity and clip) is a [`GpuPathInstance`].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct GpuPathVertex {
    position: [f32; 2],
    /// [`nana_ui_scene::PathVertex::extrude`], in node space; the vertex
    /// shader carries it to the screen (`path_screen_extrude`).
    extrude: [f32; 2],
    /// Gradient-space position; read only under a gradient.
    paint_pos: [f32; 2],
    coverage: f32,
    /// Linear RGBA, straight alpha, before the draw's opacity.
    color: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuPathVertex>() == 44);

/// What one path draw adds to its retained vertices this frame. Matches
/// `PathInstanceInput` in `path.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct GpuPathInstance {
    /// The linear part of the node-to-scene affine.
    abcd: [f32; 4],
    /// Its translation, then the mesh's origin in the node's layout space.
    ef_origin: [f32; 4],
    opacity: f32,
    clip_index: u32,
    gradient: u32,
    /// The node's `mask-image` as a gradient of the palette, evaluated at the
    /// fragment through the gradient's `space`; `NO_GRADIENT` for none.
    mask: u32,
    motion_origin: [f32; 2],
    motion_ids: [u32; 2],
}

const _: () = assert!(std::mem::size_of::<GpuPathInstance>() == 64);

impl GpuPathInstance {
    /// Bitwise, so equal draws share an instance (and can merge) whatever
    /// their floats hold.
    fn same(&self, other: &Self) -> bool {
        bytemuck::bytes_of(self) == bytemuck::bytes_of(other)
    }
}

const NO_GRADIENT: u32 = u32::MAX;
/// Colour stops a GPU gradient holds. A gradient with more is resampled.
const GRADIENT_STOPS: usize = 16;
const INITIAL_GRADIENTS: usize = 4;

/// One gradient or pattern entry. Matches `GpuGradient` in `path.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct GpuGradient {
    /// kind (0 linear, 1 radial, 2 conic, 3 two-circle radial, 4 pattern),
    /// extend (0 pad, 1 repeat, 2 reflect; or pattern repeat bits),
    /// stop count, interpolation color space (0 PremulSrgb, 1 LinearScRgb, 2 Oklab).
    header: [u32; 4],
    /// Linear: start.xy, end.xy. Radial: center.xy, radius. Conic: center.xy,
    /// start angle. Two-circle radial: start.xy, end.xy. Pattern: src uv [u0, v0, du, dv].
    geometry: [f32; 4],
    /// Two-circle radial: [start_radius, end_radius, 0, 0]. Pattern: [tile_w, tile_h, 0, 0].
    geometry2: [f32; 4],
    offsets: [[f32; 4]; GRADIENT_STOPS / 4],
    /// Premultiplied stops, in the space `header.w` names.
    colors: [[f32; 4]; GRADIENT_STOPS],
    /// A mask's map from scene px into its `geometry`'s space, `[a, b, c, d]`
    /// and `[e, f, _, _]` as an [`Affine`](nana_ui_runtime::Affine). Unused by
    /// a paint gradient, which is evaluated at its vertices' `paint_pos`.
    space: [[f32; 4]; 2],
}

#[allow(clippy::excessive_precision)]
fn linear_to_oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

impl GpuGradient {
    fn from_resolved(gradient: &nana_ui_runtime::ResolvedGradient) -> Self {
        use nana_ui_runtime::{GradientColorSpace, GradientExtend, GradientShape};
        let (kind, geometry, geometry2) = match gradient.shape {
            GradientShape::Linear { start, end } => {
                (0, [start[0], start[1], end[0], end[1]], [0.0; 4])
            }
            GradientShape::Radial { center, radius } => {
                (1, [center[0], center[1], radius, 0.0], [0.0; 4])
            }
            GradientShape::RadialTwoCircle {
                start,
                start_radius,
                end,
                end_radius,
            } => (
                3,
                [start[0], start[1], end[0], end[1]],
                [start_radius.max(0.0), end_radius.max(0.0), 0.0, 0.0],
            ),
            GradientShape::Conic {
                center,
                start_angle,
            } => (2, [center[0], center[1], start_angle, 0.0], [0.0; 4]),
        };
        let extend = match gradient.extend {
            GradientExtend::Pad => 0,
            GradientExtend::Repeat => 1,
            GradientExtend::Reflect => 2,
        };
        let space = match gradient.color_space {
            GradientColorSpace::PremulSrgb => u32::from(gradient.linear_stops.is_some()),
            GradientColorSpace::LinearScRgb => 1,
            GradientColorSpace::Oklab => 2,
        };
        let raw_source = match space {
            0 => gradient.stops.as_slice(),
            _ => gradient
                .linear_stops
                .as_deref()
                .unwrap_or(gradient.stops.as_slice()),
        };
        let converted: Vec<(f32, [f32; 4])> = if space == 2 {
            raw_source
                .iter()
                .map(|&(offset, [r, g, b, a])| {
                    let [l, ok_a, ok_b] = if gradient.linear_stops.is_some() {
                        linear_to_oklab([r, g, b])
                    } else {
                        let (linear_rgb, _) = nana_ui_core::PaintColor::Srgb {
                            rgba: [r, g, b, 1.0],
                        }
                        .to_linear_sc_rgb();
                        linear_to_oklab(linear_rgb)
                    };
                    (offset, [l, ok_a, ok_b, a])
                })
                .collect()
        } else {
            raw_source.to_vec()
        };
        let stops: Vec<(f32, [f32; 4])> = if converted.len() <= GRADIENT_STOPS {
            converted
        } else {
            (0..GRADIENT_STOPS)
                .map(|i| {
                    let t = i as f32 / (GRADIENT_STOPS - 1) as f32;
                    (t, sample_stops(&converted, t))
                })
                .collect()
        };
        let mut packed = Self::zeroed();
        packed.header = [kind, extend, stops.len() as u32, space];
        packed.geometry = geometry;
        packed.geometry2 = geometry2;
        for (index, (offset, [r, g, b, a])) in stops.iter().enumerate() {
            let alpha = if a.is_finite() {
                a.clamp(0.0, 1.0)
            } else {
                0.0
            };
            packed.offsets[index / 4][index % 4] = *offset;
            packed.colors[index] = [r * alpha, g * alpha, b * alpha, alpha];
        }
        packed
    }

    fn from_pattern(pattern: &nana_ui_runtime::ResolvedPattern, tex_w: u32, tex_h: u32) -> Self {
        use nana_ui_runtime::PatternRepeat;
        let repeat_bits = match pattern.repeat {
            PatternRepeat::NoRepeat => 0u32,
            PatternRepeat::RepeatX => 1u32,
            PatternRepeat::RepeatY => 2u32,
            PatternRepeat::Repeat => 3u32,
        };
        let tw = tex_w.max(1) as f32;
        let th = tex_h.max(1) as f32;
        let (src_uv, tile_size) = match pattern.src_rect {
            Some(sr) => {
                let u0 = (sr.x / tw).clamp(0.0, 1.0);
                let v0 = (sr.y / th).clamp(0.0, 1.0);
                let u1 = ((sr.x + sr.width) / tw).clamp(u0, 1.0);
                let v1 = ((sr.y + sr.height) / th).clamp(v0, 1.0);
                let du = (u1 - u0).max(1e-6);
                let dv = (v1 - v0).max(1e-6);
                ([u0, v0, du, dv], [(du * tw).max(1.0), (dv * th).max(1.0)])
            }
            None => ([0.0, 0.0, 1.0, 1.0], [tw, th]),
        };
        let mut packed = Self::zeroed();
        packed.header = [4, repeat_bits, 0, 0];
        packed.geometry = src_uv;
        packed.geometry2 = [tile_size[0], tile_size[1], 0.0, 0.0];
        packed
    }
}

impl GpuGradient {
    /// A node's `mask-image` as the path shader evaluates it at a fragment:
    /// `to_layout` takes scene px back to layout space, where the node's box
    /// starts at `origin`.
    ///
    /// This is `mask_alpha` of `quad_paint_data.wgsl` over the node's own
    /// box, rewritten as a palette gradient: the same gradient line, the same
    /// eight stops at most, interpolated premultiplied in linear scRGB. A
    /// point past the box takes the gradient's end value. `None` for a radial
    /// gradient whose centre does not resolve, which the quad skips too.
    fn from_node_mask(
        mask: &nana_ui_scene::NodeMask,
        to_layout: [f32; 6],
        origin: [f32; 2],
    ) -> Option<Self> {
        use nana_ui_core::CssGradient;
        let [width, height] = mask.size;
        // `geometry` lies in the box's uv, scaled per axis by `scale`.
        let (kind, geometry, scale, stops) = match &mask.gradient {
            CssGradient::Linear(linear) => {
                // `gradient_t`: t = dot(uv − ½, axis) / (|axis.x| + |axis.y|)
                // + ½, the line from ½ − d/2 to ½ + d/2 with d = axis · denom.
                let (sin, cos) = linear.angle_deg.to_radians().sin_cos();
                let denom = sin.abs() + cos.abs();
                let half = [sin * denom * 0.5, -cos * denom * 0.5];
                (
                    0,
                    [0.5 - half[0], 0.5 - half[1], 0.5 + half[0], 0.5 + half[1]],
                    [1.0, 1.0],
                    linear.stops.as_slice(),
                )
            }
            CssGradient::Radial(radial) => {
                let [cx, cy] = radial.resolved_center(width, height)?;
                if radial.circle {
                    // `radial_gradient_t`: distance in uv over the farthest
                    // corner's.
                    let farthest = (cx.max(1.0 - cx)).hypot(cy.max(1.0 - cy)).max(1e-4);
                    (
                        1,
                        [cx, cy, farthest, 0.0],
                        [1.0, 1.0],
                        radial.stops.as_slice(),
                    )
                } else {
                    // An ellipse reaching the farther side on each axis: in
                    // uv scaled by its radii it is the unit circle.
                    let rx = cx.max(1.0 - cx).max(1e-4);
                    let ry = cy.max(1.0 - cy).max(1e-4);
                    (
                        1,
                        [cx / rx, cy / ry, 1.0, 0.0],
                        [1.0 / rx, 1.0 / ry],
                        radial.stops.as_slice(),
                    )
                }
            }
        };
        let mut packed = Self::zeroed();
        let stops = &stops[..stops.len().min(8)];
        // No stops at all is one transparent stop, as the quad reads it.
        packed.header = [kind, 0, stops.len().max(1) as u32, 1];
        packed.geometry = geometry;
        for (index, stop) in stops.iter().enumerate() {
            let [r, g, b, a] = pack_paint_color(stop.color);
            let a = a.clamp(0.0, 1.0);
            packed.offsets[index / 4][index % 4] = stop.position;
            packed.colors[index] = [r * a, g * a, b * a, a];
        }
        // Scene px → layout → node-local (− origin) → uv (÷ size) → `scale`.
        let [a, b, c, d, e, f] = to_layout;
        let sx = scale[0] / width;
        let sy = scale[1] / height;
        packed.space = [
            [sx * a, sy * b, sx * c, sy * d],
            [sx * (e - origin[0]), sy * (f - origin[1]), 0.0, 0.0],
        ];
        Some(packed)
    }
}

/// Straight colour of sorted stops at `t`, interpolated premultiplied in the
/// stops' own space.
fn sample_stops(stops: &[(f32, [f32; 4])], t: f32) -> [f32; 4] {
    let premultiplied = |[r, g, b, a]: [f32; 4]| {
        let a = if a.is_finite() {
            a.clamp(0.0, 1.0)
        } else {
            0.0
        };
        [r * a, g * a, b * a, a]
    };
    let Some(next) = stops.iter().position(|(offset, _)| *offset >= t) else {
        return stops.last().map_or([0.0; 4], |stop| stop.1);
    };
    if next == 0 {
        return stops[0].1;
    }
    let (o0, c0) = stops[next - 1];
    let (o1, c1) = stops[next];
    let k = if o1 > o0 { (t - o0) / (o1 - o0) } else { 1.0 };
    let (p0, p1) = (premultiplied(c0), premultiplied(c1));
    let mixed: [f32; 4] = std::array::from_fn(|i| p0[i] + (p1[i] - p0[i]) * k);
    if mixed[3] <= 0.0 {
        return [0.0; 4];
    }
    [
        mixed[0] / mixed[3],
        mixed[1] / mixed[3],
        mixed[2] / mixed[3],
        mixed[3],
    ]
}

const INITIAL_PATH_VERTICES: usize = 256;
const INITIAL_PATH_INDICES: usize = 768;
const INITIAL_PATH_INSTANCES: usize = 16;
const PATH_GRADIENTS: BufferKind = BufferKind::storage(
    "nana-ui.scene.mesh.gradients",
    std::mem::size_of::<GpuGradient>() as u64,
);
const PATH_VERTICES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.mesh.vertices",
    std::mem::size_of::<GpuPathVertex>() as u64,
);
const PATH_INDICES: BufferKind = BufferKind::index(
    "nana-ui.scene.mesh.indices",
    std::mem::size_of::<u32>() as u64,
);
const PATH_INSTANCES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.mesh.path_instances",
    std::mem::size_of::<GpuPathInstance>() as u64,
);
/// The gradient and instance tables share one shrink window, counted while
/// either is at least four times its fit.
const PATH_GRADIENT_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_GRADIENTS,
    slack: Slack::AtLeast(4),
};
const PATH_INSTANCE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PATH_INSTANCES,
    slack: Slack::AtLeast(4),
};
/// The arena's two buffers share another window, counted while either is
/// more than four times its fit: one at exactly four times stays.
const PATH_VERTEX_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PATH_VERTICES,
    slack: Slack::MoreThan(4),
};
const PATH_INDEX_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PATH_INDICES,
    slack: Slack::MoreThan(4),
};
/// Frames a retained mesh stays on the GPU after the last frame that drew it.
const PATH_RETAIN_FRAMES: u64 = 120;
/// Retained path bytes past which a frame keeps only the meshes the frame
/// before it drew.
const PATH_ARENA_BUDGET: usize = 64 << 20;
/// Dead vertices the arena carries before it is compacted, whatever it holds.
const PATH_COMPACT_MIN_VERTICES: u32 = 16 * 1024;

pub(super) struct PathRange {
    pub first_index: u32,
    pub index_count: u32,
    /// The draw's [`GpuPathInstance`]. Ranges merge only within one.
    pub instance: u32,
    /// Cache key when painted with a [`ResolvedPattern`].
    pub pattern: Option<String>,
}

/// A cheap fingerprint of what a mesh puts in the arena: a hash of its
/// bounds, explicit solid and a few sampled vertices and indices, with its
/// vertex and index counts. Meshes that share one are compared in full
/// before they share a range.
type Probe = (u64, u32, u32);

/// A retained mesh the scene holds.
struct ResidentPath {
    /// While this is held the mesh's allocation cannot be reused, so its
    /// address keys the entry for as long as the entry lives.
    mesh: Weak<nana_ui_scene::PathMesh>,
    slot: u64,
}

/// One range of the path arena, shared by every mesh with its content.
struct PathSlot {
    /// The mesh the range is written from, one the scene holds while any
    /// does. Once none does, the slot keeps it one more frame, its bytes
    /// still on the GPU, for a mesh re-recorded with the same content to
    /// be compared with and take the range over.
    mesh: Arc<nana_ui_scene::PathMesh>,
    probe: Probe,
    /// A mesh the scene holds names the slot.
    held: bool,
    first_vertex: u32,
    vertex_count: u32,
    first_index: u32,
    index_count: u32,
    /// The last frame that drew it.
    frame: u64,
}

/// Custom-paint path triangles, retained on the GPU per mesh. A mesh's
/// vertices and indices are written once, when a frame first draws it, at
/// a range of one shared arena, node-local; each draw then only sends a
/// [`GpuPathInstance`], so a scroll or a compositor scale moves no vertex.
/// Meshes with the same content share a range, so a mesh re-recorded with
/// unchanged geometry takes over the one its predecessor left.
/// Separate from the stroke instances, but drawn with the same globals and
/// clip palette.
pub(super) struct PathBuffers {
    gradients: ManagedBuffer,
    gradient_capacity: usize,
    pending_gradients: Vec<GpuGradient>,
    uploaded_gradients: Vec<GpuGradient>,
    /// Gradients already queued this frame, by the resolved gradient they
    /// came from: a mesh repainted every frame shares one.
    gradient_intern: HashMap<usize, u32>,
    vertices: ManagedBuffer,
    vertex_capacity: usize,
    indices: ManagedBuffer,
    index_capacity: usize,
    resident: HashMap<usize, ResidentPath>,
    slots: HashMap<u64, PathSlot>,
    /// The slots with each [`Probe`].
    probes: HashMap<Probe, Vec<u64>>,
    next_slot: u64,
    /// The arena's used ends; what lies below them and no slot names is dead.
    vertex_end: u32,
    index_end: u32,
    live_vertices: u32,
    live_indices: u32,
    frame: u64,
    /// Slots placed since the last upload, in arena order, not yet written.
    unwritten: Vec<u64>,
    /// Every slot must be written again: the arena was compacted or replaced.
    rewrite: bool,
    instances: ManagedBuffer,
    instance_capacity: usize,
    pending_instances: Vec<GpuPathInstance>,
    uploaded_instances: Vec<GpuPathInstance>,
    arena_shrink: IdleDecay,
    buffer_shrink: IdleDecay,
    scratch_vertices: Vec<GpuPathVertex>,
    scratch_indices: Vec<u32>,
    /// [`MeshPipeline::transform_paths_on_cpu`]: this frame's moved copies.
    #[cfg(test)]
    cpu_transformed: Option<Vec<Arc<nana_ui_scene::PathMesh>>>,
}

impl PathBuffers {
    fn new(device: &wgpu::Device) -> Self {
        Self {
            gradients: PATH_GRADIENTS.create(device, INITIAL_GRADIENTS),
            gradient_capacity: INITIAL_GRADIENTS,
            pending_gradients: Vec::new(),
            uploaded_gradients: Vec::new(),
            gradient_intern: HashMap::new(),
            vertices: PATH_VERTICES.create(device, INITIAL_PATH_VERTICES),
            vertex_capacity: INITIAL_PATH_VERTICES,
            indices: PATH_INDICES.create(device, INITIAL_PATH_INDICES),
            index_capacity: INITIAL_PATH_INDICES,
            resident: HashMap::new(),
            slots: HashMap::new(),
            probes: HashMap::new(),
            next_slot: 0,
            vertex_end: 0,
            index_end: 0,
            live_vertices: 0,
            live_indices: 0,
            frame: 0,
            unwritten: Vec::new(),
            rewrite: false,
            instances: PATH_INSTANCES.create(device, INITIAL_PATH_INSTANCES),
            instance_capacity: INITIAL_PATH_INSTANCES,
            pending_instances: Vec::new(),
            uploaded_instances: Vec::new(),
            arena_shrink: IdleDecay::default(),
            buffer_shrink: IdleDecay::default(),
            scratch_vertices: Vec::new(),
            scratch_indices: Vec::new(),
            #[cfg(test)]
            cpu_transformed: None,
        }
    }

    /// Meshes retained and the bytes their arena allocates.
    fn counters(&self) -> (u64, u64) {
        (
            self.resident.len() as u64,
            (self.vertex_capacity * std::mem::size_of::<GpuPathVertex>()
                + self.index_capacity * std::mem::size_of::<u32>()) as u64,
        )
    }

    fn live_bytes(&self) -> usize {
        self.live_vertices as usize * std::mem::size_of::<GpuPathVertex>()
            + self.live_indices as usize * std::mem::size_of::<u32>()
    }

    /// Start a frame: drop the meshes the scene let go of, the ranges no
    /// held mesh names unless the last frame drew them, those no frame drew
    /// for [`PATH_RETAIN_FRAMES`], and over [`PATH_ARENA_BUDGET`] every one
    /// the last frame did not draw; compact the arena once it is mostly dead.
    /// Draw ranges are handed out after this, so they stay valid.
    fn begin_frame(&mut self) {
        #[cfg(test)]
        if let Some(kept) = self.cpu_transformed.as_mut() {
            kept.clear();
        }
        self.pending_gradients.clear();
        self.gradient_intern.clear();
        self.pending_instances.clear();
        self.frame += 1;
        let frame = self.frame;
        let over_budget = self.live_bytes() > PATH_ARENA_BUDGET;
        let slots = &self.slots;
        self.resident.retain(|_, entry| {
            // The slot's own reference does not keep a mesh in the scene.
            let ours = slots
                .get(&entry.slot)
                .is_some_and(|slot| std::ptr::eq(Arc::as_ptr(&slot.mesh), entry.mesh.as_ptr()));
            entry.mesh.strong_count() > usize::from(ours)
        });
        for slot in self.slots.values_mut() {
            slot.held = false;
        }
        for entry in self.resident.values() {
            if let Some(slot) = self.slots.get_mut(&entry.slot) {
                slot.held = true;
                // Hold a mesh the scene holds, not one it let go of.
                if Arc::strong_count(&slot.mesh) == 1
                    && let Some(mesh) = entry.mesh.upgrade()
                {
                    slot.mesh = mesh;
                }
            }
        }
        let (mut live_vertices, mut live_indices) = (0u32, 0u32);
        let probes = &mut self.probes;
        self.slots.retain(|id, slot| {
            // Unheld, a range lingers one frame after its last draw: a mesh
            // re-recorded with the same content takes it over.
            let keep = (slot.held || slot.frame + 1 >= frame)
                && slot.frame + PATH_RETAIN_FRAMES >= frame
                && !(over_budget && slot.frame + 1 < frame);
            if keep {
                live_vertices += slot.vertex_count;
                live_indices += slot.index_count;
            } else if let Some(ids) = probes.get_mut(&slot.probe) {
                ids.retain(|other| other != id);
                if ids.is_empty() {
                    probes.remove(&slot.probe);
                }
            }
            keep
        });
        let slots = &self.slots;
        self.resident
            .retain(|_, entry| slots.contains_key(&entry.slot));
        self.live_vertices = live_vertices;
        self.live_indices = live_indices;
        let dead_vertices = self.vertex_end - live_vertices;
        let dead_indices = self.index_end - live_indices;
        if (live_vertices == 0 && self.vertex_end > 0)
            || dead_vertices > live_vertices.max(PATH_COMPACT_MIN_VERTICES)
            || dead_indices > live_indices.max(3 * PATH_COMPACT_MIN_VERTICES)
        {
            self.compact();
        }
    }

    /// Pack the live slots at the start of the arena, in the order they
    /// were placed, so ranges that were adjacent stay adjacent. An unheld
    /// slot moves too, but is written only once a mesh takes it over.
    fn compact(&mut self) {
        let mut order: Vec<(u32, u64)> = self
            .slots
            .iter()
            .map(|(key, slot)| (slot.first_vertex, *key))
            .collect();
        order.sort_unstable();
        let (mut vertex, mut index) = (0u32, 0u32);
        for (_, key) in &order {
            let slot = self.slots.get_mut(key).expect("listed slot");
            slot.first_vertex = vertex;
            slot.first_index = index;
            vertex += slot.vertex_count;
            index += slot.index_count;
        }
        self.vertex_end = vertex;
        self.index_end = index;
        self.unwritten.clear();
        self.rewrite = !self.slots.is_empty();
    }

    /// The arena range of `mesh`'s indices: the one a mesh with the same
    /// content holds or just let go of, or a new one, written at upload.
    fn resident(&mut self, mesh: &Arc<nana_ui_scene::PathMesh>) -> (u32, u32) {
        let key = Arc::as_ptr(mesh) as usize;
        let id = match self.resident.get(&key) {
            Some(entry) => entry.slot,
            None => {
                let slot = self.share_or_place(mesh);
                self.resident.insert(
                    key,
                    ResidentPath {
                        mesh: Arc::downgrade(mesh),
                        slot,
                    },
                );
                slot
            }
        };
        let frame = self.frame;
        let slot = self.slots.get_mut(&id).expect("a resident mesh's slot");
        slot.held = true;
        // Taking over a range: let the mesh the scene dropped go.
        if Arc::strong_count(&slot.mesh) == 1 && !Arc::ptr_eq(&slot.mesh, mesh) {
            slot.mesh = Arc::clone(mesh);
        }
        slot.frame = frame;
        (slot.first_index, slot.index_count)
    }

    /// The slot of a mesh with `mesh`'s content, or a new one. Only a mesh
    /// new to the painter comes here, so only a frame that records meshes
    /// pays for the probe, and for the full comparison only on a match.
    fn share_or_place(&mut self, mesh: &Arc<nana_ui_scene::PathMesh>) -> u64 {
        let probe = mesh_probe(mesh);
        if let Some(ids) = self.probes.get(&probe)
            && let Some(&id) = ids
                .iter()
                .find(|id| same_content(&self.slots[*id].mesh, mesh))
        {
            return id;
        }
        let id = self.next_slot;
        self.next_slot += 1;
        let (_, vertex_count, index_count) = probe;
        self.slots.insert(
            id,
            PathSlot {
                mesh: Arc::clone(mesh),
                probe,
                held: true,
                first_vertex: self.vertex_end,
                vertex_count,
                first_index: self.index_end,
                index_count,
                frame: self.frame,
            },
        );
        self.probes.entry(probe).or_default().push(id);
        self.vertex_end += vertex_count;
        self.index_end += index_count;
        self.live_vertices += vertex_count;
        self.live_indices += index_count;
        if !self.rewrite {
            self.unwritten.push(id);
        }
        id
    }

    /// Queue `instance`, sharing the last one when it is the same draw state:
    /// the meshes of one node then draw as one.
    fn instance(&mut self, instance: GpuPathInstance) -> u32 {
        if let Some(last) = self.pending_instances.last()
            && last.same(&instance)
        {
            return self.pending_instances.len() as u32 - 1;
        }
        self.pending_instances.push(instance);
        self.pending_instances.len() as u32 - 1
    }

    /// Returns whether the gradient buffer was replaced, which invalidates
    /// the bind group that names it.
    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> bool {
        let mut rebind = false;
        let (gradients, instances) = (self.pending_gradients.len(), self.pending_instances.len());
        let shrink_buffers = self.buffer_shrink.tick_while(
            PATH_GRADIENT_CAPACITY.oversized(self.gradient_capacity, gradients)
                || PATH_INSTANCE_CAPACITY.oversized(self.instance_capacity, instances),
        );
        let resize = Resize::shrink_oversized_if(shrink_buffers);
        if let Some(capacity) =
            PATH_GRADIENT_CAPACITY.plan(self.gradient_capacity, gradients, resize)
        {
            self.uploaded_gradients.clear();
            self.gradient_capacity = capacity;
            PATH_GRADIENTS.replace(
                device,
                gpu_work,
                &mut self.gradients,
                capacity,
                Realloc::Recorded,
            );
            if shrink_buffers {
                self.pending_gradients.shrink_to(self.gradient_capacity);
                self.uploaded_gradients.shrink_to(self.gradient_capacity);
            }
            rebind = true;
        }
        if self.pending_gradients != self.uploaded_gradients {
            super::buffer_upload::upload_changed_with_work(
                queue,
                &self.gradients,
                bytemuck::cast_slice(&self.uploaded_gradients),
                bytemuck::cast_slice(&self.pending_gradients),
                gpu_work,
            );
            self.uploaded_gradients.clone_from(&self.pending_gradients);
        }
        self.upload_arena(device, queue, gpu_work);
        if let Some(capacity) =
            PATH_INSTANCE_CAPACITY.plan(self.instance_capacity, instances, resize)
        {
            self.uploaded_instances.clear();
            self.instance_capacity = capacity;
            PATH_INSTANCES.replace(
                device,
                gpu_work,
                &mut self.instances,
                capacity,
                Realloc::Recorded,
            );
            if shrink_buffers {
                self.pending_instances.shrink_to(self.instance_capacity);
                self.uploaded_instances.shrink_to(self.instance_capacity);
            }
        }
        if self.pending_instances != self.uploaded_instances {
            super::buffer_upload::upload_changed_with_work(
                queue,
                &self.instances,
                bytemuck::cast_slice(&self.uploaded_instances),
                bytemuck::cast_slice(&self.pending_instances),
                gpu_work,
            );
            self.uploaded_instances.clone_from(&self.pending_instances);
        }
        rebind
    }

    /// Write the meshes placed since the last upload, or every one when the
    /// arena moved, growing it first, or shrinking it once it sits below a
    /// quarter used for [`super::util::SHRINK_IDLE_FRAMES`].
    fn upload_arena(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let (vertices, indices) = (self.vertex_end as usize, self.index_end as usize);
        let shrink_arena = self.arena_shrink.tick_while(
            PATH_VERTEX_CAPACITY.oversized(self.vertex_capacity, vertices)
                || PATH_INDEX_CAPACITY.oversized(self.index_capacity, indices),
        );
        let resize = Resize::shrink_oversized_if(shrink_arena);
        if let Some(capacity) = PATH_VERTEX_CAPACITY.plan(self.vertex_capacity, vertices, resize) {
            self.vertex_capacity = capacity;
            PATH_VERTICES.replace(
                device,
                gpu_work,
                &mut self.vertices,
                capacity,
                Realloc::Recorded,
            );
            self.rewrite = true;
        }
        if let Some(capacity) = PATH_INDEX_CAPACITY.plan(self.index_capacity, indices, resize) {
            self.index_capacity = capacity;
            PATH_INDICES.replace(
                device,
                gpu_work,
                &mut self.indices,
                capacity,
                Realloc::Recorded,
            );
            self.rewrite = true;
        }
        let mut keys = std::mem::take(&mut self.unwritten);
        if self.rewrite {
            keys.clear();
            keys.extend(self.slots.keys().copied());
            keys.sort_unstable_by_key(|key| self.slots[key].first_vertex);
            self.rewrite = false;
        }
        if keys.is_empty() {
            self.unwritten = keys;
            return;
        }
        // Meshes placed one after another are written as one run.
        let mut run: Option<(u32, u32)> = None;
        for key in &keys {
            let Some(entry) = self.slots.get(key) else {
                continue;
            };
            // Kept only for a re-recorded mesh to take over, and none did:
            // not drawn, and dropped at the next frame.
            if !entry.held && entry.frame != self.frame {
                continue;
            }
            let mesh = Arc::clone(&entry.mesh);
            let (first_vertex, first_index) = (entry.first_vertex, entry.first_index);
            match run {
                Some((vertex, index))
                    if vertex + self.scratch_vertices.len() as u32 == first_vertex
                        && index + self.scratch_indices.len() as u32 == first_index => {}
                _ => {
                    if let Some((vertex, index)) = run {
                        self.write_run(queue, vertex, index, gpu_work);
                    }
                    run = Some((first_vertex, first_index));
                }
            }
            append_retained(
                &mesh,
                first_vertex,
                &mut self.scratch_vertices,
                &mut self.scratch_indices,
            );
        }
        if let Some((vertex, index)) = run {
            self.write_run(queue, vertex, index, gpu_work);
            if let Some(work) = gpu_work {
                work.record_batch_rebuild();
            }
        }
        keys.clear();
        self.unwritten = keys;
    }

    fn write_run(
        &mut self,
        queue: &wgpu::Queue,
        first_vertex: u32,
        first_index: u32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let write = |buffer: &wgpu::Buffer, offset: u64, bytes: &[u8]| {
            if bytes.is_empty() {
                return;
            }
            if let Some(work) = gpu_work {
                work.write_buffer(queue, buffer, offset, bytes);
            } else {
                queue.write_buffer(buffer, offset, bytes);
            }
        };
        write(
            &self.vertices,
            u64::from(first_vertex) * std::mem::size_of::<GpuPathVertex>() as u64,
            bytemuck::cast_slice(&self.scratch_vertices),
        );
        write(
            &self.indices,
            u64::from(first_index) * std::mem::size_of::<u32>() as u64,
            bytemuck::cast_slice(&self.scratch_indices),
        );
        self.scratch_vertices.clear();
        self.scratch_indices.clear();
    }
}

/// `mesh` placed at `origin` and moved through `affine` on the CPU, its
/// fringe carried as [`screen_extrude`] does: what the GPU drew before path
/// vertices stayed node-local.
#[cfg(test)]
fn cpu_transformed(
    mesh: &nana_ui_scene::PathMesh,
    origin: [f32; 2],
    [a, b, c, d, e, f]: [f32; 6],
) -> nana_ui_scene::PathMesh {
    let mut moved = mesh.clone();
    for vertex in &mut moved.vertices {
        let x = vertex.position[0] + origin[0];
        let y = vertex.position[1] + origin[1];
        vertex.position = [a * x + c * y + e, b * x + d * y + f];
        vertex.extrude = screen_extrude([a, b, c, d], vertex.extrude);
    }
    moved
}

/// The [`Probe`] of `mesh`: a few of its vertices and indices, evenly
/// spaced, so it costs the same for any size of mesh.
// Kept out of line so profiles can tell it from the draw it serves.
#[inline(never)]
fn mesh_probe(mesh: &nana_ui_scene::PathMesh) -> Probe {
    const SAMPLES: usize = 8;
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    fn fold(a: u64, b: u64) -> u64 {
        let product = u128::from(a) * u128::from(b);
        product as u64 ^ (product >> 64) as u64
    }
    fn bits([a, b]: [f32; 2]) -> u64 {
        u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32)
    }
    let bounds = mesh.bounds;
    let mut hash = fold(
        bits([bounds.x, bounds.y]) ^ K,
        bits([bounds.width, bounds.height]) ^ K.rotate_left(32),
    );
    if let Some(color) = mesh.paint_color {
        let [r, g, b, a] = pack_paint_color(color);
        hash = fold(hash ^ bits([r, g]), bits([b, a]) ^ K);
    }
    let vertices = &mesh.vertices;
    for sample in 0..SAMPLES.min(vertices.len()) {
        let vertex = &vertices[sample * vertices.len() / SAMPLES.min(vertices.len())];
        let [r, g, b, a] = vertex.color;
        hash = fold(hash ^ bits(vertex.position), bits(vertex.extrude) ^ K);
        hash = fold(hash ^ bits([r, g]), bits([b, a]) ^ K);
        hash = fold(
            hash ^ bits(vertex.paint_pos),
            u64::from(vertex.coverage.to_bits()) ^ K,
        );
    }
    let indices = &mesh.indices;
    for sample in 0..SAMPLES.min(indices.len()) {
        let index = indices[sample * indices.len() / SAMPLES.min(indices.len())];
        hash = fold(hash ^ u64::from(index), K);
    }
    (hash, vertices.len() as u32, indices.len() as u32)
}

/// Whether `a` and `b` put the same bytes in the arena. Bitwise, a chunk
/// of vertices at a time without a branch per field, so it runs at memory
/// speed: the derived float comparison is several times slower.
#[inline(never)]
fn same_content(a: &nana_ui_scene::PathMesh, b: &nana_ui_scene::PathMesh) -> bool {
    fn differ(p: &nana_ui_scene::PathVertex, q: &nana_ui_scene::PathVertex) -> u32 {
        let pair = |x: [f32; 2], y: [f32; 2]| {
            (x[0].to_bits() ^ y[0].to_bits()) | (x[1].to_bits() ^ y[1].to_bits())
        };
        pair(p.position, q.position)
            | pair(p.extrude, q.extrude)
            | pair(p.paint_pos, q.paint_pos)
            | (p.coverage.to_bits() ^ q.coverage.to_bits())
            | pair([p.color[0], p.color[1]], [q.color[0], q.color[1]])
            | pair([p.color[2], p.color[3]], [q.color[2], q.color[3]])
    }
    a.vertices.len() == b.vertices.len()
        && a.paint_color == b.paint_color
        && a.indices == b.indices
        && a.vertices
            .chunks(64)
            .zip(b.vertices.chunks(64))
            .all(|(x, y)| x.iter().zip(y).fold(0, |acc, (p, q)| acc | differ(p, q)) == 0)
}

/// `mesh` as the arena holds it: vertices node-local in linear colour, and
/// indices into the arena at `first_vertex`.
fn append_retained(
    mesh: &nana_ui_scene::PathMesh,
    first_vertex: u32,
    vertices: &mut Vec<GpuPathVertex>,
    indices: &mut Vec<u32>,
) {
    let paint = mesh.paint_color.map(pack_paint_color);
    let mut last_color = ([f32::NAN; 4], [0.0f32; 4]);
    vertices.extend(mesh.vertices.iter().map(|vertex| {
        // A mesh is mostly one colour: convert it to linear once, not
        // three `powf`s a vertex.
        if vertex.color != last_color.0 {
            let packed = if let Some([r, g, b, _]) = paint {
                [r, g, b, vertex.color[3]]
            } else {
                pack_linear(vertex.color)
            };
            last_color = (vertex.color, packed);
        }
        GpuPathVertex {
            position: vertex.position,
            extrude: vertex.extrude,
            paint_pos: vertex.paint_pos,
            coverage: vertex.coverage,
            color: last_color.1,
        }
    }));
    indices.extend(mesh.indices.iter().map(|index| first_vertex + index));
}

/// A mesh vertex's AA extrude, built in node space to push its edges one
/// pixel out, carried through the linear part `[a, b, c, d]` of the draw
/// transform so the edges still move one pixel on screen.
///
/// The extrude is a miter: along the bisector of the two edge normals, as
/// long as `1 / cos` of half the angle between them (a straight edge's is
/// its unit normal). That gives both normals back. Each maps by the inverse
/// transpose — not the matrix itself: under `scaleX(0.01)` a vertical edge's
/// normal stays one pixel long rather than shrinking to a hundredth — and
/// the miter is rebuilt on screen from the two. A degenerate transform has
/// no screen normal and gets no fringe.
///
/// The reference for `path_screen_extrude` in `path.wgsl`, which does this
/// per vertex on the GPU so a mesh's vertices stay node-local.
#[cfg(test)]
fn screen_extrude([a, b, c, d]: [f32; 4], extrude: [f32; 2]) -> [f32; 2] {
    const MITER_LIMIT: f32 = 4.0;
    let det = a * d - b * c;
    let length = (extrude[0] * extrude[0] + extrude[1] * extrude[1]).sqrt();
    if !det.is_finite() || det.abs() < 1e-12 || length.is_nan() || length <= 1e-12 {
        return [0.0, 0.0];
    }
    if a == d && b == -c {
        // A rotation and uniform scale, as nearly every node is under: the
        // miter just turns with it.
        let k = (a * a + b * b).sqrt();
        return [
            (a * extrude[0] + c * extrude[1]) / k,
            (b * extrude[0] + d * extrude[1]) / k,
        ];
    }
    let bisector = [extrude[0] / length, extrude[1] / length];
    let cos = (1.0 / length).min(1.0);
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let normal = |sin: f32| {
        let n = [
            bisector[0] * cos - bisector[1] * sin,
            bisector[0] * sin + bisector[1] * cos,
        ];
        let mapped = [(d * n[0] - b * n[1]) / det, (-c * n[0] + a * n[1]) / det];
        let len = (mapped[0] * mapped[0] + mapped[1] * mapped[1]).sqrt();
        if len.is_nan() || len <= 1e-12 {
            None
        } else {
            Some([mapped[0] / len, mapped[1] / len])
        }
    };
    let (Some(n1), Some(n2)) = (normal(sin), normal(-sin)) else {
        return [0.0, 0.0];
    };
    let denominator = 1.0 + n1[0] * n2[0] + n1[1] * n2[1];
    let miter = if denominator > 1e-3 {
        [(n1[0] + n2[0]) / denominator, (n1[1] + n2[1]) / denominator]
    } else {
        n1
    };
    let reach = (miter[0] * miter[0] + miter[1] * miter[1]).sqrt();
    if reach > MITER_LIMIT {
        [
            miter[0] * MITER_LIMIT / reach,
            miter[1] * MITER_LIMIT / reach,
        ]
    } else {
        miter
    }
}

pub(super) struct MeshPipeline {
    pipeline: wgpu::RenderPipeline,
    path_pipeline: wgpu::RenderPipeline,
    /// Layer masks (Issue #217).
    erase_pipeline: wgpu::RenderPipeline,
    tint_pipeline: wgpu::RenderPipeline,
    keep_pipeline: wgpu::RenderPipeline,
    bind_layout: wgpu::BindGroupLayout,
    pattern_layout: wgpu::BindGroupLayout,
    pattern_fallback_view: wgpu::TextureView,
    pattern_fallback_group: wgpu::BindGroup,
    pattern_sampler_linear: wgpu::Sampler,
    pattern_sampler_nearest: wgpu::Sampler,
}

impl MeshPipeline {
    #[cfg(test)]
    pub(super) fn cached_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }
    #[cfg(test)]
    #[allow(dead_code)]
    pub(super) fn new_with_policy(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
        precompiled: bool,
    ) -> Self {
        Self::try_new_with_policy(device, format, policy, precompiled).expect("mesh test pipeline")
    }

    pub(super) fn try_new_with_policy(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
        precompiled: bool,
    ) -> Result<Self, super::validate::ScenePaintError> {
        let shader = super::wgsl::program_joined!(
            "nana-ui.scene.triangle.solid.shader",
            [
                super::wgsl::TRIANGLE,
                super::wgsl::MOTION,
                super::wgsl::TRIANGLE_SOLID,
                super::wgsl::PATH,
                super::wgsl::COLOR,
            ]
        );
        #[cfg(target_os = "windows")]
        let shader = shader.precompiled(&super::precompiled::MESH, precompiled, mesh_layout_key);
        #[cfg(not(target_os = "windows"))]
        let _ = precompiled;
        let bind_layout = if let Some(policy) = policy {
            let table = ResourceTable::new(vec![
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
            ])
            .expect("mesh logical table is valid")
            .for_generation(policy.generation());
            let logical = __framework::logical_layout(device, policy.generation(), &table)
                .expect("mesh logical layout matches the device");
            __framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.triangle.uniforms"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(
                                std::mem::size_of::<Uniforms>() as u64,
                            ),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            })
        };
        let motion_layout = super::motion::motion_bind_layout_for_policy(device, policy);
        let pattern_layout = if let Some(policy) = policy {
            let table = ResourceTable::new(vec![
                LogicalBinding::new(0, LogicalBindingType::SampledTexture, MESH_FRAGMENT),
                LogicalBinding::new(1, LogicalBindingType::Sampler, MESH_FRAGMENT),
            ])
            .expect("pattern logical table is valid")
            .for_generation(policy.generation());
            let logical = __framework::logical_layout(device, policy.generation(), &table)
                .expect("pattern logical layout matches the device");
            __framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.path.pattern.layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            })
        };
        let pattern_fallback_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("nana-ui.scene.path.pattern.fallback"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let pattern_sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.path.pattern.sampler.linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let pattern_sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.path.pattern.sampler.nearest"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let pattern_fallback_group = create_pattern_bind_group(
            device,
            &pattern_layout,
            &pattern_fallback_view,
            &pattern_sampler_linear,
        );
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.scene.triangle.solid.pipeline"),
            bind_group_layouts: &[
                Some(&bind_layout),
                Some(&motion_layout),
                Some(&pattern_layout),
            ],
            immediate_size: 0,
        });
        let pipeline = try_cached_mesh_pipeline(policy, device, &shader, &layout, format, 1)?;
        let path_pipeline = try_cached_path_pipeline(
            policy,
            device,
            &shader,
            &layout,
            format,
            "path_fs_main",
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            3,
            2,
        )?;
        // dst · (1 − coverage)
        let erase = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        // src · dst alpha: the mesh's paint where the layer already is.
        let tint = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::DstAlpha,
            dst_factor: wgpu::BlendFactor::Zero,
            operation: wgpu::BlendOperation::Add,
        };
        let erase_pipeline = try_cached_path_pipeline(
            policy,
            device,
            &shader,
            &layout,
            format,
            "path_fs_main",
            wgpu::BlendState {
                color: erase,
                alpha: erase,
            },
            5,
            3,
        )?;
        let tint_pipeline = try_cached_path_pipeline(
            policy,
            device,
            &shader,
            &layout,
            format,
            "path_fs_main",
            wgpu::BlendState {
                color: tint,
                alpha: tint,
            },
            6,
            4,
        )?;
        // Erases what the node's mask takes away.
        let keep_pipeline = try_cached_path_pipeline(
            policy,
            device,
            &shader,
            &layout,
            format,
            "path_keep_fs_main",
            wgpu::BlendState {
                color: erase,
                alpha: erase,
            },
            7,
            5,
        )?;
        Ok(Self {
            pipeline,
            path_pipeline,
            erase_pipeline,
            tint_pipeline,
            keep_pipeline,
            bind_layout,
            pattern_layout,
            pattern_fallback_view,
            pattern_fallback_group,
            pattern_sampler_linear,
            pattern_sampler_nearest,
        })
    }

    pub(super) fn new_target(&self, device: &wgpu::Device) -> MeshPipelineTarget {
        let uniforms = ShadowUniform::new(device, "nana.target.mesh.uniforms");
        let clips = CLIPS.create(device, INITIAL_CLIPS);
        let paths = PathBuffers::new(device);
        MeshPipelineTarget {
            bind_group: mesh_bind_group(
                device,
                &self.bind_layout,
                uniforms.buffer(),
                &clips,
                &paths.gradients,
            ),
            paths,
            uniforms,
            clips,
            clip_capacity: INITIAL_CLIPS,
            instances: INSTANCES.create(device, INITIAL_INSTANCES),
            instance_capacity: INITIAL_INSTANCES,
            pending_instances: Vec::new(),
            uploaded_instances: Vec::new(),
            pending_clips: Vec::new(),
            uploaded_clips: Vec::new(),
            clip_intern: HashMap::new(),
            pattern_bind_groups: HashMap::new(),
            pending_patterns: std::collections::HashSet::new(),
            corner_exponent: 2.0,
            motion_ids: [0, 0],
            motion_origin: [0.0, 0.0],
            shrink: IdleDecay::default(),
        }
    }

    fn bind_path_buffers(
        &self,
        target: &MeshPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        motion: &wgpu::BindGroup,
        pattern: Option<&str>,
    ) {
        pass.set_bind_group(0, &target.bind_group, &[]);
        pass.set_bind_group(1, motion, &[]);
        let pat_group = pattern
            .and_then(|key| target.pattern_bind_groups.get(key))
            .unwrap_or(&self.pattern_fallback_group);
        pass.set_bind_group(2, pat_group, &[]);
        pass.set_vertex_buffer(0, target.paths.vertices.slice(..));
        pass.set_vertex_buffer(1, target.paths.instances.slice(..));
        pass.set_index_buffer(target.paths.indices.slice(..), wgpu::IndexFormat::Uint32);
    }

    /// Apply a painter layer's mask to the open group.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_mask(
        &self,
        target: &MeshPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        range: &PathRange,
        scissor: PhysicalRect,
        mode: nana_ui_scene::LayerMaskMode,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if range.index_count == 0 {
            return;
        }
        pass.set_pipeline(match mode {
            nana_ui_scene::LayerMaskMode::Erase => &self.erase_pipeline,
            nana_ui_scene::LayerMaskMode::Tint => &self.tint_pipeline,
            nana_ui_scene::LayerMaskMode::Keep => &self.keep_pipeline,
        });
        self.bind_path_buffers(target, pass, motion, range.pattern.as_deref());
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.draw_indexed(
            range.first_index..range.first_index + range.index_count,
            0,
            range.instance..range.instance + 1,
        );
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_path(
        &self,
        target: &MeshPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        range: &PathRange,
        scissor: PhysicalRect,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if range.index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.path_pipeline);
        self.bind_path_buffers(target, pass, motion, range.pattern.as_deref());
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.draw_indexed(
            range.first_index..range.first_index + range.index_count,
            0,
            range.instance..range.instance + 1,
        );
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn upload(
        &self,
        target: &mut MeshPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        url_cache: &super::url_texture_cache::UrlTextureCache,
        physical_size: [u32; 2],
        scale_factor: f32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let viewport_scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let uniforms = Uniforms {
            transform: orthographic_scaled(physical_size[0], physical_size[1], viewport_scale),
            viewport_scale,
            corner_exponent: target.corner_exponent,
            _pad: [0.0; 2],
        };
        // A write has a fixed cost far above these bytes; the size rarely changes.
        let uniform_bytes: &[u8; std::mem::size_of::<Uniforms>()] = bytemuck::bytes_of(&uniforms)
            .try_into()
            .expect("Uniforms byte size");
        target
            .uniforms
            .write_if_changed(queue, gpu_work, uniform_bytes);
        let mut rebind = target.paths.upload(device, queue, gpu_work);
        for key in &target.pending_patterns {
            if target.pattern_bind_groups.contains_key(key) {
                continue;
            }
            let view = url_cache
                .get(key)
                .and_then(|c| c.as_ref())
                .map(|c| &c.view)
                .unwrap_or(&self.pattern_fallback_view);
            let sampler = if super::url_texture_cache::is_nearest_key(key) {
                &self.pattern_sampler_nearest
            } else {
                &self.pattern_sampler_linear
            };
            target.pattern_bind_groups.insert(
                key.clone(),
                create_pattern_bind_group(device, &self.pattern_layout, view, sampler),
            );
        }
        target
            .pattern_bind_groups
            .retain(|key, _| url_cache.contains_retained(key));

        let (instances, clips) = (target.pending_instances.len(), target.pending_clips.len());
        let shrink_now = target.shrink.tick_while(
            INSTANCE_CAPACITY.oversized(target.instance_capacity, instances)
                || CLIP_CAPACITY.oversized(target.clip_capacity, clips),
        );

        if target.pending_instances.is_empty() && target.paths.pending_instances.is_empty() {
            if shrink_now {
                // A target drawing nothing goes back to its floors, the clip
                // table whatever rows are still pending in it.
                if INSTANCE_CAPACITY.above_floor(target.instance_capacity) {
                    target.replace_instance_buffer(device, INITIAL_INSTANCES, gpu_work);
                }
                if CLIP_CAPACITY.above_floor(target.clip_capacity) {
                    target.replace_clip_buffer(device, INITIAL_CLIPS, gpu_work);
                    rebind = true;
                }
                target.pending_instances.shrink_to(INITIAL_INSTANCES);
                target.uploaded_instances.shrink_to(INITIAL_INSTANCES);
                target.pending_clips.shrink_to(INITIAL_CLIPS);
                target.uploaded_clips.shrink_to(INITIAL_CLIPS);
            }
            if rebind {
                target.bind_group = mesh_bind_group(
                    device,
                    &self.bind_layout,
                    target.uniforms.buffer(),
                    &target.clips,
                    &target.paths.gradients,
                );
            }
            target.uploaded_instances.clear();
            target.uploaded_clips.clear();
            return;
        }
        if !shrink_now
            && target.pending_instances == target.uploaded_instances
            && clips_bit_eq(&target.pending_clips, &target.uploaded_clips)
        {
            if rebind {
                target.bind_group = mesh_bind_group(
                    device,
                    &self.bind_layout,
                    target.uniforms.buffer(),
                    &target.clips,
                    &target.paths.gradients,
                );
            }
            return;
        }
        let resize = Resize::shrink_oversized_if(shrink_now);
        if let Some(capacity) = INSTANCE_CAPACITY.plan(target.instance_capacity, instances, resize)
        {
            target.replace_instance_buffer(device, capacity, gpu_work);
            if shrink_now {
                target.pending_instances.shrink_to(capacity);
                target.uploaded_instances.shrink_to(capacity);
            }
        }
        if let Some(capacity) = CLIP_CAPACITY.plan(target.clip_capacity, clips, resize) {
            target.replace_clip_buffer(device, capacity, gpu_work);
            if shrink_now {
                target.pending_clips.shrink_to(capacity);
                target.uploaded_clips.shrink_to(capacity);
            }
            rebind = true;
        }
        if rebind {
            target.bind_group = mesh_bind_group(
                device,
                &self.bind_layout,
                target.uniforms.buffer(),
                &target.clips,
                &target.paths.gradients,
            );
        }
        let instance_bytes = bytemuck::cast_slice(&target.pending_instances);
        super::buffer_upload::upload_changed_with_work(
            queue,
            &target.instances,
            bytemuck::cast_slice(&target.uploaded_instances),
            instance_bytes,
            gpu_work,
        );
        let clip_bytes = bytemuck::cast_slice(&target.pending_clips);
        super::buffer_upload::upload_changed_with_work(
            queue,
            &target.clips,
            bytemuck::cast_slice(&target.uploaded_clips),
            clip_bytes,
            gpu_work,
        );
        target
            .uploaded_instances
            .clone_from(&target.pending_instances);
        target.uploaded_clips.clone_from(&target.pending_clips);
        if let Some(work) = gpu_work {
            work.record_batch_rebuild();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        target: &MeshPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        range: &MeshRange,
        scissor: PhysicalRect,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if range.instance_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &target.bind_group, &[]);
        pass.set_bind_group(1, motion, &[]);
        pass.set_bind_group(2, &self.pattern_fallback_group, &[]);
        pass.set_vertex_buffer(0, target.instances.slice(..));
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.draw(
            0..6,
            range.first_instance..range.first_instance + range.instance_count,
        );
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }
}

fn create_pattern_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.path.pattern.bind_group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn mesh_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    clips: &wgpu::Buffer,
    gradients: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.triangle.uniforms.bind_group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: clips.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: gradients.as_entire_binding(),
            },
        ],
    })
}

fn try_cached_mesh_pipeline(
    policy: Option<&nana_gpu::GpuDeviceState>,
    device: &wgpu::Device,
    shader: &super::wgsl::Program,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    material: u64,
) -> Result<wgpu::RenderPipeline, super::validate::ScenePaintError> {
    shader.try_cached_pipeline(
        policy,
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x6d65_7368_736f_6c69,
            layout: mesh_layout_key(),
            material,
            primitive: 0,
            blend: 1,
            depth: 0,
            vertex_layout: std::mem::size_of::<MeshInstance>() as u64,
        },
        device,
        "solid_vs_main",
        "solid_fs_main",
        &[],
        |vertex, vs_ep, fragment, fs_ep, _| {
            build_mesh_pipeline_desc(device, layout, format, vertex, vs_ep, fragment, fs_ep)
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn try_cached_path_pipeline(
    policy: Option<&nana_gpu::GpuDeviceState>,
    device: &wgpu::Device,
    shader: &super::wgsl::Program,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    fragment_entry: &str,
    blend: wgpu::BlendState,
    material: u64,
    blend_key: u64,
) -> Result<wgpu::RenderPipeline, super::validate::ScenePaintError> {
    shader.try_cached_pipeline(
        policy,
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x6d65_7368_7061_7468,
            layout: mesh_layout_key(),
            material,
            primitive: 0,
            blend: blend_key,
            depth: 0,
            vertex_layout: (std::mem::size_of::<GpuPathVertex>() as u64) << 32
                | std::mem::size_of::<GpuPathInstance>() as u64,
        },
        device,
        "path_vs_main",
        fragment_entry,
        &[],
        |vertex, vertex_entry, fragment, resolved_fragment_entry, constants| {
            build_path_pipeline_desc(
                device,
                layout,
                format,
                blend,
                vertex,
                vertex_entry,
                fragment,
                resolved_fragment_entry,
                constants,
            )
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn build_path_pipeline_desc(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    vertex: &wgpu::ShaderModule,
    vertex_entry: &str,
    fragment: &wgpu::ShaderModule,
    resolved_fragment_entry: &str,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nana-ui.scene.path.pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some(vertex_entry),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuPathVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array!(
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x2,
                        3 => Float32,
                        4 => Float32x4,
                    ),
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuPathInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array!(
                        5 => Float32x4,
                        6 => Float32x4,
                        7 => Float32,
                        8 => Uint32,
                        9 => Uint32,
                        10 => Uint32,
                        11 => Float32x2,
                        12 => Uint32x2,
                    ),
                }),
            ],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: fragment,
            entry_point: Some(resolved_fragment_entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
        }),
        // Tessellated triangles come in either winding.
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_mesh_pipeline_desc(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    vertex: &wgpu::ShaderModule,
    vs_ep: &str,
    fragment: &wgpu::ShaderModule,
    fs_ep: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nana-ui.scene.triangle.solid.pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some(vs_ep),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<MeshInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array!(
                    0 => Float32x4,
                    1 => Float32x2,
                    2 => Float32x2,
                    3 => Float32x2,
                    4 => Uint32,
                    5 => Float32,
                    6 => Float32x4,
                    7 => Float32x2,
                    8 => Float32x2,
                    9 => Uint32x2,
                ),
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: fragment,
            entry_point: Some(fs_ep),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                // Premultiplied alpha, not BlendState::MAX (MAX would also
                // combine against dest quads in this pass).
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Cw,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Graph / TimeSeries (`pattern: None`: empty dash, empty colors, cap != Square)
/// skip dash and Square expansion. Other attributes share the solid drawable walk.
fn emit_stroke_instances(
    instances: &mut Vec<MeshInstance>,
    points: &[[f32; 2]],
    style: StrokeStyle<'_>,
    color: [f32; 4],
    path_length: f32,
) {
    let colors = if style.colors.len() == points.len() {
        style.colors
    } else {
        &[]
    };
    if style.dash.is_empty() && colors.is_empty() && style.cap != StrokeCap::Square {
        append_stroke_instances(
            instances,
            points,
            style.width,
            style.widths,
            style.cap,
            color,
        );
        return;
    }
    match normalize_dash(style.dash) {
        DashPattern::Empty => {}
        DashPattern::Solid => append_solid_polyline(
            instances,
            points,
            style.width,
            style.widths,
            style.cap,
            color,
            colors,
        ),
        DashPattern::Cycle(pattern) => append_dashed_stroke_instances(
            instances,
            points,
            style.width,
            style.widths,
            style.cap,
            color,
            colors,
            &pattern,
            style.dash_offset,
            path_length,
        ),
    }
}

fn append_stroke_instances(
    instances: &mut Vec<MeshInstance>,
    points: &[[f32; 2]],
    width: f32,
    widths: &[f32],
    cap: StrokeCap,
    color: [f32; 4],
) {
    append_solid_polyline(instances, points, width, widths, cap, color, &[]);
}

/// One pass over drawable segments. Interior Round joins share a disc (Butt
/// start on the next segment). A closed polyline (first==last, ≥2 drawable
/// segments) is an interior join at the close. Dash reuses this walk.
fn append_solid_polyline(
    instances: &mut Vec<MeshInstance>,
    points: &[[f32; 2]],
    width: f32,
    widths: &[f32],
    cap: StrokeCap,
    color: [f32; 4],
    colors: &[[f32; 4]],
) {
    let per_point = widths.len() == points.len();
    let per_color = colors.len() == points.len();
    let expand_square = cap == StrokeCap::Square;
    let closed = polyline_is_closed(points, width, widths, per_point);
    let mut current = next_drawable_segment(points, width, widths, per_point, 0);
    let mut first = true;
    while let Some((index, r0, r1)) = current {
        let next = next_drawable_segment(points, width, widths, per_point, index + 1);
        let start_cap = if first && !closed {
            cap
        } else {
            StrokeCap::Butt
        };
        let end_cap = if next.is_none() {
            if closed && cap == StrokeCap::Square {
                StrokeCap::Butt
            } else {
                cap
            }
        } else if cap == StrokeCap::Butt {
            cap
        } else {
            StrokeCap::Round
        };
        let segment_color = if per_color { colors[index] } else { color };
        push_polyline_segment(
            instances,
            points[index],
            points[index + 1],
            r0.max(0.0),
            r1.max(0.0),
            start_cap,
            end_cap,
            segment_color,
            expand_square,
        );
        first = false;
        current = next;
    }
}

fn next_drawable_segment(
    points: &[[f32; 2]],
    width: f32,
    widths: &[f32],
    per_point: bool,
    start: usize,
) -> Option<(usize, f32, f32)> {
    let last = points.len().saturating_sub(1);
    for index in start..last {
        let (r0, r1) = if per_point {
            (widths[index] * 0.5, widths[index + 1] * 0.5)
        } else {
            let radius = width * 0.5;
            (radius, radius)
        };
        if segment_is_drawable(points[index], points[index + 1], r0, r1) {
            return Some((index, r0, r1));
        }
    }
    None
}

fn points_coincide(a: [f32; 2], b: [f32; 2]) -> bool {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let length_sq = dx * dx + dy * dy;
    length_sq.is_finite() && length_sq < MIN_SEGMENT_LEN_SQ
}

/// SVG/CSS close: `points[0]` coincides with `points[last]` and the loop still
/// has two drawable segments after skipping zero-length windows.
fn polyline_is_closed(points: &[[f32; 2]], width: f32, widths: &[f32], per_point: bool) -> bool {
    match (points.first(), points.last()) {
        (Some(&first), Some(&last)) if points_coincide(first, last) => {
            let Some((index, _, _)) = next_drawable_segment(points, width, widths, per_point, 0)
            else {
                return false;
            };
            next_drawable_segment(points, width, widths, per_point, index + 1).is_some()
        }
        _ => false,
    }
}

fn drawable_polyline_length(
    points: &[[f32; 2]],
    width: f32,
    widths: &[f32],
    per_point: bool,
) -> f32 {
    let mut total = 0.0;
    let mut start = 0;
    while let Some((index, _, _)) = next_drawable_segment(points, width, widths, per_point, start) {
        let p0 = points[index];
        let p1 = points[index + 1];
        total += (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
        start = index + 1;
    }
    total
}

/// Same drawable walk as `append_solid_polyline`. Closed paths wrap phase
/// (`s = 0 ≡ s = L`); `wrap_join` butts both ends when dash is ON on each side.
/// `path_length` scales geometric `s` into pathLength units before phase.
#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
fn append_dashed_stroke_instances(
    instances: &mut Vec<MeshInstance>,
    points: &[[f32; 2]],
    width: f32,
    widths: &[f32],
    cap: StrokeCap,
    color: [f32; 4],
    colors: &[[f32; 4]],
    pattern: &[f32],
    dash_offset: f32,
    path_length: f32,
) {
    let cycle: f32 = pattern.iter().copied().sum();
    if cycle <= f32::EPSILON {
        return;
    }
    let per_point = widths.len() == points.len();
    let per_color = colors.len() == points.len();
    let expand_square = cap == StrokeCap::Square;
    let closed = polyline_is_closed(points, width, widths, per_point);
    let geometric_length = drawable_polyline_length(points, width, widths, per_point);
    let scale = dash_path_scale(path_length, geometric_length);
    let wrap_join = closed && {
        geometric_length > 1e-4
            && dash_phase(dash_offset + 1e-4, pattern, cycle).0
            && dash_phase(
                geometric_length * scale + dash_offset - 1e-4,
                pattern,
                cycle,
            )
            .0
    };
    let mut path_s = 0.0;
    let mut prev_ended_on_at_vertex = wrap_join;
    let mut current = next_drawable_segment(points, width, widths, per_point, 0);
    while let Some((index, r0, r1)) = current {
        let next = next_drawable_segment(points, width, widths, per_point, index + 1);
        let p0 = points[index];
        let p1 = points[index + 1];
        let r0 = r0.max(0.0);
        let r1 = r1.max(0.0);
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let len = dx.hypot(dy);
        let c0 = if per_color { colors[index] } else { color };
        let c1 = if per_color { colors[index + 1] } else { color };
        let mut local = 0.0;
        while local < len {
            let (on, remaining) =
                dash_phase((path_s + local) * scale + dash_offset, pattern, cycle);
            let remaining_geo = remaining / scale;
            if remaining_geo <= 1e-5 {
                local += 1e-4;
                continue;
            }
            let take = remaining_geo.min(len - local);
            if on && take > f32::EPSILON {
                let t0 = local / len;
                let t1 = (local + take) / len;
                let starts_at_vertex = local <= 1e-5;
                let ends_at_vertex = (local + take) >= len - 1e-5;
                let at_path_start = path_s + local <= 1e-4;
                let next_on = if !ends_at_vertex {
                    false
                } else if next.is_some() {
                    dash_phase((path_s + len) * scale + dash_offset + 1e-4, pattern, cycle).0
                } else {
                    wrap_join
                };
                let start_cap =
                    if wrap_join && at_path_start || starts_at_vertex && prev_ended_on_at_vertex {
                        StrokeCap::Butt
                    } else {
                        cap
                    };
                let end_cap = if ends_at_vertex && next_on {
                    StrokeCap::Butt
                } else {
                    cap
                };
                push_polyline_segment(
                    instances,
                    lerp2(p0, p1, t0),
                    lerp2(p0, p1, t1),
                    (r0 + (r1 - r0) * t0).max(0.0),
                    (r0 + (r1 - r0) * t1).max(0.0),
                    start_cap,
                    end_cap,
                    lerp4(c0, c1, t0),
                    expand_square,
                );
                prev_ended_on_at_vertex = ends_at_vertex;
            } else {
                prev_ended_on_at_vertex = false;
            }
            local += take;
        }
        path_s += len;
        current = next;
    }
}

fn dash_path_scale(path_length: f32, geometric_length: f32) -> f32 {
    if path_length > 0.0
        && path_length.is_finite()
        && geometric_length > 0.0
        && geometric_length.is_finite()
    {
        path_length / geometric_length
    } else {
        1.0
    }
}

enum DashPattern {
    Solid,
    Empty,
    Cycle(Vec<f32>),
}

fn normalize_dash(dash: &[f32]) -> DashPattern {
    if dash.is_empty() {
        return DashPattern::Solid;
    }
    if dash.iter().any(|value| !value.is_finite() || *value < 0.0) {
        return DashPattern::Solid;
    }
    if dash.iter().all(|value| *value == 0.0) {
        return DashPattern::Empty;
    }
    let mut pattern = dash.to_vec();
    if pattern.len() % 2 == 1 {
        pattern.extend_from_slice(dash);
    }
    DashPattern::Cycle(pattern)
}

fn dash_phase(distance: f32, pattern: &[f32], cycle: f32) -> (bool, f32) {
    let mut d = distance % cycle;
    if d < 0.0 {
        d += cycle;
    }
    let mut on = true;
    for &len in pattern {
        if d < len {
            return (on, (len - d).max(0.0));
        }
        d -= len;
        on = !on;
    }
    (false, 0.0)
}

fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
fn push_polyline_segment(
    instances: &mut Vec<MeshInstance>,
    p0: [f32; 2],
    p1: [f32; 2],
    r0: f32,
    r1: f32,
    start_cap: StrokeCap,
    end_cap: StrokeCap,
    color: [f32; 4],
    expand_square: bool,
) {
    if expand_square {
        push_capped_segment(instances, p0, p1, r0, r1, start_cap, end_cap, color);
    } else {
        push_segment(instances, p0, p1, r0, r1, start_cap, end_cap, color);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
fn push_capped_segment(
    instances: &mut Vec<MeshInstance>,
    p0: [f32; 2],
    p1: [f32; 2],
    r0: f32,
    r1: f32,
    start_cap: StrokeCap,
    end_cap: StrokeCap,
    color: [f32; 4],
) {
    let origin = p0;
    let (p0, start_cap) = square_end(p0, p1, r0, start_cap, true);
    let (p1, end_cap) = square_end(origin, p1, r1, end_cap, false);
    push_segment(instances, p0, p1, r0, r1, start_cap, end_cap, color);
}

fn square_end(
    p0: [f32; 2],
    p1: [f32; 2],
    radius: f32,
    cap: StrokeCap,
    start: bool,
) -> ([f32; 2], StrokeCap) {
    if cap != StrokeCap::Square {
        return (if start { p0 } else { p1 }, cap);
    }
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let len_sq = dx * dx + dy * dy;
    if !len_sq.is_finite() || len_sq < MIN_SEGMENT_LEN_SQ {
        return (if start { p0 } else { p1 }, StrokeCap::Butt);
    }
    let inv_len = len_sq.sqrt().recip();
    let tx = dx * inv_len * radius;
    let ty = dy * inv_len * radius;
    if start {
        ([p0[0] - tx, p0[1] - ty], StrokeCap::Butt)
    } else {
        ([p1[0] + tx, p1[1] + ty], StrokeCap::Butt)
    }
}

/// One articulated-line segment. Interior joins keep a single endpoint disc:
/// the previous segment draws it, this segment uses a butt start.
#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
fn push_segment(
    instances: &mut Vec<MeshInstance>,
    p0: [f32; 2],
    p1: [f32; 2],
    r0: f32,
    r1: f32,
    start_cap: StrokeCap,
    end_cap: StrokeCap,
    color: [f32; 4],
) {
    if !segment_is_drawable(p0, p1, r0, r1) {
        return;
    }
    instances.push(MeshInstance::segment(
        color, p0, p1, r0, r1, start_cap, end_cap,
    ));
}

fn segment_is_drawable(p0: [f32; 2], p1: [f32; 2], r0: f32, r1: f32) -> bool {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let length_sq = dx * dx + dy * dy;
    length_sq.is_finite()
        && length_sq >= MIN_SEGMENT_LEN_SQ
        && r0.is_finite()
        && r1.is_finite()
        && (r0 > 0.0 || r1 > 0.0)
}

/// Stamp the CSS/Canvas 2×3. Endpoints stay pre-affine; identity is already the
/// instance default.
fn apply_affine_to_instances(instances: &mut [MeshInstance], start: usize, affine: [f32; 6]) {
    if affine == super::clip::IDENTITY_AFFINE {
        return;
    }
    for instance in &mut instances[start..] {
        instance.affine = affine;
    }
}

fn stamp_motion_to_instances(
    instances: &mut [MeshInstance],
    start: usize,
    motion_ids: [u32; 2],
    motion_origin: [f32; 2],
) {
    if motion_ids == [0, 0] {
        return;
    }
    for instance in &mut instances[start..] {
        instance.motion_ids = motion_ids;
        instance.motion_origin = motion_origin;
    }
}

fn clips_bit_eq(a: &[GpuClip], b: &[GpuClip]) -> bool {
    a.len() == b.len()
        && bytemuck::cast_slice::<GpuClip, u8>(a) == bytemuck::cast_slice::<GpuClip, u8>(b)
}

fn intern_clip(
    clips: &mut Vec<GpuClip>,
    intern: &mut HashMap<ClipInternKey, u32>,
    clip: FragmentClip,
) -> u32 {
    let packed = GpuClip::from_fragment(clip);
    match intern.entry(bytemuck::cast(packed)) {
        std::collections::hash_map::Entry::Occupied(slot) => *slot.get(),
        std::collections::hash_map::Entry::Vacant(slot) => {
            let index = clips.len() as u32;
            clips.push(packed);
            *slot.insert(index)
        }
    }
}

fn stamp_fragment_clip(
    instances: &mut [MeshInstance],
    clips: &mut Vec<GpuClip>,
    intern: &mut HashMap<ClipInternKey, u32>,
    start: usize,
    clip: FragmentClip,
) {
    if start >= instances.len() {
        return;
    }
    let index = intern_clip(clips, intern, clip);
    for instance in &mut instances[start..] {
        instance.clip_index = index;
    }
}

/// CPU covering-fringe / SDF. Same formulas as `triangle_solid.wgsl`
/// (`STROKE_AA_FRINGE`, `hull_half_width`, `covering_corner`, `local_aa_fringe`,
/// `sd_variable_capsule`).
#[cfg(test)]
const STROKE_AA_FRINGE: f32 = 1.0;

#[cfg(test)]
fn hull_half_width(along: f32, pad0: f32, pad1: f32, seg_len: f32) -> f32 {
    let dr = pad0 - pad1;
    if dr.abs() >= seg_len {
        return pad0.max(pad1);
    }
    let sin_a = dr / seg_len;
    let cos_a = (1.0 - sin_a * sin_a).max(0.0).sqrt();
    (pad0 - sin_a * along) / cos_a.max(1e-8)
}

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "Independent stroke geometry fixture inputs"
)]
fn covering_with_fringe(
    p0: [f32; 2],
    p1: [f32; 2],
    r0: f32,
    r1: f32,
    start: StrokeCap,
    end: StrokeCap,
    fringe: f32,
    corner: [f32; 2],
) -> Option<[f32; 2]> {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let seg_len = dx.hypot(dy);
    if !seg_len.is_finite() || seg_len < f32::EPSILON {
        return None;
    }
    let tx = dx / seg_len;
    let ty = dy / seg_len;
    let nx = -ty;
    let ny = tx;
    let pad0 = r0 + fringe;
    let pad1 = r1 + fringe;
    let mut end0 = match start {
        StrokeCap::Round | StrokeCap::Square => pad0,
        StrokeCap::Butt => fringe,
    };
    let mut end1 = match end {
        StrokeCap::Round | StrokeCap::Square => pad1,
        StrokeCap::Butt => fringe,
    };
    if pad0 >= pad1 + seg_len && end != StrokeCap::Butt {
        end1 = end1.max(pad0 - seg_len);
    }
    if pad1 >= pad0 + seg_len && start != StrokeCap::Butt {
        end0 = end0.max(pad1 - seg_len);
    }
    let along = if corner[0] > 0.0 {
        seg_len + end1
    } else {
        -end0
    };
    let side = hull_half_width(along, pad0, pad1, seg_len);
    Some([
        p0[0] + tx * along + nx * (corner[1] * side),
        p0[1] + ty * along + ny * (corner[1] * side),
    ])
}

#[cfg(test)]
fn covering_corner(
    p0: [f32; 2],
    p1: [f32; 2],
    r0: f32,
    r1: f32,
    start: StrokeCap,
    end: StrokeCap,
    corner: [f32; 2],
) -> Option<[f32; 2]> {
    covering_with_fringe(p0, p1, r0, r1, start, end, STROKE_AA_FRINGE, corner)
}

#[cfg(test)]
fn local_aa_fringe(abcd: [f32; 4], viewport_scale: f32) -> f32 {
    let sigma = if abcd == [1.0, 0.0, 0.0, 1.0] {
        1.0
    } else {
        let [a, b, c, d] = abcd;
        let det = a * d - b * c;
        let fro2 = a * a + b * b + c * c + d * d;
        let disc = (fro2 * fro2 - 4.0 * det * det).max(0.0);
        ((fro2 - disc.sqrt()) * 0.5).max(0.0).sqrt()
    };
    STROKE_AA_FRINGE / (sigma * viewport_scale.max(1e-4)).max(1e-4)
}

#[cfg(test)]
fn sd_variable_capsule(point: [f32; 2], a: [f32; 2], b: [f32; 2], r0: f32, r1: f32) -> f32 {
    let ba = [b[0] - a[0], b[1] - a[1]];
    let l = ba[0].hypot(ba[1]);
    if l <= 1e-8 {
        return (point[0] - a[0]).hypot(point[1] - a[1]) - r0.max(r1);
    }
    let tx = ba[0] / l;
    let ty = ba[1] / l;
    let nx = -ty;
    let ny = tx;
    let pa0 = point[0] - a[0];
    let pa1 = point[1] - a[1];
    let along = pa0 * tx + pa1 * ty;
    let perp = (pa0 * nx + pa1 * ny).abs();
    let dr = r0 - r1;
    if dr.abs() >= l {
        return if r0 > r1 {
            (point[0] - a[0]).hypot(point[1] - a[1]) - r0
        } else {
            (point[0] - b[0]).hypot(point[1] - b[1]) - r1
        };
    }
    let sin_a = dr / l;
    let cos_a = (1.0 - sin_a * sin_a).max(0.0).sqrt();
    let k = along * cos_a - perp * sin_a;
    if k < 0.0 {
        return (point[0] - a[0]).hypot(point[1] - a[1]) - r0;
    }
    if k > cos_a * l {
        return (point[0] - b[0]).hypot(point[1] - b[1]) - r1;
    }
    along * sin_a + perp * cos_a - r0
}

#[cfg(test)]
fn sd_stroke(
    point: [f32; 2],
    a: [f32; 2],
    b: [f32; 2],
    r0: f32,
    r1: f32,
    start: StrokeCap,
    end: StrokeCap,
) -> f32 {
    let (a, start) = square_end(a, b, r0, start, true);
    let (b, end) = square_end(a, b, r1, end, false);
    let mut distance = sd_variable_capsule(point, a, b, r0, r1);
    if start == StrokeCap::Butt || end == StrokeCap::Butt {
        let ba = [b[0] - a[0], b[1] - a[1]];
        let seg_len = ba[0].hypot(ba[1]).max(1e-8);
        let local_x = (point[0] - a[0]) * (ba[0] / seg_len) + (point[1] - a[1]) * (ba[1] / seg_len);
        if start == StrokeCap::Butt {
            distance = distance.max(-local_x);
        }
        if end == StrokeCap::Butt {
            distance = distance.max(local_x - seg_len);
        }
    }
    distance
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::super::clip::{IDENTITY_AFFINE, invert_affine, transform_point};
    use super::*;

    fn capsule_distance(point: [f32; 2], p0: [f32; 2], p1: [f32; 2]) -> f32 {
        let pa = [point[0] - p0[0], point[1] - p0[1]];
        let ba = [p1[0] - p0[0], p1[1] - p0[1]];
        let denom = ba[0] * ba[0] + ba[1] * ba[1];
        let t = if denom <= f32::EPSILON {
            0.0
        } else {
            ((pa[0] * ba[0] + pa[1] * ba[1]) / denom).clamp(0.0, 1.0)
        };
        let closest = [p0[0] + ba[0] * t, p0[1] + ba[1] * t];
        (point[0] - closest[0]).hypot(point[1] - closest[1])
    }

    #[test]
    fn one_segment_emits_one_instance() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [10.0, 0.0]],
            4.0,
            &[],
            StrokeCap::Round,
            [1.0, 0.0, 0.0, 1.0],
        );
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].p0, [0.0, 0.0]);
        assert_eq!(instances[0].p1, [10.0, 0.0]);
        assert_eq!(instances[0].radii, [2.0, 2.0]);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Round)
        );
        assert_eq!(instances[0].affine, IDENTITY_AFFINE);
        assert_eq!(std::mem::size_of::<MeshInstance>(), 88);
        let pad = 2.0 + STROKE_AA_FRINGE;
        let corner = covering_corner(
            instances[0].p0,
            instances[0].p1,
            2.0,
            2.0,
            StrokeCap::Round,
            StrokeCap::Round,
            [-1.0, -1.0],
        )
        .expect("quad");
        assert!(corner[0] <= -pad + 1e-4);
        assert!(corner[1] <= -pad + 1e-4);
    }

    #[test]
    fn zero_length_and_empty_strokes_emit_nothing() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[3.0, 3.0], [3.0, 3.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0, 1.0, 1.0, 1.0],
        );
        assert!(instances.is_empty());
        append_stroke_instances(
            &mut instances,
            &[[1.0, 1.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        assert!(instances.is_empty());
    }

    #[test]
    fn two_segments_share_an_endpoint_disc() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [0.0, 0.0, 1.0, 1.0],
        );
        assert_eq!(instances.len(), 2);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Round)
        );
        assert_eq!(
            instances[1].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        let join = [8.0, 0.0];
        let first = capsule_distance(join, instances[0].p0, instances[0].p1);
        assert!(first <= instances[0].radii[1] + 1e-5);
        assert!(
            sd_stroke(
                join,
                instances[1].p0,
                instances[1].p1,
                instances[1].radii[0],
                instances[1].radii[1],
                StrokeCap::Butt,
                StrokeCap::Round,
            ) <= 1e-5,
            "join stays on the first segment's end disc, not a second start disc"
        );
    }

    #[test]
    fn capsule_covers_midline_and_rejects_far_normal() {
        let p0 = [0.0, 0.0];
        let p1 = [20.0, 0.0];
        let radius = 1.5;
        assert!(capsule_distance([10.0, 0.0], p0, p1) < radius);
        assert!(capsule_distance([0.0, 0.0], p0, p1) < radius);
        assert!(capsule_distance([-0.5, 0.0], p0, p1) < radius);
        assert!(capsule_distance([10.0, 4.0], p0, p1) > radius);
        let outside_corner = covering_corner(
            p0,
            p1,
            radius,
            radius,
            StrokeCap::Round,
            StrokeCap::Round,
            [-1.0, -1.0],
        )
        .expect("quad");
        assert!(
            capsule_distance(outside_corner, p0, p1) > radius,
            "covering-quad corner must be discarded by the capsule, got {}",
            capsule_distance(outside_corner, p0, p1)
        );
    }

    #[test]
    fn affine_scales_radius_and_moves_endpoints() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [4.0, 0.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0, 1.0, 1.0, 1.0],
        );
        let affine = [2.0, 0.0, 0.0, 2.0, 5.0, 7.0];
        apply_affine_to_instances(&mut instances, 0, affine);
        assert_eq!(instances[0].p0, [0.0, 0.0]);
        assert_eq!(instances[0].p1, [4.0, 0.0]);
        assert_eq!(instances[0].radii, [1.0, 1.0]);
        assert_eq!(instances[0].affine, affine);
        let world0 = transform_point(affine, instances[0].p0[0], instances[0].p0[1]);
        let world1 = transform_point(affine, instances[0].p1[0], instances[0].p1[1]);
        assert!((world0[0] - 5.0).abs() < 1e-5);
        assert!((world0[1] - 7.0).abs() < 1e-5);
        assert!((world1[0] - 13.0).abs() < 1e-5);
        let inv = invert_affine(affine).expect("invert");
        let back = transform_point(inv, world0[0], world0[1]);
        assert!((back[0]).abs() < 1e-5);
        assert!((back[1]).abs() < 1e-5);
        let world_edge = transform_point(affine, 2.0, 1.0);
        assert!(
            (world_edge[1] - 9.0).abs() < 1e-5,
            "uniform scale 2 maps local radius 1 to world radius 2, got {world_edge:?}"
        );
    }

    #[test]
    fn affine_non_uniform_scale_covers_the_stretched_ellipse() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [4.0, 0.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0, 1.0, 1.0, 1.0],
        );
        // Local disc r=1; affine maps it to ellipse 2 × 0.5, not a min-axis disc.
        let affine = [2.0, 0.0, 0.0, 0.5, 5.0, 7.0];
        apply_affine_to_instances(&mut instances, 0, affine);
        assert_eq!(instances[0].p0, [0.0, 0.0]);
        assert_eq!(instances[0].p1, [4.0, 0.0]);
        assert_eq!(instances[0].radii, [1.0, 1.0]);
        assert_eq!(instances[0].affine, affine);
        let inv = invert_affine(affine).expect("invert");
        // Local (−0.5, 0) is inside the start disc; world (4, 7) is outside a
        // baked min-axis disc of 0.5.
        let world_stretched = transform_point(affine, -0.5, 0.0);
        assert!((world_stretched[0] - 4.0).abs() < 1e-5);
        assert!((world_stretched[1] - 7.0).abs() < 1e-5);
        let local = transform_point(inv, world_stretched[0], world_stretched[1]);
        assert!(
            sd_stroke(
                local,
                instances[0].p0,
                instances[0].p1,
                instances[0].radii[0],
                instances[0].radii[1],
                StrokeCap::Round,
                StrokeCap::Round,
            ) < 0.0,
            "stretched-axis sample must stay inside the local disc SDF"
        );
        let local_end = covering_with_fringe(
            instances[0].p0,
            instances[0].p1,
            instances[0].radii[0],
            instances[0].radii[1],
            StrokeCap::Round,
            StrokeCap::Round,
            local_aa_fringe([2.0, 0.0, 0.0, 0.5], 1.0),
            [-1.0, 0.0],
        )
        .expect("quad");
        let world_cover = transform_point(affine, local_end[0], local_end[1]);
        let p0_world = transform_point(affine, 0.0, 0.0);
        let ellipse_along_x = instances[0].radii[0] * 2.0;
        assert!(
            world_cover[0] <= p0_world[0] - ellipse_along_x + 1e-4,
            "covering quad must enclose the stretched ellipse, cover={} p0={} extent={}",
            world_cover[0],
            p0_world[0],
            ellipse_along_x
        );
        let fringe = local_aa_fringe([2.0, 0.0, 0.0, 0.5], 1.0);
        assert!(
            world_cover[0] <= p0_world[0] - ellipse_along_x - fringe * 2.0 + 1e-3,
            "1/σ_min local pad must survive the stretch, cover={} expected<={}",
            world_cover[0],
            p0_world[0] - ellipse_along_x - fringe * 2.0
        );
    }

    #[test]
    fn affine_rotation_does_not_change_radius() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [4.0, 0.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0, 1.0, 1.0, 1.0],
        );
        // 90° CCW: (x, y) -> (-y, x). Rotation lives in the affine; local
        // radii stay 1 so isotropic scale of the disc is unchanged.
        let affine = [0.0, 1.0, -1.0, 0.0, 0.0, 0.0];
        apply_affine_to_instances(&mut instances, 0, affine);
        assert_eq!(instances[0].p0, [0.0, 0.0]);
        assert_eq!(instances[0].p1, [4.0, 0.0]);
        assert_eq!(instances[0].radii, [1.0, 1.0]);
        assert_eq!(instances[0].affine, affine);
        let world1 = transform_point(affine, instances[0].p1[0], instances[0].p1[1]);
        assert!((world1[0]).abs() < 1e-5);
        assert!((world1[1] - 4.0).abs() < 1e-5);
    }

    #[test]
    fn per_point_widths_emit_tapered_radii() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0]],
            2.0,
            &[8.0, 2.0, 4.0],
            StrokeCap::Round,
            [1.0; 4],
        );
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[0].radii, [4.0, 1.0]);
        assert_eq!(instances[1].radii, [1.0, 2.0]);
    }

    #[test]
    fn mismatched_widths_fall_back_to_uniform_width() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [4.0, 0.0]],
            6.0,
            &[1.0],
            StrokeCap::Round,
            [1.0; 4],
        );
        assert_eq!(instances[0].radii, [3.0, 3.0]);
    }

    #[test]
    fn variable_capsule_matches_constant_radius() {
        let p0 = [0.0, 0.0];
        let p1 = [16.0, 0.0];
        let radius = 2.0;
        for point in [[8.0, 0.0], [0.0, 0.0], [16.0, 1.0], [8.0, 3.0], [-1.0, 0.0]] {
            let constant = capsule_distance(point, p0, p1) - radius;
            let variable = sd_variable_capsule(point, p0, p1, radius, radius);
            assert!(
                (constant - variable).abs() < 2e-4,
                "point {point:?}: constant {constant} vs variable {variable}"
            );
        }
    }

    #[test]
    fn variable_capsule_keeps_large_end_and_thins() {
        let p0 = [0.0, 0.0];
        let p1 = [20.0, 0.0];
        assert!(sd_variable_capsule([0.0, 3.0], p0, p1, 4.0, 1.0) < 0.0);
        assert!(sd_variable_capsule([20.0, 0.4], p0, p1, 4.0, 1.0) < 0.0);
        assert!(sd_variable_capsule([20.0, 2.0], p0, p1, 4.0, 1.0) > 0.0);
        assert!(sd_variable_capsule([10.0, 0.0], p0, p1, 4.0, 1.0) < 0.0);
    }

    #[test]
    fn variable_capsule_uses_external_tangents() {
        let p0 = [0.0, 0.0];
        let p1 = [10.0, 0.0];
        // Naive centerline lerp at x=5 is mix(4,1,0.5)=2.5. The hull's
        // external tangent sits farther out (~2.62), so this point is inside.
        assert!(sd_variable_capsule([5.0, 2.55], p0, p1, 4.0, 1.0) < 0.0);
        assert!(sd_variable_capsule([5.0, 3.5], p0, p1, 4.0, 1.0) > 0.0);
    }

    #[test]
    fn variable_capsule_larger_disc_contains_smaller() {
        let p0 = [0.0, 0.0];
        let p1 = [5.0, 0.0];
        assert!(sd_variable_capsule([5.0, 6.0], p0, p1, 10.0, 1.0) < 0.0);
        assert!(sd_variable_capsule([0.0, 9.5], p0, p1, 10.0, 1.0) < 0.0);
        assert!(sd_variable_capsule([0.0, 11.0], p0, p1, 10.0, 1.0) > 0.0);
        assert!(sd_variable_capsule([8.0, 0.0], p0, p1, 10.0, 1.0) < 0.0);
    }

    #[test]
    fn butt_cap_cuts_the_endpoint_disc() {
        let p0 = [0.0, 0.0];
        let p1 = [20.0, 0.0];
        let radius = 2.0;
        assert!(
            sd_stroke(
                [10.0, 0.0],
                p0,
                p1,
                radius,
                radius,
                StrokeCap::Butt,
                StrokeCap::Butt
            ) < 0.0
        );
        assert!(
            sd_stroke(
                [0.0, 0.0],
                p0,
                p1,
                radius,
                radius,
                StrokeCap::Butt,
                StrokeCap::Butt
            ) <= 1e-5
        );
        assert!(
            sd_stroke(
                [-0.5, 0.0],
                p0,
                p1,
                radius,
                radius,
                StrokeCap::Butt,
                StrokeCap::Butt
            ) > 0.0,
            "butt must reject the round-cap disc past the start"
        );
        assert!(capsule_distance([-0.5, 0.0], p0, p1) < radius);
        let butt_corner = covering_corner(
            p0,
            p1,
            radius,
            radius,
            StrokeCap::Butt,
            StrokeCap::Butt,
            [-1.0, 0.0],
        )
        .expect("quad");
        assert!(
            butt_corner[0] > -radius,
            "butt covering quad must not extend a full radius past the start, got {}",
            butt_corner[0]
        );
    }

    #[test]
    fn tapered_covering_quad_contains_external_tangents() {
        let p0 = [0.0, 0.0];
        let p1 = [10.0, 0.0];
        let r0 = 4.0;
        let r1 = 1.0;
        let thick = covering_corner(
            p0,
            p1,
            r0,
            r1,
            StrokeCap::Round,
            StrokeCap::Round,
            [-1.0, 1.0],
        )
        .expect("quad");
        let thin = covering_corner(
            p0,
            p1,
            r0,
            r1,
            StrokeCap::Round,
            StrokeCap::Round,
            [1.0, 1.0],
        )
        .expect("quad");
        assert!(
            thick[1] >= r0 + STROKE_AA_FRINGE - 1e-4,
            "start corner must cover the large disc, got {}",
            thick[1]
        );
        let span = thin[0] - thick[0];
        for x in [0.0, 5.0, 10.0] {
            let t = (x - thick[0]) / span;
            let cover_y = thick[1] + t * (thin[1] - thick[1]);
            let distance = sd_variable_capsule([x, cover_y], p0, p1, r0, r1);
            assert!(
                distance >= -1e-3,
                "covering edge at x={x} must not sit inside the hull, sd={distance}"
            );
        }
        let t0 = (0.0 - thick[0]) / span;
        let cover_at_start = thick[1] + t0 * (thin[1] - thick[1]);
        assert!(
            cover_at_start >= r0 + STROKE_AA_FRINGE - 1e-3,
            "expanded start disc must stay inside the trapezoid, got {cover_at_start}"
        );
        let t1 = (10.0 - thick[0]) / span;
        let cover_at_end = thick[1] + t1 * (thin[1] - thick[1]);
        assert!(
            cover_at_end >= r1 + STROKE_AA_FRINGE - 1e-3,
            "expanded end disc must stay inside the trapezoid, got {cover_at_end}"
        );

        let uniform0 = covering_corner(
            p0,
            p1,
            2.0,
            2.0,
            StrokeCap::Round,
            StrokeCap::Round,
            [-1.0, 1.0],
        )
        .expect("quad");
        let uniform1 = covering_corner(
            p0,
            p1,
            2.0,
            2.0,
            StrokeCap::Round,
            StrokeCap::Round,
            [1.0, 1.0],
        )
        .expect("quad");
        assert!((uniform0[1] - (2.0 + STROKE_AA_FRINGE)).abs() < 1e-4);
        assert!((uniform1[1] - (2.0 + STROKE_AA_FRINGE)).abs() < 1e-4);
    }

    #[test]
    fn covering_quad_contains_larger_disc_when_nested() {
        let far = covering_corner(
            [0.0, 0.0],
            [5.0, 0.0],
            10.0,
            1.0,
            StrokeCap::Round,
            StrokeCap::Round,
            [1.0, 1.0],
        )
        .expect("quad");
        assert!(
            far[0] >= 10.0 + STROKE_AA_FRINGE - 1e-3,
            "nested larger disc must cover past the small end, got {}",
            far[0]
        );
        assert!(
            far[1] >= 10.0 + STROKE_AA_FRINGE - 1e-3,
            "nested larger disc must keep its radius, got {}",
            far[1]
        );
    }

    #[test]
    fn interior_round_join_omits_the_second_start_disc() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 8.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        assert_eq!(instances.len(), 3);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Round)
        );
        assert_eq!(
            instances[1].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        assert_eq!(
            instances[2].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
    }

    #[test]
    fn closed_round_polyline_shares_one_disc_at_the_close() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 0.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        assert_eq!(instances.len(), 3);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        assert_eq!(
            instances[1].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        assert_eq!(
            instances[2].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        let close = [0.0, 0.0];
        assert!(
            sd_stroke(
                close,
                instances[2].p0,
                instances[2].p1,
                instances[2].radii[0],
                instances[2].radii[1],
                StrokeCap::Butt,
                StrokeCap::Round,
            ) <= 1e-5,
            "last end disc covers the close vertex"
        );
        assert!(
            sd_stroke(
                [-0.5, 0.0],
                instances[0].p0,
                instances[0].p1,
                instances[0].radii[0],
                instances[0].radii[1],
                StrokeCap::Butt,
                StrokeCap::Round,
            ) > 0.0,
            "first start is Butt: no second disc past the close"
        );
    }

    #[test]
    fn closed_butt_polyline_keeps_both_close_ends_butt() {
        let mut instances = Vec::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 0.0]],
            2.0,
            &[],
            StrokeCap::Butt,
            [1.0; 4],
        );
        assert_eq!(instances.len(), 3);
        let butt = pack_caps(StrokeCap::Butt, StrokeCap::Butt);
        assert!(
            instances
                .iter()
                .all(|instance| instance.packed_caps == butt)
        );
        assert!(
            sd_stroke(
                [-0.5, 0.0],
                instances[0].p0,
                instances[0].p1,
                1.0,
                1.0,
                StrokeCap::Butt,
                StrokeCap::Butt,
            ) > 0.0
        );
        assert!(
            sd_stroke(
                [-0.5, 0.0],
                instances[2].p0,
                instances[2].p1,
                1.0,
                1.0,
                StrokeCap::Butt,
                StrokeCap::Butt,
            ) > 0.0
        );
    }

    #[test]
    fn open_polyline_keeps_two_end_caps() {
        let mut closed = Vec::new();
        append_stroke_instances(
            &mut closed,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 0.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        let mut open = Vec::new();
        append_stroke_instances(
            &mut open,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        assert_eq!(open.len(), 2);
        assert_eq!(
            open[0].packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Round)
        );
        assert_eq!(
            open[1].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        assert_ne!(open[0].packed_caps, closed[0].packed_caps);
    }

    #[test]
    fn duplicate_close_vertex_is_skipped_and_still_closed() {
        let mut closed = Vec::new();
        append_stroke_instances(
            &mut closed,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 0.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        let mut duplicate = Vec::new();
        append_stroke_instances(
            &mut duplicate,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 0.0], [0.0, 0.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        assert_eq!(duplicate, closed);
        assert_eq!(duplicate.len(), 3);
        assert_eq!(
            duplicate[0].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        assert_eq!(
            duplicate[2].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
    }

    #[test]
    fn closed_square_polyline_butts_the_close_instead_of_double_expand() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 0.0]],
            solid_style(4.0, &[], StrokeCap::Square),
            [1.0; 4],
            0.0,
        );
        assert_eq!(instances.len(), 3);
        assert_eq!(instances[0].p0, [0.0, 0.0]);
        assert_eq!(instances[2].p1, [0.0, 0.0]);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        assert_eq!(
            instances[2].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Butt)
        );
    }

    fn solid_style<'a>(width: f32, widths: &'a [f32], cap: StrokeCap) -> StrokeStyle<'a> {
        StrokeStyle {
            width,
            widths,
            cap,
            dash: &[],
            dash_offset: 0.0,
            colors: &[],
        }
    }

    #[test]
    fn unused_attributes_match_legacy_solid_emit() {
        let points = [[0.0, 0.0], [8.0, 0.0], [8.0, 8.0]];
        let color = [1.0, 0.0, 0.0, 1.0];
        let mut legacy = Vec::new();
        append_stroke_instances(&mut legacy, &points, 2.0, &[], StrokeCap::Round, color);
        let mut via_style = Vec::new();
        emit_stroke_instances(
            &mut via_style,
            &points,
            solid_style(2.0, &[], StrokeCap::Round),
            color,
            0.0,
        );
        assert_eq!(
            via_style, legacy,
            "empty dash/colors and Round must reuse the solid instance loop"
        );
        emit_stroke_instances(
            &mut via_style,
            &points,
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[-4.0, 2.0],
                dash_offset: 3.0,
                colors: &[[0.0, 1.0, 0.0, 1.0]],
            },
            color,
            0.0,
        );
        assert_eq!(
            via_style[legacy.len()..],
            legacy,
            "invalid dash and mismatched colors must stay on the solid emit"
        );
    }

    #[test]
    fn square_cap_expands_endpoints_onto_the_butt_gpu_path() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [10.0, 0.0]],
            solid_style(4.0, &[], StrokeCap::Square),
            [1.0; 4],
            0.0,
        );
        assert_eq!(instances.len(), 1);
        assert!((instances[0].p0[0] + 2.0).abs() < 1e-5);
        assert!((instances[0].p1[0] - 12.0).abs() < 1e-5);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Butt)
        );
        assert!(
            sd_stroke(
                [-1.5, 1.5],
                [0.0, 0.0],
                [10.0, 0.0],
                2.0,
                2.0,
                StrokeCap::Square,
                StrokeCap::Square,
            ) < 0.0
        );
        assert!(
            sd_stroke(
                [-1.5, 1.5],
                [0.0, 0.0],
                [10.0, 0.0],
                2.0,
                2.0,
                StrokeCap::Round,
                StrokeCap::Round,
            ) > 0.0
        );
        assert!(
            sd_stroke(
                [-2.5, 0.0],
                [0.0, 0.0],
                [10.0, 0.0],
                2.0,
                2.0,
                StrokeCap::Square,
                StrokeCap::Square,
            ) > 0.0
        );
    }

    #[test]
    fn dash_emits_only_on_segments() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [40.0, 0.0]],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Butt,
                dash: &[10.0, 10.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[0].p0, [0.0, 0.0]);
        assert!((instances[0].p1[0] - 10.0).abs() < 1e-4);
        assert!((instances[1].p0[0] - 20.0).abs() < 1e-4);
        assert!((instances[1].p1[0] - 30.0).abs() < 1e-4);
    }

    fn dashed_line_style() -> StrokeStyle<'static> {
        StrokeStyle {
            width: 2.0,
            widths: &[],
            cap: StrokeCap::Butt,
            dash: &[10.0, 10.0],
            dash_offset: 0.0,
            colors: &[],
        }
    }

    #[test]
    fn path_length_twice_geometry_halves_dash_period() {
        // 40px line, dash 10,10 → two on-segments. path_length = 80 maps
        // geometric s → 2s (dashes in pathLength units), so on-dashes are
        // 5px and four on-segments cover the line.
        let points = [[0.0, 0.0], [40.0, 0.0]];
        let mut geometric = Vec::new();
        emit_stroke_instances(&mut geometric, &points, dashed_line_style(), [1.0; 4], 0.0);
        assert_eq!(geometric.len(), 2);
        let mut scaled = Vec::new();
        emit_stroke_instances(&mut scaled, &points, dashed_line_style(), [1.0; 4], 80.0);
        assert_eq!(scaled.len(), 4);
        assert_eq!(scaled[0].p0, [0.0, 0.0]);
        assert!((scaled[0].p1[0] - 5.0).abs() < 1e-4);
        assert!((scaled[1].p0[0] - 10.0).abs() < 1e-4);
        assert!((scaled[1].p1[0] - 15.0).abs() < 1e-4);
        assert!((scaled[2].p0[0] - 20.0).abs() < 1e-4);
        assert!((scaled[2].p1[0] - 25.0).abs() < 1e-4);
        assert!((scaled[3].p0[0] - 30.0).abs() < 1e-4);
        assert!((scaled[3].p1[0] - 35.0).abs() < 1e-4);
    }

    #[test]
    fn unset_path_length_keeps_geometric_dash() {
        let points = [[0.0, 0.0], [40.0, 0.0]];
        let mut baseline = Vec::new();
        emit_stroke_instances(&mut baseline, &points, dashed_line_style(), [1.0; 4], 0.0);
        for path_length in [0.0, -8.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut instances = Vec::new();
            emit_stroke_instances(
                &mut instances,
                &points,
                dashed_line_style(),
                [1.0; 4],
                path_length,
            );
            assert_eq!(
                instances, baseline,
                "path_length {path_length} must match geometric dash"
            );
        }
    }

    #[test]
    fn solid_stroke_ignores_path_length() {
        let points = [[0.0, 0.0], [40.0, 0.0]];
        let color = [1.0; 4];
        let mut geometric = Vec::new();
        emit_stroke_instances(
            &mut geometric,
            &points,
            solid_style(2.0, &[], StrokeCap::Round),
            color,
            0.0,
        );
        let mut scaled = Vec::new();
        emit_stroke_instances(
            &mut scaled,
            &points,
            solid_style(2.0, &[], StrokeCap::Round),
            color,
            80.0,
        );
        assert_eq!(scaled, geometric);
    }

    #[test]
    fn odd_dash_repeats_and_zero_pattern_emits_nothing() {
        let mut odd = Vec::new();
        emit_stroke_instances(
            &mut odd,
            &[[0.0, 0.0], [40.0, 0.0]],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Butt,
                dash: &[10.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert_eq!(odd.len(), 2);
        let mut empty = Vec::new();
        emit_stroke_instances(
            &mut empty,
            &[[0.0, 0.0], [40.0, 0.0]],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[0.0, 0.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert!(empty.is_empty());
    }

    #[test]
    fn continuous_dash_keeps_join_once_across_vertices() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0]],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[100.0, 4.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert_eq!(instances.len(), 2);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Butt)
        );
        assert_eq!(
            instances[1].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
    }

    #[test]
    fn dash_mid_segment_uses_stroke_cap() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [40.0, 0.0]],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[10.0, 10.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert_eq!(instances.len(), 2);
        let round = pack_caps(StrokeCap::Round, StrokeCap::Round);
        assert_eq!(instances[0].packed_caps, round);
        assert_eq!(instances[1].packed_caps, round);
        assert!((instances[1].p0[0] - 20.0).abs() < 1e-4);
        assert!((instances[1].p1[0] - 30.0).abs() < 1e-4);
    }

    #[test]
    fn continuous_dash_skips_zero_length_like_solid() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 0.0], [8.0, 8.0]],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[100.0, 4.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert_eq!(instances.len(), 2);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Butt)
        );
        assert_eq!(
            instances[1].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
    }

    #[test]
    fn dash_square_cap_expands_open_ends_onto_butt() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [40.0, 0.0]],
            StrokeStyle {
                width: 4.0,
                widths: &[],
                cap: StrokeCap::Square,
                dash: &[10.0, 10.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert_eq!(instances.len(), 2);
        assert!((instances[0].p0[0] + 2.0).abs() < 1e-5);
        assert!((instances[0].p1[0] - 12.0).abs() < 1e-5);
        assert!((instances[1].p0[0] - 18.0).abs() < 1e-5);
        assert!((instances[1].p1[0] - 32.0).abs() < 1e-5);
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Butt)
        );
    }

    #[test]
    fn closed_dash_butts_once_when_on_across_the_close() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 0.0]],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[100.0, 4.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert_eq!(instances.len(), 3);
        let butt = pack_caps(StrokeCap::Butt, StrokeCap::Butt);
        assert!(
            instances
                .iter()
                .all(|instance| instance.packed_caps == butt),
            "ON dash wrapping the close Butt-joins like other vertices"
        );
    }

    #[test]
    fn closed_dash_first_start_is_butt_when_wrap_on() {
        // Square length 40. Pattern [9, 7] cycle 16: ON at s=0 and at s=40−
        // (40 % 16 = 8, still in the 9 ON). First slice is 0..9 on the first
        // edge, so start Butt is wrap, not an interior vertex join.
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[
                [0.0, 0.0],
                [10.0, 0.0],
                [10.0, 10.0],
                [0.0, 10.0],
                [0.0, 0.0],
            ],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[9.0, 7.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert!(
            !instances.is_empty(),
            "wrap-ON closed dash still emits slices"
        );
        assert_eq!(
            instances[0].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round),
            "first drawable start is Butt so the close shares one disc"
        );
        assert!((instances[0].p0[0]).abs() < 1e-4 && (instances[0].p0[1]).abs() < 1e-4);
        assert!((instances[0].p1[0] - 9.0).abs() < 1e-4);
        let last = instances.last().expect("last slice");
        assert_eq!(
            last.packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Butt),
            "last drawable end is Butt when wrap ON"
        );
        assert!((last.p1[0]).abs() < 1e-4 && (last.p1[1]).abs() < 1e-4);
    }

    #[test]
    fn closed_dash_gap_at_close_uses_stroke_cap() {
        // Cycle 10 on length 40: s=0 is ON, s=40− is OFF (last interval).
        // Open dash ends at the close use Round, same as a mid-segment cut.
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[
                [0.0, 0.0],
                [10.0, 0.0],
                [10.0, 10.0],
                [0.0, 10.0],
                [0.0, 0.0],
            ],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[6.0, 4.0],
                dash_offset: 0.0,
                colors: &[],
            },
            [1.0; 4],
            0.0,
        );
        assert!(!instances.is_empty(), "gap at close still emits ON slices");
        let round = pack_caps(StrokeCap::Round, StrokeCap::Round);
        assert_eq!(
            instances[0].packed_caps, round,
            "first start is the stroke cap when the close is a gap"
        );
        assert_eq!(
            instances.last().expect("last slice").packed_caps,
            round,
            "last ON end is the stroke cap when it does not wrap"
        );
    }

    #[test]
    fn closed_dash_offset_shifts_wrap_join() {
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [0.0, 0.0],
        ];
        let style = |dash_offset: f32| StrokeStyle {
            width: 2.0,
            widths: &[],
            cap: StrokeCap::Round,
            dash: &[6.0, 4.0],
            dash_offset,
            colors: &[],
        };
        let mut no_wrap = Vec::new();
        emit_stroke_instances(&mut no_wrap, &points, style(0.0), [1.0; 4], 0.0);
        assert_eq!(
            no_wrap[0].packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Round)
        );

        let mut wrap = Vec::new();
        emit_stroke_instances(&mut wrap, &points, style(2.0), [1.0; 4], 0.0);
        assert_eq!(
            wrap[0].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round),
            "dash_offset 2 puts both close sides in ON"
        );
        assert_eq!(
            wrap.last().expect("last slice").packed_caps,
            pack_caps(StrokeCap::Round, StrokeCap::Butt)
        );
    }

    #[test]
    fn path_length_scales_closed_wrap_join() {
        // Square length 40, dash [9, 7] cycle 16: wrap ON without pathLength.
        // path_length = 80 samples the close at 80− (OFF), so the close is a gap.
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [0.0, 0.0],
        ];
        let style = || StrokeStyle {
            width: 2.0,
            widths: &[],
            cap: StrokeCap::Round,
            dash: &[9.0, 7.0],
            dash_offset: 0.0,
            colors: &[],
        };
        let mut wrap = Vec::new();
        emit_stroke_instances(&mut wrap, &points, style(), [1.0; 4], 0.0);
        assert_eq!(
            wrap[0].packed_caps,
            pack_caps(StrokeCap::Butt, StrokeCap::Round)
        );
        let mut scaled = Vec::new();
        emit_stroke_instances(&mut scaled, &points, style(), [1.0; 4], 80.0);
        let round = pack_caps(StrokeCap::Round, StrokeCap::Round);
        assert_eq!(
            scaled[0].packed_caps, round,
            "scaled close is OFF, so first start uses the stroke cap"
        );
        assert_eq!(
            scaled.last().expect("last slice").packed_caps,
            round,
            "scaled close is OFF, so last ON end uses the stroke cap"
        );
    }

    #[test]
    fn per_point_colors_use_the_segment_start() {
        let mut instances = Vec::new();
        emit_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [10.0, 0.0], [10.0, 8.0]],
            StrokeStyle {
                width: 2.0,
                widths: &[],
                cap: StrokeCap::Round,
                dash: &[],
                dash_offset: 0.0,
                colors: &[
                    [1.0, 0.0, 0.0, 1.0],
                    [0.0, 1.0, 0.0, 1.0],
                    [0.0, 0.0, 1.0, 1.0],
                ],
            },
            [0.0, 0.0, 1.0, 1.0],
            0.0,
        );
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[0].color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(instances[1].color, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn stamp_interns_identical_clips_once() {
        let mut instances = Vec::new();
        let mut clips = Vec::new();
        let mut intern = HashMap::new();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 0.0], [8.0, 0.0], [8.0, 8.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        stamp_fragment_clip(
            &mut instances,
            &mut clips,
            &mut intern,
            0,
            FragmentClip::PASS,
        );
        assert_eq!(clips.len(), 1);
        assert!(instances.iter().all(|instance| instance.clip_index == 0));
        let start = instances.len();
        append_stroke_instances(
            &mut instances,
            &[[0.0, 8.0], [4.0, 8.0]],
            2.0,
            &[],
            StrokeCap::Round,
            [1.0; 4],
        );
        stamp_fragment_clip(
            &mut instances,
            &mut clips,
            &mut intern,
            start,
            FragmentClip::PASS,
        );
        assert_eq!(clips.len(), 1);
        stamp_fragment_clip(
            &mut instances,
            &mut clips,
            &mut intern,
            start,
            FragmentClip::REJECT,
        );
        assert_eq!(clips.len(), 2);
        assert_eq!(instances[start].clip_index, 1);
        assert_eq!(instances[0].clip_index, 0);
    }

    #[test]
    fn intern_clip_keeps_polygon_vertices() {
        let mut clip = FragmentClip::PASS;
        clip.polygon_count = 3;
        clip.polygon[0] = [0.0, 0.0];
        clip.polygon[1] = [64.0, 0.0];
        clip.polygon[2] = [32.0, 64.0];
        let packed = GpuClip::from_fragment(clip);
        assert_eq!(packed.inv_ef_radius[3], 3.0);
        assert_eq!(packed.poly0, [0.0, 0.0, 64.0, 0.0]);
        assert_eq!(packed.poly1[0], 32.0);
        assert_eq!(packed.poly1[1], 64.0);
        assert_eq!(std::mem::size_of::<GpuClip>(), 112);
    }

    #[test]
    fn a_path_fringe_stays_one_pixel_on_screen_under_any_scale() {
        let length = |v: [f32; 2]| (v[0] * v[0] + v[1] * v[1]).sqrt();
        // A vertical edge's outward normal under scaleX(0.01) and scale(3):
        // still one pixel, still along x.
        for m in [[0.01, 0.0, 0.0, 1.0], [3.0, 0.0, 0.0, 3.0]] {
            let e = screen_extrude(m, [1.0, 0.0]);
            assert!(
                (length(e) - 1.0).abs() < 1e-5 && e[1].abs() < 1e-6,
                "{m:?}: {e:?}"
            );
        }
        // A mirror keeps it pointing out of the mirrored shape.
        assert!(screen_extrude([-1.0, 0.0, 0.0, 1.0], [1.0, 0.0])[0] < 0.0);
        // A skew keeps it perpendicular to the edge on screen: the edge
        // (0,1) maps to (0.5, 1).
        let e = screen_extrude([1.0, 0.0, 0.5, 1.0], [1.0, 0.0]);
        assert!((e[0] * 0.5 + e[1]).abs() < 1e-5, "{e:?}");
        // A square corner's miter under scaleX(0.01) still pushes both of
        // its edges one pixel: (1, 1) on screen, not (1.41, 0.01).
        let corner = screen_extrude([0.01, 0.0, 0.0, 1.0], [1.0, 1.0]);
        assert!(
            (corner[0] - 1.0).abs() < 1e-4 && (corner[1] - 1.0).abs() < 1e-4,
            "{corner:?}"
        );
        // Collapsed to a line: no fringe rather than an infinite one.
        assert_eq!(screen_extrude([0.0, 0.0, 0.0, 1.0], [1.0, 0.0]), [0.0, 0.0]);
    }

    #[test]
    fn local_aa_fringe_matches_shader_one_over_sigma_min() {
        assert!((local_aa_fringe([1.0, 0.0, 0.0, 1.0], 1.0) - 1.0).abs() < 1e-5);
        let squashed = local_aa_fringe([2.0, 0.0, 0.0, 0.5], 1.0);
        assert!(
            (squashed - 2.0).abs() < 1e-4,
            "σ_min of scale(2, 0.5) is 0.5 so fringe is 2, got {squashed}"
        );
        let zoomed_out = local_aa_fringe([1.0, 0.0, 0.0, 1.0], 0.5);
        assert!(
            (zoomed_out - 2.0).abs() < 1e-5,
            "viewport 0.5 must lift the 1px physical pad into 2 local px, got {zoomed_out}"
        );
        let zoomed_in = local_aa_fringe([1.0, 0.0, 0.0, 1.0], 2.0);
        assert!(
            (zoomed_in - 0.5).abs() < 1e-5,
            "viewport 2 must keep a 1 physical px pad, got {zoomed_in}"
        );
        let combined = local_aa_fringe([2.0, 0.0, 0.0, 0.5], 0.5);
        assert!(
            (combined - 4.0).abs() < 1e-4,
            "σ_min 0.5 and viewport 0.5 must compose, got {combined}"
        );
    }

    #[test]
    fn intern_keeps_negative_zero_and_nan_payloads_distinct() {
        let mut clips = Vec::new();
        let mut intern = HashMap::new();
        let mut plus_zero = FragmentClip::PASS;
        plus_zero.rect[0] = 0.0;
        let mut minus_zero = FragmentClip::PASS;
        minus_zero.rect[0] = -0.0;
        assert_eq!(intern_clip(&mut clips, &mut intern, plus_zero), 0);
        assert_eq!(intern_clip(&mut clips, &mut intern, minus_zero), 1);
        assert_eq!(intern_clip(&mut clips, &mut intern, plus_zero), 0);
        let mut nan_a = FragmentClip::PASS;
        nan_a.corner_radius = f32::from_bits(0x7fc0_0001);
        let mut nan_b = FragmentClip::PASS;
        nan_b.corner_radius = f32::from_bits(0x7fc0_0002);
        assert_eq!(intern_clip(&mut clips, &mut intern, nan_a), 2);
        assert_eq!(intern_clip(&mut clips, &mut intern, nan_a), 2);
        assert_eq!(intern_clip(&mut clips, &mut intern, nan_b), 3);
        assert_eq!(clips.len(), 4);
    }
}

pub(super) struct MeshPipelineTarget {
    paths: PathBuffers,
    bind_group: wgpu::BindGroup,
    uniforms: ShadowUniform<{ std::mem::size_of::<Uniforms>() }>,
    clips: ManagedBuffer,
    clip_capacity: usize,
    instances: ManagedBuffer,
    instance_capacity: usize,
    pending_instances: Vec<MeshInstance>,
    uploaded_instances: Vec<MeshInstance>,
    pending_clips: Vec<GpuClip>,
    clip_intern: HashMap<ClipInternKey, u32>,
    uploaded_clips: Vec<GpuClip>,
    pattern_bind_groups: HashMap<String, wgpu::BindGroup>,
    pending_patterns: std::collections::HashSet<String>,
    /// The scene's corner curve exponent, set each frame before upload.
    corner_exponent: f32,
    motion_ids: [u32; 2],
    motion_origin: [f32; 2],
    shrink: IdleDecay,
}

impl MeshPipelineTarget {
    fn replace_instance_buffer(
        &mut self,
        device: &wgpu::Device,
        capacity: usize,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        self.uploaded_instances.clear();
        self.instance_capacity = capacity;
        INSTANCES.replace(
            device,
            gpu_work,
            &mut self.instances,
            capacity,
            Realloc::Recorded,
        );
    }

    fn replace_clip_buffer(
        &mut self,
        device: &wgpu::Device,
        capacity: usize,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        self.uploaded_clips.clear();
        self.clip_capacity = capacity;
        CLIPS.replace(
            device,
            gpu_work,
            &mut self.clips,
            capacity,
            Realloc::Recorded,
        );
    }
    /// The scene's corner curve exponent, for the clips of the meshes and
    /// paths pushed this frame.
    pub(super) fn set_corner_exponent(&mut self, exponent: f32) {
        self.corner_exponent = exponent;
    }

    pub(super) fn set_motion(&mut self, motion_ids: (u32, u32), motion_origin: [f32; 2]) {
        self.motion_ids = [motion_ids.0, motion_ids.1];
        self.motion_origin = motion_origin;
    }

    pub(super) fn begin_frame(&mut self) {
        self.pending_instances.clear();
        self.pending_clips.clear();
        self.clip_intern.clear();
        self.pending_patterns.clear();
        self.motion_ids = [0, 0];
        self.motion_origin = [0.0, 0.0];
        self.paths.begin_frame();
    }

    pub(super) fn invalidate_image_bindings(&mut self) {
        self.pattern_bind_groups.clear();
    }

    /// Queue a custom-paint path mesh (Issue #217). `origin` places the
    /// node-local vertices in layout space, then `affine` maps them to the
    /// scene. Both go to the GPU with the draw, not into the vertices: the
    /// mesh is written once, when a frame first draws it, and kept while the
    /// scene holds it. The vertex shader carries the fringe extrusion through
    /// the same linear map, normalised to stay one physical pixel under scale.
    ///
    /// `node_mask` is the painted node's `mask-image`, evaluated at each
    /// fragment's node-local position.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_path(
        &mut self,
        mesh: &Arc<nana_ui_scene::PathMesh>,
        origin: [f32; 2],
        affine: [f32; 6],
        opacity: f32,
        fragment_clip: FragmentClip,
        node_mask: Option<&Arc<nana_ui_scene::NodeMask>>,
        pattern_ctx: Option<(
            &wgpu::Device,
            &wgpu::Queue,
            &mut super::url_texture_cache::UrlTextureCache,
            Option<&crate::gpu_work::GpuWorkSink>,
        )>,
    ) -> Option<PathRange> {
        if mesh.indices.is_empty() || (opacity <= 0.0 && self.motion_ids[1] == 0) {
            return None;
        }
        let mut pattern_key: Option<String> = None;
        let gradient = if let Some(resolved_pattern) = mesh.pattern.as_ref() {
            let (device, queue, url_cache, work) = pattern_ctx?;
            let (tex_w, tex_h) = url_cache.load_image(
                device,
                queue,
                &resolved_pattern.source,
                resolved_pattern.sampling,
                super::url_texture_cache::Demand::Waiting,
                work,
            )?;
            let key = super::url_texture_cache::cache_key(
                &resolved_pattern.source,
                resolved_pattern.sampling,
            )
            .into_owned();
            self.pending_patterns.insert(key.clone());
            pattern_key = Some(key);
            self.paths.pending_gradients.push(GpuGradient::from_pattern(
                resolved_pattern,
                tex_w,
                tex_h,
            ));
            self.paths.pending_gradients.len() as u32 - 1
        } else {
            match mesh.gradient.as_ref() {
                None => NO_GRADIENT,
                Some(resolved) => {
                    let paths = &mut self.paths;
                    *paths
                        .gradient_intern
                        .entry(Arc::as_ptr(resolved) as usize)
                        .or_insert_with(|| {
                            paths
                                .pending_gradients
                                .push(GpuGradient::from_resolved(resolved));
                            paths.pending_gradients.len() as u32 - 1
                        })
                }
            }
        };
        let clip_index = intern_clip(
            &mut self.pending_clips,
            &mut self.clip_intern,
            fragment_clip,
        );
        let [a, b, c, d, e, f] = affine;
        // The mask is evaluated where each fragment lands, AA fringe
        // included. Its own entry each time: its map depends on where the
        // mesh is.
        let mask = node_mask
            .zip(super::clip::invert_affine(affine))
            .and_then(|(mask, to_layout)| GpuGradient::from_node_mask(mask, to_layout, origin))
            .map_or(NO_GRADIENT, |gradient| {
                self.paths.pending_gradients.push(gradient);
                self.paths.pending_gradients.len() as u32 - 1
            });
        #[cfg(test)]
        if let Some(kept) = self.paths.cpu_transformed.as_mut() {
            // How every frame drew paths before they were retained: each
            // vertex moved to the scene on the CPU, drawn untransformed.
            let moved = Arc::new(cpu_transformed(mesh, origin, affine));
            kept.push(Arc::clone(&moved));
            let instance = self.paths.instance(GpuPathInstance {
                abcd: [1.0, 0.0, 0.0, 1.0],
                ef_origin: [0.0; 4],
                opacity,
                clip_index,
                gradient,
                mask,
                motion_origin: [0.0, 0.0],
                motion_ids: [0, 0],
            });
            let (first_index, index_count) = self.paths.resident(&moved);
            return Some(PathRange {
                first_index,
                index_count,
                instance,
                pattern: pattern_key.clone(),
            });
        }
        let instance = self.paths.instance(GpuPathInstance {
            abcd: [a, b, c, d],
            ef_origin: [e, f, origin[0], origin[1]],
            opacity,
            clip_index,
            gradient,
            mask,
            motion_origin: self.motion_origin,
            motion_ids: self.motion_ids,
        });
        let (first_index, index_count) = self.paths.resident(mesh);
        Some(PathRange {
            first_index,
            index_count,
            instance,
            pattern: pattern_key,
        })
    }

    /// Meshes retained on the GPU and the bytes their arena allocates.
    pub(super) fn path_counters(&self) -> (u64, u64) {
        self.paths.counters()
    }

    /// Draw paths as every frame did before meshes were retained: their
    /// vertices transformed on the CPU. The reference for pixel tests.
    #[cfg(test)]
    pub(super) fn transform_paths_on_cpu(&mut self, on: bool) {
        self.paths.cpu_transformed = on.then(Vec::new);
    }

    /// Arena ranges held, including those kept a frame for a re-record.
    #[cfg(test)]
    pub(super) fn path_slots(&self) -> usize {
        self.paths.slots.len()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Explicit fields of the host or GPU projection contract"
    )]
    pub(super) fn push_stroke_with_path_length(
        &mut self,
        points: &[[f32; 2]],
        style: StrokeStyle<'_>,
        affine: [f32; 6],
        color: [f32; 4],
        opacity: f32,
        fragment_clip: FragmentClip,
        path_length: f32,
    ) -> Option<MeshRange> {
        if points.len() < 2 || style.width <= 0.0 {
            return None;
        }
        let start = self.pending_instances.len() as u32;
        let packed_color = pack_linear(with_opacity(color, opacity));
        let packed_colors: Vec<[f32; 4]> = if style.colors.len() == points.len() {
            style
                .colors
                .iter()
                .map(|item| pack_linear(with_opacity(*item, opacity)))
                .collect()
        } else {
            Vec::new()
        };
        emit_stroke_instances(
            &mut self.pending_instances,
            points,
            StrokeStyle {
                colors: &packed_colors,
                ..style
            },
            packed_color,
            path_length,
        );
        apply_affine_to_instances(&mut self.pending_instances, start as usize, affine);
        stamp_fragment_clip(
            &mut self.pending_instances,
            &mut self.pending_clips,
            &mut self.clip_intern,
            start as usize,
            fragment_clip,
        );
        stamp_motion_to_instances(
            &mut self.pending_instances,
            start as usize,
            self.motion_ids,
            self.motion_origin,
        );
        let instance_count = self.pending_instances.len() as u32 - start;
        (instance_count > 0).then_some(MeshRange {
            first_instance: start,
            instance_count,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_spinner(
        &mut self,
        bounds: LogicalRect,
        affine: [f32; 6],
        phase: u8,
        color: nana_ui_core::PaintColor,
        opacity: f32,
        fragment_clip: FragmentClip,
    ) -> Option<MeshRange> {
        let scale = bounds.width.min(bounds.height) / 24.0;
        if scale <= 0.0 {
            return None;
        }
        let [r, g, b, a] = pack_paint_color(color);
        let color = [r, g, b, a * opacity];
        let center = [
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        ];
        let start = self.pending_instances.len() as u32;
        let radius = 2.2 * scale * 0.5;
        for index in 0..8_u8 {
            let angle = f32::from(index) * std::f32::consts::FRAC_PI_4;
            let from = [
                center[0] + angle.cos() * 6.0 * scale,
                center[1] + angle.sin() * 6.0 * scale,
            ];
            let to = [
                center[0] + angle.cos() * 10.0 * scale,
                center[1] + angle.sin() * 10.0 * scale,
            ];
            let distance = (index + 8 - phase % 8) % 8;
            let alpha = 1.0 - f32::from(distance) * 0.105;
            let mut packed = color;
            packed[3] *= alpha;
            push_segment(
                &mut self.pending_instances,
                from,
                to,
                radius,
                radius,
                StrokeCap::Round,
                StrokeCap::Round,
                packed,
            );
        }
        apply_affine_to_instances(&mut self.pending_instances, start as usize, affine);
        stamp_fragment_clip(
            &mut self.pending_instances,
            &mut self.pending_clips,
            &mut self.clip_intern,
            start as usize,
            fragment_clip,
        );
        stamp_motion_to_instances(
            &mut self.pending_instances,
            start as usize,
            self.motion_ids,
            self.motion_origin,
        );
        let instance_count = self.pending_instances.len() as u32 - start;
        (instance_count > 0).then_some(MeshRange {
            first_instance: start,
            instance_count,
        })
    }
}

#[cfg(test)]
mod gradient_space_tests {
    use super::GpuGradient;
    use nana_ui_runtime::{GradientExtend, GradientShape, ResolvedGradient};

    fn gradient(linear: Option<Vec<(f32, [f32; 4])>>) -> ResolvedGradient {
        let color_space = if linear.is_some() {
            nana_ui_runtime::GradientColorSpace::LinearScRgb
        } else {
            nana_ui_runtime::GradientColorSpace::PremulSrgb
        };
        ResolvedGradient {
            shape: GradientShape::Linear {
                start: [0.0, 0.0],
                end: [10.0, 0.0],
            },
            stops: vec![(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0, 1.0, 1.0, 1.0])],
            linear_stops: linear,
            extend: GradientExtend::Pad,
            transform: nana_ui_runtime::AFFINE_IDENTITY,
            color_space,
        }
    }

    /// Plain sRGB stops go up as sRGB, to blend there as a browser does; the
    /// shader decodes after interpolating. Stops written in a colour space
    /// of their own go up linear.
    #[test]
    fn plain_stops_interpolate_in_srgb_and_explicit_ones_in_linear() {
        let plain = GpuGradient::from_resolved(&gradient(None));
        assert_eq!(plain.header[3], 0);
        assert_eq!(plain.colors[1], [1.0, 1.0, 1.0, 1.0]);

        let explicit = GpuGradient::from_resolved(&gradient(Some(vec![
            (0.0, [0.0, 0.0, 0.0, 1.0]),
            (1.0, [2.0, 2.0, 2.0, 1.0]),
        ])));
        assert_eq!(explicit.header[3], 1);
        assert_eq!(explicit.colors[1], [2.0, 2.0, 2.0, 1.0]);
    }
}

/// One frame of a mesh target, for [`mesh_buffer_events`].
#[cfg(test)]
#[derive(Clone)]
struct MeshTraceFrame {
    /// One-segment strokes, the first of them `tint` red.
    strokes: usize,
    tint: f32,
    /// The strokes go round this many clips, the first of them `clip_width`
    /// wide.
    clips: usize,
    clip_width: f32,
    /// The translation every stroke is drawn under.
    stroke_shift: f32,
    /// Path meshes, each drawn once at its opacity.
    paths: Vec<(Arc<nana_ui_scene::PathMesh>, f32)>,
    /// The layout origin every path is drawn at.
    path_origin: f32,
    size: [u32; 2],
}

#[cfg(test)]
impl Default for MeshTraceFrame {
    fn default() -> Self {
        Self {
            strokes: 0,
            tint: 0.25,
            clips: 1,
            clip_width: 50.0,
            stroke_shift: 0.0,
            paths: Vec::new(),
            path_origin: 0.0,
            size: [4096, 4096],
        }
    }
}

/// A triangle painted with a gradient of its own, whose first stop is `red`.
#[cfg(test)]
fn trace_path(red: f32) -> Arc<nana_ui_scene::PathMesh> {
    use nana_ui_runtime::{GradientColorSpace, GradientExtend, GradientShape, ResolvedGradient};
    let vertex = |x: f32, y: f32| nana_ui_scene::PathVertex {
        position: [x, y],
        extrude: [0.0, 0.0],
        coverage: 1.0,
        color: [1.0; 4],
        paint_pos: [x, y],
    };
    Arc::new(nana_ui_scene::PathMesh {
        vertices: vec![vertex(0.0, 0.0), vertex(8.0, 0.0), vertex(0.0, 8.0)],
        indices: vec![0, 1, 2],
        bounds: nana_ui_scene::SceneRect {
            x: 0.0,
            y: 0.0,
            width: 8.0,
            height: 8.0,
        },
        gradient: Some(Arc::new(ResolvedGradient {
            shape: GradientShape::Linear {
                start: [0.0, 0.0],
                end: [8.0, 0.0],
            },
            stops: vec![(0.0, [red, 0.0, 0.0, 1.0]), (1.0, [0.0, 0.0, 1.0, 1.0])],
            linear_stops: None,
            extend: GradientExtend::Pad,
            transform: nana_ui_runtime::AFFINE_IDENTITY,
            color_space: GradientColorSpace::PremulSrgb,
        })),
        ..Default::default()
    })
}

/// Push `frame` and upload it through a sink; returns what the sink was asked
/// to do to the target's buffers, in order, and whether the frame counted a
/// rebuilt batch. A write names its buffer by usage and byte size: the
/// replacements say which label each size is.
#[cfg(test)]
fn mesh_buffer_events(
    pipeline: &MeshPipeline,
    target: &mut MeshPipelineTarget,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame: &MeshTraceFrame,
) -> Vec<String> {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};

    target.begin_frame();
    for index in 0..frame.strokes {
        let (x, y) = ((index % 64) as f32 * 8.0, (index / 64) as f32 * 8.0);
        let clip = index % frame.clips;
        let width = if clip == 0 {
            frame.clip_width
        } else {
            100.0 + clip as f32
        };
        target
            .push_stroke_with_path_length(
                &[[x, y], [x + 4.0, y]],
                StrokeStyle {
                    width: 2.0,
                    widths: &[],
                    cap: StrokeCap::Round,
                    dash: &[],
                    dash_offset: 0.0,
                    colors: &[],
                },
                [1.0, 0.0, 0.0, 1.0, frame.stroke_shift, 0.0],
                [if index == 0 { frame.tint } else { 0.5 }, 0.5, 0.5, 1.0],
                1.0,
                FragmentClip {
                    rect: [0.0, 0.0, width, 4096.0],
                    ..FragmentClip::PASS
                },
                0.0,
            )
            .expect("stroke pushed");
    }
    for (mesh, opacity) in &frame.paths {
        target
            .push_path(
                mesh,
                [frame.path_origin, 0.0],
                super::clip::IDENTITY_AFFINE,
                *opacity,
                FragmentClip::PASS,
                None,
                None,
            )
            .expect("path pushed");
    }
    let sink = GpuWorkSink::new();
    let url_cache = super::url_texture_cache::UrlTextureCache::default();
    pipeline.upload(
        target,
        device,
        queue,
        &url_cache,
        frame.size,
        1.0,
        Some(&sink),
    );
    let mut events: Vec<String> = sink
        .buffer_events()
        .into_iter()
        .map(|event| match event {
            BufferEvent::Replace { label, size } => format!("replace {label} {size}"),
            BufferEvent::Write {
                usage,
                size,
                offset,
                len,
            } => {
                let kind = if usage.contains(wgpu::BufferUsages::VERTEX) {
                    "vertex"
                } else if usage.contains(wgpu::BufferUsages::INDEX) {
                    "index"
                } else if usage.contains(wgpu::BufferUsages::STORAGE) {
                    "storage"
                } else {
                    "uniform"
                };
                format!("write {kind}/{size} {offset}+{len}")
            }
        })
        .collect();
    if sink.snapshot().batch_rebuilds > 0 {
        events.push("batch rebuilt".to_owned());
    }
    events
}

/// Records the trace of a scenario: each frame's events, with runs of
/// identical frames folded.
#[cfg(test)]
fn mesh_trace(frames: &[(&str, MeshTraceFrame, usize)]) -> Vec<String> {
    let (device, queue) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let mut trace = Vec::new();
    for (name, frame, times) in frames {
        let mut last: Option<(Vec<String>, usize)> = None;
        let flush = |last: &mut Option<(Vec<String>, usize)>, trace: &mut Vec<String>| {
            if let Some((events, count)) = last.take() {
                trace.push(format!("{name} x{count}: {}", events.join("; ")));
            }
        };
        for _ in 0..*times {
            let events = mesh_buffer_events(&pipeline, &mut target, &device, &queue, frame);
            match &mut last {
                Some((same, count)) if *same == events => *count += 1,
                _ => {
                    flush(&mut last, &mut trace);
                    last = Some((events, 1));
                }
            }
        }
        flush(&mut last, &mut trace);
    }
    trace
}

/// Every replacement and write the stroke instances and the clip table cost,
/// frame by frame: growth, one row changed in either, a frame equal to the
/// last under `==` (a zero that changed sign) and one never equal to itself
/// (a NaN), frames that draw nothing, and the shrink window the two share.
/// The offsets and lengths are the record.
#[cfg(test)]
#[test]
fn the_stroke_and_clip_buffers_are_replaced_and_written_only_as_frames_need() {
    use super::util::SHRINK_IDLE_FRAMES;

    let idle = SHRINK_IDLE_FRAMES as usize;
    let strokes = |strokes, clips| MeshTraceFrame {
        strokes,
        clips,
        ..Default::default()
    };
    let changed = MeshTraceFrame {
        tint: 0.75,
        clip_width: 60.0,
        size: [640, 480],
        ..strokes(2000, 100)
    };
    let trace = mesh_trace(&[
        ("grow", strokes(2000, 100), 2),
        (
            "tint",
            MeshTraceFrame {
                tint: 0.75,
                ..strokes(2000, 100)
            },
            2,
        ),
        (
            "clip",
            MeshTraceFrame {
                size: [4096, 4096],
                ..changed.clone()
            },
            2,
        ),
        ("resized", changed.clone(), 2),
        (
            "minus zero",
            MeshTraceFrame {
                stroke_shift: -0.0,
                ..changed.clone()
            },
            2,
        ),
        ("plus zero", changed, 1),
        (
            "nan",
            MeshTraceFrame {
                stroke_shift: f32::NAN,
                ..strokes(2000, 100)
            },
            3,
        ),
        ("empty", strokes(0, 1), 2),
        ("again", strokes(2000, 100), 2),
        ("fewer clips", strokes(2000, 1), idle + 1),
        ("fewer strokes", strokes(10, 1), idle + 1),
        ("grow again", strokes(2000, 100), 1),
        ("idle", strokes(0, 1), idle + 1),
        ("after idle", strokes(10, 1), 2),
    ]);
    assert_eq!(
        trace,
        [
            "grow x1: write uniform/80 0+80; replace nana-ui.scene.triangle.instances 180224; replace nana-ui.scene.triangle.clips 14336; write vertex/180224 0+176000; write storage/14336 0+11200; batch rebuilt",
            "grow x1: ",
            "tint x1: write vertex/180224 0+64; batch rebuilt",
            "tint x1: ",
            "clip x1: write storage/14336 0+64; batch rebuilt",
            "clip x1: ",
            "resized x1: write uniform/80 0+80",
            "resized x1: ",
            "minus zero x2: ",
            "plus zero x1: ",
            "nan x1: write uniform/80 0+80; write vertex/180224 0+176000; write storage/14336 0+64; batch rebuilt",
            "nan x2: batch rebuilt",
            "empty x2: ",
            "again x1: write vertex/180224 0+176000; write storage/14336 0+11200; batch rebuilt",
            "again x1: ",
            "fewer clips x1: write vertex/180224 128+175872; batch rebuilt",
            "fewer clips x118: ",
            "fewer clips x1: replace nana-ui.scene.triangle.clips 1792; write storage/1792 0+112; batch rebuilt",
            "fewer clips x1: ",
            "fewer strokes x1: batch rebuilt",
            "fewer strokes x118: ",
            "fewer strokes x1: replace nana-ui.scene.triangle.instances 22528; write vertex/22528 0+880; batch rebuilt",
            "fewer strokes x1: ",
            "grow again x1: replace nana-ui.scene.triangle.instances 180224; replace nana-ui.scene.triangle.clips 14336; write vertex/180224 0+176000; write storage/14336 0+11200; batch rebuilt",
            "idle x119: ",
            "idle x1: replace nana-ui.scene.triangle.instances 22528; replace nana-ui.scene.triangle.clips 1792",
            "idle x1: ",
            "after idle x1: write vertex/22528 0+880; write storage/1792 0+112; batch rebuilt",
            "after idle x1: ",
        ]
    );
}

/// The same record for the gradient table and the path instances, which
/// share another window and are each written only when `!=` the last frame's.
#[cfg(test)]
#[test]
fn the_gradient_and_path_instance_buffers_are_replaced_and_written_only_as_frames_need() {
    use super::util::SHRINK_IDLE_FRAMES;

    let idle = SHRINK_IDLE_FRAMES as usize;
    let paths: Vec<_> = (0..40)
        .map(|index| (trace_path(index as f32 / 64.0), 1.0 - index as f32 / 128.0))
        .collect();
    let with = |paths: &[(Arc<nana_ui_scene::PathMesh>, f32)]| MeshTraceFrame {
        paths: paths.to_vec(),
        ..Default::default()
    };
    let mut faded = paths.clone();
    faded[3].1 = 0.125;
    let mut recoloured = faded.clone();
    recoloured[5].0 = trace_path(0.9);
    let mut zero_stop = recoloured.clone();
    zero_stop[0].0 = trace_path(-0.0);
    let trace = mesh_trace(&[
        ("grow", with(&paths), 2),
        ("fade", with(&faded), 2),
        ("recolour", with(&recoloured), 2),
        (
            "minus zero origin",
            MeshTraceFrame {
                path_origin: -0.0,
                ..with(&recoloured)
            },
            2,
        ),
        ("plus zero origin", with(&recoloured), 1),
        ("minus zero stop", with(&zero_stop), 2),
        ("plus zero stop", with(&recoloured), 1),
        (
            "nan origin",
            MeshTraceFrame {
                path_origin: f32::NAN,
                ..with(&recoloured)
            },
            3,
        ),
        (
            "with strokes",
            MeshTraceFrame {
                strokes: 300,
                clips: 20,
                ..with(&recoloured)
            },
            2,
        ),
        ("empty", with(&[]), 2),
        ("again", with(&recoloured), 2),
        ("fewer", with(&recoloured[..2]), idle + 1),
        ("grow again", with(&recoloured), 1),
        ("idle", with(&[]), idle + 1),
        ("after idle", with(&recoloured[..2]), 2),
    ]);
    assert_eq!(
        trace,
        [
            "grow x1: write uniform/80 0+80; replace nana-ui.scene.mesh.gradients 25600; write storage/25600 0+16000; write vertex/11264 0+132; write index/3072 0+12; replace nana-ui.scene.mesh.path_instances 4096; write vertex/4096 0+2560; write storage/1792 0+112; batch rebuilt",
            "grow x1: ",
            "fade x1: write vertex/4096 192+64",
            "fade x1: ",
            "recolour x1: write storage/25600 2112+64",
            "recolour x1: ",
            "minus zero origin x2: ",
            "plus zero origin x1: ",
            "minus zero stop x2: ",
            "plus zero stop x1: ",
            "nan origin x1: write vertex/4096 0+2560",
            "nan origin x2: ",
            "with strokes x1: write vertex/4096 0+2560; replace nana-ui.scene.triangle.instances 45056; replace nana-ui.scene.triangle.clips 3584; write vertex/45056 0+26400; write storage/3584 0+2352; batch rebuilt",
            "with strokes x1: ",
            "empty x2: ",
            "again x1: write storage/25600 0+16000; write vertex/4096 0+2560; write storage/3584 0+112; batch rebuilt",
            "again x1: ",
            "fewer x119: ",
            "fewer x1: replace nana-ui.scene.mesh.gradients 1600; write storage/1600 0+800; replace nana-ui.scene.mesh.path_instances 1024; write vertex/1024 0+128",
            "fewer x1: ",
            "grow again x1: replace nana-ui.scene.mesh.gradients 25600; write storage/25600 0+16000; replace nana-ui.scene.mesh.path_instances 4096; write vertex/4096 0+2560",
            "idle x119: ",
            "idle x1: replace nana-ui.scene.mesh.gradients 1600; replace nana-ui.scene.mesh.path_instances 1024",
            "idle x1: ",
            "after idle x1: write storage/1600 0+800; write vertex/11264 0+132; write index/3072 0+12; write vertex/1024 0+128; write storage/3584 0+112; batch rebuilt",
            "after idle x1: ",
        ]
    );
}
