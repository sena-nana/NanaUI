// Variable stop data for QuadPaintData. Gradient stops are five words
// (`offset, premultiplied rgba`); mask stops are two (`offset, alpha`).
@group(0) @binding(4)
var<storage, read> quad_paint_stops: array<f32>;

fn quad_grad_stop_offset(paint: QuadPaintData, i: u32) -> f32 {
    return quad_paint_stops[(paint.grad_stop_start & 0x7fffffffu) + i * 5u];
}

fn quad_grad_stop_color(paint: QuadPaintData, i: u32) -> vec4<f32> {
    let at = (paint.grad_stop_start & 0x7fffffffu) + i * 5u + 1u;
    return vec4<f32>(
        quad_paint_stops[at],
        quad_paint_stops[at + 1u],
        quad_paint_stops[at + 2u],
        quad_paint_stops[at + 3u],
    );
}

fn sample_quad_gradient_stops(t: f32, stop_count: u32, paint: QuadPaintData) -> vec4<f32> {
    let count = min(stop_count, 8u);
    if count == 0u {
        return vec4<f32>(0.0);
    }
    if count == 1u || t <= quad_grad_stop_offset(paint, 0u) {
        return quad_grad_stop_color(paint, 0u);
    }
    let last = count - 1u;
    if t >= quad_grad_stop_offset(paint, last) {
        return quad_grad_stop_color(paint, last);
    }
    for (var i = 0u; i < last; i = i + 1u) {
        let p0 = quad_grad_stop_offset(paint, i);
        let p1 = quad_grad_stop_offset(paint, i + 1u);
        if t >= p0 && t <= p1 {
            let k = (t - p0) / max(p1 - p0, 0.0001);
            return mix(
                quad_grad_stop_color(paint, i),
                quad_grad_stop_color(paint, i + 1u),
                k,
            );
        }
    }
    return quad_grad_stop_color(paint, 0u);
}

fn quad_mask_stop_offset(paint: QuadPaintData, i: u32) -> f32 {
    return quad_paint_stops[(paint.mask_stop_start & 0x7fffffffu) + i * 2u];
}

fn quad_mask_stop_alpha(paint: QuadPaintData, i: u32) -> f32 {
    return quad_paint_stops[(paint.mask_stop_start & 0x7fffffffu) + i * 2u + 1u];
}

fn sample_quad_mask_stops(t: f32, stop_count: u32, paint: QuadPaintData) -> f32 {
    let count = min(stop_count, 8u);
    if count == 0u {
        return 0.0;
    }
    if count == 1u || t <= quad_mask_stop_offset(paint, 0u) {
        return quad_mask_stop_alpha(paint, 0u);
    }
    let last = count - 1u;
    if t >= quad_mask_stop_offset(paint, last) {
        return quad_mask_stop_alpha(paint, last);
    }
    for (var i = 0u; i < last; i = i + 1u) {
        let p0 = quad_mask_stop_offset(paint, i);
        let p1 = quad_mask_stop_offset(paint, i + 1u);
        if t >= p0 && t <= p1 {
            let k = (t - p0) / max(p1 - p0, 0.0001);
            return mix(
                quad_mask_stop_alpha(paint, i),
                quad_mask_stop_alpha(paint, i + 1u),
                k,
            );
        }
    }
    return quad_mask_stop_alpha(paint, 0u);
}

// The node's gradient `mask-image` at `local`: the stops' alpha, as CSS
// `mask-mode: match-source` reads a gradient.
fn mask_alpha(local: vec2<f32>, paint: QuadPaintData) -> f32 {
    var t: f32;
    if ((paint.flags & PAINT_MASK_RADIAL) != 0u) {
        t = radial_gradient_t(
            local,
            vec2(paint.mask_center_x, paint.mask_center_y),
            (paint.mask_stop_start & 0x80000000u) == 0u,
        );
    } else {
        t = gradient_t(local, paint.mask_angle);
    }
    return sample_quad_mask_stops(t, paint.mask_stop_count, paint);
}
