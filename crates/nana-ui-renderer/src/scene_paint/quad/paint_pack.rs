//! Rich quad paint packing (`QuadPaintData`), gradient stops, layers, and URL bind groups.

use super::*;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(in crate::scene_paint) struct QuadPaintData {
    pub(super) flags: u32,
    pub(super) grad_angle: f32,
    pub(super) grad_stop_count: u32,
    pub(super) mask_stop_count: u32,
    pub(super) mask_angle: f32,
    pub(super) polygon_count: u32,
    pub(super) url_tex_index: u32,
    pub(super) url_fit: u32,
    pub(super) filter_b: f32,
    pub(super) filter_s: f32,
    pub(super) filter_c: f32,
    pub(super) filter_hue: f32,
    pub(super) grad_stops0: [f32; 4],
    pub(super) grad_stops1: [f32; 4],
    pub(super) grad_stops2: [f32; 4],
    pub(super) grad_stops3: [f32; 4],
    pub(super) grad_pos: [f32; 4],
    pub(super) grad_pos2: [f32; 4],
    // The mask stops' alpha, which is all a gradient mask reads.
    pub(super) mask_alpha: [f32; 4],
    pub(super) mask_alpha2: [f32; 4],
    pub(super) mask_pos: [f32; 4],
    pub(super) poly0: [f32; 4],
    pub(super) poly1: [f32; 4],
    pub(super) poly2: [f32; 4],
    pub(super) poly3: [f32; 4],
    pub(super) grad_stops4: [f32; 4],
    pub(super) grad_stops5: [f32; 4],
    pub(super) grad_stops6: [f32; 4],
    pub(super) grad_stops7: [f32; 4],
    pub(super) mask_pos2: [f32; 4],
    pub(super) grad_center_x: f32,
    pub(super) grad_center_y: f32,
    pub(super) grad_radial_shape: u32,
    pub(super) clip_motion_id: u32,
    pub(super) mask_center_x: f32,
    pub(super) mask_center_y: f32,
    pub(super) mask_radial_shape: u32,
    pub(super) _pad_tail1: u32,
    pub(super) url_dest: [f32; 4],
    pub(super) outline_width: f32,
    pub(super) border_styles: u32,
    pub(super) filter_invert: f32,
    pub(super) filter_opacity: f32,
    pub(super) outline_color: [f32; 4],
    pub(super) border_color_right: [f32; 4],
    pub(super) border_color_bottom: [f32; 4],
    pub(super) border_color_left: [f32; 4],
    pub(super) presentation0: [f32; 4],
    pub(super) presentation1: [f32; 4],
    pub(super) target0: [f32; 4],
    pub(super) target1: [f32; 4],
    pub(super) url_src_uv: [f32; 4],
}

pub(super) type PaintInternKey = [u32; 136];
const _: () = assert!(std::mem::size_of::<QuadPaintData>() == 544);
const _: () = assert!(std::mem::align_of::<QuadPaintData>() == 4);
const _: () =
    assert!(std::mem::size_of::<PaintInternKey>() == std::mem::size_of::<QuadPaintData>());

/// The retained GPU row. Stop arrays live in the shared `quad_paint_stops`
/// table, five `f32`s per gradient stop (`offset, rgba`) and two per mask
/// stop (`offset, alpha`). The two start words index that table.
/// `polygon_count` packs the vertex count in its low four bits and, for
/// polygon clips, the first `quad_paint_rows` row in the high bits.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(in crate::scene_paint) struct GpuQuadPaint {
    pub(super) flags: u32,
    pub(super) grad_angle: f32,
    pub(super) grad_stop_count: u32,
    pub(super) mask_stop_count: u32,
    pub(super) mask_angle: f32,
    pub(super) polygon_count: u32,
    pub(super) url_tex_index: u32,
    pub(super) url_fit: u32,
    pub(super) filter_b: f32,
    pub(super) filter_s: f32,
    pub(super) filter_c: f32,
    pub(super) filter_hue: f32,
    /// Low 31 bits index the stop pool; bit 31 stores the radial-shape flag.
    pub(super) grad_stop_start: u32,
    /// Low 31 bits index the stop pool; bit 31 stores the radial-shape flag.
    pub(super) mask_stop_start: u32,
    pub(super) grad_center_x: f32,
    pub(super) grad_center_y: f32,
    pub(super) clip_motion_id: u32,
    pub(super) mask_center_x: f32,
    pub(super) mask_center_y: f32,
    pub(super) _pad_tail1: u32,
    pub(super) outline_width: f32,
    pub(super) border_styles: u32,
    pub(super) filter_invert: f32,
    pub(super) filter_opacity: f32,
    pub(super) url_dest: [f32; 4],
    pub(super) outline_color: [f32; 4],
    pub(super) border_color_right: [f32; 4],
    pub(super) border_color_bottom: [f32; 4],
    pub(super) border_color_left: [f32; 4],
    pub(super) url_src_uv: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuQuadPaint>() == 192);
const _: () = assert!(std::mem::offset_of!(GpuQuadPaint, grad_stop_start) == 48);
const _: () = assert!(std::mem::offset_of!(GpuQuadPaint, grad_center_x) == 56);
const _: () = assert!(std::mem::offset_of!(GpuQuadPaint, outline_width) == 80);
const _: () = assert!(std::mem::offset_of!(GpuQuadPaint, url_dest) == 96);
const _: () = assert!(std::mem::offset_of!(GpuQuadPaint, outline_color) == 112);
const _: () = assert!(std::mem::offset_of!(GpuQuadPaint, url_src_uv) == 176);

/// Append this paint's variable stop data and return its fixed GPU row.
pub(super) fn push_gpu_paint(
    paint: &QuadPaintData,
    stops: &mut Vec<f32>,
    rows: &mut Vec<[f32; 4]>,
) -> GpuQuadPaint {
    let grad_colors = [
        paint.grad_stops0,
        paint.grad_stops1,
        paint.grad_stops2,
        paint.grad_stops3,
        paint.grad_stops4,
        paint.grad_stops5,
        paint.grad_stops6,
        paint.grad_stops7,
    ];
    let grad_positions = [
        paint.grad_pos[0],
        paint.grad_pos[1],
        paint.grad_pos[2],
        paint.grad_pos[3],
        paint.grad_pos2[0],
        paint.grad_pos2[1],
        paint.grad_pos2[2],
        paint.grad_pos2[3],
    ];
    let grad_count = (paint.grad_stop_count as usize).min(8);
    let grad_stop_start = u32::try_from(stops.len()).expect("quad stop pool fits u32")
        | if paint.grad_radial_shape != 0 {
            1 << 31
        } else {
            0
        };
    for index in 0..grad_count {
        stops.push(grad_positions[index]);
        stops.extend_from_slice(&grad_colors[index]);
    }

    let mask_alpha = [
        paint.mask_alpha[0],
        paint.mask_alpha[1],
        paint.mask_alpha[2],
        paint.mask_alpha[3],
        paint.mask_alpha2[0],
        paint.mask_alpha2[1],
        paint.mask_alpha2[2],
        paint.mask_alpha2[3],
    ];
    let mask_positions = [
        paint.mask_pos[0],
        paint.mask_pos[1],
        paint.mask_pos[2],
        paint.mask_pos[3],
        paint.mask_pos2[0],
        paint.mask_pos2[1],
        paint.mask_pos2[2],
        paint.mask_pos2[3],
    ];
    let mask_count = (paint.mask_stop_count as usize).min(8);
    let mask_stop_start = u32::try_from(stops.len()).expect("quad stop pool fits u32")
        | if paint.mask_radial_shape != 0 {
            1 << 31
        } else {
            0
        };
    for index in 0..mask_count {
        stops.push(mask_positions[index]);
        stops.push(mask_alpha[index]);
    }
    let polygon_count = paint.polygon_count.min(8);
    let polygon_start = rows.len() as u32;
    if polygon_count >= 3 {
        debug_assert!(polygon_start <= (u32::MAX >> 4));
        rows.extend_from_slice(&[paint.poly0, paint.poly1, paint.poly2, paint.poly3]);
    }
    let url_tex_index = if paint.flags & PAINT_PRESENTATION_MASK != 0 {
        let presentation_start = rows.len() as u32;
        debug_assert!(presentation_start < (1 << 29));
        rows.extend_from_slice(&[
            paint.presentation0,
            paint.presentation1,
            paint.target0,
            paint.target1,
        ]);
        (paint.url_tex_index & 3) | 4 | (presentation_start << 3)
    } else {
        paint.url_tex_index
    };

    GpuQuadPaint {
        flags: paint.flags,
        grad_angle: paint.grad_angle,
        grad_stop_count: paint.grad_stop_count,
        mask_stop_count: paint.mask_stop_count,
        mask_angle: paint.mask_angle,
        polygon_count: if polygon_count >= 3 {
            (polygon_start << 4) | polygon_count
        } else {
            polygon_count
        },
        url_tex_index,
        url_fit: paint.url_fit,
        filter_b: paint.filter_b,
        filter_s: paint.filter_s,
        filter_c: paint.filter_c,
        filter_hue: paint.filter_hue,
        grad_stop_start,
        mask_stop_start,
        grad_center_x: paint.grad_center_x,
        grad_center_y: paint.grad_center_y,
        clip_motion_id: paint.clip_motion_id,
        mask_center_x: paint.mask_center_x,
        mask_center_y: paint.mask_center_y,
        _pad_tail1: paint._pad_tail1,
        outline_width: paint.outline_width,
        border_styles: paint.border_styles,
        filter_invert: paint.filter_invert,
        filter_opacity: paint.filter_opacity,
        url_dest: paint.url_dest,
        outline_color: paint.outline_color,
        border_color_right: paint.border_color_right,
        border_color_bottom: paint.border_color_bottom,
        border_color_left: paint.border_color_left,
        url_src_uv: paint.url_src_uv,
    }
}

impl QuadPipeline {
    pub(super) fn rebuild_url_bind_groups(
        &self,
        target: &mut QuadPipelineTarget,
        device: &wgpu::Device,
        url_cache: &UrlTextureCache,
    ) {
        // Every image bind group names the paint buffer, so none outlives it.
        let paint = target.binding_generation;
        if target.bound_paint != paint {
            target.bound_paint = paint;
            target.fallback_bind_group = None;
            target.url_bind_groups.clear();
        }
        if target.fallback_bind_group.is_none() {
            target.fallback_bind_group =
                Some(self.create_url_bind_group(target, device, url_cache, None));
        }
        for url in target.pending_urls.iter().flatten() {
            if target.url_bind_groups.contains_key(url.as_str()) {
                continue;
            }
            let bind_group =
                self.create_url_bind_group(target, device, url_cache, Some(url.as_str()));
            target.url_bind_groups.insert(url.clone(), bind_group);
        }
    }

    pub(super) fn create_url_bind_group(
        &self,
        target: &QuadPipelineTarget,
        device: &wgpu::Device,
        url_cache: &UrlTextureCache,
        url: Option<&str>,
    ) -> wgpu::BindGroup {
        let url_view = url
            .and_then(|key| url_cache.get(key))
            .and_then(|cached| cached.as_ref())
            .map(|cached| &cached.view)
            .unwrap_or(&self.url_view);
        let sampler = if url.is_some_and(scene_paint::url_texture_cache::is_nearest_key) {
            &self.url_sampler_nearest
        } else {
            &self.url_sampler
        };
        self.create_url_bind_group_with(
            device,
            target.uniforms.buffer(),
            target.paint.buffer(),
            target.paint_stops.buffer(),
            target.paint_rows.buffer(),
            target.fragments.buffer(),
            url_view,
            sampler,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_url_bind_group_with(
        &self,
        device: &wgpu::Device,
        uniforms: &wgpu::Buffer,
        paint_buffer: &wgpu::Buffer,
        paint_stops: &wgpu::Buffer,
        paint_rows: &wgpu::Buffer,
        fragments: &wgpu::Buffer,
        url_view: &wgpu::TextureView,
        url_sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nana-ui.scene.quad.bind_group"),
            layout: &self.bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: paint_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(url_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(url_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: paint_stops.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: paint_rows.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: fragments.as_entire_binding(),
                },
            ],
        })
    }
}

/// Device px per logical px along an image's own x and y axes: the scale
/// factor times the length of each transformed axis. A perspective term is
/// left out; it only foreshortens part of the quad.
pub(super) fn image_device_scale(affine: [f32; 6], scale_factor: f32) -> [f32; 2] {
    let axis = |x: f32, y: f32| {
        let length = x.hypot(y) * scale_factor;
        if length.is_finite() && length > 0.0 {
            length
        } else {
            scale_factor
        }
    };
    [axis(affine[0], affine[1]), axis(affine[2], affine[3])]
}

pub(super) fn surface_paint_layers(surface: &QuadSurfacePaint) -> Vec<&BackgroundImage> {
    let mut layers = Vec::new();
    for layer in surface.background_layers.iter().rev() {
        layers.push(layer);
    }
    if let Some(image) = surface.background_image.as_ref() {
        layers.push(image);
    }
    let cap = if surface.content_image.is_some() {
        MAX_BACKGROUND_LAYERS.saturating_sub(1)
    } else {
        MAX_BACKGROUND_LAYERS
    };
    if layers.len() > cap {
        let skip = layers.len() - cap;
        layers.drain(..skip);
    }
    if let Some(image) = surface.content_image.as_ref() {
        layers.push(image);
    }
    layers
}

#[cfg(test)]
pub(super) fn pack_paint(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    surface: &QuadSurfacePaint,
    width: f32,
    height: f32,
) -> QuadPaintData {
    let layers = surface_paint_layers(surface);
    pack_shared(
        device,
        queue,
        cache,
        surface,
        width,
        height,
        [1.0, 1.0],
        layers.first().copied(),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn pack_layer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    surface: &QuadSurfacePaint,
    layer: &BackgroundImage,
    width: f32,
    height: f32,
    image_scale: [f32; 2],
    work: Option<&crate::gpu_work::GpuWorkSink>,
) -> (QuadPaintData, Option<String>) {
    let paint = pack_shared(
        device,
        queue,
        cache,
        surface,
        width,
        height,
        image_scale,
        Some(layer),
        work,
    );
    let paint_url = if paint.flags & PAINT_URL != 0 {
        match layer {
            BackgroundImage::Url { url, sampling, .. } => {
                Some(cache_key(url, *sampling).into_owned())
            }
            BackgroundImage::Gradient(_) => None,
        }
    } else {
        packed_mask_url(&paint, surface)
    };
    (paint, paint_url)
}

pub(super) fn packed_mask_url(paint: &QuadPaintData, surface: &QuadSurfacePaint) -> Option<String> {
    if paint.flags & PAINT_MASK_URL != 0 {
        surface
            .mask
            .as_ref()
            .and_then(|mask| mask.url_str().map(str::to_string))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn pack_shared(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    surface: &QuadSurfacePaint,
    width: f32,
    height: f32,
    image_scale: [f32; 2],
    layer: Option<&BackgroundImage>,
    work: Option<&crate::gpu_work::GpuWorkSink>,
) -> QuadPaintData {
    let mut paint = QuadPaintData::default();
    if surface.shadow_solid {
        paint.flags |= PAINT_SHADOW_SOLID;
    }
    if let Some(BackgroundImage::Gradient(grad)) = layer {
        match grad {
            CssGradient::Linear(linear) => {
                paint.flags |= PAINT_GRADIENT;
                paint.grad_angle = linear.angle_deg;
                pack_gradient_stops(&mut paint, &linear.stops);
            }
            CssGradient::Radial(radial) => {
                if let Some(center) = radial.resolved_center(width, height) {
                    paint.flags |= PAINT_GRADIENT | PAINT_RADIAL;
                    paint.grad_center_x = center[0];
                    paint.grad_center_y = center[1];
                    paint.grad_radial_shape = if radial.circle { 0 } else { 1 };
                    pack_gradient_stops(&mut paint, &radial.stops);
                }
            }
        }
    }
    if let Some(mask) = surface.mask.as_ref() {
        match mask {
            MaskImage::Gradient(CssGradient::Linear(linear)) => {
                paint.flags |= PAINT_MASK;
                paint.mask_angle = linear.angle_deg;
                pack_mask_stops(&mut paint, &linear.stops);
            }
            MaskImage::Gradient(CssGradient::Radial(radial)) => {
                if let Some(center) = radial.resolved_center(width, height) {
                    paint.flags |= PAINT_MASK | PAINT_MASK_RADIAL;
                    paint.mask_center_x = center[0];
                    paint.mask_center_y = center[1];
                    paint.mask_radial_shape = if radial.circle { 0 } else { 1 };
                    pack_mask_stops(&mut paint, &radial.stops);
                }
            }
            MaskImage::Url(_) => {}
        }
    }
    if let Some(filter) = surface.filter
        && !filter.is_identity()
    {
        paint.flags |= PAINT_FILTER;
        paint.filter_b = filter.brightness;
        paint.filter_s = filter.saturate;
        paint.filter_c = filter.contrast;
        paint.filter_hue = filter.hue_rotate_deg;
        paint.filter_invert = filter.invert;
        paint.filter_opacity = filter.opacity;
    }
    if surface.outline_width > 0.0 {
        paint.outline_width = surface.outline_width;
        paint.outline_color = surface
            .outline_color
            .map_or([0.0, 0.0, 0.0, 1.0], pack_paint_color);
    }
    paint.border_styles = pack_border_styles(surface.border_styles);
    if let Some(points) = surface.polygon_clip.as_ref()
        && points.len() >= 3
    {
        paint.flags |= PAINT_POLYGON;
        let count = points.len().min(8);
        paint.polygon_count = count as u32;
        let mut flat = [[0.0f32; 2]; 8];
        for (index, point) in points.iter().take(count).enumerate() {
            flat[index] = [point[0] / width.max(1.0), point[1] / height.max(1.0)];
        }
        let [poly0, poly1, poly2, poly3] = scene_paint::clip::pack_polygon(&flat, count as u8);
        paint.poly0 = poly0;
        paint.poly1 = poly1;
        paint.poly2 = poly2;
        paint.poly3 = poly3;
    }
    if let Some(
        src_layer @ BackgroundImage::Url {
            url,
            fit,
            size_width,
            size_height,
            position,
            repeat,
            sampling,
        },
    ) = layer
        && let Some((tex_w, tex_h)) = cache.load_image(
            device,
            queue,
            url,
            *sampling,
            Demand::Layer(LayerDemand {
                fit: *fit,
                size_width: *size_width,
                size_height: *size_height,
                position: *position,
                repeat: *repeat,
                box_size: [width, height],
                scale: image_scale,
            }),
            work,
        )
        && let Some(bits) = repeat_bits(*repeat)
    {
        paint.flags |= PAINT_URL;
        paint.url_tex_index = bits;
        paint.url_fit = match fit {
            BackgroundImageFit::Cover => 0,
            BackgroundImageFit::Contain => 1,
            BackgroundImageFit::Stretch => 2,
            BackgroundImageFit::Auto => 3,
            BackgroundImageFit::Length => 4,
            BackgroundImageFit::ScaleDown => 5,
        };
        let is_content = surface
            .content_image
            .as_ref()
            .is_some_and(|c| std::ptr::eq(c, src_layer));
        let (eff_w, eff_h) = if is_content && let Some(sr) = surface.content_src_rect {
            let tw = tex_w.max(1) as f32;
            let th = tex_h.max(1) as f32;
            let u0 = (sr.x / tw).clamp(0.0, 1.0);
            let v0 = (sr.y / th).clamp(0.0, 1.0);
            let u1 = ((sr.x + sr.width) / tw).clamp(u0, 1.0);
            let v1 = ((sr.y + sr.height) / th).clamp(v0, 1.0);
            let du = (u1 - u0).max(1.0e-6);
            let dv = (v1 - v0).max(1.0e-6);
            paint.url_src_uv = [u0, v0, du, dv];
            ((du * tw).max(1.0), (dv * th).max(1.0))
        } else {
            (tex_w as f32, tex_h as f32)
        };
        paint.url_dest = url_dest_rect(
            *fit,
            *size_width,
            *size_height,
            *position,
            *repeat,
            width,
            height,
            eff_w,
            eff_h,
        );
    }
    if paint.flags & PAINT_URL == 0
        && let Some(MaskImage::Url(url)) = surface.mask.as_ref()
        && cache.load_with_work(device, queue, url, work).is_some()
    {
        paint.flags |= PAINT_MASK | PAINT_MASK_URL;
    }
    paint
}

pub(super) fn pack_gradient_stops(paint: &mut QuadPaintData, stops: &[nana_ui_core::GradientStop]) {
    let srgb = stops_interpolate_in_srgb(stops);
    if srgb {
        paint.flags |= PAINT_GRADIENT_SRGB;
    }
    let (count, colors, positions) = pack_css_stop_arrays(stops, srgb);
    paint.grad_stop_count = count;
    paint.grad_stops0 = colors[0];
    paint.grad_stops1 = colors[1];
    paint.grad_stops2 = colors[2];
    paint.grad_stops3 = colors[3];
    paint.grad_stops4 = colors[4];
    paint.grad_stops5 = colors[5];
    paint.grad_stops6 = colors[6];
    paint.grad_stops7 = colors[7];
    paint.grad_pos = [positions[0], positions[1], positions[2], positions[3]];
    paint.grad_pos2 = [positions[4], positions[5], positions[6], positions[7]];
}

pub(super) fn pack_mask_stops(paint: &mut QuadPaintData, stops: &[nana_ui_core::GradientStop]) {
    let (count, colors, positions) = pack_css_stop_arrays(stops, false);
    let alpha = colors.map(|color| color[3]);
    paint.mask_stop_count = count;
    paint.mask_alpha = [alpha[0], alpha[1], alpha[2], alpha[3]];
    paint.mask_alpha2 = [alpha[4], alpha[5], alpha[6], alpha[7]];
    paint.mask_pos = [positions[0], positions[1], positions[2], positions[3]];
    paint.mask_pos2 = [positions[4], positions[5], positions[6], positions[7]];
}

pub(super) fn url_dest_for_uv(u0: f32, v0: f32, u1: f32, v1: f32) -> [f32; 4] {
    let du = (u1 - u0).max(1.0e-6);
    let dv = (v1 - v0).max(1.0e-6);
    [-u0 / du, -v0 / dv, 1.0 / du, 1.0 / dv]
}

pub(super) fn repeat_bits(repeat: BackgroundRepeat) -> Option<u32> {
    match repeat {
        BackgroundRepeat::NoRepeat => Some(0),
        BackgroundRepeat::Repeat | BackgroundRepeat::Round => Some(1 | 2),
        BackgroundRepeat::RepeatX | BackgroundRepeat::RoundX => Some(1),
        BackgroundRepeat::RepeatY | BackgroundRepeat::RoundY => Some(2),
        BackgroundRepeat::Unsupported => None,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
pub(in crate::scene_paint) fn url_dest_rect(
    fit: BackgroundImageFit,
    size_width: Option<LengthSpec>,
    size_height: Option<LengthSpec>,
    position: nana_ui_core::BackgroundPosition,
    repeat: BackgroundRepeat,
    box_w: f32,
    box_h: f32,
    tex_w: f32,
    tex_h: f32,
) -> [f32; 4] {
    // `object-fit` and the `background-size` keywords are the one replaced
    // content fit (Issue #202); only explicit lengths are background's own.
    let (mut drawn_w, mut drawn_h) = match fit.object_fit() {
        Some(fit) => fit.fitted_size(box_w, box_h, tex_w, tex_h),
        None => resolve_explicit_size(size_width, size_height, box_w, box_h, tex_w, tex_h),
    };
    match repeat {
        BackgroundRepeat::Round | BackgroundRepeat::RoundX => {
            drawn_w = round_tile_len(box_w, drawn_w);
        }
        _ => {}
    }
    match repeat {
        BackgroundRepeat::Round | BackgroundRepeat::RoundY => {
            drawn_h = round_tile_len(box_h, drawn_h);
        }
        _ => {}
    }
    let origin_x = position_origin(position.x, box_w, drawn_w);
    let origin_y = position_origin(position.y, box_h, drawn_h);
    [
        origin_x / box_w.max(1.0),
        origin_y / box_h.max(1.0),
        drawn_w / box_w.max(1.0),
        drawn_h / box_h.max(1.0),
    ]
}

pub(super) fn round_tile_len(box_len: f32, image_len: f32) -> f32 {
    if image_len <= 0.0 || box_len <= 0.0 {
        return image_len;
    }
    let n = (box_len / image_len).round().max(1.0);
    box_len / n
}

pub(super) fn resolve_explicit_size(
    size_width: Option<LengthSpec>,
    size_height: Option<LengthSpec>,
    box_w: f32,
    box_h: f32,
    tex_w: f32,
    tex_h: f32,
) -> (f32, f32) {
    let width = size_width.and_then(|spec| resolve_size_len(spec, box_w));
    let height = size_height.and_then(|spec| resolve_size_len(spec, box_h));
    match (width, height) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => (width, width * tex_h / tex_w.max(1.0)),
        (None, Some(height)) => (height * tex_w / tex_h.max(1.0), height),
        (None, None) => (tex_w, tex_h),
    }
}

pub(super) fn resolve_size_len(spec: LengthSpec, box_len: f32) -> Option<f32> {
    match spec {
        LengthSpec::Auto | LengthSpec::Fill | LengthSpec::Shrink => None,
        other => other.resolve_px(Some(box_len)),
    }
}

pub(super) fn position_origin(spec: LengthSpec, box_len: f32, image_len: f32) -> f32 {
    match spec {
        LengthSpec::Percent(percent) => (box_len - image_len) * (percent / 100.0),
        LengthSpec::Px(value) => value,
        other => other.resolve_px(Some(box_len)).unwrap_or(0.0),
    }
}
