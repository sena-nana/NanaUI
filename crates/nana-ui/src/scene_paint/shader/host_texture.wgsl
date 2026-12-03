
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

// The scene quads' `rounded_box_distance` (`color.wgsl`), so a HostTexture and
// its sibling Quad share an edge: signed device px to a rounded box of half
// extents `half`, `p` in local px with screen derivatives `dx`/`dy`, its
// corners shaped by `corner_exponent` (2 is a circular arc).
fn rounded_box_distance(
    p: vec2<f32>,
    half: vec2<f32>,
    radii: vec4<f32>,
    dx: vec2<f32>,
    dy: vec2<f32>,
    corner_exponent: f32,
) -> f32 {
    let pair = select(radii.yz, radii.xw, p.x > 0.0);
    let radius = select(pair.y, pair.x, p.y > 0.0);
    let q = abs(p) - half + radius;
    let s = select(vec2(-1.0), vec2(1.0), p >= vec2(0.0));
    let v = q * s;
    if radius <= 0.0 && any(q > vec2(0.0)) {
        // The corner is nearest where the pixel's foot on both sides falls
        // past it. On screen: `J⁻¹` (up to its determinant) of the local
        // offset and of each side's direction past the corner.
        let adjugate = mat2x2(vec2(dy.y, -dx.y), vec2(-dy.x, dx.x));
        let offset = adjugate * v;
        if dot(offset, adjugate * vec2(0.0, s.y)) >= 0.0 && dot(offset, adjugate * vec2(s.x, 0.0)) >= 0.0 {
            return length(offset) / max(abs(dx.x * dy.y - dx.y * dy.x), 1.0e-12);
        }
    }
    if radius > 0.0 && all(q > vec2(0.0)) {
        if corner_exponent > 2.0 {
            // The superellipse corner of `color.wgsl`, term for term.
            let m = max(q.x, q.y);
            let u = q / m;
            let norm = pow(pow(u.x, corner_exponent) + pow(u.y, corner_exponent), 1.0 / corner_exponent);
            let g = pow(u / norm, vec2(corner_exponent - 1.0)) * s;
            return (m * norm - radius) / max(length(vec2(dot(g, dx), dot(g, dy))), 1.0e-6);
        }
        let n = normalize(v);
        return (length(q) - radius) / max(length(vec2(dot(n, dx), dot(n, dy))), 1.0e-6);
    }
    let across = max(vec2(length(vec2(dx.x, dy.x)), length(vec2(dx.y, dy.y))), vec2(1.0e-6));
    return max((q.x - radius) / across.x, (q.y - radius) / across.y);
}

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

fn overflow_clip_local(world: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        layer.clip_inv_abcd.x * world.x + layer.clip_inv_abcd.z * world.y + layer.clip_inv_ef.x,
        layer.clip_inv_abcd.y * world.x + layer.clip_inv_abcd.w * world.y + layer.clip_inv_ef.y,
    );
}

// An ancestor overflow clip's coverage, ramped as `fragment_clip_coverage`.
fn overflow_clip_coverage(world: vec2<f32>) -> f32 {
    if (layer.clip_rect.z >= 1.0e7 && layer.clip_rect.w >= 1.0e7) {
        return 1.0;
    }
    let local = overflow_clip_local(world);
    // Rounded or not, the clip's edge ramps over one device pixel (as
    // `color.wgsl`).
    let half = layer.clip_rect.zw * 0.5;
    let corner = min(max(layer.clip_inv_ef.z, 0.0), min(half.x, half.y));
    let scale = max(layer.source.y, 0.0001);
    let center = local - layer.clip_rect.xy - half;
    if (abs(layer.clip_inv_abcd.x - 1.0) <= 1.0e-5
        && abs(layer.clip_inv_abcd.w - 1.0) <= 1.0e-5
        && abs(layer.clip_inv_abcd.y) <= 1.0e-5
        && abs(layer.clip_inv_abcd.z) <= 1.0e-5
        && all(abs(center) <= half - vec2<f32>(corner + 1.0 / scale)))
    {
        return 1.0;
    }
    // `world` is logical px: it moves `1 / scale` per device pixel, and the
    // inverse's columns take that to clip-local space (as `color.wgsl`).
    let dx = layer.clip_inv_abcd.xy / scale;
    let dy = layer.clip_inv_abcd.zw / scale;
    return clamp(
        0.5 - rounded_box_distance(center, half, vec4(corner), dx, dy, layer.params.y),
        0.0,
        1.0,
    );
}

fn gradient_axis(angle_deg: f32) -> vec2<f32> {
    let rad = angle_deg * 0.017453292;
    return vec2(sin(rad), -cos(rad));
}

fn gradient_t(local: vec2<f32>, angle_deg: f32) -> f32 {
    let axis = gradient_axis(angle_deg);
    let p = local - vec2(0.5);
    let denom = abs(axis.x) + abs(axis.y);
    if (denom <= 0.0001) {
        return 0.5;
    }
    return clamp(p.x * axis.x / denom + p.y * axis.y / denom + 0.5, 0.0, 1.0);
}

fn radial_max_distance(center: vec2<f32>) -> f32 {
    let c0 = length(center);
    let c1 = length(vec2(1.0 - center.x, center.y));
    let c2 = length(vec2(center.x, 1.0 - center.y));
    let c3 = length(vec2(1.0 - center.x, 1.0 - center.y));
    return max(c0, max(c1, max(c2, c3)));
}

fn radial_gradient_t(local: vec2<f32>, center: vec2<f32>, circle: bool) -> f32 {
    let p = local - center;
    if (circle) {
        let dist = length(p);
        return clamp(dist / max(radial_max_distance(center), 0.0001), 0.0, 1.0);
    }
    let rx = max(center.x, 1.0 - center.x);
    let ry = max(center.y, 1.0 - center.y);
    let nx = p.x / max(rx, 0.0001);
    let ny = p.y / max(ry, 0.0001);
    return clamp(length(vec2(nx, ny)), 0.0, 1.0);
}

// The mask stops' alpha at `t`, as `sample_alpha_stops` in
// quad_paint_data.wgsl.
fn sample_mask_alpha(t: f32) -> f32 {
    let count = u32(round(layer.mask_meta.y));
    var alpha = array<f32, 8>(
        layer.mask_alpha.x, layer.mask_alpha.y, layer.mask_alpha.z, layer.mask_alpha.w,
        layer.mask_alpha2.x, layer.mask_alpha2.y, layer.mask_alpha2.z, layer.mask_alpha2.w,
    );
    var positions = array<f32, 8>(
        layer.mask_pos.x, layer.mask_pos.y, layer.mask_pos.z, layer.mask_pos.w,
        layer.mask_pos2.x, layer.mask_pos2.y, layer.mask_pos2.z, layer.mask_pos2.w,
    );
    if (count <= 1u || t <= positions[0]) {
        return alpha[0];
    }
    let last = min(count, 8u) - 1u;
    if (t >= positions[last]) {
        return alpha[last];
    }
    for (var i: u32 = 0u; i < last; i = i + 1u) {
        let p0 = positions[i];
        let p1 = positions[i + 1u];
        if (t >= p0 && t <= p1) {
            return mix(alpha[i], alpha[i + 1u], (t - p0) / max(p1 - p0, 0.0001));
        }
    }
    return alpha[0];
}

fn mask_alpha(local: vec2<f32>) -> f32 {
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
    return sample_mask_alpha(t);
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
        * mask_alpha(mask_uv);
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
