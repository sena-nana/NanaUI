//! Unit tests for scene_paint::mesh.

use scene_paint::clip::{IDENTITY_AFFINE, invert_affine, transform_point};

use super::arena::*;
use super::pipeline::*;
use super::stroke::*;
use super::*;
use crate::scene_paint;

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
    assert_eq!(instances[0].transform_index, 0);
    assert_eq!(instances[0].motion_index, 0);
    assert_eq!(std::mem::size_of::<MeshInstance>(), 56);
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
    assert_eq!(instances[0].p0, [0.0, 0.0]);
    assert_eq!(instances[0].p1, [4.0, 0.0]);
    assert_eq!(instances[0].radii, [1.0, 1.0]);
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
    assert_eq!(instances[0].p0, [0.0, 0.0]);
    assert_eq!(instances[0].p1, [4.0, 0.0]);
    assert_eq!(instances[0].radii, [1.0, 1.0]);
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
    assert_eq!(instances[0].p0, [0.0, 0.0]);
    assert_eq!(instances[0].p1, [4.0, 0.0]);
    assert_eq!(instances[0].radii, [1.0, 1.0]);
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
    let mut polygons = Vec::new();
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
        &mut polygons,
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
        &mut polygons,
        &mut intern,
        start,
        FragmentClip::PASS,
    );
    assert_eq!(clips.len(), 1);
    stamp_fragment_clip(
        &mut instances,
        &mut clips,
        &mut polygons,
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
    let packed = PackedClip::from_fragment(clip);
    assert_eq!(packed.header.inv_ef_radius[3], 3.0);
    assert_eq!(packed.polygon[0], [0.0, 0.0, 64.0, 0.0]);
    assert_eq!(packed.polygon[1][0], 32.0);
    assert_eq!(packed.polygon[1][1], 64.0);
    assert_eq!(std::mem::size_of::<GpuClipHeader>(), 64);
    assert_eq!(std::mem::size_of::<GpuClip>(), 128);
    assert_eq!(std::mem::size_of::<PackedClip>(), 128);

    let mut clips = Vec::new();
    let mut polygons = Vec::new();
    let mut intern = HashMap::new();
    for index in 0..40 {
        let mut rect = FragmentClip::PASS;
        rect.rect[0] = index as f32;
        intern_clip(&mut clips, &mut polygons, &mut intern, rect);
    }
    assert_eq!(clips.len(), 40);
    assert!(polygons.is_empty());
    assert_eq!(
        clips.len() * std::mem::size_of::<GpuClipHeader>() + polygons.len() * 64,
        2_560,
        "ordinary rectangular clips must not pay for unused polygon vertices"
    );
    intern_clip(&mut clips, &mut polygons, &mut intern, clip);
    assert_eq!(clips.len(), 41);
    assert_eq!(polygons.len(), 1);
    assert_eq!(
        clips.len() * std::mem::size_of::<GpuClipHeader>() + polygons.len() * 64,
        2_688,
        "only the one polygon clip pays the optional 64-byte row"
    );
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
    let mut polygons = Vec::new();
    let mut intern = HashMap::new();
    let mut plus_zero = FragmentClip::PASS;
    plus_zero.rect[0] = 0.0;
    let mut minus_zero = FragmentClip::PASS;
    minus_zero.rect[0] = -0.0;
    assert_eq!(
        intern_clip(&mut clips, &mut polygons, &mut intern, plus_zero),
        0
    );
    assert_eq!(
        intern_clip(&mut clips, &mut polygons, &mut intern, minus_zero),
        1
    );
    assert_eq!(
        intern_clip(&mut clips, &mut polygons, &mut intern, plus_zero),
        0
    );
    let mut nan_a = FragmentClip::PASS;
    nan_a.corner_radius = f32::from_bits(0x7fc0_0001);
    let mut nan_b = FragmentClip::PASS;
    nan_b.corner_radius = f32::from_bits(0x7fc0_0002);
    assert_eq!(
        intern_clip(&mut clips, &mut polygons, &mut intern, nan_a),
        2
    );
    assert_eq!(
        intern_clip(&mut clips, &mut polygons, &mut intern, nan_a),
        2
    );
    assert_eq!(
        intern_clip(&mut clips, &mut polygons, &mut intern, nan_b),
        3
    );
    assert_eq!(clips.len(), 4);
    assert!(polygons.is_empty());
}
#[cfg(test)]
mod gradient_space_tests {
    use super::super::PackedGradient;
    use super::super::gradient::GpuGradient;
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
        let plain = PackedGradient::from_resolved(&gradient(None));
        assert_eq!(plain.header.header[3], 0);
        assert_eq!(plain.stop(1).1, [1.0, 1.0, 1.0, 1.0]);

        let explicit = PackedGradient::from_resolved(&gradient(Some(vec![
            (0.0, [0.0, 0.0, 0.0, 1.0]),
            (1.0, [2.0, 2.0, 2.0, 1.0]),
        ])));
        assert_eq!(explicit.header.header[3], 1);
        assert_eq!(explicit.stop(1).1, [2.0, 2.0, 2.0, 1.0]);
    }

    #[test]
    fn gradient_storage_pays_for_its_own_stops_only() {
        const FORMER_FIXED_ROW: usize = 400;
        let packed = PackedGradient::from_resolved(&gradient(None));
        let stored = std::mem::size_of::<GpuGradient>() + packed.stop_words().len() * 4;
        assert_eq!(packed.stop_count(), 2);
        assert_eq!(stored, 88);
        assert_eq!(40 * FORMER_FIXED_ROW, 16_000);
        assert_eq!(40 * stored, 3_520);

        let mut dense = gradient(None);
        dense.stops = (0..20)
            .map(|index| {
                let t = index as f32 / 19.0;
                (t, [t, 1.0 - t, 0.5, 1.0])
            })
            .collect();
        let resampled = PackedGradient::from_resolved(&dense);
        assert_eq!(resampled.stop_count(), 16);
        assert_eq!(
            std::mem::size_of::<GpuGradient>() + resampled.stop_words().len() * 4,
            368,
            "sixteen stops still stay below the former 400 B row"
        );

        let mut empty = gradient(None);
        empty.stops.clear();
        let transparent = PackedGradient::from_resolved(&empty);
        assert_eq!(transparent.stop_count(), 1);
        assert_eq!(transparent.stop(0), (0.0, [0.0; 4]));
        assert_eq!(
            std::mem::size_of::<GpuGradient>() + transparent.stop_words().len() * 4,
            68,
            "a low-level empty gradient gets one compact transparent stop"
        );
    }

    #[test]
    fn mask_gradient_keeps_its_scene_map_out_of_line_without_worst_case_growth() {
        use nana_ui_core::{CssGradient, GradientStop, LinearGradient};
        use nana_ui_scene::NodeMask;

        let plain = PackedGradient::from_resolved(&gradient(None));
        assert!(plain.space.is_none());
        assert_eq!(std::mem::size_of::<GpuGradient>(), 48);

        let mask = NodeMask {
            gradient: CssGradient::Linear(LinearGradient {
                angle_deg: 90.0,
                stops: vec![
                    GradientStop {
                        position: 0.0,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                    GradientStop {
                        position: 1.0,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                ],
            }),
            size: [100.0, 20.0],
        };
        let packed =
            PackedGradient::from_node_mask(&mask, nana_ui_runtime::AFFINE_IDENTITY, [0.0; 2])
                .expect("resolved mask gradient");
        let space = packed.space.expect("mask scene map");
        assert_eq!(std::mem::size_of_val(&space), 32);
        assert_eq!(space, [[0.01, 0.0, 0.0, 0.05], [0.0; 4]]);
        assert_eq!(
            std::mem::size_of::<GpuGradient>() + packed.stop_words().len() * 4 + 32,
            120,
            "a two-stop mask keeps the previous compact footprint"
        );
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
                scene_paint::clip::IDENTITY_AFFINE,
                *opacity,
                FragmentClip::PASS,
                None,
                None,
            )
            .expect("path pushed");
    }
    let sink = GpuWorkSink::new();
    let url_cache = scene_paint::url_texture_cache::UrlTextureCache::default();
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
    use crate::scene_paint::util::SHRINK_IDLE_FRAMES;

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
            "grow x1: write uniform/80 0+80; replace nana-ui.scene.triangle.instances 114688; replace nana-ui.scene.triangle.clips 8192; write vertex/114688 0+112000; write storage/8192 0+6400; batch rebuilt",
            "grow x1: ",
            "tint x1: write vertex/114688 0+64; batch rebuilt",
            "tint x1: ",
            "clip x1: write storage/8192 0+64; batch rebuilt",
            "clip x1: ",
            "resized x1: write uniform/80 0+80",
            "resized x1: ",
            "minus zero x2: ",
            "plus zero x1: ",
            "nan x1: write uniform/80 0+80; write vertex/114688 0+112000; write storage/8192 0+64; write storage/256 0+32; batch rebuilt",
            "nan x2: ",
            "empty x2: ",
            "again x1: write vertex/114688 0+112000; write storage/8192 0+6400; batch rebuilt",
            "again x1: ",
            "fewer clips x1: write vertex/114688 64+111936; batch rebuilt",
            "fewer clips x118: ",
            "fewer clips x1: replace nana-ui.scene.triangle.clips 1024; write storage/1024 0+64; batch rebuilt",
            "fewer clips x1: ",
            "fewer strokes x119: ",
            "fewer strokes x1: replace nana-ui.scene.triangle.instances 14336; write vertex/14336 0+560; batch rebuilt",
            "fewer strokes x1: ",
            "grow again x1: replace nana-ui.scene.triangle.instances 114688; replace nana-ui.scene.triangle.clips 8192; write vertex/114688 0+112000; write storage/8192 0+6400; batch rebuilt",
            "idle x119: ",
            "idle x1: replace nana-ui.scene.triangle.instances 14336; replace nana-ui.scene.triangle.clips 1024",
            "idle x1: ",
            "after idle x1: write vertex/14336 0+560; write storage/1024 0+64; batch rebuilt",
            "after idle x1: ",
        ]
    );
}

/// The same record for the gradient table and the path instances, which
/// share another window and are each written only when `!=` the last frame's.
#[cfg(test)]
#[test]
fn the_gradient_and_path_instance_buffers_are_replaced_and_written_only_as_frames_need() {
    use crate::scene_paint::util::SHRINK_IDLE_FRAMES;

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
            "grow x1: write uniform/80 0+80; replace nana-ui.scene.mesh.gradients 3072; replace nana-ui.scene.mesh.gradient_stops 2048; write storage/3072 0+1920; write storage/2048 0+1600; write vertex/8192 0+96; write storage/1024 0+16; write index/3072 0+12; replace nana-ui.scene.mesh.path_instances 4096; write vertex/4096 0+2560; write storage/1024 0+64; batch rebuilt",
            "grow x1: ",
            "fade x1: write vertex/4096 192+64",
            "fade x1: ",
            "recolour x1: write storage/2048 192+64",
            "recolour x1: ",
            "minus zero origin x1: write vertex/4096 0+2560",
            "minus zero origin x1: ",
            "plus zero origin x1: write vertex/4096 0+2560",
            "minus zero stop x1: write storage/2048 0+64",
            "minus zero stop x1: ",
            "plus zero stop x1: write storage/2048 0+64",
            "nan origin x1: write vertex/4096 0+2560",
            "nan origin x2: ",
            "with strokes x1: write vertex/4096 0+2560; replace nana-ui.scene.triangle.instances 28672; replace nana-ui.scene.triangle.clips 2048; write vertex/28672 0+16800; write storage/2048 0+1344; batch rebuilt",
            "with strokes x1: ",
            "empty x2: ",
            "again x1: write storage/3072 0+1920; write storage/2048 0+1600; write vertex/4096 0+2560; write storage/2048 0+64; batch rebuilt",
            "again x1: ",
            "fewer x119: ",
            "fewer x1: replace nana-ui.scene.mesh.gradients 192; replace nana-ui.scene.mesh.gradient_stops 256; write storage/192 0+96; write storage/256 0+80; replace nana-ui.scene.mesh.path_instances 1024; write vertex/1024 0+128",
            "fewer x1: ",
            "grow again x1: replace nana-ui.scene.mesh.gradients 3072; replace nana-ui.scene.mesh.gradient_stops 2048; write storage/3072 0+1920; write storage/2048 0+1600; replace nana-ui.scene.mesh.path_instances 4096; write vertex/4096 0+2560",
            "idle x119: ",
            "idle x1: replace nana-ui.scene.mesh.gradients 192; replace nana-ui.scene.mesh.gradient_stops 256; replace nana-ui.scene.mesh.path_instances 1024",
            "idle x1: ",
            "after idle x1: write storage/192 0+96; write storage/256 0+80; write vertex/8192 0+96; write storage/1024 0+16; write index/3072 0+12; write vertex/1024 0+128; write storage/2048 0+64; batch rebuilt",
            "after idle x1: ",
        ]
    );
}

#[test]
fn staged_gradients_move_their_header_and_stop_ranges_and_remap_instances() {
    let (device, _) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    target.begin_frame();

    let first_a = trace_path(0.1);
    let first_b = trace_path(0.2);
    let mut wide = (*first_a).clone();
    let mut gradient = (**first_a.gradient.as_ref().unwrap()).clone();
    gradient.stops = vec![
        (0.0, [0.5, 0.0, 0.0, 1.0]),
        (0.5, [0.0, 0.5, 0.0, 1.0]),
        (1.0, [0.0, 0.0, 0.5, 1.0]),
    ];
    wide.gradient = Some(Arc::new(gradient));
    let wide = Arc::new(wide);

    target.begin_stage();
    for path in [&first_a, &first_b] {
        target
            .push_path(
                path,
                [0.0, 0.0],
                scene_paint::clip::IDENTITY_AFFINE,
                1.0,
                FragmentClip::PASS,
                None,
                None,
            )
            .unwrap();
    }
    let first = target.commit_stage(MeshBucketSpan::default());
    assert_eq!(first.path_gradients.start, 0);
    assert_eq!(first.path_gradients.len, 2);
    assert_eq!(first.path_gradient_stops.start, 0);
    assert_eq!(first.path_gradient_stops.len, 20);
    assert_eq!(first.path_gradient_stops.cap, 20);
    assert_eq!(target.paths.gradients.pending()[0].stop_start, 0);
    assert_eq!(target.paths.gradients.pending()[1].stop_start, 10);

    target.begin_stage();
    let second_a = trace_path(0.3);
    let second_b = trace_path(0.4);
    for path in [&wide, &second_a, &second_b] {
        target
            .push_path(
                path,
                [0.0, 0.0],
                scene_paint::clip::IDENTITY_AFFINE,
                1.0,
                FragmentClip::PASS,
                None,
                None,
            )
            .unwrap();
    }
    let second = target.commit_stage(first);
    assert_eq!(second.path_gradients.start, 2);
    assert_eq!(second.path_gradients.len, 3);
    assert_eq!(second.path_gradients.cap, 4);
    assert_eq!(second.path_gradient_stops.start, 20);
    assert_eq!(second.path_gradient_stops.len, 35);
    assert_eq!(second.path_gradient_stops.cap, 64);
    for (index, stop_start) in [(2, 20), (3, 35), (4, 45)] {
        assert_eq!(
            target.paths.gradients.pending()[index].stop_start,
            stop_start
        );
    }
    let instances = target.paths.instances.pending();
    assert_eq!(instances[2].gradient, 2);
    assert_eq!(instances[3].gradient, 3);
    assert_eq!(instances[4].gradient, 4);

    target.release_bucket(second);
    let reused = trace_path(0.6);
    target.begin_stage();
    target
        .push_path(
            &reused,
            [0.0, 0.0],
            scene_paint::clip::IDENTITY_AFFINE,
            1.0,
            FragmentClip::PASS,
            None,
            None,
        )
        .unwrap();
    let third = target.commit_stage(MeshBucketSpan::default());
    assert_eq!(third.path_gradients.start, 0);
    assert_eq!(third.path_gradient_stops.start, 0);
    assert_eq!(third.path_instances.start, 0);
}

#[test]
fn staged_polygon_clips_move_and_reuse_both_tables() {
    let (device, _) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    target.begin_frame();

    let polygon = |x: f32| {
        let mut clip = FragmentClip::PASS;
        clip.rect = [0.0, 0.0, 64.0, 64.0];
        clip.polygon_count = 3;
        clip.polygon[0] = [x, 0.0];
        clip.polygon[1] = [x + 32.0, 0.0];
        clip.polygon[2] = [x + 16.0, 32.0];
        clip
    };
    let push = |target: &mut MeshPipelineTarget, clip| {
        target
            .push_stroke_with_path_length(
                &[[0.0, 0.0], [8.0, 0.0]],
                StrokeStyle {
                    width: 2.0,
                    widths: &[],
                    cap: StrokeCap::Round,
                    dash: &[],
                    dash_offset: 0.0,
                    colors: &[],
                },
                scene_paint::clip::IDENTITY_AFFINE,
                [1.0; 4],
                1.0,
                clip,
                0.0,
            )
            .unwrap()
    };
    let push_path = |target: &mut MeshPipelineTarget, mesh: &Arc<nana_ui_scene::PathMesh>, clip| {
        target
            .push_path(
                mesh,
                [0.0, 0.0],
                scene_paint::clip::IDENTITY_AFFINE,
                1.0,
                clip,
                None,
                None,
            )
            .unwrap()
    };

    target.begin_stage();
    push_path(&mut target, &trace_path(0.1), polygon(0.0));
    push(&mut target, FragmentClip::PASS);
    let first = target.commit_stage(MeshBucketSpan::default());
    assert_eq!(first.clips.start, 0);
    assert_eq!(first.clips.len, 2);
    assert_eq!(first.clips.cap, 2);
    assert_eq!(first.clip_polygons.start, 0);
    assert_eq!(first.clip_polygons.len, 1);
    assert_eq!(first.clip_polygons.cap, 1);
    assert_eq!(first.path_instances.start, 0);
    assert_eq!(first.path_instances.len, 1);

    target.begin_stage();
    let second_a = trace_path(0.2);
    let second_b = trace_path(0.3);
    push_path(&mut target, &second_a, polygon(2.0));
    push(&mut target, FragmentClip::PASS);
    push_path(&mut target, &second_b, polygon(3.0));
    let second = target.commit_stage(first);
    assert_eq!(second.clips.start, 2);
    assert_eq!(second.clips.len, 3);
    assert_eq!(second.clips.cap, 4);
    assert_eq!(second.clip_polygons.start, 1);
    assert_eq!(second.clip_polygons.len, 2);
    assert_eq!(second.clip_polygons.cap, 2);
    assert_eq!(target.clips.pending()[2].clip_meta[1], 1);
    assert_eq!(target.clips.pending()[3].clip_meta[1], u32::MAX);
    assert_eq!(target.clips.pending()[4].clip_meta[1], 2);
    assert_eq!(target.instances.pending()[0].clip_index, 3);
    assert_eq!(second.path_instances.start, 1);
    assert_eq!(second.path_instances.len, 2);
    assert_eq!(target.paths.instances.pending()[1].clip_index, 2);
    assert_eq!(target.paths.instances.pending()[2].clip_index, 4);

    target.release_bucket(second);
    target.begin_stage();
    push_path(&mut target, &trace_path(0.4), polygon(4.0));
    let third = target.commit_stage(MeshBucketSpan::default());
    assert_eq!(third.clips.start, 0);
    assert_eq!(third.clip_polygons.start, 0);
    assert_eq!(third.path_instances.start, 0);
}

/// Path instances past their slack beside a gradient table at its floor: the
/// window the gradient table keeps is counted for them too.
#[cfg(test)]
#[test]
fn path_instances_shrink_through_the_window_the_gradient_table_keeps() {
    use crate::scene_paint::util::SHRINK_IDLE_FRAMES;

    let plain: Vec<_> = (0..40)
        .map(|index| {
            let mesh = nana_ui_scene::PathMesh {
                gradient: None,
                ..(*trace_path(0.0)).clone()
            };
            (Arc::new(mesh), 1.0 - index as f32 / 128.0)
        })
        .collect();
    let with = |paths: &[(Arc<nana_ui_scene::PathMesh>, f32)]| MeshTraceFrame {
        paths: paths.to_vec(),
        ..Default::default()
    };
    let trace = mesh_trace(&[
        ("grow", with(&plain), 2),
        ("fewer", with(&plain[..2]), SHRINK_IDLE_FRAMES as usize + 1),
    ]);
    assert_eq!(
        trace,
        [
            "grow x1: write uniform/80 0+80; write vertex/8192 0+96; write storage/1024 0+16; write index/3072 0+12; replace nana-ui.scene.mesh.path_instances 4096; write vertex/4096 0+2560; write storage/1024 0+64; batch rebuilt",
            "grow x1: ",
            "fewer x119: ",
            "fewer x1: replace nana-ui.scene.mesh.path_instances 1024; write vertex/1024 0+128",
            "fewer x1: "
        ]
    );
}

/// The target's bind group names the clip table and both gradient tables: a
/// frame that replaces any of them rebuilds it, drawing or not, and no other
/// frame does.
#[cfg(test)]
#[test]
fn the_bind_group_follows_the_clip_and_gradient_buffers() {
    use crate::scene_paint::util::SHRINK_IDLE_FRAMES;

    let (device, queue) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let mut rebound = |frame: &MeshTraceFrame| {
        let before = target.bind_group.clone();
        let events = mesh_buffer_events(&pipeline, &mut target, &device, &queue, frame);
        (target.bind_group != before, events.join("; "))
    };
    let strokes = |strokes, clips| MeshTraceFrame {
        strokes,
        clips,
        ..Default::default()
    };
    let paths: Vec<_> = (0..40)
        .map(|index| (trace_path(index as f32 / 64.0), 1.0))
        .collect();
    let with_paths = MeshTraceFrame {
        paths: paths.clone(),
        ..strokes(300, 100)
    };

    assert!(!rebound(&strokes(10, 1)).0);
    // The instances alone are replaced.
    let (group, events) = rebound(&strokes(300, 1));
    assert!(!group && events.contains("replace nana-ui.scene.triangle.instances"));
    let (group, events) = rebound(&strokes(300, 100));
    assert!(group && events.contains("replace nana-ui.scene.triangle.clips"));
    assert!(!rebound(&strokes(300, 100)).0);
    // Frames that draw nothing give the clip table back when the window
    // elapses, the gradient table still at its floor.
    for _ in 1..SHRINK_IDLE_FRAMES {
        assert!(!rebound(&strokes(0, 1)).0);
    }
    let (group, events) = rebound(&strokes(0, 1));
    assert!(
        group
            && events.contains("replace nana-ui.scene.triangle.clips")
            && !events.contains("gradient"),
        "{events}"
    );
    assert!(!rebound(&strokes(0, 1)).0);
    let (group, events) = rebound(&with_paths);
    assert!(
        group
            && events.contains("replace nana-ui.scene.mesh.gradients")
            && events.contains("replace nana-ui.scene.mesh.gradient_stops"),
        "{events}"
    );
    assert!(!rebound(&with_paths).0);
    // And a gradient table shrinking under strokes that still draw.
    rebound(&with_paths);
    let few = MeshTraceFrame {
        paths: paths[..1].to_vec(),
        ..strokes(300, 100)
    };
    for _ in 1..SHRINK_IDLE_FRAMES {
        assert!(!rebound(&few).0);
    }
    let (group, events) = rebound(&few);
    assert!(
        group
            && events.contains("replace nana-ui.scene.mesh.gradients")
            && events.contains("replace nana-ui.scene.mesh.gradient_stops"),
        "{events}"
    );
}

#[test]
fn mask_gradient_spaces_grow_shrink_and_rebind_with_path_masks() {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};
    use crate::scene_paint::util::SHRINK_IDLE_FRAMES;
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient};
    use nana_ui_scene::NodeMask;

    let (device, queue) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let url_cache = scene_paint::url_texture_cache::UrlTextureCache::default();
    let mask = Arc::new(NodeMask {
        gradient: CssGradient::Linear(LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
                GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
            ],
        }),
        size: [8.0, 8.0],
    });
    let mesh = Arc::new(nana_ui_scene::PathMesh {
        gradient: None,
        ..(*trace_path(0.0)).clone()
    });
    let push = |target: &mut MeshPipelineTarget, x: f32| {
        target
            .push_path(
                &mesh,
                [x, 0.0],
                scene_paint::clip::IDENTITY_AFFINE,
                1.0,
                FragmentClip::PASS,
                Some(&mask),
                None,
            )
            .expect("masked path pushed");
    };
    let upload = |target: &mut MeshPipelineTarget, work: Option<&GpuWorkSink>| {
        pipeline.upload(target, &device, &queue, &url_cache, [64, 64], 1.0, work);
    };

    target.begin_frame();
    let before_growth = target.bind_group.clone();
    for index in 0..3 {
        push(&mut target, index as f32 * 4.0);
    }
    let growth_work = GpuWorkSink::new();
    upload(&mut target, Some(&growth_work));
    let growth_events = growth_work.buffer_events();
    assert!(
        growth_events.iter().any(|event| matches!(
            event,
            BufferEvent::Replace { label, size: 128 }
                if label.ends_with("gradient_spaces")
        )),
        "three masks must grow the optional space table to four rows: {growth_events:?}"
    );
    assert_ne!(
        target.bind_group, before_growth,
        "binding 5 must follow the replaced gradient space buffer"
    );
    assert_eq!(target.paths.gradient_spaces.pending().len(), 3);
    let headers = target.paths.gradients.pending();
    assert_eq!(headers.len(), 3);
    assert_eq!(headers[0].mask_space, 0);
    assert_eq!(headers[1].mask_space, 1);
    assert_eq!(headers[2].mask_space, 2);

    let before_shrink = target.bind_group.clone();
    let mut shrank = false;
    for _ in 0..SHRINK_IDLE_FRAMES {
        target.begin_frame();
        let work = GpuWorkSink::new();
        upload(&mut target, Some(&work));
        if work.buffer_events().iter().any(|event| {
            matches!(
                event,
                BufferEvent::Replace { label, size: 32 } if label.ends_with("gradient_spaces")
            )
        }) {
            assert_ne!(target.bind_group, before_shrink);
            shrank = true;
            break;
        }
    }
    assert!(shrank, "idle mask space table must return to one row");

    target.begin_frame();
    push(&mut target, 0.0);
    upload(&mut target, None);
    assert_eq!(target.paths.gradient_spaces.pending().len(), 1);
    assert_eq!(target.paths.gradients.pending()[0].mask_space, 0);
}

#[test]
fn staged_mask_gradients_move_and_reuse_their_space_rows() {
    use super::gradient::NO_GRADIENT;
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient};
    use nana_ui_scene::NodeMask;

    let (device, _) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let mask = Arc::new(NodeMask {
        gradient: CssGradient::Linear(LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
                GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
            ],
        }),
        size: [8.0, 8.0],
    });
    let mesh = Arc::new(nana_ui_scene::PathMesh {
        gradient: None,
        ..(*trace_path(0.0)).clone()
    });
    let push = |target: &mut MeshPipelineTarget, index: usize| {
        target
            .push_path(
                &mesh,
                [index as f32 * 4.0, 0.0],
                scene_paint::clip::IDENTITY_AFFINE,
                1.0,
                FragmentClip::PASS,
                Some(&mask),
                None,
            )
            .expect("staged masked path pushed");
    };

    target.begin_frame();
    target.begin_stage();
    for index in 0..3 {
        push(&mut target, index);
    }
    let first = target.commit_stage(MeshBucketSpan::default());
    assert_eq!(first.path_gradients.start, 0);
    assert_eq!(first.path_gradients.len, 3);
    assert_eq!(first.path_gradients.cap, 3);
    assert_eq!(first.path_gradient_spaces.start, 0);
    assert_eq!(first.path_gradient_spaces.len, 3);
    assert_eq!(first.path_gradient_spaces.cap, 3);
    for space in 0..3 {
        assert_eq!(
            target.paths.gradients.pending()[first.path_gradients.start as usize + space]
                .mask_space,
            space as u32
        );
    }

    target.begin_stage();
    for index in 3..8 {
        push(&mut target, index);
    }
    let second = target.commit_stage(first);
    assert_eq!(second.path_gradients.start, 3);
    assert_eq!(second.path_gradients.len, 5);
    assert_eq!(second.path_gradients.cap, 8);
    assert_eq!(second.path_gradient_spaces.start, 3);
    assert_eq!(second.path_gradient_spaces.len, 5);
    assert_eq!(second.path_gradient_spaces.cap, 8);
    for space in 3..8 {
        assert_eq!(
            target.paths.gradients.pending()[second.path_gradients.start as usize + space - 3]
                .mask_space,
            space as u32
        );
    }
    let instances = target.paths.instances.pending();
    for local in 0..5 {
        let instance = instances[second.path_instances.start as usize + local];
        assert_eq!(instance.mask, second.path_gradients.start + local as u32);
        assert_eq!(instance.gradient, NO_GRADIENT);
    }

    target.release_bucket(second);
    target.begin_stage();
    push(&mut target, 8);
    let third = target.commit_stage(MeshBucketSpan::default());
    assert_eq!(third.path_gradients.start, 0);
    assert_eq!(third.path_gradient_spaces.start, 0);
    assert_eq!(
        target.paths.gradients.pending()[third.path_gradients.start as usize].mask_space,
        0
    );
    let instance = target.paths.instances.pending()[third.path_instances.start as usize];
    assert_eq!(instance.mask, third.path_gradients.start);
    assert_eq!(instance.gradient, NO_GRADIENT);
}

#[test]
fn path_node_mask_reads_its_non_uniform_scene_map_from_binding_five() {
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient};
    use nana_ui_scene::{NodeMask, PathMesh, PathVertex, SceneRect};

    let (device, queue) = crate::test_gpu::device();
    let mut pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let motion_layout = scene_paint::motion::motion_bind_layout_for_policy(&device, None);
    let motion = scene_paint::motion::dummy_motion_bind_group(
        &device,
        &motion_layout,
        "nana-ui.scene.path.mask.test.motion",
    );
    let vertex = |x: f32, y: f32| PathVertex {
        position: [x, y],
        extrude: [0.0; 2],
        coverage: 1.0,
        color: [1.0; 4],
        paint_pos: [x, y],
    };
    let mesh = Arc::new(PathMesh {
        vertices: vec![
            vertex(0.0, 0.0),
            vertex(32.0, 0.0),
            vertex(0.0, 32.0),
            vertex(32.0, 32.0),
        ],
        indices: vec![0, 1, 3, 0, 3, 2],
        bounds: SceneRect {
            x: 0.0,
            y: 0.0,
            width: 32.0,
            height: 32.0,
        },
        ..Default::default()
    });
    let mask = Arc::new(NodeMask {
        gradient: CssGradient::Linear(LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
                GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
            ],
        }),
        size: [32.0, 32.0],
    });
    let render = |pipeline: &mut MeshPipeline,
                  target: &mut MeshPipelineTarget,
                  node_mask: Option<&Arc<NodeMask>>| {
        target.begin_frame();
        let range = target
            .push_path(
                &mesh,
                [0.0; 2],
                [2.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                1.0,
                FragmentClip::PASS,
                node_mask,
                None,
            )
            .expect("masked path retained");
        let cache = scene_paint::url_texture_cache::UrlTextureCache::default();
        pipeline.upload(target, &device, &queue, &cache, [64, 32], 1.0, None);
        let (texture, view) = crate::scene_paint::tests::test_copy_target(
            &device,
            wgpu::TextureFormat::Rgba8Unorm,
            64,
            32,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("path scene mask"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pipeline.draw_path(
                target,
                &mut pass,
                &range,
                PhysicalRect {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 32,
                },
                &motion,
                None,
            );
        }
        crate::scene_paint::tests::readback_rgba(&device, &queue, encoder, &texture, 64, 32)
    };

    let unmasked = render(&mut pipeline, &mut target, None);
    let masked = render(&mut pipeline, &mut target, Some(&mask));
    let alpha = |pixels: &[u8], x: usize, y: usize| pixels[(y * 64 + x) * 4 + 3];
    let painted = unmasked
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[3] > 0)
        .count();
    assert_eq!(
        alpha(&unmasked, 8, 16),
        255,
        "painted={painted}, max={}",
        unmasked.iter().copied().max().unwrap_or(0)
    );
    assert_eq!(alpha(&unmasked, 56, 16), 255);
    let samples: Vec<u8> = [4, 16, 32, 48, 60]
        .into_iter()
        .map(|x| alpha(&masked, x, 16))
        .collect();
    assert!(
        samples.windows(2).all(|pair| pair[0] < pair[1]) && samples[0] < 32 && samples[4] > 224,
        "non-uniform affine mask must fade strictly left to right across the scene: {samples:?}"
    );
}

#[test]
fn path_color_table_grows_rebinds_and_dedups_vertex_colors() {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};
    use nana_ui_scene::{PathMesh, PathVertex, SceneRect};

    let (device, queue) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let url_cache = scene_paint::url_texture_cache::UrlTextureCache::default();
    let vertex = |index: u32, color: [f32; 4]| PathVertex {
        position: [(index % 32) as f32, (index / 32) as f32],
        extrude: [0.0; 2],
        coverage: 1.0,
        color,
        paint_pos: [(index % 32) as f32, (index / 32) as f32],
    };
    let mesh = |vertices: Vec<PathVertex>| {
        Arc::new(PathMesh {
            vertices,
            indices: vec![0, 1, 2],
            bounds: SceneRect {
                x: 0.0,
                y: 0.0,
                width: 32.0,
                height: 9.0,
            },
            ..Default::default()
        })
    };
    let push = |target: &mut MeshPipelineTarget, mesh: &Arc<PathMesh>| {
        target
            .push_path(
                mesh,
                [0.0; 2],
                scene_paint::clip::IDENTITY_AFFINE,
                1.0,
                FragmentClip::PASS,
                None,
                None,
            )
            .expect("path pushed");
    };

    // Repeated colours share one row; distinct ones take a row each.
    let repeated = mesh(vec![
        vertex(0, [1.0, 0.0, 0.0, 1.0]),
        vertex(1, [1.0, 0.0, 0.0, 1.0]),
        vertex(2, [0.0, 0.0, 1.0, 1.0]),
    ]);
    target.begin_frame();
    push(&mut target, &repeated);
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        None,
    );
    assert_eq!(target.paths.color_end, 2, "two distinct vertex colours");

    // 257 distinct colours outgrow the 64-row floor and replace the buffer,
    // which must rebind binding 6.
    let many = mesh(
        (0..257u32)
            .map(|index| vertex(index, [index as f32 / 256.0, 0.25, 0.5, 1.0]))
            .collect(),
    );
    target.begin_frame();
    let before_growth = target.bind_group.clone();
    push(&mut target, &many);
    let growth = GpuWorkSink::new();
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        Some(&growth),
    );
    let events = growth.buffer_events();
    assert!(
        events.iter().any(|event| matches!(
            event,
            BufferEvent::Replace { label, size: 8192 } if label.ends_with("mesh.colors")
        )),
        "259 rows must grow the colour table to 512 rows: {events:?}"
    );
    assert_ne!(
        target.bind_group, before_growth,
        "binding 6 must follow the replaced path colour buffer"
    );
    assert_eq!(target.paths.color_end, 259);
    assert_eq!(target.paths.color_capacity, 512);

    // A steady frame keeps both the buffer and the bind group.
    let steady = target.bind_group.clone();
    target.begin_frame();
    push(&mut target, &many);
    let work = GpuWorkSink::new();
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        Some(&work),
    );
    assert!(
        !work
            .buffer_events()
            .iter()
            .any(|event| matches!(event, BufferEvent::Replace { .. })),
        "{:?}",
        work.buffer_events()
    );
    assert_eq!(target.bind_group, steady);

    // Once the retained meshes age out, the arena compacts empty and the
    // idle window returns the colour table to its 64-row floor, rebinding
    // binding 6 once more.
    let before_shrink = target.bind_group.clone();
    let mut shrank = false;
    for _ in 0..400 {
        target.begin_frame();
        let work = GpuWorkSink::new();
        pipeline.upload(
            &mut target,
            &device,
            &queue,
            &url_cache,
            [64, 64],
            1.0,
            Some(&work),
        );
        if work.buffer_events().iter().any(|event| {
            matches!(
                event,
                BufferEvent::Replace { label, size: 1024 } if label.ends_with("mesh.colors")
            )
        }) {
            assert_ne!(target.bind_group, before_shrink);
            shrank = true;
            break;
        }
    }
    assert!(
        shrank,
        "the idle arena returns the colour table to its floor"
    );
    assert_eq!(target.paths.color_capacity, 64);

    // The next mesh writes into the shrunk table the bind group now names.
    let settled = target.bind_group.clone();
    target.begin_frame();
    push(&mut target, &repeated);
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        None,
    );
    assert_eq!(target.paths.color_end, 2);
    assert_eq!(target.bind_group, settled);
}

#[test]
fn path_vertex_colors_interpolate_through_the_color_table() {
    use nana_ui_scene::{PathMesh, PathVertex, SceneRect};

    let (device, queue) = crate::test_gpu::device();
    let mut pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let motion_layout = scene_paint::motion::motion_bind_layout_for_policy(&device, None);
    let motion = scene_paint::motion::dummy_motion_bind_group(
        &device,
        &motion_layout,
        "nana-ui.scene.path.color.test.motion",
    );
    let vertex = |x: f32, y: f32, color: [f32; 4]| PathVertex {
        position: [x, y],
        extrude: [0.0; 2],
        coverage: 1.0,
        color,
        paint_pos: [x, y],
    };
    let mesh = |colors: [[f32; 4]; 3]| {
        Arc::new(PathMesh {
            vertices: vec![
                vertex(0.0, 0.0, colors[0]),
                vertex(64.0, 0.0, colors[1]),
                vertex(0.0, 64.0, colors[2]),
            ],
            indices: vec![0, 1, 2],
            bounds: SceneRect {
                x: 0.0,
                y: 0.0,
                width: 64.0,
                height: 64.0,
            },
            ..Default::default()
        })
    };
    let render =
        |pipeline: &mut MeshPipeline, target: &mut MeshPipelineTarget, mesh: &Arc<PathMesh>| {
            target.begin_frame();
            let range = target
                .push_path(
                    mesh,
                    [0.0; 2],
                    scene_paint::clip::IDENTITY_AFFINE,
                    1.0,
                    FragmentClip::PASS,
                    None,
                    None,
                )
                .expect("colored path retained");
            let cache = scene_paint::url_texture_cache::UrlTextureCache::default();
            pipeline.upload(target, &device, &queue, &cache, [64, 64], 1.0, None);
            let (texture, view) = crate::scene_paint::tests::test_copy_target(
                &device,
                wgpu::TextureFormat::Rgba8Unorm,
                64,
                64,
            );
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("path vertex colors"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pipeline.draw_path(
                    target,
                    &mut pass,
                    &range,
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
            crate::scene_paint::tests::readback_rgba(&device, &queue, encoder, &texture, 64, 64)
        };
    let at = |pixels: &[u8], x: usize, y: usize| {
        let i = (y * 64 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };

    // Three distinct linear channels: the pixel centre (16.5, 16.5) has
    // barycentric weights 0.484375, 0.2578125 and 0.2578125.
    let mixed = render(
        &mut pipeline,
        &mut target,
        &mesh([
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
        ]),
    );
    assert_eq!(
        target.paths.color_end, 3,
        "each distinct vertex colour takes one row"
    );
    let center = at(&mixed, 16, 16);
    assert_eq!(center[3], 255);
    for (channel, expected) in center[..3].iter().zip([124u8, 66, 66]) {
        assert!(
            channel.abs_diff(expected) <= 3,
            "interpolated linear vertex colour should be ~{expected}, got {center:?}"
        );
    }

    // One colour repeated across the vertices takes a single row.
    let solid = render(
        &mut pipeline,
        &mut target,
        &mesh([
            [1.0, 0.5, 0.25, 1.0],
            [1.0, 0.5, 0.25, 1.0],
            [1.0, 0.5, 0.25, 1.0],
        ]),
    );
    assert_eq!(
        target.paths.color_end, 4,
        "the repeated colour adds one row"
    );
    let linear = pack_linear([1.0, 0.5, 0.25, 1.0]);
    let expected: [u8; 3] = std::array::from_fn(|i| (linear[i] * 255.0).round() as u8);
    let pixel = at(&solid, 8, 8);
    assert_eq!(pixel[3], 255);
    for (channel, expected) in pixel[..3].iter().zip(expected) {
        assert!(
            channel.abs_diff(expected) <= 2,
            "uniform colour row should give {expected}, got {pixel:?}"
        );
    }
}

/// Paints `range` into a fresh 64×64 rgba8 target and returns the pixel at
/// (16, 16), where the 64×64 triangle's barycentric weights are 0.484375,
/// 0.2578125 and 0.2578125.
fn read_colored_path_pixel(
    pipeline: &MeshPipeline,
    target: &MeshPipelineTarget,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    range: &PathRange,
) -> [u8; 4] {
    let motion_layout = scene_paint::motion::motion_bind_layout_for_policy(device, None);
    let motion = scene_paint::motion::dummy_motion_bind_group(
        device,
        &motion_layout,
        "nana-ui.scene.path.color.test.motion",
    );
    let (texture, view) = crate::scene_paint::tests::test_copy_target(
        device,
        wgpu::TextureFormat::Rgba8Unorm,
        64,
        64,
    );
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("path vertex colors"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pipeline.draw_path(
            target,
            &mut pass,
            range,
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
    let pixels = crate::scene_paint::tests::readback_rgba(device, queue, encoder, &texture, 64, 64);
    let i = (16 * 64 + 16) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

#[test]
fn path_color_palette_keeps_bit_patterns_and_authoring_rgb() {
    use nana_ui_core::PaintColor;
    use nana_ui_scene::{PathMesh, PathVertex, SceneRect};

    let (device, queue) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let url_cache = scene_paint::url_texture_cache::UrlTextureCache::default();
    let mesh = |paint_color: Option<PaintColor>, colors: Vec<[f32; 4]>| {
        Arc::new(PathMesh {
            vertices: colors
                .into_iter()
                .map(|color| PathVertex {
                    position: [0.0, 0.0],
                    extrude: [0.0; 2],
                    coverage: 1.0,
                    color,
                    paint_pos: [0.0; 2],
                })
                .collect(),
            indices: vec![0, 1, 2],
            bounds: SceneRect {
                x: 0.0,
                y: 0.0,
                width: 8.0,
                height: 8.0,
            },
            paint_color,
            ..Default::default()
        })
    };
    let place = |target: &mut MeshPipelineTarget, mesh: &Arc<PathMesh>| {
        target
            .push_path(
                mesh,
                [0.0; 2],
                IDENTITY_AFFINE,
                1.0,
                FragmentClip::PASS,
                None,
                None,
            )
            .expect("path pushed");
        pipeline.upload(target, &device, &queue, &url_cache, [8, 8], 1.0, None);
    };
    let palette = |target: &MeshPipelineTarget, first_color: u32| -> Vec<[u32; 4]> {
        target
            .paths
            .slots
            .values()
            .find(|slot| slot.first_color == first_color)
            .map(|slot| {
                slot.palette
                    .iter()
                    .map(|color| color.map(f32::to_bits))
                    .collect()
            })
            .expect("a slot starting at that colour row")
    };

    // NaN is zeroed before packing; -0.0 keeps its sign when it leads a run,
    // and the float-equal 0.0 that follows reuses the same row, as the
    // former per-vertex `last_color` cache did.
    let zero = [0.0f32, 0.0, 0.0, 1.0];
    let neg_zero = [-0.0f32, 0.0, 0.0, 1.0];
    let nan = [f32::NAN, 0.0, 0.0, 1.0];
    let linear = mesh(None, vec![neg_zero, zero, nan, zero]);
    target.begin_frame();
    place(&mut target, &linear);
    assert_eq!(target.paths.color_end, 2);
    assert_eq!(
        palette(&target, 0),
        vec![
            pack_linear(neg_zero).map(f32::to_bits),
            pack_linear(nan).map(f32::to_bits),
        ]
    );

    // An explicit authoring colour supplies RGB (extended scRGB included)
    // and the vertex supplies only alpha.
    let authoring = PaintColor::LinearScRgb {
        channels: [1.25, -0.125, 0.25],
        alpha: 0.6,
    };
    let [r, g, b, _] = pack_paint_color(authoring);
    let painted = mesh(
        Some(authoring),
        vec![
            [1.0, 0.0, 0.0, 0.25],
            [0.0, 1.0, 0.0, 0.25],
            [0.0, 0.0, 1.0, 0.5],
            [f32::NAN, f32::NAN, f32::NAN, 0.25],
        ],
    );
    target.begin_frame();
    place(&mut target, &painted);
    assert_eq!(target.paths.color_end, 4);
    assert_eq!(
        palette(&target, 2),
        vec![
            [r, g, b, 0.25].map(f32::to_bits),
            [r, g, b, 0.5].map(f32::to_bits),
        ]
    );
}

#[test]
fn path_colors_follow_slots_through_compaction() {
    use nana_ui_scene::{PathMesh, PathVertex, SceneRect};

    let (device, queue) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let url_cache = scene_paint::url_texture_cache::UrlTextureCache::default();
    let vertex = |x: f32, y: f32, color: [f32; 4]| PathVertex {
        position: [x, y],
        extrude: [0.0; 2],
        coverage: 1.0,
        color,
        paint_pos: [x, y],
    };
    // A big single-colour mesh placed first puts the coloured triangle that
    // follows at a non-zero colour row; once the big mesh is dropped the
    // arena compacts and the triangle wraps to row 0.
    let big = Arc::new(PathMesh {
        vertices: (0..16_385u32)
            .map(|index| vertex((index % 64) as f32, (index / 64) as f32, [0.5; 4]))
            .collect(),
        indices: vec![0, 1, 2],
        bounds: SceneRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 257.0,
        },
        ..Default::default()
    });
    let colored = Arc::new(PathMesh {
        vertices: vec![
            vertex(0.0, 0.0, [1.0, 0.0, 0.0, 1.0]),
            vertex(64.0, 0.0, [0.0, 1.0, 0.0, 1.0]),
            vertex(0.0, 64.0, [0.0, 0.0, 1.0, 1.0]),
        ],
        indices: vec![0, 1, 2],
        bounds: SceneRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        },
        ..Default::default()
    });
    let push = |target: &mut MeshPipelineTarget, mesh: &Arc<PathMesh>| {
        target
            .push_path(
                mesh,
                [0.0; 2],
                IDENTITY_AFFINE,
                1.0,
                FragmentClip::PASS,
                None,
                None,
            )
            .expect("path pushed")
    };
    let upload = |target: &mut MeshPipelineTarget| {
        pipeline.upload(target, &device, &queue, &url_cache, [64, 64], 1.0, None);
    };

    target.begin_frame();
    let _ = push(&mut target, &big);
    let _ = push(&mut target, &colored);
    upload(&mut target);
    assert_eq!(target.paths.vertex_end, 16_388);
    assert_eq!(target.paths.color_end, 4);
    let before = target
        .paths
        .slots
        .values()
        .find(|slot| slot.vertex_count == 3)
        .map(|slot| (slot.first_vertex, slot.first_color))
        .expect("the coloured slot");
    assert_eq!(before, (16_385, 1));

    // Full redraws keep the triangle held; the big mesh lingers one retain
    // window and is then dropped, passing the compaction threshold.
    let mut compacted = false;
    for _ in 0..140 {
        target.begin_frame();
        let _ = push(&mut target, &colored);
        if target.paths.vertex_end == 3 {
            compacted = true;
        }
        upload(&mut target);
        if compacted {
            break;
        }
    }
    assert!(compacted, "the retained big mesh must age out and compact");
    assert_eq!(target.paths.vertex_end, 3);
    assert_eq!(target.paths.color_end, 3);
    assert_eq!(target.paths.index_end, 3);
    let slot = target
        .paths
        .slots
        .values()
        .find(|slot| slot.vertex_count == 3)
        .expect("the coloured slot");
    assert_eq!((slot.first_vertex, slot.first_color), (0, 0));

    // The rewritten rows still paint the interpolated linear colours.
    target.begin_frame();
    let range = push(&mut target, &colored);
    upload(&mut target);
    let pixel = read_colored_path_pixel(&pipeline, &target, &device, &queue, &range);
    assert_eq!(pixel[3], 255);
    for (channel, expected) in pixel[..3].iter().zip([124u8, 66, 66]) {
        assert!(
            channel.abs_diff(expected) <= 3,
            "the compacted colour table must still paint its rows: {pixel:?}"
        );
    }
}

#[test]
fn path_colors_paint_through_the_device_policy_layout() {
    use nana_ui_scene::{PathMesh, PathVertex, SceneRect};

    let gpu = crate::test_gpu::context();
    let policy = gpu.policy();
    let (device, queue) = crate::test_gpu::device();
    let pipeline = MeshPipeline::new_with_policy(
        &device,
        wgpu::TextureFormat::Rgba8Unorm,
        Some(policy),
        false,
    );
    let mut target = pipeline.new_target(&device);
    let url_cache = scene_paint::url_texture_cache::UrlTextureCache::default();
    let vertex = |x: f32, y: f32, color: [f32; 4]| PathVertex {
        position: [x, y],
        extrude: [0.0; 2],
        coverage: 1.0,
        color,
        paint_pos: [x, y],
    };
    let colored = Arc::new(PathMesh {
        vertices: vec![
            vertex(0.0, 0.0, [1.0, 0.0, 0.0, 1.0]),
            vertex(64.0, 0.0, [0.0, 1.0, 0.0, 1.0]),
            vertex(0.0, 64.0, [0.0, 0.0, 1.0, 1.0]),
        ],
        indices: vec![0, 1, 2],
        bounds: SceneRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        },
        ..Default::default()
    });
    target.begin_frame();
    let range = target
        .push_path(
            &colored,
            [0.0; 2],
            IDENTITY_AFFINE,
            1.0,
            FragmentClip::PASS,
            None,
            None,
        )
        .expect("colored path retained");
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        None,
    );
    let pixel = read_colored_path_pixel(&pipeline, &target, &device, &queue, &range);
    assert_eq!(pixel[3], 255);
    for (channel, expected) in pixel[..3].iter().zip([124u8, 66, 66]) {
        assert!(
            channel.abs_diff(expected) <= 3,
            "the policy layout must paint the same colours: {pixel:?}"
        );
    }
}

#[test]
fn stroke_transforms_and_motions_are_shared_rows() {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};
    use nana_ui_scene::StrokeCap;

    let (device, queue) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let url_cache = scene_paint::url_texture_cache::UrlTextureCache::default();
    let style = || StrokeStyle {
        width: 2.0,
        widths: &[],
        cap: StrokeCap::Round,
        dash: &[],
        dash_offset: 0.0,
        colors: &[],
    };
    let push = |target: &mut MeshPipelineTarget, affine: [f32; 6]| {
        target
            .push_stroke_with_path_length(
                &[[0.0, 0.0], [4.0, 0.0], [8.0, 0.0]],
                style(),
                affine,
                [1.0, 0.5, 0.25, 1.0],
                1.0,
                FragmentClip::PASS,
                0.0,
            )
            .expect("stroke pushed")
    };

    target.begin_frame();
    // With no motion ids a stray origin is ignored, so an identity affine
    // takes implicit row 0 without touching either table.
    target.set_motion((0, 0), [9.0, 9.0]);
    push(&mut target, IDENTITY_AFFINE);
    assert!(target.transforms.pending().is_empty());
    assert!(target.motions.pending().is_empty());
    assert!(
        target
            .instances
            .pending()
            .iter()
            .all(|instance| instance.transform_index == 0 && instance.motion_index == 0)
    );

    target.set_motion((0, 0), [0.0, 0.0]);
    let shifted = [1.0, 0.0, 0.0, 1.0, 12.0, -4.0];
    push(&mut target, shifted);
    push(&mut target, shifted);
    push(&mut target, [1.0, 0.0, 0.0, 1.0, 20.0, 0.0]);
    assert_eq!(target.transforms.pending().len(), 2);
    assert_eq!(
        target.transforms.pending()[0],
        GpuStrokeTransform {
            abcd: [1.0, 0.0, 0.0, 1.0],
            ef_origin: [12.0, -4.0, 0.0, 0.0],
        }
    );

    // A motion state stores its origin in the transform row and its ids in
    // a shared motion row.
    target.set_motion((7, 3), [1.5, -2.5]);
    push(&mut target, IDENTITY_AFFINE);
    assert_eq!(target.transforms.pending().len(), 3);
    assert_eq!(
        target.transforms.pending()[2],
        GpuStrokeTransform {
            abcd: [1.0, 0.0, 0.0, 1.0],
            ef_origin: [0.0, 0.0, 1.5, -2.5],
        }
    );
    assert_eq!(target.motions.pending(), &[GpuStrokeMotion { ids: [7, 3] }]);

    let instances = target.instances.pending();
    assert_eq!(instances.len(), 10, "five strokes of two segments");
    assert_eq!(
        instances
            .iter()
            .map(|instance| instance.transform_index)
            .collect::<Vec<_>>(),
        [0, 0, 1, 1, 1, 1, 2, 2, 3, 3]
    );
    assert_eq!(
        instances
            .iter()
            .map(|instance| instance.motion_index)
            .collect::<Vec<_>>(),
        [0, 0, 0, 0, 0, 0, 0, 0, 1, 1]
    );

    // Opacity-only motion ignores the origin too: the identity affine stays
    // on implicit row 0 while the ids get a motion row.
    target.set_motion((0, 5), [4.0, -4.0]);
    push(&mut target, IDENTITY_AFFINE);
    assert_eq!(target.transforms.pending().len(), 3);
    assert_eq!(
        target.motions.pending(),
        &[
            GpuStrokeMotion { ids: [7, 3] },
            GpuStrokeMotion { ids: [0, 5] },
        ]
    );
    let tail = &target.instances.pending()[10..];
    assert_eq!(tail.len(), 2);
    assert!(tail.iter().all(|instance| instance.transform_index == 0));
    assert!(tail.iter().all(|instance| instance.motion_index == 2));

    // 12 segments: 672 B of instances + 96 B of shared transforms + 16 B of
    // shared motion ids, where each segment used to carry an 88-byte row.
    let work = GpuWorkSink::new();
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        Some(&work),
    );
    let events = work.buffer_events();
    assert!(
        events.iter().any(|event| matches!(
            event,
            BufferEvent::Write { usage, size: 256, offset: 0, len: 96 }
                if usage.contains(wgpu::BufferUsages::STORAGE)
        )),
        "{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            BufferEvent::Write { usage, size: 32, offset: 0, len: 16 }
                if usage.contains(wgpu::BufferUsages::STORAGE)
        )),
        "{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            BufferEvent::Write { usage, size: 14336, offset: 0, len: 672 }
                if usage.contains(wgpu::BufferUsages::VERTEX)
        )),
        "{events:?}"
    );
}

#[test]
fn staged_stroke_transforms_and_motions_remap_and_reuse_their_rows() {
    use nana_ui_scene::StrokeCap;

    let (device, _) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let style = || StrokeStyle {
        width: 2.0,
        widths: &[],
        cap: StrokeCap::Round,
        dash: &[],
        dash_offset: 0.0,
        colors: &[],
    };
    let push = |target: &mut MeshPipelineTarget, affine: [f32; 6]| {
        target
            .push_stroke_with_path_length(
                &[[0.0, 0.0], [4.0, 0.0], [8.0, 0.0]],
                style(),
                affine,
                [1.0; 4],
                1.0,
                FragmentClip::PASS,
                0.0,
            )
            .expect("stroke pushed")
    };
    let stage_bit = 1u32 << 31;

    target.begin_frame();
    target.begin_stage();
    target.set_motion((0, 0), [0.0, 0.0]);
    push(&mut target, [1.0, 0.0, 0.0, 1.0, 5.0, 0.0]);
    push(&mut target, [1.0, 0.0, 0.0, 1.0, 5.0, 0.0]);
    target.set_motion((3, 4), [1.0, 2.0]);
    push(&mut target, [2.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert_eq!(target.stage.transforms.len(), 2);
    assert_eq!(target.stage.motions.len(), 1);
    assert_eq!(
        target
            .stage
            .instances
            .iter()
            .map(|instance| instance.transform_index)
            .collect::<Vec<_>>(),
        [
            stage_bit,
            stage_bit,
            stage_bit,
            stage_bit,
            stage_bit | 1,
            stage_bit | 1
        ]
    );
    assert_eq!(
        target
            .stage
            .instances
            .iter()
            .map(|instance| instance.motion_index)
            .collect::<Vec<_>>(),
        [0, 0, 0, 0, stage_bit, stage_bit]
    );

    let first = target.commit_stage(MeshBucketSpan::default());
    assert_eq!((first.transforms.start, first.transforms.len), (0, 2));
    assert_eq!((first.motions.start, first.motions.len), (0, 1));
    assert_eq!(
        target
            .instances
            .pending()
            .iter()
            .map(|instance| instance.transform_index)
            .collect::<Vec<_>>(),
        [1, 1, 1, 1, 2, 2]
    );
    assert_eq!(
        target
            .instances
            .pending()
            .iter()
            .map(|instance| instance.motion_index)
            .collect::<Vec<_>>(),
        [0, 0, 0, 0, 1, 1]
    );
    assert_eq!(
        target.transforms.pending(),
        &[
            GpuStrokeTransform {
                abcd: [1.0, 0.0, 0.0, 1.0],
                ef_origin: [5.0, 0.0, 0.0, 0.0],
            },
            GpuStrokeTransform {
                abcd: [2.0, 0.0, 0.0, 1.0],
                ef_origin: [0.0, 0.0, 1.0, 2.0],
            },
        ]
    );
    assert_eq!(target.motions.pending(), &[GpuStrokeMotion { ids: [3, 4] }]);

    // A rebuilt bucket reuses its previous spans and row indices.
    target.begin_stage();
    target.set_motion((3, 4), [1.0, 2.0]);
    push(&mut target, [2.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let second = target.commit_stage(first);
    assert_eq!((second.transforms.start, second.transforms.len), (0, 1));
    assert_eq!((second.motions.start, second.motions.len), (0, 1));
    assert_eq!(second.instances.start, 0);
    assert_eq!(target.instances.pending()[0].transform_index, 1);
    assert_eq!(target.instances.pending()[0].motion_index, 1);
}

#[test]
fn stroke_shared_transform_and_motion_rows_paint_on_gpu() {
    use nana_ui_scene::StrokeCap;

    let (device, queue) = crate::test_gpu::device();
    let pipeline =
        MeshPipeline::new_with_policy(&device, wgpu::TextureFormat::Rgba8Unorm, None, false);
    let mut target = pipeline.new_target(&device);
    let url_cache = scene_paint::url_texture_cache::UrlTextureCache::default();
    let motion_layout = scene_paint::motion::motion_bind_layout_for_policy(&device, None);
    let motion = scene_paint::motion::dummy_motion_bind_group(
        &device,
        &motion_layout,
        "nana-ui.scene.stroke.state.test.motion",
    );
    let render = |target: &mut MeshPipelineTarget, motion_ids, origin| {
        target.begin_frame();
        target.set_motion(motion_ids, origin);
        let range = target
            .push_stroke_with_path_length(
                &[[0.0, 0.0], [20.0, 0.0]],
                StrokeStyle {
                    width: 4.0,
                    widths: &[],
                    cap: StrokeCap::Round,
                    dash: &[],
                    dash_offset: 0.0,
                    colors: &[],
                },
                [1.0, 0.0, 0.0, 1.0, 22.0, 30.0],
                [1.0, 0.0, 0.0, 1.0],
                1.0,
                FragmentClip::PASS,
                0.0,
            )
            .expect("stroke pushed");
        pipeline.upload(target, &device, &queue, &url_cache, [64, 64], 1.0, None);
        let (texture, view) = crate::scene_paint::tests::test_copy_target(
            &device,
            wgpu::TextureFormat::Rgba8Unorm,
            64,
            64,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("stroke shared state"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pipeline.draw(
                target,
                &mut pass,
                &range,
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
        let pixels =
            crate::scene_paint::tests::readback_rgba(&device, &queue, encoder, &texture, 64, 64);
        let pixel = |x: usize, y: usize| {
            let i = (y * 64 + x) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        let inside = pixel(32, 30);
        assert!(inside[3] > 200, "halfway along the stroke: {inside:?}");
        assert!(
            inside[0] > 200 && inside[1] < 40,
            "stroke keeps its colour: {inside:?}"
        );
        assert_eq!(pixel(8, 8)[3], 0, "the untranslated origin stays clear");
        assert!(pixel(42, 30)[3] > 200, "translated round end cap");
        assert!(pixel(22, 30)[3] > 200, "translated start cap");
    };

    render(&mut target, (0, 0), [0.0, 0.0]);
    render(&mut target, (1, 2), [11.0, -7.0]);
    assert_eq!(target.transforms.pending().len(), 1);
    assert_eq!(target.motions.pending(), &[GpuStrokeMotion { ids: [1, 2] }]);
}
