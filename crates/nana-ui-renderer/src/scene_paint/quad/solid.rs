//! Solid SDF quad instances, shadow geometry, and base pipeline builder.

use super::paint_pack::{GpuQuadPaint, PaintInternKey, QuadPaintData, push_gpu_paint};
use super::*;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(in crate::scene_paint) struct GpuQuadFragment {
    pub(super) rect: [f32; 4],
    pub(super) inv_abcd: [f32; 4],
    pub(super) inv_ef_radius: [f32; 4],
    pub(super) border_color: [f32; 4],
    pub(super) border_widths: [f32; 4],
    pub(super) shadow_color: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuQuadFragment>() == 96);
pub(super) type QuadFragmentKey = [u32; 24];

impl GpuQuadFragment {
    pub(super) fn new(
        clip: FragmentClip,
        border_color: [f32; 4],
        border_widths: [f32; 4],
        shadow_color: [f32; 4],
    ) -> Self {
        Self {
            rect: clip.rect,
            inv_abcd: clip.inv_abcd,
            inv_ef_radius: [clip.inv_ef[0], clip.inv_ef[1], clip.corner_radius, 0.0],
            border_color,
            border_widths,
            shadow_color,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(in crate::scene_paint) struct SolidInstance {
    pub(super) color: [f32; 4],
    pub(super) position: [f32; 2],
    pub(super) size: [f32; 2],
    pub(super) border_radius: [f32; 4],
    pub(super) shadow_offset: [f32; 2],
    pub(super) shadow_blur_radius: f32,
    /// Outline width plus the spread, negated for an inset shadow.
    pub(super) shadow_spread_radius: f32,
    /// Scene-space pivot of the GPU transform overlay.
    pub(super) motion_origin: [f32; 2],
    /// Pixel snap and transform id in `[0]` (with inset shadow bit in the high
    /// half), and the `QuadPaintData` slot index in `[1]` (`0` = plain quad).
    pub(super) snap_paint: [u32; 2],
    pub(super) affine_abcd: [f32; 4],
    pub(super) affine_ef: [f32; 4],
    pub(super) fragment_index: u32,
}

const _: () = assert!(std::mem::size_of::<SolidInstance>() == 116);

pub(super) fn collect_shadows(
    primary: Option<ComponentElevation>,
    surface: &QuadSurfacePaint,
) -> Vec<ComponentElevation> {
    let mut shadows = Vec::new();
    if let Some(shadow) = primary {
        shadows.push(shadow);
    }
    shadows.extend(surface.extra_shadows.iter().copied());
    shadows.truncate(nana_ui_core::MAX_BOX_SHADOWS);
    shadows
}

/// A blurred outer shadow thinner than its blur never reaches full strength:
/// a Gaussian over a strip `t` wide peaks at `erf(t / (√2·blur))`, as the
/// Path shadow fades it.
pub(super) fn shadow_peak(size: [f32; 2], shadow: &ComponentElevation) -> f32 {
    if shadow.inset || shadow.blur_radius <= 0.0 {
        return 1.0;
    }
    let t = (size[0].min(size[1]) + shadow.spread_radius * 2.0).max(0.0);
    let x = t / (std::f32::consts::SQRT_2 * shadow.blur_radius);
    // erf(x) for x >= 0, to 5e-4 (Abramowitz and Stegun 7.1.27).
    1.0 - (1.0 + x * (0.278_393 + x * (0.230_389 + x * (0.000_972 + x * 0.078_108)))).powi(-4)
}

pub(super) fn shadow_only_paint(inset: bool, solid: bool) -> QuadPaintData {
    let mut paint = QuadPaintData::default();
    if solid {
        paint.flags |= PAINT_SHADOW_SOLID;
    }
    if inset {
        paint.flags |= PAINT_SHADOW_INSET;
    }
    paint
}

pub(super) fn apply_presentation_masks(
    paint: &mut QuadPaintData,
    masks: &[nana_ui_core::PresentationMaskSample],
) {
    if masks.is_empty() {
        return;
    }
    paint.flags |= PAINT_PRESENTATION_MASK;
    for (i, sample) in masks.iter().take(2).enumerate() {
        let params = [
            sample.progress,
            f32::from(sample.mask.space == nana_ui_core::PresentationMaskSpace::Target),
            0.0,
            0.0,
        ];
        let target_rect = [
            sample.target.x,
            sample.target.y,
            sample.target.width,
            sample.target.height,
        ];
        if i == 0 {
            paint.presentation0 = params;
            paint.target0 = target_rect;
        } else {
            paint.presentation1 = params;
            paint.target1 = target_rect;
        }
    }
}

pub(super) fn intern_paint(
    pending_paint: &mut Vec<GpuQuadPaint>,
    pending_stops: &mut Vec<f32>,
    pending_rows: &mut Vec<[f32; 4]>,
    paint_intern: &mut HashMap<PaintInternKey, u32>,
    paint: QuadPaintData,
) -> u32 {
    if pending_paint.is_empty() {
        pending_paint.push(GpuQuadPaint::zeroed());
    }
    match paint_intern.entry(bytemuck::cast(paint)) {
        std::collections::hash_map::Entry::Occupied(slot) => *slot.get(),
        std::collections::hash_map::Entry::Vacant(slot) => {
            let index = pending_paint.len() as u32;
            pending_paint.push(push_gpu_paint(&paint, pending_stops, pending_rows));
            *slot.insert(index)
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
pub(super) fn push_solid_instance(
    target: &mut QuadPipelineTarget,
    mut paint: QuadPaintData,
    paint_url: Option<String>,
    force_non_zero_paint: bool,
    position: [f32; 2],
    size: [f32; 2],
    background: Option<nana_ui_core::PaintColor>,
    border_colors: [Option<nana_ui_core::PaintColor>; 4],
    border_widths: [f32; 4],
    corner_radius: [f32; 4],
    shadow: Option<ComponentElevation>,
    opacity: f32,
    snap: u32,
    motion_origin: [f32; 2],
    instance_affine: [f32; 6],
    instance_persp: [f32; 2],
    fragment_clip: scene_paint::clip::FragmentClip,
) {
    let border_top = pack_color(border_colors[0], opacity);
    let border_right = pack_color(border_colors[1], opacity);
    let border_bottom = pack_color(border_colors[2], opacity);
    let border_left = pack_color(border_colors[3], opacity);
    let uniform_border_color = bytemuck::bytes_of(&border_right) == bytemuck::bytes_of(&border_top)
        && bytemuck::bytes_of(&border_bottom) == bytemuck::bytes_of(&border_top)
        && bytemuck::bytes_of(&border_left) == bytemuck::bytes_of(&border_top);
    paint.border_color_right = border_right;
    paint.border_color_bottom = border_bottom;
    paint.border_color_left = border_left;
    paint.clip_motion_id = fragment_clip.motion_id;
    paint._pad_tail1 = snap >> 16;
    let is_plain = !force_non_zero_paint
        && uniform_border_color
        && paint.flags == 0
        && paint.outline_width == 0.0
        && paint.border_styles == 0
        && paint.clip_motion_id == 0
        && paint._pad_tail1 == 0;
    let paint_index = if is_plain {
        0
    } else {
        target.intern_paint_slot(paint)
    };
    let shadow_color = if let Some(shadow) = shadow {
        pack_color(Some(shadow.color), shadow_peak(size, &shadow) * opacity)
    } else {
        [0.0; 4]
    };
    let fragment_index = target.intern_fragment_slot(GpuQuadFragment::new(
        fragment_clip,
        border_top,
        border_widths,
        shadow_color,
    ));
    target.push_instance_row(
        paint_url,
        SolidInstance {
            color: pack_color(background, opacity),
            position,
            size,
            border_radius: corner_radius,
            shadow_offset: [
                shadow.map(|shadow| shadow.offset_x).unwrap_or(0.0),
                shadow.map(|shadow| shadow.offset_y).unwrap_or(0.0),
            ],
            shadow_blur_radius: shadow.map(|shadow| shadow.blur_radius).unwrap_or(0.0),
            // An inset spread shrinks the shape instead of growing it.
            shadow_spread_radius: shadow.map_or(0.0, |shadow| {
                match paint.flags & PAINT_SHADOW_INSET {
                    0 => shadow.spread_radius,
                    _ => -shadow.spread_radius,
                }
            }) + paint.outline_width.max(0.0),
            motion_origin,
            snap_paint: [
                (snap & 0xffff)
                    | ((target.bounds_motion_id & 0x7fff) << 16)
                    | (u32::from((paint.flags & PAINT_SHADOW_INSET) != 0) << 31),
                paint_index,
            ],
            affine_abcd: [
                instance_affine[0],
                instance_affine[1],
                instance_affine[2],
                instance_affine[3],
            ],
            affine_ef: [
                instance_affine[4],
                instance_affine[5],
                instance_persp[0],
                instance_persp[1],
            ],
            fragment_index,
        },
    );
}

/// One slot's colour in the instance ABI: linear scRGB, straight alpha times
/// `opacity`, converted from the space it was authored in. No colour is clear.
pub(super) fn pack_color(color: Option<nana_ui_core::PaintColor>, opacity: f32) -> [f32; 4] {
    color.map_or([0.0; 4], |color| {
        let [r, g, b, a] = pack_paint_color(color);
        [r, g, b, a * opacity]
    })
}

pub(super) fn pack_border_styles(codes: [u8; 4]) -> u32 {
    (u32::from(codes[0]) & 3)
        | ((u32::from(codes[1]) & 3) << 2)
        | ((u32::from(codes[2]) & 3) << 4)
        | ((u32::from(codes[3]) & 3) << 6)
}

/// The quad's four border widths and colours. Per-side widths come with
/// per-side colours, each falling back to the quad's colour; without them,
/// every side strokes `border_width` in the quad's colour.
pub(super) fn resolved_instance_border(
    border_color: Option<nana_ui_core::PaintColor>,
    border_width: f32,
    surface: &QuadSurfacePaint,
) -> ([f32; 4], [Option<nana_ui_core::PaintColor>; 4]) {
    if surface
        .border_widths
        .iter()
        .copied()
        .any(|width| width > 0.0)
    {
        (
            surface.border_widths,
            surface.border_colors.map(|side| side.or(border_color)),
        )
    } else {
        ([border_width.max(0.0); 4], [border_color; 4])
    }
}

pub(super) fn try_cached_solid_pipeline(
    policy: Option<&nana_gpu::GpuDeviceState>,
    device: &wgpu::Device,
    program: &scene_paint::wgsl::Program,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    material: u64,
) -> Result<wgpu::RenderPipeline, scene_paint::validate::ScenePaintError> {
    program.try_cached_pipeline(
        policy,
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x7175_6164_736f_6c69,
            layout: quad_layout_key(),
            material,
            primitive: 0,
            blend: 1,
            depth: 0,
            vertex_layout: std::mem::size_of::<SolidInstance>() as u64,
        },
        device,
        "solid_vs_main",
        "solid_fs_main",
        &[],
        |vertex, vs_ep, fragment, fs_ep, _| {
            solid_pipeline_from(device, vertex, vs_ep, fragment, fs_ep, layout, format)
        },
    )
}

#[cfg(feature = "runtime-wgsl")]
pub(super) fn try_solid_pipeline(
    device: &wgpu::Device,
    program: &scene_paint::wgsl::Program,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> Result<wgpu::RenderPipeline, scene_paint::validate::ScenePaintError> {
    program.try_pipeline(
        device,
        "solid_vs_main",
        "solid_fs_main",
        &[],
        |vertex, vs_ep, fragment, fs_ep, _| {
            solid_pipeline_from(device, vertex, vs_ep, fragment, fs_ep, layout, format)
        },
    )
}

/// One [`SolidInstance`], as the solid vertex stage reads it.
pub(super) const SOLID_ATTRIBUTES: [wgpu::VertexAttribute; 11] = wgpu::vertex_attr_array!(
    0 => Float32x4,
    1 => Float32x2,
    2 => Float32x2,
    3 => Float32x4,
    4 => Float32x2,
    5 => Float32x2,
    6 => Float32x2,
    7 => Uint32x2,
    8 => Float32x4,
    9 => Float32x4,
    10 => Uint32,
);

/// [`solid_pipeline`] with its vertex and fragment stages in modules of their
/// own, as precompiled stages come.
#[allow(clippy::too_many_arguments)]
pub(super) fn solid_pipeline_from(
    device: &wgpu::Device,
    vertex: &wgpu::ShaderModule,
    vertex_entry: &str,
    fragment: &wgpu::ShaderModule,
    fragment_entry: &str,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nana-ui.scene.quad.solid.pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some(vertex_entry),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<SolidInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &SOLID_ATTRIBUTES,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: fragment,
            entry_point: Some(fragment_entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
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
