// Test-only GPU readback evaluator for `motion.wgsl`. Joined after `wgsl::MOTION`
// inside `#[cfg(test)]` so production shader families never include or compile
// `motion_eval_vs` / `motion_eval_fs`.

@vertex
fn motion_eval_vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(positions[index], 0.0, 1.0);
}

@fragment
fn motion_eval_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let sample = motion_evaluate(motion_time.eval_motion_id);
    if (pos.x < 1.0) {
        return sample.value.channels;
    }
    if (pos.x < 2.0) {
        return vec4<f32>(sample.value.extra.xy, sample.progress, f32(sample.applies));
    }
    if (pos.x < 3.0) {
        return sample.value.extra;
    }
    if (pos.x < 4.0) {
        return sample.value.extra2;
    }
    return sample.value.extra3;
}
