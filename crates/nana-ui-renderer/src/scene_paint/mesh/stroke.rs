//! Capsule-based antialiased stroke generation (`triangle_solid`) and hit utilities.

use super::*;

pub(in crate::scene_paint) const INITIAL_INSTANCES: usize = 256;
/// Unique `FragmentClip` slots interned per frame. The storage buffer grows
/// to the next power of two past this; strokes are never dropped.
pub(in crate::scene_paint) const INITIAL_CLIPS: usize = 16;
/// Shared stroke transform rows, one per distinct affine + motion origin.
pub(in crate::scene_paint) const INITIAL_TRANSFORMS: usize = 8;
/// Shared stroke motion rows, one per distinct pair of motion ids.
pub(in crate::scene_paint) const INITIAL_MOTIONS: usize = 4;
pub(in crate::scene_paint) const INSTANCES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.triangle.instances",
    std::mem::size_of::<MeshInstance>() as u64,
);
pub(in crate::scene_paint) const TRANSFORMS: BufferKind = BufferKind::storage(
    "nana-ui.scene.triangle.transforms",
    std::mem::size_of::<GpuStrokeTransform>() as u64,
);
pub(in crate::scene_paint) const MOTIONS: BufferKind = BufferKind::storage(
    "nana-ui.scene.triangle.motions",
    std::mem::size_of::<GpuStrokeMotion>() as u64,
);
pub(in crate::scene_paint) const CLIPS: BufferKind = BufferKind::storage(
    "nana-ui.scene.triangle.clips",
    std::mem::size_of::<GpuClipHeader>() as u64,
);
pub(in crate::scene_paint) const CLIP_POLYGONS: BufferKind = BufferKind::storage(
    "nana-ui.scene.triangle.clip_polygons",
    std::mem::size_of::<[[f32; 4]; 4]>() as u64,
);
/// The two share one shrink window, counted while either is at least four
/// times its fit; when it elapses only a buffer that is itself that large
/// shrinks.
pub(in crate::scene_paint) const INSTANCE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_INSTANCES,
    slack: Slack::AtLeast(4),
};
pub(in crate::scene_paint) const CLIP_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_CLIPS,
    slack: Slack::AtLeast(4),
};
pub(in crate::scene_paint) const TRANSFORM_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_TRANSFORMS,
    slack: Slack::AtLeast(4),
};
pub(in crate::scene_paint) const MOTION_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_MOTIONS,
    slack: Slack::AtLeast(4),
};
pub(in crate::scene_paint) const INITIAL_CLIP_POLYGONS: usize = 1;
pub(in crate::scene_paint) const CLIP_POLYGON_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_CLIP_POLYGONS,
    slack: Slack::AtLeast(4),
};
const ROUND_CAP: f32 = 0.0;
const BUTT_CAP: f32 = 1.0;
const MIN_SEGMENT_LEN_SQ: f32 = f32::EPSILON * f32::EPSILON;

pub(in crate::scene_paint) struct StrokeStyle<'a> {
    pub width: f32,
    pub widths: &'a [f32],
    pub cap: StrokeCap,
    pub dash: &'a [f32],
    pub dash_offset: f32,
    pub colors: &'a [[f32; 4]],
}

/// One stroke transform shared by every segment of a range: the affine's
/// linear part, its translation, and the motion origin. Matches
/// `StrokeTransform` in `triangle_solid.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(in crate::scene_paint) struct GpuStrokeTransform {
    pub(super) abcd: [f32; 4],
    /// `xy` = affine translation, `zw` = motion origin.
    pub(super) ef_origin: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuStrokeTransform>() == 32);

/// The row a zero `transform_index` stands for: identity affine, no origin.
pub(in crate::scene_paint) const IDENTITY_STROKE_TRANSFORM: GpuStrokeTransform =
    GpuStrokeTransform {
        abcd: [1.0, 0.0, 0.0, 1.0],
        ef_origin: [0.0; 4],
    };

/// One pair of motion ids shared by every segment of a range. Matches
/// `StrokeMotion` in `triangle_solid.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(in crate::scene_paint) struct GpuStrokeMotion {
    pub(super) ids: [u32; 2],
}

const _: () = assert!(std::mem::size_of::<GpuStrokeMotion>() == 8);

/// Per-segment instance. Clip, transform and motion are all shared rows named
/// by index, not inline records. Color stays on the instance so per-point
/// strokes can differ in one draw. Endpoints/radii stay pre-affine; the shared
/// transform maps the covering quad and inverts in the fragment SDF so a
/// vanilla disc becomes an ellipse under non-uniform scale.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(in crate::scene_paint) struct MeshInstance {
    pub(super) color: [f32; 4],
    pub(super) p0: [f32; 2],
    pub(super) p1: [f32; 2],
    pub(super) radii: [f32; 2],
    pub(super) clip_index: u32,
    pub(super) packed_caps: f32,
    /// Row + 1 in the shared transform table; 0 is the identity affine.
    pub(super) transform_index: u32,
    /// Row + 1 in the shared motion table; 0 is no motion.
    pub(super) motion_index: u32,
}

const _: () = assert!(std::mem::size_of::<MeshInstance>() == 56);
const _: () = assert!(std::mem::offset_of!(MeshInstance, p0) == 16);
const _: () = assert!(std::mem::offset_of!(MeshInstance, p1) == 24);
const _: () = assert!(std::mem::offset_of!(MeshInstance, radii) == 32);
const _: () = assert!(std::mem::offset_of!(MeshInstance, clip_index) == 40);
const _: () = assert!(std::mem::offset_of!(MeshInstance, packed_caps) == 44);
const _: () = assert!(std::mem::offset_of!(MeshInstance, transform_index) == 48);
const _: () = assert!(std::mem::offset_of!(MeshInstance, motion_index) == 52);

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
            transform_index: 0,
            motion_index: 0,
        }
    }
}

pub(in crate::scene_paint) fn cap_code(cap: StrokeCap) -> f32 {
    match cap {
        StrokeCap::Round => ROUND_CAP,
        StrokeCap::Butt | StrokeCap::Square => BUTT_CAP,
    }
}

pub(in crate::scene_paint) fn pack_caps(start: StrokeCap, end: StrokeCap) -> f32 {
    cap_code(start) + 2.0 * cap_code(end)
}

/// Graph / TimeSeries (`pattern: None`: empty dash, empty colors, cap != Square)
/// skip dash and Square expansion. Other attributes share the solid drawable walk.
pub(in crate::scene_paint) fn emit_stroke_instances(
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
    match nana_ui_scene::normalize_dash_pattern(style.dash) {
        nana_ui_scene::DashPattern::Empty => {}
        nana_ui_scene::DashPattern::Solid => append_solid_polyline(
            instances,
            points,
            style.width,
            style.widths,
            style.cap,
            color,
            colors,
        ),
        nana_ui_scene::DashPattern::Cycle(pattern) => append_dashed_stroke_instances(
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

pub(in crate::scene_paint) fn append_stroke_instances(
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

pub(in crate::scene_paint) fn points_coincide(a: [f32; 2], b: [f32; 2]) -> bool {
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
    pattern: &[f64],
    dash_offset: f32,
    path_length: f32,
) {
    let cycle: f64 = pattern.iter().copied().sum();
    if cycle <= f64::EPSILON {
        return;
    }
    let per_point = widths.len() == points.len();
    let per_color = colors.len() == points.len();
    let expand_square = cap == StrokeCap::Square;
    let closed = polyline_is_closed(points, width, widths, per_point);
    let geometric_length = drawable_polyline_length(points, width, widths, per_point);
    let scale = f64::from(dash_path_scale(path_length, geometric_length));
    let dash_offset = f64::from(dash_offset);
    let wrap_join = closed && {
        geometric_length > 1e-4
            && nana_ui_scene::dash_phase_at(dash_offset + 1e-4, pattern, cycle).0
            && nana_ui_scene::dash_phase_at(
                f64::from(geometric_length) * scale + dash_offset - 1e-4,
                pattern,
                cycle,
            )
            .0
    };
    let mut path_s = 0.0f64;
    let mut prev_ended_on_at_vertex = wrap_join;
    let mut current = next_drawable_segment(points, width, widths, per_point, 0);
    while let Some((index, r0, r1)) = current {
        let next = next_drawable_segment(points, width, widths, per_point, index + 1);
        let p0 = points[index];
        let p1 = points[index + 1];
        let r0 = r0.max(0.0);
        let r1 = r1.max(0.0);
        let len = f64::from((p1[0] - p0[0]).hypot(p1[1] - p0[1]));
        let c0 = if per_color { colors[index] } else { color };
        let c1 = if per_color { colors[index + 1] } else { color };
        nana_ui_scene::walk_dashed_segment(
            len,
            path_s,
            scale,
            dash_offset,
            pattern,
            cycle,
            |t0, t1, on, starts_at_vertex, ends_at_vertex| {
                if on {
                    let at_path_start = path_s + t0 * len <= 1e-4;
                    let next_on = if !ends_at_vertex {
                        false
                    } else if next.is_some() {
                        nana_ui_scene::dash_phase_at(
                            (path_s + len) * scale + dash_offset + 1e-4,
                            pattern,
                            cycle,
                        )
                        .0
                    } else {
                        wrap_join
                    };
                    let start_cap = if wrap_join && at_path_start
                        || starts_at_vertex && prev_ended_on_at_vertex
                    {
                        StrokeCap::Butt
                    } else {
                        cap
                    };
                    let end_cap = if ends_at_vertex && next_on {
                        StrokeCap::Butt
                    } else {
                        cap
                    };
                    let (t0, t1) = (t0 as f32, t1 as f32);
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
            },
        );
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
pub(in crate::scene_paint) fn push_polyline_segment(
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
pub(in crate::scene_paint) fn push_capped_segment(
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

pub(in crate::scene_paint) fn square_end(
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
pub(in crate::scene_paint) fn push_segment(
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

pub(in crate::scene_paint) fn segment_is_drawable(
    p0: [f32; 2],
    p1: [f32; 2],
    r0: f32,
    r1: f32,
) -> bool {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let length_sq = dx * dx + dy * dy;
    length_sq.is_finite()
        && length_sq >= MIN_SEGMENT_LEN_SQ
        && r0.is_finite()
        && r1.is_finite()
        && (r0 > 0.0 || r1 > 0.0)
}

pub(in crate::scene_paint) fn intern_clip(
    clips: &mut Vec<GpuClipHeader>,
    polygons: &mut Vec<[[f32; 4]; 4]>,
    intern: &mut HashMap<ClipInternKey, u32>,
    clip: FragmentClip,
) -> u32 {
    let packed = PackedClip::from_fragment(clip);
    match intern.entry(bytemuck::cast(packed)) {
        std::collections::hash_map::Entry::Occupied(slot) => *slot.get(),
        std::collections::hash_map::Entry::Vacant(slot) => {
            let index = clips.len() as u32;
            let mut header = packed.header;
            if packed.has_polygon() {
                header.clip_meta[1] = polygons.len() as u32;
                polygons.push(packed.polygon);
            }
            clips.push(header);
            *slot.insert(index)
        }
    }
}

#[cfg(test)]
pub(in crate::scene_paint) fn stamp_fragment_clip(
    instances: &mut [MeshInstance],
    clips: &mut Vec<GpuClipHeader>,
    polygons: &mut Vec<[[f32; 4]; 4]>,
    intern: &mut HashMap<ClipInternKey, u32>,
    start: usize,
    clip: FragmentClip,
) {
    if start >= instances.len() {
        return;
    }
    let index = intern_clip(clips, polygons, intern, clip);
    for instance in instances.get_mut(start..).into_iter().flatten() {
        instance.clip_index = index;
    }
}

/// CPU covering-fringe / SDF. Same formulas as `triangle_solid.wgsl`
/// (`STROKE_AA_FRINGE`, `hull_half_width`, `covering_corner`, `local_aa_fringe`,
/// `sd_variable_capsule`).
#[cfg(test)]
pub(super) const STROKE_AA_FRINGE: f32 = 1.0;

#[cfg(test)]
pub(in crate::scene_paint) fn hull_half_width(
    along: f32,
    pad0: f32,
    pad1: f32,
    seg_len: f32,
) -> f32 {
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
pub(in crate::scene_paint) fn covering_with_fringe(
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
pub(in crate::scene_paint) fn covering_corner(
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
pub(in crate::scene_paint) fn local_aa_fringe(abcd: [f32; 4], viewport_scale: f32) -> f32 {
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
pub(in crate::scene_paint) fn sd_variable_capsule(
    point: [f32; 2],
    a: [f32; 2],
    b: [f32; 2],
    r0: f32,
    r1: f32,
) -> f32 {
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
pub(in crate::scene_paint) fn sd_stroke(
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
