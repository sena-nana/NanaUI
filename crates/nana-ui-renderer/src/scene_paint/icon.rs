use nana_ui_core::sort::CompactSort as _;
use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};
use nana_gpu::{__framework, LogicalBinding, LogicalBindingType, ResourceTable, ShaderStage};

use super::{
    clip::{self, FragmentClip, LogicalRect},
    color::{orthographic, pack_paint_color},
    retained_buffer::{BufferSpan, RetainedBuffer, SpanArena},
    util::{BufferKind, CapacityPolicy, IdleDecay, Realloc, Resize, ShadowUniform, Slack},
};
#[cfg(test)]
use crate::Icons;
use crate::{PhysicalRect, icons::Icon};

/// Per-glyph raster edge cap. A glyph is rasterized at twice its dest size,
/// so this also caps the biggest cell the shared atlas has to place.
const MAX_ATLAS_PX: u32 = 256;
/// Starting edge of the shared atlas, one sheet per render target that has
/// drawn an icon. Not a cap: [`IconPipeline::repack`] doubles it when one
/// frame's glyphs do not fit.
///
/// 256² RGBA is 256 KiB, and it is spent on a target's first glyph rather than
/// per glyph; a target that never draws an icon spends nothing. That
/// is *more* than the per-glyph textures cost a typical window — a 20-glyph
/// 16px toolbar was ~82 KiB — and it is the price of the single bind group
/// that lets those 20 glyphs be one draw. It is sized so a real shell needs no
/// repack at all: 20 cells of 34px plus a row glyph is 24 KiB of the sheet.
const ATLAS_START_PX: u32 = 256;
/// Largest atlas edge we will grow to, independent of what the device allows.
/// 2048² RGBA is 16 MiB, which is already far past any real icon working set.
const MAX_ATLAS_EDGE: u32 = 2048;
fn icon_layout_key() -> u64 {
    let vertex = &[ShaderStage::Vertex];
    let fragment = &[ShaderStage::Fragment];
    let uniforms = ResourceTable::new(vec![
        LogicalBinding::new(0, LogicalBindingType::UniformBuffer, vertex)
            .min_size(std::mem::size_of::<Uniforms>() as u64),
        LogicalBinding::new(
            1,
            LogicalBindingType::StorageBuffer { read_only: true },
            fragment,
        )
        .min_size(std::mem::size_of::<GpuIconFragment>() as u64),
        LogicalBinding::new(
            2,
            LogicalBindingType::StorageBuffer { read_only: true },
            vertex,
        )
        .min_size(std::mem::size_of::<GpuIconMotion>() as u64),
        LogicalBinding::new(
            3,
            LogicalBindingType::StorageBuffer { read_only: true },
            fragment,
        )
        .min_size(std::mem::size_of::<[f32; 4]>() as u64),
    ])
    .expect("icon uniform table")
    .layout_key();
    let atlas = ResourceTable::new(vec![
        LogicalBinding::new(0, LogicalBindingType::SampledTexture, fragment),
        LogicalBinding::new(1, LogicalBindingType::Sampler, fragment),
    ])
    .expect("icon atlas table")
    .layout_key();
    uniforms ^ atlas.rotate_left(17) ^ super::motion::motion_layout_key().rotate_left(29)
}
/// Transparent border around every cell. The sampler clamps at the texture
/// border, not at the cell, and a quad can sample up to half a texel outside
/// its own cell — a rotated icon, or one drawn wider than `MAX_ATLAS_PX`. One
/// texel of nobody's pixels is what keeps such a tap from reading a
/// neighbouring glyph.
///
/// It reads transparent rather than replicating the glyph's own edge, which
/// is what a per-glyph texture's `ClampToEdge` used to give. Replicating was
/// implemented first and then dropped: no frame could be built where it
/// changed a pixel, a full-bleed glyph included, because the rasterizer
/// confines UV to `[0, 1]` and the taps only leave the cell inside the last
/// half texel.
const CELL_GUTTER: u32 = 1;
const INITIAL_INSTANCES: usize = 64;
const INSTANCES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.icon.instances",
    std::mem::size_of::<IconInstance>() as u64,
);
const INSTANCE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_INSTANCES,
    slack: Slack::AtLeast(4),
};
const INITIAL_FRAGMENTS: usize = 1;
const FRAGMENTS: BufferKind = BufferKind::storage(
    "nana-ui.scene.icon.fragments",
    std::mem::size_of::<GpuIconFragment>() as u64,
);
const FRAGMENT_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_FRAGMENTS,
    slack: Slack::AtLeast(4),
};
const INITIAL_COLORS: usize = 1;
const COLORS: BufferKind = BufferKind::storage(
    "nana-ui.scene.icon.colors",
    std::mem::size_of::<[f32; 4]>() as u64,
);
const COLOR_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_COLORS,
    slack: Slack::AtLeast(4),
};
const INITIAL_MOTIONS: usize = 1;
const MOTIONS: BufferKind = BufferKind::storage(
    "nana-ui.scene.icon.motions",
    std::mem::size_of::<GpuIconMotion>() as u64,
);
const MOTION_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_MOTIONS,
    slack: Slack::AtLeast(4),
};
/// One packed 16-bit field per instance names a clip fragment (low half) and
/// a color row (high half). While staging, bit 15 inside each field marks a
/// stage-local index; committed and cold indices stay below this limit.
const ICON_TABLE_LIMIT: u32 = 1 << 15;
const STAGE_ICON_BIT: u32 = 1 << 15;
const ICON_FIELD_MASK: u32 = 0xffff;
const STAGE_MOTION_BIT: u32 = 1 << 31;
const NO_ICON_MOTION: u32 = u32::MAX;
#[cfg(test)]
use super::util::SHRINK_IDLE_FRAMES;

/// The icon program's own stages; the colour maths goes before them.
pub(super) const ICON_STAGES: &str = super::wgsl::stripped!(
    r#"
struct Globals {
    transform: mat4x4<f32>,
    // The scene's corner curve exponent: 2 is a circular arc (`corner_norm`).
    corner_exponent: f32,
}

@group(0) @binding(0)
var<uniform> globals: Globals;

struct IconFragment {
    rect: vec4<f32>,
    inv_abcd: vec4<f32>,
    inv_ef_radius: vec4<f32>,
}

@group(0) @binding(1)
var<storage, read> icon_fragments: array<IconFragment>;

struct IconMotion {
    abcd: vec4<f32>,
    ef_origin: vec4<f32>,
    ids_scale: vec4<u32>,
}

@group(0) @binding(2)
var<storage, read> icon_motions: array<IconMotion>;

@group(0) @binding(3)
var<storage, read> icon_colors: array<vec4<f32>>;

const NO_ICON_MOTION: u32 = 0xffffffffu;

@group(1) @binding(0)
var atlas: texture_2d<f32>;

@group(1) @binding(1)
var atlas_sampler: sampler;

struct VsIn {
    // The four transformed icon corners: tl/tr, then bl/br.
    @location(0) top: vec4<f32>,
    @location(1) bottom: vec4<f32>,
    // Atlas cell minimum and maximum UV.
    @location(2) uv_bounds: vec4<f32>,
    @location(3) style_index: u32,
    @location(4) motion_index: u32,
}

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_pos: vec2<f32>,
    @location(2) @interpolate(flat) style_index: u32,
    // The glyph's cell in the atlas: the taps a shrunk glyph averages stay in
    // it rather than read a neighbour.
    @location(3) @interpolate(flat) cell: vec4<f32>,
    // `globals.corner_exponent`: the uniform is bound to the vertex stage only.
    @location(4) @interpolate(flat) corner_exponent: f32,
    @location(5) @interpolate(flat) clip_motion_id: u32,
    @location(6) @interpolate(flat) clip_scale: f32,
    @location(7) @interpolate(flat) motion_opacity: f32,
}

@vertex
fn vs_main(input: VsIn, @builtin(vertex_index) vertex_index: u32) -> VsOut {
    // The two triangles of one quad, in the same corner order the CPU uses
    // to define the four transformed positions and normalized UV bounds.
    let corner_ids = array<u32, 6>(0u, 1u, 2u, 1u, 3u, 2u);
    let uv_corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let xs = array<f32, 4>(input.top.x, input.top.z, input.bottom.x, input.bottom.z);
    let ys = array<f32, 4>(input.top.y, input.top.w, input.bottom.y, input.bottom.w);
    let quad_px = vec2<f32>(xs[corner_ids[vertex_index]], ys[corner_ids[vertex_index]]);
    let uv = mix(
        input.uv_bounds.xy,
        input.uv_bounds.zw,
        uv_corners[vertex_index],
    );
    var out: VsOut;
    var world_px = quad_px;
    var motion_abcd = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    var motion_ef_origin = vec4<f32>(0.0);
    var motion_ids = vec2<u32>(0u);
    var motion_scale = 1.0;
    if (input.motion_index != NO_ICON_MOTION) {
        let motion = icon_motions[input.motion_index];
        motion_abcd = motion.abcd;
        motion_ef_origin = motion.ef_origin;
        motion_ids = motion.ids_scale.xy;
        motion_scale = bitcast<f32>(motion.ids_scale.z);
    }
    if (motion_ids.x != 0u) {
        let composed = motion_compose_projective(
            motion_abcd,
            vec4<f32>(motion_ef_origin.xy, 0.0, 0.0),
            motion_ef_origin.zw,
            motion_evaluate(motion_ids.x),
        );
        let wx = composed.abcd.x * quad_px.x + composed.abcd.z * quad_px.y + composed.ef.x;
        let wy = composed.abcd.y * quad_px.x + composed.abcd.w * quad_px.y + composed.ef.y;
        world_px = vec2<f32>(wx, wy) * motion_scale;
    }
    let motion_opacity = clamp(
        motion_sample_scalar(motion_evaluate(motion_ids.y & 0xffffu), 1.0),
        0.0,
        1.0,
    );
    out.position = globals.transform * vec4<f32>(world_px, 0.0, 1.0);
    out.uv = uv;
    out.world_pos = world_px;
    out.style_index = input.style_index;
    out.cell = input.uv_bounds;
    out.corner_exponent = globals.corner_exponent;
    out.clip_motion_id = (motion_ids.y >> 16u) & 0xffffu;
    out.clip_scale = motion_scale;
    out.motion_opacity = motion_opacity;
    return out;
}

// One device pixel's worth of the atlas at `uv`, whose screen derivatives are
// `dx`/`dy`. A glyph is rasterized at twice its size for its transform's
// larger scale, which one bilinear tap per pixel filters exactly; shrunk
// further along the other axis, that axis averages a grid of such taps across
// the pixel's footprint. A tap past the glyph's `cell` reads its transparent
// gutter, never a neighbour.
fn icon_sample(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, cell: vec4<f32>) -> vec4<f32> {
    let texels = vec2<f32>(textureDimensions(atlas));
    let footprint = vec2(length(dx * texels), length(dy * texels));
    let taps = clamp(ceil(footprint * 0.5 - 1.0 / 16.0), vec2(1.0), vec2(8.0));
    if all(taps <= vec2(1.0)) {
        return textureSampleLevel(atlas, atlas_sampler, uv, 0.0);
    }
    let half_texel = 0.5 / texels;
    var sum = vec4(0.0);
    for (var i = 0.0; i < taps.x; i += 1.0) {
        for (var j = 0.0; j < taps.y; j += 1.0) {
            let offset = ((i + 0.5) / taps.x - 0.5) * dx + ((j + 0.5) / taps.y - 0.5) * dy;
            let at = clamp(uv + offset, cell.xy - half_texel, cell.zw + half_texel);
            sum += textureSampleLevel(atlas, atlas_sampler, at, 0.0);
        }
    }
    return sum / (taps.x * taps.y);
}

@fragment
fn fs_main(input: VsOut) -> @location(0) vec4<f32> {
    let uv_dx = dpdx(input.uv);
    let uv_dy = dpdy(input.uv);
    let fragment = icon_fragments[input.style_index & 0xffffu];
    let authored = icon_colors[(input.style_index >> 16u) & 0xffffu];
    let color = vec4<f32>(authored.rgb, authored.a * input.motion_opacity);
    var clip_rect = fragment.rect;
    var clip_radii = vec4<f32>(fragment.inv_ef_radius.z);
    if (input.clip_motion_id != 0u) {
        let clip_eval = motion_sample_clip(input.clip_motion_id);
        if (clip_eval.applies != 0u) {
            clip_rect = vec4<f32>(
                fragment.rect.xy + clip_eval.rect.xy * input.clip_scale,
                max(clip_eval.rect.zw * input.clip_scale, vec2<f32>(0.0)),
            );
            clip_radii = clip_eval.radii * input.clip_scale;
        }
    }
    let clip_cover = fragment_clip_coverage_radii(
        input.world_pos,
        clip_rect,
        fragment.inv_abcd,
        fragment.inv_ef_radius.xy,
        clip_radii,
        0u,
        vec4<f32>(0.0),
        vec4<f32>(0.0),
        vec4<f32>(0.0),
        vec4<f32>(0.0),
        1.0,
        input.corner_exponent,
    );
    if clip_cover <= 0.0 {
        discard;
    }
    let sampled = icon_sample(input.uv, uv_dx, uv_dy, input.cell);
    return vec4<f32>(sampled.rgb * color.rgb, sampled.a * color.a * clip_cover);
}
"#
);

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Uniforms {
    transform: [f32; 16],
    /// The scene's corner curve exponent ([`nana_ui_core::CornerShape::exponent`]).
    corner_exponent: f32,
    _pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct GpuIconFragment {
    rect: [f32; 4],
    inv_abcd: [f32; 4],
    inv_ef_radius: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuIconFragment>() == 48);
type IconFragmentKey = [u32; 12];
type IconColorKey = [u32; 4];

impl GpuIconFragment {
    fn new(clip: FragmentClip) -> Self {
        Self {
            rect: clip.rect,
            inv_abcd: clip.inv_abcd,
            inv_ef_radius: [clip.inv_ef[0], clip.inv_ef[1], clip.corner_radius, 0.0],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct GpuIconMotion {
    abcd: [f32; 4],
    ef_origin: [f32; 4],
    ids_scale: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuIconMotion>() == 48);
type IconMotionKey = [u32; 12];

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct IconInstance {
    /// `tl`, `tr`, `bl`, `br`, already in the space the vertex and clip stages
    /// use. Read as two `vec4`s by the vertex buffer layout.
    corners: [[f32; 2]; 4],
    /// Atlas cell minimum and maximum UV; the six vertex UVs and their clamp
    /// bounds derive from it in the vertex stage.
    uv_bounds: [f32; 4],
    style_index: u32,
    motion_index: u32,
}

const _: () = assert!(std::mem::size_of::<IconInstance>() == 56);
const _: () = assert!(std::mem::offset_of!(IconInstance, uv_bounds) == 32);
const _: () = assert!(std::mem::offset_of!(IconInstance, style_index) == 48);
const _: () = assert!(std::mem::offset_of!(IconInstance, motion_index) == 52);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AtlasKey {
    icon: usize,
    px: u32,
}

/// One glyph's placement in the shared atlas.
struct AtlasEntry {
    /// Glyph origin in atlas texels, gutter excluded.
    origin: [u32; 2],
    px: u32,
    /// Kept so a repack can re-rasterize without the caller handing the icon
    /// back. `Icon` geometry is `'static`, so this borrows nothing per frame.
    icon: Icon,
}

/// A row of equal-sized cells. Glyphs are square, so a shelf that only takes
/// its own cell size never fragments internally.
struct Shelf {
    /// Cell edge including both gutters.
    cell: u32,
    y: u32,
    next_x: u32,
}

/// The one texture every icon draws from. A single bind group is what lets a
/// run of *different* glyphs collapse into one `pass.draw`.
struct Atlas {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    edge: u32,
    shelves: Vec<Shelf>,
    next_y: u32,
}

#[derive(Clone, Copy)]
struct FrameSlot {
    icon: usize,
    px: u32,
    first_instance: u32,
}

impl FrameSlot {
    const VACANT: Self = Self {
        icon: 0,
        px: 0,
        first_instance: u32::MAX,
    };

    fn is_live(self) -> bool {
        self.first_instance != u32::MAX
    }

    fn key(self) -> AtlasKey {
        AtlasKey {
            icon: self.icon,
            px: self.px,
        }
    }
}

const _: () = assert!(std::mem::size_of::<FrameSlot>() == 16);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::scene_paint) struct IconBucketSpan {
    pub(super) instances: BufferSpan,
    pub(super) fragments: BufferSpan,
    pub(super) colors: BufferSpan,
    pub(super) motions: BufferSpan,
    pub(super) slots: BufferSpan,
}

#[derive(Default)]
struct IconStage {
    active: bool,
    instances: Vec<IconInstance>,
    fragments: Vec<GpuIconFragment>,
    fragment_intern: HashMap<IconFragmentKey, u32>,
    colors: Vec<[f32; 4]>,
    color_intern: HashMap<IconColorKey, u32>,
    motions: Vec<GpuIconMotion>,
    motion_intern: HashMap<IconMotionKey, u32>,
    slots: Vec<FrameSlot>,
}

#[derive(Clone, Copy)]
pub(super) struct PreparedIcon {
    pub(super) index: usize,
}

pub(super) struct IconPipeline {
    /// The one part compiled for a working format; see [`Self::swap_pipeline`].
    pipeline: wgpu::RenderPipeline,
    uniform_layout: wgpu::BindGroupLayout,
    atlas_layout: wgpu::BindGroupLayout,
    motion_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

#[cfg(test)]
pub(super) fn icon_shader() -> String {
    [super::wgsl::COLOR, super::wgsl::MOTION_G2, ICON_STAGES].concat()
}

/// What the precompiled icon stages must have been compiled from: the
/// program and its resource layout key.
#[cfg(test)]
pub(super) fn precompiled_inputs() -> (String, u64) {
    (
        [super::wgsl::COLOR, super::wgsl::MOTION_G2, ICON_STAGES].concat(),
        icon_layout_key(),
    )
}

/// The icon program for targets of `format`: the only part of
/// [`IconPipeline`] that depends on the working format.
fn try_icon_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    policy: Option<&nana_gpu::GpuDeviceState>,
    uniform_layout: &wgpu::BindGroupLayout,
    atlas_layout: &wgpu::BindGroupLayout,
    motion_layout: &wgpu::BindGroupLayout,
) -> Result<wgpu::RenderPipeline, super::validate::ScenePaintError> {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nana-ui.scene.icon.pipeline"),
        bind_group_layouts: &[
            Some(uniform_layout),
            Some(atlas_layout),
            Some(motion_layout),
        ],
        immediate_size: 0,
    });
    let shader = super::wgsl::program_concat!(
        "nana-ui.scene.icon.shader",
        [super::wgsl::COLOR, super::wgsl::MOTION_G2, ICON_STAGES]
    );
    #[cfg(target_os = "windows")]
    let shader = shader.precompiled(
        &super::precompiled::ICON,
        super::precompiled::runs_on_device(device),
        icon_layout_key,
    );
    shader.try_cached_pipeline(
        policy,
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x6963_6f6e_7069_7065,
            layout: icon_layout_key(),
            material: 0,
            primitive: 0,
            blend: 1,
            depth: 0,
            vertex_layout: std::mem::size_of::<IconInstance>() as u64,
        },
        device,
        "vs_main",
        "fs_main",
        &[],
        |vs_module, vs_ep, fs_module, fs_ep, _| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("nana-ui.scene.icon.pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: vs_module,
                    entry_point: Some(vs_ep),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<IconInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array!(
                            0 => Float32x4,
                            1 => Float32x4,
                            2 => Float32x4,
                            3 => Uint32,
                            4 => Uint32,
                        ),
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: fs_module,
                    entry_point: Some(fs_ep),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        },
    )
}

fn intern_icon_fragment(target: &mut IconPipelineTarget, fragment: GpuIconFragment) -> Option<u32> {
    let bits = bytemuck::cast::<GpuIconFragment, IconFragmentKey>(fragment);
    if target.stage.active {
        if let Some(&index) = target.fragment_intern.get(&bits)
            && index < target.static_fragment_end
        {
            return Some(index);
        }
        if let Some(&local) = target.stage.fragment_intern.get(&bits) {
            return Some(STAGE_ICON_BIT | local);
        }
        let local = u32::try_from(target.stage.fragments.len()).ok()?;
        // A staged row lands at `span.start + local`, and `commit` starts the
        // new span no later than the committed table's end (reusing `prev`
        // only moves it down). Earlier staged commits, not just the cold
        // build, have already extended that end.
        let reachable = target.fragments.len().checked_add(local as usize);
        if local >= ICON_TABLE_LIMIT
            || reachable.is_none_or(|index| index >= ICON_TABLE_LIMIT as usize)
        {
            return None;
        }
        target.stage.fragments.push(fragment);
        target.stage.fragment_intern.insert(bits, local);
        Some(STAGE_ICON_BIT | local)
    } else {
        if let Some(&index) = target.fragment_intern.get(&bits) {
            return Some(index);
        }
        let index = u32::try_from(target.fragments.pending().len()).ok()?;
        if index >= ICON_TABLE_LIMIT {
            return None;
        }
        target.fragments.pending_mut().push(fragment);
        target.fragment_intern.insert(bits, index);
        Some(index)
    }
}

fn intern_icon_color(target: &mut IconPipelineTarget, color: [f32; 4]) -> Option<u32> {
    let bits = bytemuck::cast::<[f32; 4], IconColorKey>(color);
    if target.stage.active {
        if let Some(&index) = target.color_intern.get(&bits)
            && index < target.static_color_end
        {
            return Some(index);
        }
        if let Some(&local) = target.stage.color_intern.get(&bits) {
            return Some(STAGE_ICON_BIT | local);
        }
        let local = u32::try_from(target.stage.colors.len()).ok()?;
        let reachable = target.colors.len().checked_add(local as usize);
        if local >= ICON_TABLE_LIMIT
            || reachable.is_none_or(|index| index >= ICON_TABLE_LIMIT as usize)
        {
            return None;
        }
        target.stage.colors.push(color);
        target.stage.color_intern.insert(bits, local);
        Some(STAGE_ICON_BIT | local)
    } else {
        if let Some(&index) = target.color_intern.get(&bits) {
            return Some(index);
        }
        let index = u32::try_from(target.colors.pending().len()).ok()?;
        if index >= ICON_TABLE_LIMIT {
            return None;
        }
        target.colors.pending_mut().push(color);
        target.color_intern.insert(bits, index);
        Some(index)
    }
}

fn intern_icon_motion(target: &mut IconPipelineTarget, motion: GpuIconMotion) -> u32 {
    let bits = bytemuck::cast::<GpuIconMotion, IconMotionKey>(motion);
    if target.stage.active {
        if let Some(&index) = target.motion_intern.get(&bits)
            && index < target.static_motion_end
        {
            return index;
        }
        if let Some(&local) = target.stage.motion_intern.get(&bits) {
            return STAGE_MOTION_BIT | local;
        }
        let local = target.stage.motions.len() as u32;
        target.stage.motions.push(motion);
        target.stage.motion_intern.insert(bits, local);
        STAGE_MOTION_BIT | local
    } else {
        *target.motion_intern.entry(bits).or_insert_with(|| {
            let index = target.motions.pending_mut().len() as u32;
            target.motions.pending_mut().push(motion);
            index
        })
    }
}

fn icon_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    fragments: &wgpu::Buffer,
    motions: &wgpu::Buffer,
    colors: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.icon.uniforms.bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: fragments.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: motions.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: colors.as_entire_binding(),
            },
        ],
    })
}

impl IconPipeline {
    /// The icon program for another working format, for the same atlas.
    pub(super) fn try_pipeline_for(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
    ) -> Result<wgpu::RenderPipeline, super::validate::ScenePaintError> {
        try_icon_pipeline(
            device,
            format,
            policy,
            &self.uniform_layout,
            &self.atlas_layout,
            &self.motion_layout,
        )
    }

    /// Draw through `pipeline` from now on, handing back the one in use. The
    /// atlas and its entries stay: one icon atlas serves every format.
    pub(super) fn swap_pipeline(&mut self, pipeline: &mut wgpu::RenderPipeline) {
        std::mem::swap(&mut self.pipeline, pipeline);
    }

    #[cfg(test)]
    pub(super) fn cached_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }
    #[cfg(test)]
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::try_new_with_policy(device, format, None).expect("icon test pipeline")
    }

    pub(super) fn try_new_with_policy(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
    ) -> Result<Self, super::validate::ScenePaintError> {
        let uniform_layout = if let Some(policy) = policy {
            let table = ResourceTable::new(vec![
                LogicalBinding::new(0, LogicalBindingType::UniformBuffer, &[ShaderStage::Vertex])
                    .min_size(std::mem::size_of::<Uniforms>() as u64),
                LogicalBinding::new(
                    1,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    &[ShaderStage::Fragment],
                )
                .min_size(std::mem::size_of::<GpuIconFragment>() as u64),
                LogicalBinding::new(
                    2,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    &[ShaderStage::Vertex],
                )
                .min_size(std::mem::size_of::<GpuIconMotion>() as u64),
                LogicalBinding::new(
                    3,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    &[ShaderStage::Fragment],
                )
                .min_size(std::mem::size_of::<[f32; 4]>() as u64),
            ])
            .expect("icon uniform table is valid")
            .for_generation(policy.generation());
            let logical = __framework::logical_layout(device, policy.generation(), &table)
                .expect("icon uniform layout matches the device");
            __framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.icon.uniforms"),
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
                            min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<
                                GpuIconFragment,
                            >()
                                as u64),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(
                                std::mem::size_of::<GpuIconMotion>() as u64,
                            ),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(
                                std::mem::size_of::<[f32; 4]>() as u64,
                            ),
                        },
                        count: None,
                    },
                ],
            })
        };
        let atlas_layout = if let Some(policy) = policy {
            let table = ResourceTable::new(vec![
                LogicalBinding::new(
                    0,
                    LogicalBindingType::SampledTexture,
                    &[ShaderStage::Fragment],
                ),
                LogicalBinding::new(1, LogicalBindingType::Sampler, &[ShaderStage::Fragment]),
            ])
            .expect("icon atlas table is valid")
            .for_generation(policy.generation());
            let logical = __framework::logical_layout(device, policy.generation(), &table)
                .expect("icon atlas layout matches the device");
            __framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.icon.atlas"),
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.icon.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let motion_layout = super::motion::motion_bind_layout_for_policy(device, policy);
        let pipeline = try_icon_pipeline(
            device,
            format,
            policy,
            &uniform_layout,
            &atlas_layout,
            &motion_layout,
        )?;
        Ok(Self {
            pipeline,
            uniform_layout,
            atlas_layout,
            motion_layout,
            sampler,
        })
    }

    pub(super) fn new_target(&self, device: &wgpu::Device) -> IconPipelineTarget {
        let uniforms = ShadowUniform::new(device, "nana-ui.scene.icon.uniforms");
        let fragments =
            RetainedBuffer::new(device, FRAGMENTS, FRAGMENT_CAPACITY, Realloc::Recorded);
        let colors = RetainedBuffer::new(device, COLORS, COLOR_CAPACITY, Realloc::Recorded);
        let motions = RetainedBuffer::new(device, MOTIONS, MOTION_CAPACITY, Realloc::Recorded);
        IconPipelineTarget {
            uniform_bind_group: icon_bind_group(
                device,
                &self.uniform_layout,
                uniforms.buffer(),
                fragments.buffer(),
                motions.buffer(),
                colors.buffer(),
            ),
            uniforms,
            instances: RetainedBuffer::new(device, INSTANCES, INSTANCE_CAPACITY, Realloc::Recorded),
            fragments,
            colors,
            motions,
            physical_size: [0; 2],
            frame_slots: Vec::new(),
            instance_arena: SpanArena::default(),
            fragment_arena: SpanArena::default(),
            color_arena: SpanArena::default(),
            motion_arena: SpanArena::default(),
            slot_arena: SpanArena::default(),
            fragment_intern: HashMap::new(),
            color_intern: HashMap::new(),
            motion_intern: HashMap::new(),
            static_fragment_end: 0,
            static_color_end: 0,
            static_motion_end: 0,
            atlas_epoch: 0,
            stage: IconStage::default(),
            atlas: None,
            entries: HashMap::new(),
            frame_keys: HashSet::new(),
            exhausted: false,
            atlas_shrink: IdleDecay::default(),
        }
    }

    pub(super) fn begin_frame(target: &mut IconPipelineTarget, physical_size: [u32; 2]) {
        target.instances.begin_frame();
        target.fragments.begin_frame();
        target.colors.begin_frame();
        target.motions.begin_frame();
        target.frame_slots.clear();
        target.instance_arena.reset();
        target.fragment_arena.reset();
        target.color_arena.reset();
        target.motion_arena.reset();
        target.slot_arena.reset();
        target.fragment_intern.clear();
        target.color_intern.clear();
        target.motion_intern.clear();
        target.static_fragment_end = 0;
        target.static_color_end = 0;
        target.static_motion_end = 0;
        target.stage.active = false;
        target.stage.instances.clear();
        target.stage.fragments.clear();
        target.stage.fragment_intern.clear();
        target.stage.colors.clear();
        target.stage.color_intern.clear();
        target.stage.motions.clear();
        target.stage.motion_intern.clear();
        target.stage.slots.clear();
        target.frame_keys.clear();
        target.exhausted = false;
        target.physical_size = physical_size;
    }

    pub(super) fn finish_cold_build(target: &mut IconPipelineTarget) {
        target.instance_arena.reset();
        target.fragment_arena.reset();
        target.color_arena.reset();
        target.motion_arena.reset();
        target.slot_arena.reset();
        target.static_fragment_end = target.fragments.len() as u32;
        target.static_color_end = target.colors.len() as u32;
        target.static_motion_end = target.motions.len() as u32;
    }

    pub(super) fn begin_stage(target: &mut IconPipelineTarget, physical_size: [u32; 2]) {
        target.physical_size = physical_size;
        target.stage.active = true;
        target.stage.instances.clear();
        target.stage.fragments.clear();
        target.stage.fragment_intern.clear();
        target.stage.colors.clear();
        target.stage.color_intern.clear();
        target.stage.motions.clear();
        target.stage.motion_intern.clear();
        target.stage.slots.clear();
        target.frame_keys.clear();
        target.exhausted = false;
    }

    pub(super) fn commit_stage(
        target: &mut IconPipelineTarget,
        prev: IconBucketSpan,
    ) -> IconBucketSpan {
        target.stage.active = false;
        let fragment_span = target.fragment_arena.commit(
            target.fragments.pending_mut(),
            GpuIconFragment::zeroed(),
            prev.fragments,
            &target.stage.fragments,
        );
        let color_span = target.color_arena.commit(
            target.colors.pending_mut(),
            [0.0; 4],
            prev.colors,
            &target.stage.colors,
        );
        let motion_span = target.motion_arena.commit(
            target.motions.pending_mut(),
            GpuIconMotion::zeroed(),
            prev.motions,
            &target.stage.motions,
        );
        for instance in &mut target.stage.instances {
            let style = instance.style_index;
            let mut fragment = style & ICON_FIELD_MASK;
            if (fragment & STAGE_ICON_BIT) != 0 {
                fragment = fragment_span.start + (fragment & !STAGE_ICON_BIT);
            }
            let mut color = (style >> 16) & ICON_FIELD_MASK;
            if (color & STAGE_ICON_BIT) != 0 {
                color = color_span.start + (color & !STAGE_ICON_BIT);
            }
            debug_assert!(fragment < ICON_TABLE_LIMIT && color < ICON_TABLE_LIMIT);
            instance.style_index = fragment | (color << 16);
            let motion = instance.motion_index;
            if motion != NO_ICON_MOTION && (motion & STAGE_MOTION_BIT) != 0 {
                instance.motion_index = motion_span.start + (motion & !STAGE_MOTION_BIT);
            }
        }
        let instance_span = target.instance_arena.commit(
            target.instances.pending_mut(),
            IconInstance::zeroed(),
            prev.instances,
            &target.stage.instances,
        );
        for slot in &mut target.stage.slots {
            slot.first_instance += instance_span.start;
        }
        let slot_span = target.slot_arena.commit(
            &mut target.frame_slots,
            FrameSlot::VACANT,
            prev.slots,
            &target.stage.slots,
        );
        if !prev.slots.is_empty() && (prev.slots.start != slot_span.start || slot_span.is_empty()) {
            let start = prev.slots.start as usize;
            let end = start + prev.slots.cap as usize;
            target.frame_slots[start..end].fill(FrameSlot::VACANT);
        }
        target.stage.instances.clear();
        target.stage.fragments.clear();
        target.stage.fragment_intern.clear();
        target.stage.colors.clear();
        target.stage.color_intern.clear();
        target.stage.motions.clear();
        target.stage.motion_intern.clear();
        target.stage.slots.clear();
        IconBucketSpan {
            instances: instance_span,
            fragments: fragment_span,
            colors: color_span,
            motions: motion_span,
            slots: slot_span,
        }
    }

    pub(super) fn release_bucket(target: &mut IconPipelineTarget, span: IconBucketSpan) {
        if !span.slots.is_empty() {
            let start = span.slots.start as usize;
            let end = start + span.slots.cap as usize;
            target.frame_slots[start..end].fill(FrameSlot::VACANT);
            target.slot_arena.release(span.slots);
        }
        target.instance_arena.release(span.instances);
        target.fragment_arena.release(span.fragments);
        target.color_arena.release(span.colors);
        target.motion_arena.release(span.motions);
    }

    pub(super) fn needs_compact(target: &IconPipelineTarget) -> bool {
        target.instance_arena.needs_compact(target.instances.len())
            || target.fragment_arena.needs_compact(target.fragments.len())
            || target.color_arena.needs_compact(target.colors.len())
            || target.motion_arena.needs_compact(target.motions.len())
            || target.slot_arena.needs_compact(target.frame_slots.len())
    }

    pub(super) const fn atlas_epoch(target: &IconPipelineTarget) -> u64 {
        target.atlas_epoch
    }

    pub(super) fn slot_len(target: &IconPipelineTarget) -> u32 {
        if target.stage.active {
            target.stage.slots.len() as u32
        } else {
            target.frame_slots.len() as u32
        }
    }

    pub(super) fn instance_len(target: &IconPipelineTarget) -> u32 {
        if target.stage.active {
            target.stage.instances.len() as u32
        } else {
            target.instances.len() as u32
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn prepare(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: LogicalRect,
        affine: [f32; 6],
        persp: [f32; 2],
        scale: f32,
        icon: Icon,
        color: nana_ui_core::PaintColor,
        opacity: f32,
        fragment_clip: FragmentClip,
    ) -> Option<PreparedIcon> {
        self.prepare_with_work(
            target,
            device,
            queue,
            bounds,
            affine,
            persp,
            (0, 0),
            [0.0; 2],
            scale,
            icon,
            color,
            opacity,
            fragment_clip,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_with_work(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: LogicalRect,
        affine: [f32; 6],
        persp: [f32; 2],
        motion_ids: (u32, u32),
        motion_origin: [f32; 2],
        scale: f32,
        icon: Icon,
        color: nana_ui_core::PaintColor,
        opacity: f32,
        fragment_clip: FragmentClip,
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> Option<PreparedIcon> {
        let extent = bounds.width.min(bounds.height);
        if extent <= 0.0 || scale <= 0.0 {
            return None;
        }
        let dest_px = (extent * scale * raster_factor(affine)).round().max(1.0) as u32;
        let px = dest_px.saturating_mul(2).clamp(2, MAX_ATLAS_PX);
        let key = AtlasKey {
            icon: icon.as_ptr() as usize,
            px,
        };
        if !target.entries.contains_key(&key) {
            let rgba = rasterize_icon(icon, px)?;
            if !self.insert_with_work(target, device, queue, key, px, icon, &rgba, work) {
                return None;
            }
        }
        target.frame_keys.insert(key);
        let uv_rect = UvRect::of(target.entries.get(&key)?, target.atlas.as_ref()?.edge);
        let mut color = pack_paint_color(color);
        color[3] *= opacity;
        let fragment_index = intern_icon_fragment(
            target,
            GpuIconFragment::new(fragment_clip.for_physical_pixels(scale)),
        )?;
        let color_index = intern_icon_color(target, color)?;
        let style_index = fragment_index | (color_index << 16);
        let first_instance = if target.stage.active {
            target.stage.instances.len() as u32
        } else {
            target.instances.len() as u32
        };
        let packed_motion_ids = [
            motion_ids.0,
            (motion_ids.1 & 0xffff) | ((fragment_clip.motion_id & 0xffff) << 16),
        ];
        let (quad_corners, motion_abcd, motion_ef, instance_motion_origin) = if motion_ids.0 != 0 {
            let x = bounds.x + (bounds.width - extent) * 0.5;
            let y = bounds.y + (bounds.height - extent) * 0.5;
            (
                [
                    [x, y],
                    [x + extent, y],
                    [x, y + extent],
                    [x + extent, y + extent],
                ],
                [affine[0], affine[1], affine[2], affine[3]],
                [affine[4], affine[5]],
                [motion_origin[0], motion_origin[1], scale],
            )
        } else {
            (
                icon_quad(bounds, affine, persp, scale),
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 0.0],
                [0.0, 0.0, scale],
            )
        };
        let motion_index = if packed_motion_ids == [0, 0] {
            NO_ICON_MOTION
        } else {
            intern_icon_motion(
                target,
                GpuIconMotion {
                    abcd: motion_abcd,
                    ef_origin: [
                        motion_ef[0],
                        motion_ef[1],
                        instance_motion_origin[0],
                        instance_motion_origin[1],
                    ],
                    ids_scale: [
                        packed_motion_ids[0],
                        packed_motion_ids[1],
                        instance_motion_origin[2].to_bits(),
                        0,
                    ],
                },
            )
        };
        target.push_instance(IconInstance {
            corners: quad_corners,
            uv_bounds: uv_rect.bounds(),
            style_index,
            motion_index,
        });
        let index = target.push_slot(FrameSlot {
            icon: key.icon,
            px: key.px,
            first_instance,
        });
        Some(PreparedIcon { index })
    }

    pub(super) fn upload(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        corner_exponent: f32,
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        self.maybe_shrink_atlas(target, device, queue, work);
        if target.instances.is_empty() {
            if target.instances.tick_idle(
                target.fragments.above_floor()
                    || target.colors.above_floor()
                    || target.motions.above_floor(),
            ) {
                let fragments_replaced =
                    target.fragments.resize(device, work, 0, Resize::SnapToFit);
                let colors_replaced = target.colors.resize(device, work, 0, Resize::SnapToFit);
                let motions_replaced = target.motions.resize(device, work, 0, Resize::SnapToFit);
                let rebind = fragments_replaced || colors_replaced || motions_replaced;
                target.instances.resize(device, work, 0, Resize::SnapToFit);
                target.frame_slots.shrink_to(INITIAL_INSTANCES);
                if rebind {
                    target.uniform_bind_group = icon_bind_group(
                        device,
                        &self.uniform_layout,
                        target.uniforms.buffer(),
                        target.fragments.buffer(),
                        target.motions.buffer(),
                        target.colors.buffer(),
                    );
                }
            }
            return;
        }
        let uniforms = Uniforms {
            transform: orthographic(target.physical_size[0], target.physical_size[1]),
            corner_exponent,
            _pad: [0.0; 3],
        };
        let uniform_bytes: &[u8; std::mem::size_of::<Uniforms>()] = bytemuck::bytes_of(&uniforms)
            .try_into()
            .expect("Uniforms byte size");
        target.uniforms.write_if_changed(queue, work, uniform_bytes);
        let shrink_now = target.instances.tick_shrink(
            target.fragments.oversized() || target.colors.oversized() || target.motions.oversized(),
        );
        let resize = Resize::shrink_oversized_if(shrink_now);
        let fragments = target.fragments.flush(device, queue, work, resize);
        let colors = target.colors.flush(device, queue, work, resize);
        let motions = target.motions.flush(device, queue, work, resize);
        let instances = target.instances.flush(device, queue, work, resize);
        if fragments.replaced || colors.replaced || motions.replaced || instances.replaced {
            target.uniform_bind_group = icon_bind_group(
                device,
                &self.uniform_layout,
                target.uniforms.buffer(),
                target.fragments.buffer(),
                target.motions.buffer(),
                target.colors.buffer(),
            );
        }
    }

    pub(super) fn upload_incremental(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        corner_exponent: f32,
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if target.frame_slots.iter().all(|slot| !slot.is_live()) {
            return;
        }
        let uniforms = Uniforms {
            transform: orthographic(target.physical_size[0], target.physical_size[1]),
            corner_exponent,
            _pad: [0.0; 3],
        };
        let uniform_bytes: &[u8; std::mem::size_of::<Uniforms>()] = bytemuck::bytes_of(&uniforms)
            .try_into()
            .expect("Uniforms byte size");
        target.uniforms.write_if_changed(queue, work, uniform_bytes);
        let (instances, fragments, colors, motions) = (
            target.instances.len(),
            target.fragments.len(),
            target.colors.len(),
            target.motions.len(),
        );
        let mut rebind = target
            .instances
            .resize(device, work, instances, Resize::GrowOnly);
        rebind |= target
            .fragments
            .resize(device, work, fragments, Resize::GrowOnly);
        rebind |= target.colors.resize(device, work, colors, Resize::GrowOnly);
        rebind |= target
            .motions
            .resize(device, work, motions, Resize::GrowOnly);
        if rebind {
            target.uniform_bind_group = icon_bind_group(
                device,
                &self.uniform_layout,
                target.uniforms.buffer(),
                target.fragments.buffer(),
                target.motions.buffer(),
                target.colors.buffer(),
            );
        }
        target.instances.upload(queue, work);
        target.fragments.upload(queue, work);
        target.colors.upload(queue, work);
        target.motions.upload(queue, work);
    }

    fn maybe_shrink_atlas(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if target.frame_keys.is_empty() {
            if target.atlas.is_some() {
                if target.atlas_shrink.tick() {
                    target.atlas = None;
                    target.entries.clear();
                    target.entries.shrink_to_fit();
                    target.atlas_epoch = target.atlas_epoch.wrapping_add(1);
                }
            } else {
                target.atlas_shrink.reset();
            }
            return;
        }
        let Some(atlas) = &target.atlas else {
            target.atlas_shrink.reset();
            return;
        };
        if atlas.edge <= ATLAS_START_PX {
            target.atlas_shrink.reset();
            return;
        }
        let needed: u64 = target
            .frame_keys
            .iter()
            .map(|key| {
                let cell = (key.px + CELL_GUTTER * 2) as u64;
                cell * cell
            })
            .sum();
        let cap = u64::from(atlas.edge) * u64::from(atlas.edge);
        if needed.saturating_mul(8) <= cap {
            if target.atlas_shrink.tick() {
                let _ = self.repack_with_extra(target, device, queue, None, work);
            }
        } else {
            target.atlas_shrink.reset();
        }
    }

    /// Whether `next` can extend a run that starts at `first` and holds
    /// `count` slots. Every glyph lives in the one shared atlas, so the only
    /// requirement left is that the instances are already adjacent in the
    /// shared buffer — a toolbar of distinct glyphs is one run.
    pub(super) fn can_extend_run(
        target: &IconPipelineTarget,
        first: usize,
        count: usize,
        next: usize,
    ) -> bool {
        let slots = if target.stage.active {
            &target.stage.slots
        } else {
            &target.frame_slots
        };
        let (Some(last), Some(candidate)) = (slots.get(first + count - 1), slots.get(next)) else {
            return false;
        };
        candidate.is_live() && last.first_instance.checked_add(1) == Some(candidate.first_instance)
    }

    /// True when slots `[first .. first + count)` sit in strictly consecutive
    /// `frame_slots` AND point to strictly contiguous instance runs.
    pub(super) fn slots_are_contiguous_instances(
        target: &IconPipelineTarget,
        first: usize,
        count: usize,
    ) -> bool {
        if count == 0 {
            return false;
        }
        let all_slots = if target.stage.active {
            &target.stage.slots
        } else {
            &target.frame_slots
        };
        let Some(slots) = all_slots.get(first..first + count) else {
            return false;
        };
        if !slots[0].is_live() {
            return false;
        }
        slots.windows(2).all(|pair| {
            pair[1].is_live()
                && pair[0].first_instance.checked_add(1) == Some(pair[1].first_instance)
        })
    }

    /// The first instance of a run that one call draws, if the run is one.
    pub(super) fn run_instance(
        target: &IconPipelineTarget,
        first: usize,
        count: usize,
    ) -> Option<u32> {
        Self::slots_are_contiguous_instances(target, first, count)
            .then(|| target.frame_slots[first].first_instance)
    }

    /// Draw one run of adjacent slots as a single call, whatever glyphs it
    /// holds: they all sample the same atlas and the same bind group.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        target: &IconPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        first: usize,
        count: usize,
        scissor: PhysicalRect,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let (Some(head), Some(last)) = (
            target.frame_slots.get(first),
            target.frame_slots.get(first + count.max(1) - 1),
        ) else {
            return;
        };
        if !head.is_live() || !last.is_live() {
            return;
        }
        let end = last.first_instance + 1;
        let Some(atlas) = &target.atlas else {
            return;
        };
        if end <= head.first_instance {
            return;
        }
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &target.uniform_bind_group, &[]);
        pass.set_bind_group(1, &atlas.bind_group, &[]);
        pass.set_bind_group(2, motion, &[]);
        pass.set_vertex_buffer(0, target.instances.buffer().slice(..));
        pass.draw(0..6, head.first_instance..end);
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }

    /// Place one glyph in the shared atlas. Returns `false` only when even a
    /// maximal atlas cannot hold this frame's glyphs, which is also the one
    /// case where the icon does not paint.
    #[cfg_attr(not(test), allow(dead_code))]
    #[allow(clippy::too_many_arguments)]
    fn insert(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: AtlasKey,
        px: u32,
        icon: Icon,
        rgba: &[u8],
    ) -> bool {
        self.insert_with_work(target, device, queue, key, px, icon, rgba, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_with_work(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: AtlasKey,
        px: u32,
        icon: Icon,
        rgba: &[u8],
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> bool {
        if target.exhausted {
            return false;
        }
        if target.atlas.is_none() {
            target.atlas = Some(new_atlas(
                device,
                &self.atlas_layout,
                &self.sampler,
                ATLAS_START_PX,
            ));
        }
        if let Some(cell) = Self::allocate(target, px + CELL_GUTTER * 2) {
            Self::write_cell(target, queue, cell, px, rgba, work);
            target.entries.insert(
                key,
                AtlasEntry {
                    origin: [cell[0] + CELL_GUTTER, cell[1] + CELL_GUTTER],
                    px,
                    icon,
                },
            );
            return true;
        }
        // Full for this cell size. Rebuilding the atlas around exactly this
        // frame's glyphs both reclaims every idle entry and compacts the
        // shelves, so it is the eviction policy as well as the growth path.
        self.repack(target, device, queue, (key, icon, rgba), work)
    }

    /// Reserve a `cell`-sized square. Shelves are homogeneous, so a glyph
    /// either extends a shelf of its own cell size or opens a new one.
    fn allocate(target: &mut IconPipelineTarget, cell: u32) -> Option<[u32; 2]> {
        let atlas = target.atlas.as_mut()?;
        let edge = atlas.edge;
        if cell > edge {
            return None;
        }
        if let Some(shelf) = atlas
            .shelves
            .iter_mut()
            .find(|shelf| shelf.cell == cell && shelf.next_x + cell <= edge)
        {
            let origin = [shelf.next_x, shelf.y];
            shelf.next_x += cell;
            return Some(origin);
        }
        if atlas.next_y + cell > edge {
            return None;
        }
        let y = atlas.next_y;
        atlas.next_y += cell;
        atlas.shelves.push(Shelf {
            cell,
            y,
            next_x: cell,
        });
        Some([0, y])
    }

    /// Rebuild the atlas holding this frame's glyphs plus `extra`.
    ///
    /// The new texture is sized to leave room for another working set's worth
    /// of glyphs, so a frame that alternates icon sets does not repack every
    /// frame. Every kept glyph is re-rasterized from its own geometry — the atlas
    /// is the only copy of the pixels, and re-rasterizing is bounded by the
    /// frame's glyph count.
    fn repack(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        extra: (AtlasKey, Icon, &[u8]),
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> bool {
        self.repack_with_extra(target, device, queue, Some(extra), work)
    }

    fn repack_with_extra(
        &self,
        target: &mut IconPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        extra: Option<(AtlasKey, Icon, &[u8])>,
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> bool {
        target.atlas_shrink.reset();
        if target.stage.active {
            for slot in &target.frame_slots {
                if slot.is_live() {
                    target.frame_keys.insert(slot.key());
                }
            }
        }
        // `frame_keys` gains the caller's key only after `prepare` has placed
        // it, so the glyph that triggered this repack arrives as `extra`.
        let mut keep: Vec<(AtlasKey, Icon)> = target
            .frame_keys
            .iter()
            .filter_map(|key| Some((*key, target.entries.get(key)?.icon)))
            .collect();
        if let Some((extra_key, extra_icon, _)) = extra {
            keep.push((extra_key, extra_icon));
        }
        // Biggest cells first: a shelf is only reused by its own size, so
        // placing large cells while the sheet is empty avoids stranding them.
        // The glyph order behind that is `frame_keys` iteration order, which
        // is a hash set's — pin it so one frame packs the same way twice.
        keep.compact_sort_by(|left, right| {
            right
                .0
                .px
                .cmp(&left.0.px)
                .then(left.0.icon.cmp(&right.0.icon))
        });
        let needed: u64 = keep
            .iter()
            .map(|(key, _)| {
                let cell = (key.px + CELL_GUTTER * 2) as u64;
                cell * cell
            })
            .sum();
        let max_edge = MAX_ATLAS_EDGE.min(device.limits().max_texture_dimension_2d);
        let mut edge = ATLAS_START_PX.min(max_edge);
        while (edge as u64) * (edge as u64) < needed * 2 && edge < max_edge {
            edge = (edge * 2).min(max_edge);
        }
        loop {
            target.atlas = Some(new_atlas(device, &self.atlas_layout, &self.sampler, edge));
            target.entries.clear();
            let placed = keep.iter().all(|(key, icon)| {
                let Some(cell) = Self::allocate(target, key.px + CELL_GUTTER * 2) else {
                    return false;
                };
                target.entries.insert(
                    *key,
                    AtlasEntry {
                        origin: [cell[0] + CELL_GUTTER, cell[1] + CELL_GUTTER],
                        px: key.px,
                        icon: *icon,
                    },
                );
                true
            });
            if placed {
                break;
            }
            if edge >= max_edge {
                target.entries.clear();
                target.exhausted = true;
                return false;
            }
            edge = (edge * 2).min(max_edge);
        }
        for (key, icon) in &keep {
            let Some(entry) = target.entries.get(key) else {
                continue;
            };
            let cell = [entry.origin[0] - CELL_GUTTER, entry.origin[1] - CELL_GUTTER];
            if let Some((extra_key, _, extra_rgba)) = extra
                && *key == extra_key
            {
                Self::write_cell(target, queue, cell, key.px, extra_rgba, work);
                continue;
            }
            let Some(rgba) = rasterize_icon(*icon, key.px) else {
                continue;
            };
            Self::write_cell(target, queue, cell, key.px, &rgba, work);
        }
        Self::patch_frame_uvs(target);
        target.atlas_epoch = target.atlas_epoch.wrapping_add(1);
        true
    }

    /// Rewrite the UV bounds of instances already emitted this frame. A repack
    /// moves every cell, and those instances still name the old ones.
    fn patch_frame_uvs(target: &mut IconPipelineTarget) {
        let IconPipelineTarget {
            frame_slots,
            entries,
            instances,
            stage,
            atlas,
            ..
        } = target;
        let Some(atlas) = atlas else {
            return;
        };
        let pending_instances = instances.pending_mut();
        for slot in frame_slots.iter() {
            if !slot.is_live() {
                continue;
            }
            let Some(entry) = entries.get(&slot.key()) else {
                continue;
            };
            let uv_rect = UvRect::of(entry, atlas.edge);
            let first = slot.first_instance as usize;
            if let Some(instance) = pending_instances.get_mut(first) {
                instance.uv_bounds = uv_rect.bounds();
            }
        }
        let IconStage {
            slots,
            instances: stage_instances,
            ..
        } = stage;
        for slot in slots.iter() {
            let Some(entry) = entries.get(&slot.key()) else {
                continue;
            };
            let uv_rect = UvRect::of(entry, atlas.edge);
            let first = slot.first_instance as usize;
            if let Some(instance) = stage_instances.get_mut(first) {
                instance.uv_bounds = uv_rect.bounds();
            }
        }
    }

    /// Upload one glyph into its cell. The gutter is left at the texture's
    /// initial zero, which is all it has to be: no other glyph writes there,
    /// so a tap that leaves a cell reads transparent instead of a neighbour.
    fn write_cell(
        target: &IconPipelineTarget,
        queue: &wgpu::Queue,
        cell: [u32; 2],
        px: u32,
        rgba: &[u8],
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let Some(atlas) = &target.atlas else {
            return;
        };
        if let Some(work) = work {
            work.write_texture(
                queue,
                &atlas.texture,
                [cell[0] + CELL_GUTTER, cell[1] + CELL_GUTTER, 0],
                rgba,
                px * 4,
                px,
                [px, px, 1],
            );
        } else {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &atlas.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: cell[0] + CELL_GUTTER,
                        y: cell[1] + CELL_GUTTER,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(px * 4),
                    rows_per_image: Some(px),
                },
                wgpu::Extent3d {
                    width: px,
                    height: px,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}

/// Normalized UV rect of one atlas cell.
#[derive(Clone, Copy)]
struct UvRect {
    origin: [f32; 2],
    size: [f32; 2],
}

impl UvRect {
    fn of(entry: &AtlasEntry, edge: u32) -> Self {
        let edge = edge as f32;
        Self {
            origin: [entry.origin[0] as f32 / edge, entry.origin[1] as f32 / edge],
            size: [entry.px as f32 / edge, entry.px as f32 / edge],
        }
    }

    fn bounds(self) -> [f32; 4] {
        let [x, y] = self.origin;
        [x, y, x + self.size[0], y + self.size[1]]
    }
}

fn new_atlas(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    edge: u32,
) -> Atlas {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nana-ui.scene.icon.atlas"),
        size: wgpu::Extent3d {
            width: edge,
            height: edge,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.icon.atlas.bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    Atlas {
        texture,
        bind_group,
        edge,
        shelves: Vec::new(),
        next_y: 0,
    }
}

fn icon_quad(bounds: LogicalRect, affine: [f32; 6], persp: [f32; 2], scale: f32) -> [[f32; 2]; 4] {
    let extent = bounds.width.min(bounds.height);
    let x = bounds.x + (bounds.width - extent) * 0.5;
    let y = bounds.y + (bounds.height - extent) * 0.5;
    if clip::is_translation_projective(affine, persp) {
        let cx = clip::on_grid(x + extent * 0.5, affine[4], scale);
        let cy = clip::on_grid(y + extent * 0.5, affine[5], scale);
        let (x0, px) = clip::snap_centered_origin(cx, extent, scale);
        let (y0, _) = clip::snap_centered_origin(cy, extent, scale);
        [[x0, y0], [x0 + px, y0], [x0, y0 + px], [x0 + px, y0 + px]]
    } else {
        [
            [x, y],
            [x + extent, y],
            [x, y + extent],
            [x + extent, y + extent],
        ]
        .map(|[px, py]| {
            let [tx, ty] = clip::transform_point_projective(affine, persp, px, py);
            [tx * scale, ty * scale]
        })
    }
}

/// The scale `affine` shows an icon at, in half-octave steps from 1/4 to 4 as
/// text's raster steps: rasterized at about the size it is seen, a glyph's
/// edge stays about one device pixel, where a shrunk bitmap would alias and a
/// magnified one blur. Stepped so a scale animation rasterizes each step once.
fn raster_factor(affine: [f32; 6]) -> f32 {
    let [a, b, c, d, _, _] = affine;
    let scale = (a * a + b * b).max(c * c + d * d).sqrt();
    if !scale.is_finite() || scale <= 0.0 {
        return 1.0;
    }
    2f32.powf((2.0 * scale.log2()).round().clamp(-4.0, 4.0) * 0.5)
}

fn rasterize_icon(icon: Icon, pixel_size: u32) -> Option<Vec<u8>> {
    super::icon_raster::white_mask(icon, pixel_size.min(MAX_ATLAS_PX))
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;

    #[test]
    fn a_scrolled_icon_moves_by_the_scrolls_whole_pixels() {
        // A 16 px icon at an odd y at 150% is exactly on a tie of the grid.
        // Forty thousand pixels down a list the snapped translation's own
        // rounding error would pick its side frame by frame; the icon must
        // move by the whole pixels its quad does, and no other amount.
        let scale = 1.5;
        let origin = clip::PaintOrigin::new([0.0, 0.0], scale);
        let bounds = LogicalRect::from_xywh(0.0, 40_001.0, 16.0, 16.0);
        let top = |offset: f32| {
            let affine = clip::paint_affine([1.0, 0.0, 0.0, 1.0, 0.0, -offset], origin);
            (icon_quad(bounds, affine, [0.0; 2], scale)[0][1], affine[5])
        };
        let (still, from) = top(39_900.0);
        for step in 1..300 {
            let (moved, to) = top(39_900.0 + step as f32 * 0.37);
            assert_eq!(
                moved,
                still + ((to - from) * scale).round(),
                "scrolled {} px",
                step as f32 * 0.37
            );
        }
    }

    #[test]
    fn icon_geometry_rasterizes_coverage() {
        let rgba = rasterize_icon(Icons::Search, 28).expect("search icon");
        assert_eq!(rgba.len(), 28 * 28 * 4);
        let coverage = rgba.chunks(4).filter(|pixel| pixel[3] > 16).count();
        assert!(
            coverage > 20,
            "search icon should ink the atlas, got {coverage}"
        );
        assert!(
            rgba.chunks(4).any(|pixel| pixel[3] < 16),
            "search icon should keep transparent padding"
        );
    }

    #[test]
    fn explicit_authoring_icon_upload_keeps_linear_sc_rgb_channels() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        let color = nana_ui_core::PaintColor::LinearScRgb {
            channels: [1.25, -0.125, 0.25],
            alpha: 0.6,
        };
        IconPipeline::begin_frame(&mut target, [64; 2]);
        pipeline
            .prepare(
                &mut target,
                &device,
                &queue,
                LogicalRect::from_xywh(0.0, 0.0, 16.0, 16.0),
                clip::IDENTITY_AFFINE,
                [0.0; 2],
                1.0,
                Icons::Search,
                color,
                0.5,
                FragmentClip::PASS,
            )
            .expect("icon should be prepared");
        let mut expected = pack_paint_color(color);
        expected[3] *= 0.5;
        let instance = &target.instances.pending()[0];
        assert_eq!(
            target.colors.pending()[((instance.style_index >> 16) & ICON_FIELD_MASK) as usize],
            expected
        );
    }

    fn ink_bbox(rgba: &[u8], px: u32) -> (u32, u32, u32, u32) {
        let px = px as usize;
        let mut min_x = px;
        let mut min_y = px;
        let mut max_x = 0;
        let mut max_y = 0;
        for y in 0..px {
            for x in 0..px {
                if rgba[(y * px + x) * 4 + 3] > 16 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        (min_x as u32, min_y as u32, max_x as u32, max_y as u32)
    }

    /// What the instance buffer costs a frame, by the sink's own count: a
    /// replacement when it grows, when it has sat oversized for a shrink
    /// window, and when the target has drawn nothing for one; every instance
    /// after a replacement, the changed ones otherwise, none on a frame like
    /// the last.
    #[test]
    fn the_instance_buffer_is_replaced_and_written_only_as_frames_need() {
        use crate::gpu_work::GpuWorkSink;

        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        const INSTANCE: usize = std::mem::size_of::<IconInstance>();
        const FRAGMENT: usize = std::mem::size_of::<GpuIconFragment>();
        const COLOR: usize = std::mem::size_of::<[f32; 4]>();
        const UNIFORMS: usize = std::mem::size_of::<Uniforms>();
        // One glyph at one size: the sheet is placed once, outside the sink.
        // `tinted` paints one icon another color.
        let mut frame = |icons: usize, tinted: Option<usize>| {
            IconPipeline::begin_frame(&mut target, [640, 64]);
            for index in 0..icons {
                let blue = if tinted == Some(index) { 0.1 } else { 0.8 };
                pipeline
                    .prepare(
                        &mut target,
                        &device,
                        &queue,
                        LogicalRect::from_xywh(index as f32 * 5.0, 4.0, 4.0, 4.0),
                        clip::IDENTITY_AFFINE,
                        [0.0; 2],
                        1.0,
                        Icons::Close,
                        nana_ui_core::PaintColor::srgb([0.2, 0.4, blue, 1.0]),
                        1.0,
                        FragmentClip::PASS,
                    )
                    .expect("icon should be prepared");
            }
            let sink = GpuWorkSink::new();
            pipeline.upload(&mut target, &device, &queue, 2.0, Some(&sink));
            let work = sink.snapshot();
            (work.gpu_upload_bytes, work.gpu_buffer_reallocations)
        };

        // The first frame owes the uniforms, every instance and the shared fragment.
        assert_eq!(
            frame(10, None),
            (UNIFORMS + 10 * INSTANCE + FRAGMENT + COLOR, 0)
        );
        assert_eq!(frame(10, None), (0, 0));
        // 100 instances outgrow the initial 64: a new buffer holds none of them.
        assert_eq!(frame(100, None), (100 * INSTANCE, 1));
        assert_eq!(frame(100, None), (0, 0));
        // One icon takes a second color row and repoints only its instance.
        let (tinted_bytes, tinted_allocations) = frame(100, Some(50));
        assert!(tinted_bytes >= COLOR);
        assert_eq!(tinted_allocations, 1, "the one-row color table grows");
        let (steady_bytes, steady_allocations) = frame(100, None);
        assert_eq!(steady_allocations, 0);
        assert!(steady_bytes > 0);

        // 200 instances grow to 256, four times what a 10-icon frame is
        // given: oversized, and kept for a window in which the 10 it already
        // holds cost nothing.
        assert_eq!(frame(200, None), (200 * INSTANCE, 1));
        for idle in 1..SHRINK_IDLE_FRAMES {
            assert_eq!(frame(10, None), (0, 0), "oversized frame {idle}");
        }
        assert_eq!(frame(10, None), (10 * INSTANCE, 1));
        assert_eq!(frame(10, None), (0, 0));

        // A frame without icons writes nothing and forgets nothing.
        assert_eq!(frame(0, None), (0, 0));
        assert_eq!(frame(10, None), (0, 0));

        // A target that stops drawing gives a grown buffer back after the
        // same window, without a write: 128 is inside the slack of a frame
        // needing nothing, and still more than such a frame is given.
        assert_eq!(frame(80, None), (80 * INSTANCE, 1));
        for idle in 1..SHRINK_IDLE_FRAMES {
            assert_eq!(frame(0, None), (0, 0), "idle frame {idle}");
        }
        assert_eq!(
            frame(0, None),
            (0, 2),
            "the instance and one tint row tables both shrink"
        );
        for _ in 0..2 * SHRINK_IDLE_FRAMES {
            assert_eq!(frame(0, None), (0, 0));
        }
        // What it draws next goes into the buffer that replaced it.
        assert_eq!(frame(10, None), (10 * INSTANCE + COLOR, 0));
    }

    #[test]
    fn five_hundred_icons_upload_56_byte_instances_one_fragment_and_one_color() {
        use crate::gpu_work::GpuWorkSink;

        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        IconPipeline::begin_frame(&mut target, [640, 64]);
        for index in 0..500 {
            pipeline
                .prepare(
                    &mut target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(index as f32 * 5.0, 4.0, 4.0, 4.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([0.2, 0.4, 0.8, 1.0]),
                    1.0,
                    FragmentClip::PASS,
                )
                .expect("icon should be prepared");
        }
        assert_eq!(target.instances.pending().len(), 500);
        assert_eq!(target.fragments.pending().len(), 1);
        assert!(target.motions.pending().is_empty());
        assert!(
            target
                .instances
                .pending()
                .iter()
                .all(|instance| instance.motion_index == NO_ICON_MOTION)
        );
        assert!(target.frame_slots.iter().all(|slot| slot.is_live()));

        let sink = GpuWorkSink::new();
        pipeline.upload(&mut target, &device, &queue, 2.0, Some(&sink));
        let work = sink.snapshot();
        assert_eq!(
            work.gpu_upload_bytes,
            std::mem::size_of::<Uniforms>()
                + 500 * std::mem::size_of::<IconInstance>()
                + std::mem::size_of::<GpuIconFragment>()
                + std::mem::size_of::<[f32; 4]>()
        );
        assert_eq!(
            work.gpu_upload_bytes,
            std::mem::size_of::<Uniforms>() + 28_064
        );
        assert_eq!(work.gpu_buffer_reallocations, 1);
        assert_eq!(target.instances.capacity(), 512);
        assert_eq!(
            target.instances.capacity() * std::mem::size_of::<IconInstance>(),
            28_672
        );
        assert_eq!(target.fragments.pending().len(), 1);
        assert_eq!(target.fragments.capacity(), 1);
        assert_eq!(target.colors.pending().len(), 1);
        assert_eq!(target.colors.capacity(), 1);
        assert!(target.frame_slots.capacity() >= 500);
        assert_eq!(
            target.frame_slots.capacity() * std::mem::size_of::<FrameSlot>(),
            target.frame_slots.capacity() * 16
        );
    }

    #[test]
    fn staged_icon_fragments_are_interned_and_remapped() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        IconPipeline::begin_frame(&mut target, [128, 64]);
        IconPipeline::begin_stage(&mut target, [128, 64]);

        let other_clip = FragmentClip {
            rect: [4.0, 4.0, 8.0, 8.0],
            ..FragmentClip::PASS
        };
        for (index, clip) in [FragmentClip::PASS, other_clip, FragmentClip::PASS]
            .into_iter()
            .enumerate()
        {
            pipeline
                .prepare(
                    &mut target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(index as f32 * 8.0, 4.0, 4.0, 4.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    clip,
                )
                .expect("staged icon");
        }
        assert_eq!(target.stage.fragments.len(), 2);
        assert_eq!(target.stage.colors.len(), 1);
        assert!(
            target
                .stage
                .instances
                .iter()
                .all(|instance| (instance.style_index >> 16) == STAGE_ICON_BIT)
        );
        assert_eq!(
            target
                .stage
                .instances
                .iter()
                .map(|instance| instance.style_index)
                .collect::<Vec<_>>(),
            [
                STAGE_ICON_BIT | (STAGE_ICON_BIT << 16),
                STAGE_ICON_BIT | 1 | (STAGE_ICON_BIT << 16),
                STAGE_ICON_BIT | (STAGE_ICON_BIT << 16)
            ]
        );

        let span = IconPipeline::commit_stage(&mut target, IconBucketSpan::default());
        assert_eq!((span.instances.start, span.instances.len), (0, 3));
        assert_eq!((span.fragments.start, span.fragments.len), (0, 2));
        assert_eq!((span.colors.start, span.colors.len), (0, 1));
        assert_eq!(
            target
                .instances
                .pending()
                .iter()
                .map(|instance| instance.style_index)
                .collect::<Vec<_>>(),
            [0, 1, 0]
        );
        assert_eq!(target.fragments.len(), 2);
        assert!(
            target
                .instances
                .pending()
                .iter()
                .all(|instance| (instance.style_index >> 16) == 0)
        );
    }

    #[test]
    fn icon_motion_rows_intern_only_for_dynamic_states() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        let prepare = |target: &mut IconPipelineTarget, x: f32, ids, origin| {
            pipeline
                .prepare_with_work(
                    target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(x, 4.0, 8.0, 8.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    ids,
                    origin,
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    FragmentClip::PASS,
                    None,
                )
                .expect("icon prepared");
        };
        IconPipeline::begin_frame(&mut target, [128, 64]);
        prepare(&mut target, 0.0, (0, 0), [0.0; 2]);
        prepare(&mut target, 12.0, (1, 0), [4.0, 6.0]);
        prepare(&mut target, 24.0, (1, 0), [4.0, 6.0]);
        prepare(&mut target, 36.0, (1, 0), [8.0, 6.0]);
        assert_eq!(target.motions.pending().len(), 2);
        assert_eq!(
            target
                .instances
                .pending()
                .iter()
                .map(|instance| instance.motion_index)
                .collect::<Vec<_>>(),
            [NO_ICON_MOTION, 0, 0, 1]
        );
    }

    #[test]
    fn shared_cold_icon_motions_are_not_overwritten_by_staged_rebuilds() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        let prepare = |target: &mut IconPipelineTarget, x: f32, origin| {
            pipeline
                .prepare_with_work(
                    target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(x, 4.0, 8.0, 8.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    (1, 0),
                    origin,
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    FragmentClip::PASS,
                    None,
                )
                .expect("icon prepared");
        };
        IconPipeline::begin_frame(&mut target, [128, 64]);
        prepare(&mut target, 0.0, [4.0, 6.0]);
        IconPipeline::finish_cold_build(&mut target);
        assert_eq!(target.static_motion_end, 1);

        IconPipeline::begin_stage(&mut target, [128, 64]);
        prepare(&mut target, 12.0, [4.0, 6.0]);
        prepare(&mut target, 24.0, [8.0, 6.0]);
        assert_eq!(target.stage.motions.len(), 1);
        let span = IconPipeline::commit_stage(&mut target, IconBucketSpan::default());
        assert_eq!((span.motions.start, span.motions.len), (1, 1));
        assert_eq!(target.motions.pending().len(), 2);
        assert_eq!(target.instances.pending()[1].motion_index, 0);
        assert_eq!(target.instances.pending()[2].motion_index, 1);
        assert_eq!(
            target.motions.pending()[0],
            GpuIconMotion {
                abcd: [1.0, 0.0, 0.0, 1.0],
                ef_origin: [0.0, 0.0, 4.0, 6.0],
                ids_scale: [1, 0, 1.0f32.to_bits(), 0],
            }
        );
    }

    #[test]
    fn icon_motion_pool_grows_rebinds_and_shrinks_when_idle() {
        use crate::gpu_work::{BufferEvent, GpuWorkSink};

        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        let dynamic = |target: &mut IconPipelineTarget, x: f32, origin| {
            pipeline
                .prepare_with_work(
                    target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(x, 4.0, 8.0, 8.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    (1, 0),
                    origin,
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    FragmentClip::PASS,
                    None,
                )
                .expect("dynamic icon prepared");
        };
        IconPipeline::begin_frame(&mut target, [128, 64]);
        let before = target.uniform_bind_group.clone();
        for index in 0..3 {
            dynamic(&mut target, index as f32 * 12.0, [index as f32 * 4.0, 2.0]);
        }
        let growth = GpuWorkSink::new();
        pipeline.upload(&mut target, &device, &queue, 1.0, Some(&growth));
        assert!(
            growth.buffer_events().iter().any(|event| matches!(
                event,
                BufferEvent::Replace { label, size: 192 }
                    if *label == "nana-ui.scene.icon.motions"
            )),
            "three distinct icon motions must grow the pool to four rows"
        );
        assert_ne!(target.uniform_bind_group, before);

        let before_shrink = target.uniform_bind_group.clone();
        let mut shrank = false;
        for _ in 0..SHRINK_IDLE_FRAMES {
            IconPipeline::begin_frame(&mut target, [128, 64]);
            let work = GpuWorkSink::new();
            pipeline.upload(&mut target, &device, &queue, 1.0, Some(&work));
            if work.buffer_events().iter().any(|event| {
                matches!(
                    event,
                    BufferEvent::Replace { label, size: 48 }
                        if *label == "nana-ui.scene.icon.motions"
                )
            }) {
                assert_ne!(target.uniform_bind_group, before_shrink);
                shrank = true;
                break;
            }
        }
        assert!(shrank, "idle icon motion pool must return to one row");

        IconPipeline::begin_frame(&mut target, [128, 64]);
        dynamic(&mut target, 0.0, [4.0, 6.0]);
        pipeline.upload(&mut target, &device, &queue, 1.0, None);
        assert_eq!(target.motions.pending().len(), 1);
        assert_eq!(target.instances.pending()[0].motion_index, 0);
    }

    #[test]
    fn shared_cold_fragments_are_not_overwritten_by_staged_rebuilds() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        IconPipeline::begin_frame(&mut target, [128, 64]);
        for index in 0..2 {
            pipeline
                .prepare(
                    &mut target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(index as f32 * 12.0, 4.0, 8.0, 8.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    FragmentClip::PASS,
                )
                .expect("cold icon");
        }
        assert_eq!(target.fragments.len(), 1);
        let shared = target.fragments.pending()[0];
        IconPipeline::finish_cold_build(&mut target);

        let replacement = FragmentClip {
            rect: [2.0, 2.0, 6.0, 6.0],
            ..FragmentClip::PASS
        };
        IconPipeline::begin_stage(&mut target, [128, 64]);
        pipeline
            .prepare(
                &mut target,
                &device,
                &queue,
                LogicalRect::from_xywh(24.0, 4.0, 8.0, 8.0),
                clip::IDENTITY_AFFINE,
                [0.0; 2],
                1.0,
                Icons::Close,
                nana_ui_core::PaintColor::srgb([1.0; 4]),
                1.0,
                replacement,
            )
            .expect("rebuilt staged icon");
        let span = IconPipeline::commit_stage(&mut target, IconBucketSpan::default());

        assert_eq!(span.fragments.start, 1);
        assert_eq!(span.fragments.len, 1);
        assert_eq!(
            target.fragments.pending()[0],
            shared,
            "the shared cold fragment row stays owned by the static intern table"
        );
        assert_eq!(
            target.fragments.pending()[1],
            GpuIconFragment::new(replacement.for_physical_pixels(1.0))
        );
        assert_eq!(
            target.instances.pending()[0].style_index & ICON_FIELD_MASK,
            0
        );
        assert_eq!(
            target.instances.pending()[1].style_index & ICON_FIELD_MASK,
            0
        );
        assert_eq!(
            target.instances.pending()[2].style_index & ICON_FIELD_MASK,
            1
        );
    }

    #[test]
    fn growing_the_clip_table_rebinds_and_paints_the_new_clip() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        let motion = crate::scene_paint::motion::dummy_motion_bind_group(
            &device,
            &pipeline.motion_layout,
            "nana-ui.scene.icon.test",
        );
        let draw = |pipeline: &IconPipeline,
                    target: &IconPipelineTarget,
                    device: &wgpu::Device,
                    queue: &wgpu::Queue| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("nana-ui.scene.icon.clip.test"),
                size: wgpu::Extent3d {
                    width: 64,
                    height: 64,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("nana-ui.scene.icon.clip.test.pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pipeline.draw(
                    target,
                    &mut pass,
                    0,
                    1,
                    PhysicalRect {
                        x: 0,
                        y: 0,
                        width: 64,
                        height: 64,
                    },
                    &motion,
                    None,
                );
            }
            crate::scene_paint::tests::readback_rgba(device, queue, encoder, &texture, 64, 64)
        };

        IconPipeline::begin_frame(&mut target, [64, 64]);
        pipeline
            .prepare(
                &mut target,
                &device,
                &queue,
                LogicalRect::from_xywh(16.0, 16.0, 32.0, 32.0),
                clip::IDENTITY_AFFINE,
                [0.0; 2],
                1.0,
                Icons::Close,
                nana_ui_core::PaintColor::srgb([1.0; 4]),
                1.0,
                FragmentClip::PASS,
            )
            .expect("first icon");
        pipeline.upload(&mut target, &device, &queue, 2.0, None);
        let unclipped = draw(&pipeline, &target, &device, &queue);
        assert!(
            unclipped
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] > 0),
            "the baseline icon must paint"
        );

        IconPipeline::begin_frame(&mut target, [64, 64]);
        for index in 0..5 {
            let clip = FragmentClip {
                rect: if index == 0 {
                    [0.0, 0.0, 1.0, 1.0]
                } else {
                    [index as f32 * 6.0, 0.0, 4.0, 4.0]
                },
                ..FragmentClip::PASS
            };
            pipeline
                .prepare(
                    &mut target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(4.0 + index as f32 * 10.0, 16.0, 16.0, 16.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    clip,
                )
                .expect("clipped icon");
        }
        pipeline.upload(&mut target, &device, &queue, 2.0, None);
        assert_eq!(target.fragments.len(), 5);
        assert_eq!(target.fragments.capacity(), 8);
        let clipped = draw(&pipeline, &target, &device, &queue);
        assert!(
            clipped
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[..3].iter().all(|&channel| channel == 0)),
            "a grown clip buffer must rebind before drawing its first new clip row"
        );
    }

    #[test]
    fn a_staged_repack_updates_instances_already_emitted_in_the_stage() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        IconPipeline::begin_frame(&mut target, [512, 512]);

        // Leave rows of every size unavailable so a later large icon has to
        // rebuild the sheet after three small icons are already staged.
        let rgba = vec![255u8; 100 * 100 * 4];
        assert!(pipeline.insert(
            &mut target,
            &device,
            &queue,
            AtlasKey {
                icon: usize::MAX - 1,
                px: 100,
            },
            100,
            Icons::Close,
            &rgba,
        ));

        IconPipeline::begin_stage(&mut target, [512, 512]);
        let epoch = IconPipeline::atlas_epoch(&target);
        for index in 0..3 {
            pipeline
                .prepare(
                    &mut target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(index as f32 * 5.0, 0.0, 4.0, 4.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    FragmentClip::PASS,
                )
                .expect("small staged icon");
        }
        pipeline
            .prepare(
                &mut target,
                &device,
                &queue,
                LogicalRect::from_xywh(0.0, 0.0, 80.0, 80.0),
                clip::IDENTITY_AFFINE,
                [0.0; 2],
                1.0,
                Icons::Add,
                nana_ui_core::PaintColor::srgb([1.0; 4]),
                1.0,
                FragmentClip::PASS,
            )
            .expect("the large icon repacks after the small ones");

        assert_ne!(IconPipeline::atlas_epoch(&target), epoch);
        assert_eq!(target.stage.instances.len(), 4);
        let edge = target.atlas.as_ref().expect("repacked atlas").edge;
        for slot in &target.stage.slots {
            let entry = target
                .entries
                .get(&slot.key())
                .expect("staged key survives the repack");
            let expected = UvRect::of(entry, edge).bounds();
            assert_eq!(
                target.stage.instances[slot.first_instance as usize].uv_bounds, expected,
                "a repack must update every staged instance, not only committed slots"
            );
        }
    }

    fn limit_instance(style_index: u32) -> IconInstance {
        IconInstance {
            corners: [[0.0; 2]; 4],
            uv_bounds: [0.0; 4],
            style_index,
            motion_index: NO_ICON_MOTION,
        }
    }

    #[test]
    fn staged_icon_fragments_never_outgrow_the_shared_table() {
        let (device, _queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        let limit = ICON_TABLE_LIMIT as usize;

        IconPipeline::begin_frame(&mut target, [64; 2]);
        let cold = GpuIconFragment::new(FragmentClip::PASS.for_physical_pixels(1.0));
        target.fragments.pending_mut().push(cold);
        IconPipeline::finish_cold_build(&mut target);

        let mut committed = 0usize;
        let mut unique = 1u32;
        loop {
            IconPipeline::begin_stage(&mut target, [64; 2]);
            let mut staged = 0usize;
            while staged < 4096 {
                let fragment = GpuIconFragment::new(
                    FragmentClip {
                        rect: [unique as f32, 1.0, 2.0, 2.0],
                        ..FragmentClip::PASS
                    }
                    .for_physical_pixels(1.0),
                );
                let Some(index) = intern_icon_fragment(&mut target, fragment) else {
                    break;
                };
                let color = intern_icon_color(&mut target, [0.0; 4]).expect("one shared color");
                target
                    .stage
                    .instances
                    .push(limit_instance(index | (color << 16)));
                unique += 1;
                staged += 1;
            }
            if staged == 0 {
                break;
            }
            let span = IconPipeline::commit_stage(&mut target, IconBucketSpan::default());
            assert!(span.fragments.start + span.fragments.len <= ICON_TABLE_LIMIT);
            committed += staged;
            if committed >= limit - 1 {
                break;
            }
        }

        assert_eq!(committed, limit - 1, "the cold row shares the 15-bit table");
        assert_eq!(target.fragments.len(), limit);
        let lows: Vec<u32> = target
            .instances
            .pending()
            .iter()
            .map(|instance| instance.style_index & ICON_FIELD_MASK)
            .collect();
        assert_eq!(lows.len(), limit - 1);
        assert_eq!(lows.iter().copied().max(), Some(ICON_TABLE_LIMIT - 1));
        assert!(lows.iter().all(|&index| index < ICON_TABLE_LIMIT));

        IconPipeline::begin_stage(&mut target, [64; 2]);
        let overflow = GpuIconFragment::new(
            FragmentClip {
                rect: [unique as f32, 1.0, 2.0, 2.0],
                ..FragmentClip::PASS
            }
            .for_physical_pixels(1.0),
        );
        assert_eq!(intern_icon_fragment(&mut target, overflow), None);
        assert!(target.stage.fragments.is_empty());
    }

    #[test]
    fn staged_icon_colors_never_outgrow_the_shared_table() {
        let (device, _queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        let limit = ICON_TABLE_LIMIT as usize;

        IconPipeline::begin_frame(&mut target, [64; 2]);
        target.colors.pending_mut().push([0.0; 4]);
        IconPipeline::finish_cold_build(&mut target);

        let mut committed = 0usize;
        let mut unique = 1u32;
        loop {
            IconPipeline::begin_stage(&mut target, [64; 2]);
            let mut staged = 0usize;
            while staged < 4096 {
                let Some(color) = intern_icon_color(&mut target, [unique as f32, 0.0, 0.0, 1.0])
                else {
                    break;
                };
                let fragment = intern_icon_fragment(
                    &mut target,
                    GpuIconFragment::new(FragmentClip::PASS.for_physical_pixels(1.0)),
                )
                .expect("one shared fragment");
                target
                    .stage
                    .instances
                    .push(limit_instance(fragment | (color << 16)));
                unique += 1;
                staged += 1;
            }
            if staged == 0 {
                break;
            }
            let span = IconPipeline::commit_stage(&mut target, IconBucketSpan::default());
            assert!(span.colors.start + span.colors.len <= ICON_TABLE_LIMIT);
            committed += staged;
            if committed >= limit - 1 {
                break;
            }
        }

        assert_eq!(committed, limit - 1, "the cold row shares the 15-bit table");
        assert_eq!(target.colors.len(), limit);
        let highs: Vec<u32> = target
            .instances
            .pending()
            .iter()
            .map(|instance| (instance.style_index >> 16) & ICON_FIELD_MASK)
            .collect();
        assert_eq!(highs.len(), limit - 1);
        assert_eq!(highs.iter().copied().max(), Some(ICON_TABLE_LIMIT - 1));
        assert!(highs.iter().all(|&index| index < ICON_TABLE_LIMIT));

        IconPipeline::begin_stage(&mut target, [64; 2]);
        assert_eq!(
            intern_icon_color(&mut target, [unique as f32, 0.0, 0.0, 1.0]),
            None
        );
        assert!(target.stage.colors.is_empty());
    }

    #[test]
    fn staged_icons_read_stage_slots_and_batch_one_draw() {
        use crate::scene_paint::batching::{Batching, push_icon_run};
        use crate::scene_paint::core::DrawCommand;

        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        IconPipeline::begin_frame(&mut target, [128, 64]);
        IconPipeline::begin_stage(&mut target, [128, 64]);
        for index in 0..3 {
            pipeline
                .prepare(
                    &mut target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(index as f32 * 8.0, 4.0, 4.0, 4.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    FragmentClip::PASS,
                )
                .expect("staged icon");
        }
        assert!(IconPipeline::slots_are_contiguous_instances(&target, 0, 3));
        assert!(IconPipeline::can_extend_run(&target, 0, 2, 2));

        let scissor = PhysicalRect {
            x: 0,
            y: 0,
            width: 128,
            height: 64,
        };
        let mut commands = Vec::new();
        let mut batching = Batching::default();
        for index in 0..3 {
            push_icon_run(
                &mut commands,
                &mut batching,
                &target,
                index,
                1,
                scissor,
                PhysicalRect {
                    x: index as u32 * 8,
                    y: 4,
                    width: 4,
                    height: 4,
                },
            );
        }
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            commands[0],
            DrawCommand::Icon {
                first: 0,
                count: 3,
                ..
            }
        ));
    }

    /// The slots a frame's icons are drawn from are sized by its busiest
    /// frame; a target that stops drawing gives that room back with the
    /// instance buffer.
    #[test]
    fn an_idle_target_gives_back_the_room_of_its_frame_slots() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        IconPipeline::begin_frame(&mut target, [640, 64]);
        for index in 0..100 {
            pipeline
                .prepare(
                    &mut target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(index as f32 * 5.0, 4.0, 4.0, 4.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    1.0,
                    Icons::Close,
                    nana_ui_core::PaintColor::srgb([0.2, 0.4, 0.8, 1.0]),
                    1.0,
                    FragmentClip::PASS,
                )
                .expect("icon should be prepared");
        }
        pipeline.upload(&mut target, &device, &queue, 2.0, None);
        assert!(target.frame_slots.capacity() >= 100);
        for _ in 1..SHRINK_IDLE_FRAMES {
            IconPipeline::begin_frame(&mut target, [640, 64]);
            pipeline.upload(&mut target, &device, &queue, 2.0, None);
            assert!(target.frame_slots.capacity() >= 100);
        }
        IconPipeline::begin_frame(&mut target, [640, 64]);
        pipeline.upload(&mut target, &device, &queue, 2.0, None);
        assert!(target.frame_slots.capacity() <= INITIAL_INSTANCES);
    }

    /// Every glyph shares one sheet now, so capacity is area rather than an
    /// entry count. When the sheet fills, the glyphs this frame already
    /// emitted instances for must survive and the idle ones must go — the
    /// repack is the eviction policy.
    #[test]
    fn a_full_sheet_keeps_this_frames_glyphs_and_drops_the_idle_ones() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        const PX: u32 = 64;
        let rgba = vec![255u8; (PX * PX * 4) as usize];
        let glyph = Icons::Close;
        let key = |icon: usize| AtlasKey { icon, px: PX };

        IconPipeline::begin_frame(&mut target, [64; 2]);
        for icon in 0..3 {
            assert!(pipeline.insert(&mut target, &device, &queue, key(icon), PX, glyph, &rgba));
            target.frame_keys.insert(key(icon));
        }
        // Then fill the sheet with glyphs nothing is using this frame.
        let mut idle = 100usize;
        let mut before = target.entries.len();
        loop {
            assert!(pipeline.insert(&mut target, &device, &queue, key(idle), PX, glyph, &rgba));
            idle += 1;
            if target.entries.len() < before {
                break;
            }
            before = target.entries.len();
            assert!(
                idle < 400,
                "a {ATLAS_START_PX}² sheet of 66px cells must fill first"
            );
        }
        assert_eq!(
            target.atlas.as_ref().unwrap().edge,
            ATLAS_START_PX,
            "a working set this small must be repacked into the same sheet, not a bigger one"
        );
        for icon in 0..3 {
            assert!(
                target.entries.contains_key(&key(icon)),
                "glyph {icon} is in use this frame and must survive the repack"
            );
        }
        assert_eq!(
            target.entries.len(),
            4,
            "a repack keeps this frame's glyphs plus the one that triggered it"
        );
    }

    /// The other half: when one frame's own glyphs do not fit, the sheet grows
    /// instead of dropping a glyph that still has to paint.
    #[test]
    fn a_frame_larger_than_the_sheet_grows_it_instead_of_dropping_glyphs() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        const PX: u32 = 128;
        let rgba = vec![255u8; (PX * PX * 4) as usize];
        let glyph = Icons::Close;
        let key = |icon: usize| AtlasKey { icon, px: PX };

        IconPipeline::begin_frame(&mut target, [64; 2]);
        for icon in 0..16 {
            assert!(
                pipeline.insert(&mut target, &device, &queue, key(icon), PX, glyph, &rgba),
                "glyph {icon} must find room"
            );
            target.frame_keys.insert(key(icon));
        }
        assert!(
            target.atlas.as_ref().unwrap().edge > ATLAS_START_PX,
            "16 cells of {PX}px cannot fit {ATLAS_START_PX}², so the sheet must grow"
        );
        for icon in 0..16 {
            assert!(
                target.entries.contains_key(&key(icon)),
                "glyph {icon} must still be placed after the growth"
            );
        }
    }

    #[test]
    fn symmetric_icons_are_centered_in_the_atlas() {
        let px = 48;
        for icon in [Icons::Add, Icons::Settings, Icons::Close] {
            let rgba = rasterize_icon(icon, px).expect("icon");
            let (min_x, min_y, max_x, max_y) = ink_bbox(&rgba, px);
            let cx = (min_x + max_x) as f32 / 2.0;
            let cy = (min_y + max_y) as f32 / 2.0;
            let mid = (px - 1) as f32 / 2.0;
            assert!(
                (cx - mid).abs() < 1.5,
                "{icon:?} horizontal center {cx} vs {mid}"
            );
            assert!(
                (cy - mid).abs() < 1.5,
                "{icon:?} vertical center {cy} vs {mid}"
            );
        }
    }

    #[test]
    fn oversized_and_idle_icon_sheets_shrink_back_down() {
        let (device, queue) = crate::scene_paint::tests::test_device();
        let pipeline = IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let mut target = pipeline.new_target(&device);
        const PX: u32 = 128;
        let rgba = vec![255u8; (PX * PX * 4) as usize];
        let glyph = Icons::Close;
        let key = |icon: usize| AtlasKey { icon, px: PX };

        IconPipeline::begin_frame(&mut target, [64; 2]);
        for icon in 0..16 {
            assert!(pipeline.insert(&mut target, &device, &queue, key(icon), PX, glyph, &rgba));
            target.frame_keys.insert(key(icon));
        }
        let peak_edge = target.atlas.as_ref().unwrap().edge;
        assert!(
            peak_edge >= 1024,
            "peak edge should grow to >= 1024, got {peak_edge}"
        );

        // Sustained small working set (1 small icon) shrinks back to ATLAS_START_PX.
        for _ in 0..SHRINK_IDLE_FRAMES {
            IconPipeline::begin_frame(&mut target, [64; 2]);
            pipeline
                .prepare(
                    &mut target,
                    &device,
                    &queue,
                    LogicalRect::from_xywh(0.0, 0.0, 16.0, 16.0),
                    clip::IDENTITY_AFFINE,
                    [0.0; 2],
                    1.0,
                    Icons::Search,
                    nana_ui_core::PaintColor::srgb([1.0; 4]),
                    1.0,
                    FragmentClip::PASS,
                )
                .expect("prepare single icon");
            pipeline.upload(&mut target, &device, &queue, 2.0, None);
        }
        assert_eq!(
            target.atlas.as_ref().unwrap().edge,
            ATLAS_START_PX,
            "icon atlas must shrink from {peak_edge} back to {ATLAS_START_PX}"
        );

        // Sustained zero-icon frames release the atlas completely.
        for _ in 0..SHRINK_IDLE_FRAMES {
            IconPipeline::begin_frame(&mut target, [64; 2]);
            pipeline.upload(&mut target, &device, &queue, 2.0, None);
        }
        assert!(
            target.atlas.is_none(),
            "idle icon pipeline must drop its GPU sheet after SHRINK_IDLE_FRAMES"
        );
    }
}

pub(super) struct IconPipelineTarget {
    uniform_bind_group: wgpu::BindGroup,
    uniforms: ShadowUniform<{ std::mem::size_of::<Uniforms>() }>,
    instances: RetainedBuffer<IconInstance>,
    fragments: RetainedBuffer<GpuIconFragment>,
    colors: RetainedBuffer<[f32; 4]>,
    motions: RetainedBuffer<GpuIconMotion>,
    physical_size: [u32; 2],
    frame_slots: Vec<FrameSlot>,
    instance_arena: SpanArena,
    fragment_arena: SpanArena,
    color_arena: SpanArena,
    motion_arena: SpanArena,
    slot_arena: SpanArena,
    fragment_intern: HashMap<IconFragmentKey, u32>,
    color_intern: HashMap<IconColorKey, u32>,
    motion_intern: HashMap<IconMotionKey, u32>,
    static_fragment_end: u32,
    static_color_end: u32,
    static_motion_end: u32,
    atlas_epoch: u64,
    stage: IconStage,
    atlas: Option<Atlas>,
    entries: HashMap<AtlasKey, AtlasEntry>,
    frame_keys: HashSet<AtlasKey>,
    exhausted: bool,
    atlas_shrink: IdleDecay,
}

impl IconPipelineTarget {
    fn push_instance(&mut self, instance: IconInstance) {
        if self.stage.active {
            self.stage.instances.push(instance);
        } else {
            self.instances.push(instance);
        }
    }

    fn push_slot(&mut self, slot: FrameSlot) -> usize {
        if self.stage.active {
            let idx = self.stage.slots.len();
            self.stage.slots.push(slot);
            idx
        } else {
            let idx = self.frame_slots.len();
            self.frame_slots.push(slot);
            idx
        }
    }
}

impl IconPipeline {
    /// Atlas count and bytes across every render target that has drawn an icon.
    pub(super) fn atlas_counters_across<'a>(
        targets: impl Iterator<Item = &'a IconPipelineTarget>,
    ) -> (u64, u64) {
        targets
            .filter_map(|target| target.atlas.as_ref())
            .fold((0, 0), |(count, bytes), atlas| {
                (
                    count + 1,
                    bytes + u64::from(atlas.edge) * u64::from(atlas.edge) * 4,
                )
            })
    }
}
