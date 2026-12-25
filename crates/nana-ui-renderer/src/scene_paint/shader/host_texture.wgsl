
@group(0) @binding(0)
var source: texture_2d<f32>;

@group(0) @binding(1)
var source_sampler: sampler;

struct LayerUniform {
    // opacity, the scene's corner curve exponent (2 is a circular arc), dest
    // width, dest height
    params: vec4<f32>,
    // opaque flag, scale factor, dest tex width, dest tex height
    source: vec4<f32>,
    // CSS matrix a, b, c, d
    affine: vec4<f32>,
    // e, f, dest.x, dest.y
    origin: vec4<f32>,
    // g, h of the z=0 homography (`w = g x + h y + 1`); zeros keep 2×3
    persp: vec4<f32>,
    // rounded clip in the same pre-affine logical space as dest (sibling Quad)
    clip: vec4<f32>,
    // overflow parallelogram: local rect + inverse CSS matrix
    clip_rect: vec4<f32>,
    clip_inv_abcd: vec4<f32>,
    clip_inv_ef: vec4<f32>,
    // flags (0 none / 1 linear / 2 radial / 3 url image-alpha), stop count, angle, radial shape
    mask_meta: vec4<f32>,
    mask_center: vec4<f32>,
    // the mask stops' alpha, which is all a gradient mask reads
    mask_alpha: vec4<f32>,
    mask_alpha2: vec4<f32>,
    mask_pos: vec4<f32>,
    mask_pos2: vec4<f32>,
    // editor: checkerboard flag, zoom, checker cell (logical px), reserved
    editor: vec4<f32>,
    // rounded clip radii (logical px), in the sibling Quad's corner order
    corners: vec4<f32>,
    // target clear colour (premultiplied) for clear-fused replace draws
    clear_premul: vec4<f32>,
    // motion_ids (transform_id, opacity_id, 0, 0)
    motion_meta: vec4<u32>,
    // motion transform-origin (x, y, 0, 0)
    motion_origin: vec4<f32>,
}

@group(0) @binding(2)
var<uniform> layer: LayerUniform;

@group(0) @binding(3)
var mask_source: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) local: vec2<f32>,
    // Screen-linear: the fragment's own paint position.
    @location(2) @interpolate(linear) world: vec2<f32>,
}

// Shared helpers (`rounded_box_distance`, `clip_apply_affine`) come from `color.wgsl`;
// gradient/stop helpers come from `quad_paint_data.wgsl`.

// How much of the box `lo`..`lo + size` with `radii` covers the pixel at
// `local`, ramping over one device pixel (`dx`/`dy`: its screen derivatives).
fn box_cover(local: vec2<f32>, lo: vec2<f32>, size: vec2<f32>, radii: vec4<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    let p = -(local - lo - size * 0.5);
    let max_r = max(max(radii.x, radii.y), max(radii.z, radii.w));
    let margin = vec2<f32>(max_r) + max(abs(dx) + abs(dy), vec2<f32>(1.0e-4));
    if (all(abs(p) <= size * 0.5 - margin)) {
        return 1.0;
    }
    return clamp(0.5 - rounded_box_distance(p, size * 0.5, radii, dx, dy, layer.params.y), 0.0, 1.0);
}

fn to_world_m(local: vec2<f32>, abcd: vec4<f32>, ef: vec4<f32>) -> vec2<f32> {
    let xp = abcd.x * local.x + abcd.z * local.y + ef.x;
    let yp = abcd.y * local.x + abcd.w * local.y + ef.y;
    let w = ef.z * local.x + ef.w * local.y + 1.0;
    return select(vec2<f32>(xp, yp), vec2<f32>(xp, yp) / w, abs(w) >= 1e-8);
}

// `edge_grow` of `quad_solid.wgsl`, in logical px and from zero.
fn edge_grow_m(p: vec2<f32>, abcd: vec4<f32>, ef: vec4<f32>) -> vec2<f32> {
    let world = to_world_m(p, abcd, ef);
    let w = abs(ef.z * p.x + ef.w * p.y + 1.0);
    let along_x = vec2(abcd.x - world.x * ef.z, abcd.y - world.y * ef.z);
    let along_y = vec2(abcd.z - world.x * ef.w, abcd.w - world.y * ef.w);
    let det = abs(along_x.x * along_y.y - along_x.y * along_y.x);
    let grow = 0.5 * w * vec2(length(along_y), length(along_x))
        / (max(layer.source.y, 0.0001) * max(det, 1.0e-6));
    return min(grow, vec2(256.0));
}

@vertex
fn vertex_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    var units = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let composed = motion_compose_projective(
        layer.affine,
        vec4<f32>(layer.origin.xy, layer.persp.xy),
        layer.motion_origin.xy,
        motion_evaluate(layer.motion_meta.x),
    );
    let unit = units[index];
    let size = layer.params.zw;
    let corner = layer.origin.zw + unit * size;
    // Grown for the edge ramp's outer half; `fragment_main` masks the fringe.
    let grow = select(vec2(0.0), edge_grow_m(corner, composed.abcd, composed.ef), all(size > vec2(0.0)));
    let outward = unit * 2.0 - 1.0;
    let local = corner + outward * grow;
    let uv = unit + outward * grow / max(size, vec2(1.0e-4));
    let world = to_world_m(local, composed.abcd, composed.ef);
    let physical = world * layer.source.y;
    let dest = vec2<f32>(max(layer.source.z, 1.0), max(layer.source.w, 1.0));
    var output: VertexOutput;
    // The homography's `w` as the clip-space w, so `uv` and `local` are
    // interpolated perspective-correctly rather than affinely per triangle.
    let w = composed.ef.z * local.x + composed.ef.w * local.y + 1.0;
    let clip_w = select(1.0, w, w > 1.0e-6);
    output.position = vec4<f32>(
        2.0 * physical.x / dest.x - 1.0,
        1.0 - 2.0 * physical.y / dest.y,
        0.0,
        1.0,
    ) * clip_w;
    output.uv = uv;
    output.local = local;
    output.world = world;
    return output;
}

// An ancestor overflow clip's coverage, ramped as `fragment_clip_coverage`.
fn overflow_clip_coverage(world: vec2<f32>) -> f32 {
    var clip_rect = layer.clip_rect;
    var clip_radii = vec4<f32>(max(layer.clip_inv_ef.z, 0.0));
    if (layer.motion_meta.z != 0u) {
        let clip_eval = motion_sample_clip(layer.motion_meta.z);
        if (clip_eval.applies != 0u) {
            clip_rect = vec4<f32>(
                layer.clip_rect.xy + clip_eval.rect.xy,
                max(clip_eval.rect.zw, vec2<f32>(0.0)),
            );
            clip_radii = max(clip_eval.radii, vec4<f32>(0.0));
        }
    }
    if (clip_rect.z >= 1.0e7 && clip_rect.w >= 1.0e7 && all(clip_radii <= vec4<f32>(0.0))) {
        return 1.0;
    }
    if (clip_rect.z <= 0.0 || clip_rect.w <= 0.0) {
        return 0.0;
    }
    let local = clip_apply_affine(layer.clip_inv_abcd, layer.clip_inv_ef.xy, world);
    // Rounded or not, the clip's edge ramps over one device pixel (as
    // `color.wgsl`).
    let half = clip_rect.zw * 0.5;
    let clamped_radii = min(clip_radii, vec4<f32>(min(half.x, half.y)));
    let max_corner = max(max(clamped_radii.x, clamped_radii.y), max(clamped_radii.z, clamped_radii.w));
    let scale = max(layer.source.y, 0.0001);
    let center = local - clip_rect.xy - half;
    if (abs(layer.clip_inv_abcd.x - 1.0) <= 1.0e-5
        && abs(layer.clip_inv_abcd.w - 1.0) <= 1.0e-5
        && abs(layer.clip_inv_abcd.y) <= 1.0e-5
        && abs(layer.clip_inv_abcd.z) <= 1.0e-5
        && all(abs(center) <= half - vec2<f32>(max_corner + 1.0 / scale)))
    {
        return 1.0;
    }
    // `world` is logical px: it moves `1 / scale` per device pixel, and the
    // inverse's columns take that to clip-local space (as `color.wgsl`).
    let dx = layer.clip_inv_abcd.xy / scale;
    let dy = layer.clip_inv_abcd.zw / scale;
    return clamp(
        0.5 - rounded_box_distance(center, half, clamped_radii, dx, dy, layer.params.y),
        0.0,
        1.0,
    );
}

fn layer_mask_alpha(local: vec2<f32>) -> f32 {
    let flags = u32(round(layer.mask_meta.x));
    if (flags == 0u) {
        return 1.0;
    }
    if (flags == 3u) {
        return textureSample(mask_source, source_sampler, clamp(local, vec2(0.0), vec2(1.0))).a;
    }
    var t: f32;
    if (flags == 2u) {
        t = radial_gradient_t(
            local,
            layer.mask_center.xy,
            u32(round(layer.mask_meta.w)) == 0u,
        );
    } else {
        t = gradient_t(local, layer.mask_meta.z);
    }
    // `mask-mode: match-source`: a gradient masks by its alpha.
    return sample_alpha_stops(
        t,
        u32(round(layer.mask_meta.y)),
        layer.mask_alpha,
        layer.mask_alpha2,
        layer.mask_pos,
        layer.mask_pos2,
    );
}

// One device pixel's worth of `source` at `uv`, whose screen derivatives are
// `dx`/`dy`. Shown smaller than it is, one bilinear tap per pixel skips texels
// and aliases, so a single-level texture averages a grid of taps over the
// pixel's footprint, up to 8x8 for 8x minification (the taps a frame takes
// are bounded by the texture's own texels); a mip chain is the sampler's.
fn sample_source(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    if textureNumLevels(source) > 1u {
        return textureSampleGrad(source, source_sampler, uv, dx, dy);
    }
    let texels = vec2<f32>(textureDimensions(source));
    let footprint = vec2(length(dx * texels), length(dy * texels));
    if (max(footprint.x, footprint.y) <= 1.0625) {
        return textureSampleLevel(source, source_sampler, uv, 0.0);
    }
    let taps = clamp(ceil(footprint - 1.0 / 16.0), vec2(1.0), vec2(8.0));
    var sum = vec4(0.0);
    for (var i = 0.0; i < taps.x; i += 1.0) {
        for (var j = 0.0; j < taps.y; j += 1.0) {
            let offset = ((i + 0.5) / taps.x - 0.5) * dx + ((j + 0.5) / taps.y - 0.5) * dy;
            sum += textureSampleLevel(source, source_sampler, uv + offset, 0.0);
        }
    }
    return sum / (taps.x * taps.y);
}

struct SimpleVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex_main_simple(@builtin(vertex_index) index: u32) -> SimpleVertexOutput {
    var units = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let unit = units[index];
    let corner = layer.origin.zw + unit * layer.params.zw;
    let world = vec2<f32>(
        layer.affine.x * corner.x + layer.origin.x,
        layer.affine.w * corner.y + layer.origin.y,
    );
    let physical = world * layer.source.y;
    let dest = vec2<f32>(max(layer.source.z, 1.0), max(layer.source.w, 1.0));
    var output: SimpleVertexOutput;
    output.position = vec4<f32>(
        2.0 * physical.x / dest.x - 1.0,
        1.0 - 2.0 * physical.y / dest.y,
        0.0,
        1.0,
    );
    output.uv = unit;
    return output;
}

@fragment
fn fragment_simple_blend(input: SimpleVertexOutput) -> @location(0) vec4<f32> {
    let sampled = textureSampleLevel(source, source_sampler, input.uv, 0.0);
    let source_alpha = select(sampled.a, 1.0, layer.source.x > 0.5);
    return vec4<f32>(sampled.rgb, source_alpha) * layer.params.x;
}

@fragment
fn fragment_simple_replace(input: SimpleVertexOutput) -> @location(0) vec4<f32> {
    let sampled = textureSampleLevel(source, source_sampler, input.uv, 0.0);
    let source_alpha = select(sampled.a, 1.0, layer.source.x > 0.5);
    let src = vec4<f32>(sampled.rgb, source_alpha) * layer.params.x;
    let inv_a = 1.0 - src.a;
    return vec4<f32>(src.rgb + layer.clear_premul.rgb * inv_a, src.a + layer.clear_premul.a * inv_a);
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Logical px per device pixel, for the rounded edge's ramp.
    let local_dx = dpdx(input.local);
    let local_dy = dpdy(input.local);
    let zoom = max(layer.editor.y, 1.0);
    let sample_uv = (input.uv - vec2(0.5)) / zoom + vec2(0.5);
    let uv_dx = dpdx(sample_uv);
    let uv_dy = dpdy(sample_uv);
    let clip_cover = overflow_clip_coverage(input.world);
    if clip_cover <= 0.0 {
        discard;
    }
    let sampled = sample_source(sample_uv, uv_dx, uv_dy);
    let source_alpha = select(sampled.a, 1.0, layer.source.x > 0.5);
    let has_clip = layer.clip.z > 0.0 && layer.clip.w > 0.0;
    let box_pos = select(layer.origin.zw, layer.clip.xy, has_clip);
    let box_size = select(layer.params.zw, layer.clip.zw, has_clip);
    let mask_uv = (input.local - box_pos) / max(box_size, vec2(0.0001));
    let motion_opacity = clamp(
        motion_sample_scalar(motion_evaluate(layer.motion_meta.y), 1.0),
        0.0,
        1.0,
    );
    var color = vec4<f32>(sampled.rgb, source_alpha)
        * layer.params.x
        * motion_opacity
        * layer_mask_alpha(mask_uv);
    if (layer.editor.x > 0.5) {
        // 棋盘底：把纹理（含透明区域）合成在不透明棋盘上。
        let cell = max(layer.editor.z, 2.0);
        let p = floor((input.local - box_pos) / vec2<f32>(cell, cell));
        let tone = select(0.45, 0.75, ((p.x + p.y) % 2.0) < 0.5);
        color = vec4(mix(vec3(tone), color.rgb, color.a), 1.0);
    }
    // Premultiplied, so the clip's edge scales all four channels.
    color = color * clip_cover;
    // The image ends where its fitted dest meets the box and takes the box's
    // rounding; `vertex_main` grew the quad for both edges' outer ramps.
    let lo = max(layer.origin.zw, box_pos);
    let hi = min(layer.origin.zw + layer.params.zw, box_pos + box_size);
    let radii = min(layer.corners, vec4(min(box_size.x, box_size.y) * 0.5));
    let image = box_cover(input.local, lo, hi - lo, vec4(0.0), local_dx, local_dy);
    let shape = box_cover(input.local, box_pos, box_size, radii, local_dx, local_dy);
    return color * min(image, shape);
}
