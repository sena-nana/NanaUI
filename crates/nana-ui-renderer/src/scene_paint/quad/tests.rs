//! Unit and GPU tests for `scene_paint::quad`.

use super::border_image::*;
use super::paint_pack::*;
use super::solid::*;
use super::*;

#[cfg(test)]
fn quad_paint_test_device() -> (wgpu::Device, wgpu::Queue) {
    crate::test_gpu::device()
}

fn push_plain_quad(
    pipeline: &mut QuadPipeline,
    target: &mut QuadPipelineTarget,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    x: f32,
    fragment_clip: scene_paint::clip::FragmentClip,
) -> u32 {
    pipeline
        .push(
            target,
            device,
            queue,
            cache,
            LogicalRect::from_xywh(x, 0.0, 6.0, 6.0),
            LogicalRect::from_xywh(0.0, 0.0, 4096.0, 4096.0),
            fragment_clip,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0; 2],
            Some(nana_ui_core::PaintColor::srgb([0.2, 0.4, 0.8, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &QuadSurfacePaint::default(),
        )
        .expect("plain quad pushed")
}

#[cfg(test)]
#[test]
fn stable_frames_reuse_bind_groups_and_storage_growth_rebinds() {
    let (device, queue) = quad_paint_test_device();
    let pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let url_cache = UrlTextureCache::default();
    let initial = target.fallback_bind_group.as_ref().unwrap().clone();
    for _ in 0..3 {
        target.begin_frame(1.0);
        target.instances.push(SolidInstance::zeroed());
        target.paint.push(GpuQuadPaint::zeroed());
        target.pending_urls.push(None);
        pipeline.upload(
            &mut target,
            &device,
            &queue,
            &url_cache,
            [64, 64],
            1.0,
            None,
        );
        assert_eq!(target.fallback_bind_group.as_ref(), Some(&initial));
    }
    target.begin_frame(1.0);
    let count = target.paint.capacity() + 1;
    target
        .instances
        .pending_mut()
        .resize(count, SolidInstance::zeroed());
    target
        .paint
        .pending_mut()
        .resize(count, GpuQuadPaint::zeroed());
    target.pending_urls.resize(count, None);
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        None,
    );
    assert_ne!(target.fallback_bind_group.as_ref(), Some(&initial));

    let before_row_growth = target.fallback_bind_group.as_ref().unwrap().clone();
    target.begin_frame(1.0);
    target.instances.pending_mut().push(SolidInstance::zeroed());
    target.pending_urls.push(None);
    let row_capacity = target.paint_rows.capacity() + 1;
    target
        .paint_rows
        .pending_mut()
        .resize(row_capacity, [0.0; 4]);
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        None,
    );
    assert_ne!(
        target.fallback_bind_group.as_ref(),
        Some(&before_row_growth)
    );
}

#[test]
fn shared_quad_clips_deduplicate_grow_rebind_and_shrink() {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};
    use crate::scene_paint::util::SHRINK_IDLE_FRAMES;

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut cache = UrlTextureCache::default();

    target.begin_frame(1.0);
    let initial_group = target.fallback_bind_group.clone();
    for index in 0..8 {
        push_plain_quad(
            &mut pipeline,
            &mut target,
            &device,
            &queue,
            &mut cache,
            index as f32 * 8.0,
            scene_paint::clip::FragmentClip::PASS,
        );
    }
    // One clip row and one style row.
    assert_eq!(target.fragments.pending().len(), 2);
    assert!(
        target
            .instances
            .pending()
            .iter()
            .all(|instance| instance.fragment_rows == [0, 1])
    );
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &cache,
        [4096, 4096],
        1.0,
        None,
    );
    assert_eq!(target.fallback_bind_group, initial_group);

    target.begin_frame(1.0);
    let before_growth = target.fallback_bind_group.clone();
    for index in 0..6 {
        let mut clip = scene_paint::clip::FragmentClip::PASS;
        clip.rect = [index as f32 * 8.0, 0.0, 100.0, 100.0];
        push_plain_quad(
            &mut pipeline,
            &mut target,
            &device,
            &queue,
            &mut cache,
            index as f32 * 8.0,
            clip,
        );
    }
    // Six clips and the style they share.
    assert_eq!(target.fragments.pending().len(), 7);
    let growth_work = GpuWorkSink::new();
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &cache,
        [4096, 4096],
        1.0,
        Some(&growth_work),
    );
    assert!(
        growth_work.buffer_events().iter().any(|event| matches!(
            event,
            BufferEvent::Replace { label, size: 384 }
                if *label == "nana-ui.scene.quad.fragments"
        )),
        "seven rows must grow the fragment table to eight"
    );
    assert_ne!(target.fallback_bind_group, before_growth);

    let before_shrink = target.fallback_bind_group.clone();
    let mut shrank = false;
    for _ in 0..SHRINK_IDLE_FRAMES {
        target.begin_frame(1.0);
        let work = GpuWorkSink::new();
        pipeline.upload(
            &mut target,
            &device,
            &queue,
            &cache,
            [4096, 4096],
            1.0,
            Some(&work),
        );
        if work.buffer_events().iter().any(|event| {
            matches!(
                event,
                BufferEvent::Replace { label, size: 192 }
                    if *label == "nana-ui.scene.quad.fragments"
            )
        }) {
            assert_ne!(target.fallback_bind_group, before_shrink);
            shrank = true;
            break;
        }
    }
    assert!(shrank, "idle fragment table must return to four rows");

    target.begin_frame(1.0);
    push_plain_quad(
        &mut pipeline,
        &mut target,
        &device,
        &queue,
        &mut cache,
        0.0,
        scene_paint::clip::FragmentClip::PASS,
    );
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &cache,
        [4096, 4096],
        1.0,
        None,
    );
    assert_eq!(target.fragments.pending().len(), 2);
    assert_eq!(target.instances.pending()[0].fragment_rows, [0, 1]);
}

#[test]
fn staged_quad_clips_deduplicate_relocate_and_remap_instances() {
    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut cache = UrlTextureCache::default();
    let clip = |x: f32| {
        let mut clip = scene_paint::clip::FragmentClip::PASS;
        clip.rect = [x, 0.0, 100.0, 100.0];
        clip
    };
    let mut push =
        |target: &mut QuadPipelineTarget, pipeline: &mut QuadPipeline, x: f32, fragment_clip| {
            push_plain_quad(
                pipeline,
                target,
                &device,
                &queue,
                &mut cache,
                x,
                fragment_clip,
            );
        };

    target.begin_frame(1.0);
    target.begin_stage();
    push(
        &mut target,
        &mut pipeline,
        0.0,
        scene_paint::clip::FragmentClip::PASS,
    );
    push(
        &mut target,
        &mut pipeline,
        8.0,
        scene_paint::clip::FragmentClip::PASS,
    );
    let first = target.commit_stage(QuadBucketSpan::default());
    assert_eq!(first.fragments.start, 0);
    assert_eq!(first.fragments.len, 2);
    assert_eq!(first.fragments.cap, 2);
    assert!(
        target.instances.pending()[..2]
            .iter()
            .all(|instance| instance.fragment_rows == [0, 1])
    );

    target.begin_stage();
    push(&mut target, &mut pipeline, 0.0, clip(10.0));
    push(&mut target, &mut pipeline, 8.0, clip(20.0));
    let second = target.commit_stage(first);
    // Two clips and their one style outgrow the first commit's two rows.
    assert_eq!(second.fragments.start, 2);
    assert_eq!(second.fragments.len, 3);
    assert_eq!(second.fragments.cap, 4);
    let start = second.instances.start as usize;
    assert_eq!(target.instances.pending()[start].fragment_rows, [2, 3]);
    assert_eq!(target.instances.pending()[start + 1].fragment_rows, [4, 3]);

    target.release_bucket(second);
    target.begin_stage();
    push(&mut target, &mut pipeline, 0.0, clip(30.0));
    let third = target.commit_stage(QuadBucketSpan::default());
    assert_eq!(third.fragments.start, 0);
    assert_eq!(
        target.instances.pending()[third.instances.start as usize].fragment_rows,
        [0, 1]
    );
}

/// One frame of `plain` solid quads, then `gradients` quads each with a
/// paint row of its own, uploaded through a sink; returns what the sink was
/// asked to do to the target's buffers, in order. `tinted` gives one plain
/// quad another color (one instance changes), `turned` gives one gradient
/// another angle (one paint row changes).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn quad_buffer_events(
    pipeline: &mut QuadPipeline,
    target: &mut QuadPipelineTarget,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    plain: usize,
    gradients: usize,
    tinted: Option<usize>,
    turned: Option<usize>,
) -> Vec<String> {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient, PaintColor};

    let mut url_cache = UrlTextureCache::default();
    let clip = LogicalRect::from_xywh(0.0, 0.0, 4096.0, 4096.0);
    target.begin_frame(1.0);
    for index in 0..plain + gradients {
        let bounds = LogicalRect::from_xywh(
            (index % 64) as f32 * 8.0,
            (index / 64) as f32 * 8.0,
            6.0,
            6.0,
        );
        let gradient = index.checked_sub(plain);
        let surface =
            gradient.map_or_else(QuadSurfacePaint::default, |gradient| QuadSurfacePaint {
                background_image: Some(BackgroundImage::Gradient(CssGradient::Linear(
                    LinearGradient {
                        angle_deg: gradient as f32
                            + if turned == Some(gradient) { 0.5 } else { 0.0 },
                        stops: vec![
                            GradientStop {
                                position: 0.0,
                                color: [1.0, 0.0, 0.0, 1.0].into(),
                            },
                            GradientStop {
                                position: 1.0,
                                color: [0.0, 0.0, 1.0, 1.0].into(),
                            },
                        ],
                    },
                ))),
                ..Default::default()
            });
        let blue = if tinted == Some(index) { 0.1 } else { 0.8 };
        let background = gradient
            .is_none()
            .then(|| PaintColor::srgb([0.2, 0.4, blue, 1.0]));
        pipeline
            .push(
                target,
                device,
                queue,
                &mut url_cache,
                bounds,
                clip,
                scene_paint::clip::FragmentClip::PASS,
                scene_paint::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                background,
                None,
                0.0,
                [0.0; 4],
                None,
                1.0,
                &surface,
            )
            .expect("quad pushed");
    }
    let sink = GpuWorkSink::new();
    pipeline.upload(
        target,
        device,
        queue,
        &url_cache,
        [4096, 4096],
        1.0,
        Some(&sink),
    );
    sink.buffer_events()
        .into_iter()
        .map(|event| match event {
            BufferEvent::Replace { label, size } => format!("replace {label} {size}"),
            BufferEvent::Write {
                usage,
                size,
                offset,
                len,
            } => {
                let buffer = if usage.contains(wgpu::BufferUsages::VERTEX) {
                    "instances"
                } else if usage.contains(wgpu::BufferUsages::STORAGE) {
                    "paint"
                } else {
                    "uniforms"
                };
                format!("write {buffer}/{size} {offset}+{len}")
            }
        })
        .collect()
}

/// Every replacement and write the two buffers cost, frame by frame, across
/// growth, both shrink windows and frames that change one row. The offsets
/// and lengths are the record: two writes are not one write of their sum.
#[cfg(test)]
#[test]
fn the_instance_and_paint_buffers_are_replaced_and_written_only_as_frames_need() {
    use scene_paint::util::SHRINK_IDLE_FRAMES;

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut frame = |plain, gradients, tinted, turned| {
        quad_buffer_events(
            &mut pipeline,
            &mut target,
            &device,
            &queue,
            plain,
            gradients,
            tinted,
            turned,
        )
    };
    let nothing: [&str; 0] = [];
    let mut log = Vec::new();
    let mut step = |name: &str, events: Vec<String>| {
        log.push(format!("{name}: {}", events.join("; ")));
    };

    step("first", frame(10, 3, None, None));
    step("same", frame(10, 3, None, None));
    step("one instance", frame(10, 3, Some(5), None));
    step("one paint row", frame(10, 3, Some(5), Some(1)));
    step("empty", frame(0, 0, None, None));
    step("after empty", frame(10, 3, Some(5), Some(1)));
    step("instances grow", frame(300, 3, None, None));
    step("paint grows", frame(300, 20, None, None));
    step("both grow", frame(2000, 40, None, None));
    // 2048 instances are oversized for 103; 64 paint rows are oversized for
    // 21 only from 128 up. The window is the pair's.
    step("smaller", frame(100, 20, None, None));
    for idle in 2..SHRINK_IDLE_FRAMES {
        assert_eq!(
            frame(100, 20, None, None),
            nothing,
            "oversized frame {idle}"
        );
    }
    step("window elapsed", frame(100, 20, None, None));
    step("settled", frame(100, 20, None, None));
    for _ in 0..2 * SHRINK_IDLE_FRAMES {
        assert_eq!(frame(100, 20, None, None), nothing);
    }
    // A target that stops drawing: instances above their floor, paint rows
    // above theirs.
    step("grown again", frame(300, 20, None, None));
    for idle in 1..SHRINK_IDLE_FRAMES {
        assert_eq!(frame(0, 0, None, None), nothing, "idle frame {idle}");
    }
    step("idle window elapsed", frame(0, 0, None, None));
    for _ in 0..2 * SHRINK_IDLE_FRAMES {
        assert_eq!(frame(0, 0, None, None), nothing);
    }
    step("after idle", frame(10, 3, None, None));

    // One window for the pair: sixty frames in which only the instances are
    // oversized, then sixty in which only the paint rows are, and it elapses.
    step("both grow again", frame(2000, 40, None, None));
    step("instances oversized", frame(100, 40, None, None));
    for _ in 1..SHRINK_IDLE_FRAMES / 2 {
        assert_eq!(frame(100, 40, None, None), nothing);
    }
    step("paint oversized", frame(1500, 3, None, None));
    for _ in 2..SHRINK_IDLE_FRAMES / 2 {
        assert_eq!(frame(1500, 3, None, None), nothing);
    }
    step("shared window elapsed", frame(1500, 3, None, None));
    // And one idle window: the instances settled at their floor, the paint
    // rows above theirs.
    step("paint grows alone", frame(10, 20, None, None));
    for _ in 2..SHRINK_IDLE_FRAMES {
        assert_eq!(frame(10, 20, None, None), nothing);
    }
    step("instances settle", frame(10, 20, None, None));
    for _ in 1..SHRINK_IDLE_FRAMES {
        assert_eq!(frame(0, 0, None, None), nothing);
    }
    step("shared idle window elapsed", frame(0, 0, None, None));

    // 120-byte instances; 192-byte paint rows plus separate stop, shared vec4
    // row and fragment tables, with the first paint row reserved.
    let expected = [
        "first: write uniforms/80 0+80; replace nana-ui.scene.quad.paint_stops 128; write instances/30720 0+1560; write paint/3072 0+768; write paint/128 0+120; write paint/192 0+96",
        "same: ",
        "one instance: write instances/30720 576+64",
        "one paint row: write paint/3072 384+64",
        // A frame without quads writes nothing and forgets nothing.
        "empty: ",
        "after empty: ",
        "instances grow: replace nana-ui.scene.quad.instances 61440; \
         write instances/61440 0+36360; write paint/3072 384+64",
        "paint grows: replace nana-ui.scene.quad.paint 6144; \
         replace nana-ui.scene.quad.paint_stops 1024; \
         write instances/61440 36352+2048; write paint/6144 0+4032; write paint/1024 0+800",
        "both grow: replace nana-ui.scene.quad.instances 245760; \
         replace nana-ui.scene.quad.paint 12288; \
         replace nana-ui.scene.quad.paint_stops 2048; \
         write instances/245760 0+244800; write paint/12288 0+7872; write paint/2048 0+1600",
        "smaller: write instances/245760 11968+2432",
        // All three buffers are brought to fit together.
        "window elapsed: replace nana-ui.scene.quad.instances 30720; \
         replace nana-ui.scene.quad.paint 6144; \
         replace nana-ui.scene.quad.paint_stops 1024; \
         write instances/30720 0+14400; write paint/6144 0+4032; write paint/1024 0+800",
        "settled: ",
        "grown again: replace nana-ui.scene.quad.instances 61440; \
         write instances/61440 0+38400",
        // Back to all floors, without a write.
        "idle window elapsed: replace nana-ui.scene.quad.instances 30720; \
         replace nana-ui.scene.quad.paint 3072; \
         replace nana-ui.scene.quad.paint_stops 64",
        "after idle: replace nana-ui.scene.quad.paint_stops 128; \
         write instances/30720 0+1560; write paint/3072 0+768; write paint/128 0+120",
        "both grow again: replace nana-ui.scene.quad.instances 245760; \
         replace nana-ui.scene.quad.paint 12288; \
         replace nana-ui.scene.quad.paint_stops 2048; \
         write instances/245760 0+244800; write paint/12288 0+7872; write paint/2048 0+1600",
        "instances oversized: write instances/245760 11968+4800",
        "paint oversized: write instances/245760 11968+168392",
        // Only the paint buffers are off their fit by now, and it was the
        // instances that started the count.
        "shared window elapsed: replace nana-ui.scene.quad.paint 3072; \
         replace nana-ui.scene.quad.paint_stops 128; \
         write paint/3072 0+768; write paint/128 0+120",
        "paint grows alone: replace nana-ui.scene.quad.paint 6144; \
         replace nana-ui.scene.quad.paint_stops 1024; \
         write instances/245760 1152+2432; write paint/6144 0+4032; write paint/1024 0+800",
        "instances settle: replace nana-ui.scene.quad.instances 30720; \
         write instances/30720 0+3600",
        "shared idle window elapsed: replace nana-ui.scene.quad.paint 3072; \
         replace nana-ui.scene.quad.paint_stops 64",
    ];
    assert_eq!(log, expected, "\n{}\n", log.join("\n"));
}

#[test]
fn gpu_paint_storage_pays_for_its_own_stops_only() {
    let make_stops = |count| -> Vec<nana_ui_core::GradientStop> {
        (0..count)
            .map(|index| nana_ui_core::GradientStop {
                position: index as f32 / (count - 1).max(1) as f32,
                color: [0.2, 0.4, 0.6, 0.8].into(),
            })
            .collect()
    };

    let mut pool = Vec::new();
    let mut rows = Vec::new();
    let plain = push_gpu_paint(&QuadPaintData::default(), &mut pool, &mut rows);
    assert_eq!(pool.len(), 0);
    assert_eq!(rows.len(), 0);
    assert_eq!(std::mem::size_of_val(&plain), 192);
    assert_eq!(std::mem::size_of::<QuadPaintData>(), 544);

    let mut gradient = QuadPaintData {
        flags: PAINT_GRADIENT,
        ..Default::default()
    };
    pack_gradient_stops(&mut gradient, &make_stops(2));
    pool.clear();
    rows.clear();
    push_gpu_paint(&gradient, &mut pool, &mut rows);
    assert_eq!(pool.len() * 4, 40);
    assert_eq!(192 + pool.len() * 4, 232);

    let mut masked = gradient;
    masked.flags |= PAINT_MASK;
    pack_mask_stops(&mut masked, &make_stops(2));
    pool.clear();
    push_gpu_paint(&masked, &mut pool, &mut rows);
    assert_eq!(pool.len() * 4, 56);
    assert_eq!(192 + pool.len() * 4, 248);

    let mut full = QuadPaintData {
        flags: PAINT_GRADIENT | PAINT_MASK,
        ..Default::default()
    };
    pack_gradient_stops(&mut full, &make_stops(8));
    pack_mask_stops(&mut full, &make_stops(8));
    pool.clear();
    push_gpu_paint(&full, &mut pool, &mut rows);
    assert_eq!(pool.len(), 8 * 5 + 8 * 2);
    assert_eq!(192 + pool.len() * 4, 416, "no regression at maximum stops");

    let polygon = QuadPaintData {
        flags: PAINT_POLYGON,
        polygon_count: 4,
        ..Default::default()
    };
    pool.clear();
    rows.clear();
    let first = push_gpu_paint(&polygon, &mut pool, &mut rows);
    assert_eq!(first.polygon_count, 4);
    assert_eq!(rows.len(), 4);
    assert_eq!(192 + rows.len() * 16, 256);

    let second = push_gpu_paint(&polygon, &mut pool, &mut rows);
    assert_eq!(second.polygon_count, (4 << 4) | 4);
    assert_eq!(rows.len(), 8);

    full.flags |= PAINT_POLYGON;
    full.polygon_count = 8;
    pool.clear();
    rows.clear();
    let worst = push_gpu_paint(&full, &mut pool, &mut rows);
    assert_eq!(worst.polygon_count, 8);
    assert_eq!(pool.len(), 8 * 5 + 8 * 2);
    assert_eq!(rows.len(), 4);
    assert_eq!(
        192 + pool.len() * 4 + rows.len() * 16,
        480,
        "no regression at maximum stops plus a polygon clip"
    );

    let masked = QuadPaintData {
        flags: PAINT_PRESENTATION_MASK,
        url_tex_index: 3,
        presentation0: [0.25, 1.0, 0.0, 0.0],
        target0: [2.0, 3.0, 16.0, 12.0],
        ..Default::default()
    };
    rows.clear();
    let first_mask = push_gpu_paint(&masked, &mut pool, &mut rows);
    assert_eq!(first_mask.url_tex_index, 3 | 4);
    assert_eq!(rows.len(), 4);
    let second_mask = push_gpu_paint(&masked, &mut pool, &mut rows);
    assert_eq!(second_mask.url_tex_index, 3 | 4 | (4 << 3));
    assert_eq!(rows.len(), 8);
    assert_eq!(
        192 + 4 * 16,
        256,
        "a presentation mask keeps the old footprint"
    );

    full.flags |= PAINT_PRESENTATION_MASK;
    pool.clear();
    rows.clear();
    let combined = push_gpu_paint(&full, &mut pool, &mut rows);
    assert_eq!(combined.polygon_count, 8);
    assert_eq!(combined.url_tex_index, 4 | (4 << 3));
    assert_eq!(rows.len(), 8);
    assert_eq!(
        192 + pool.len() * 4 + rows.len() * 16,
        544,
        "polygons and masks share the row pool without overlapping"
    );
}

/// Quads share a clip row whatever their borders, and a style row whatever
/// their clips: a list whose every border differs still holds one clip.
#[test]
fn quad_clips_and_styles_are_shared_apart() {
    let (device, _) = quad_paint_test_device();
    let pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    target.begin_frame(1.0);
    let clip = |x: f32| {
        let mut clip = scene_paint::clip::FragmentClip::PASS;
        clip.rect = [x, 8.0, 200.0, 120.0];
        clip_row(clip)
    };
    let blue = [0.2, 0.4, 0.8, 1.0];
    let shadow = [0.1, 0.2, 0.3, 0.4];
    let shared_clip = target.intern_fragment_row(clip(4.0));
    let style = target.intern_fragment_row(style_row(blue, [2.0; 4], [0.0; 4]));
    let wider = target.intern_fragment_row(style_row(blue, [3.0; 4], [0.0; 4]));
    let shadowed = target.intern_fragment_row(style_row(blue, [2.0; 4], shadow));
    let other_clip = target.intern_fragment_row(clip(5.0));
    assert_eq!(
        [shared_clip, style, wider, shadowed, other_clip],
        [0, 1, 2, 3, 4],
        "each distinct clip or style is a row of its own"
    );
    assert_eq!(target.intern_fragment_row(clip(4.0)), shared_clip);
    assert_eq!(
        target.intern_fragment_row(style_row(blue, [2.0; 4], [0.0; 4])),
        style
    );
    assert_eq!(target.fragments.pending().len(), 5);
    assert_eq!(target.fragments.pending()[wider as usize][1], [3.0; 4]);
    assert_eq!(target.fragments.pending()[shadowed as usize][2], shadow);
}

#[test]
fn staged_paints_move_their_headers_and_stops_and_remap_instances() {
    let (device, _) = quad_paint_test_device();
    let pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    target.begin_frame(1.0);

    let stops = |count| -> Vec<nana_ui_core::GradientStop> {
        (0..count)
            .map(|index| nana_ui_core::GradientStop {
                position: index as f32 / (count - 1).max(1) as f32,
                color: [0.2, 0.4, 0.6, 0.8].into(),
            })
            .collect()
    };
    let gradient = |angle: f32, count| {
        let mut paint = QuadPaintData {
            flags: PAINT_GRADIENT,
            grad_angle: angle,
            ..Default::default()
        };
        pack_gradient_stops(&mut paint, &stops(count));
        paint
    };
    let add = |target: &mut QuadPipelineTarget, paint: QuadPaintData| {
        let paint_index = target.intern_paint_slot(paint);
        let mut instance = SolidInstance::zeroed();
        instance.snap_paint = [0, paint_index];
        target.push_instance_row(None, instance);
    };

    target.begin_stage();
    add(&mut target, gradient(1.0, 2));
    add(&mut target, gradient(2.0, 2));
    let first = target.commit_stage(QuadBucketSpan::default());
    assert_eq!(first.paint.start, 1);
    assert_eq!(first.paint.len, 2);
    assert_eq!(first.paint_stops.start, 0);
    assert_eq!(first.paint_stops.len, 20);
    assert_eq!(first.paint_stops.cap, 20);

    let mut full = gradient(3.0, 8);
    full.flags |= PAINT_MASK;
    full.grad_radial_shape = 1;
    full.mask_radial_shape = 1;
    pack_mask_stops(&mut full, &stops(8));
    target.begin_stage();
    add(&mut target, full);
    add(&mut target, gradient(4.0, 2));
    add(&mut target, gradient(5.0, 2));
    let second = target.commit_stage(first);
    assert_eq!(second.paint.start, 3);
    assert_eq!(second.paint.len, 3);
    assert_eq!(second.paint.cap, 4);
    assert_eq!(second.paint_stops.start, 20);
    assert_eq!(second.paint_stops.len, 76);
    assert_eq!(second.paint_stops.cap, 128);
    let headers = target.paint.pending();
    assert_eq!(headers[3].grad_stop_start, 20 | (1 << 31));
    assert_eq!(headers[3].mask_stop_start, 60 | (1 << 31));
    assert_eq!(headers[4].grad_stop_start, 76);
    assert_eq!(headers[5].grad_stop_start, 86);
    let instances = target.instances.pending();
    assert_eq!(instances[2].snap_paint[1], 3);
    assert_eq!(instances[3].snap_paint[1], 4);
    assert_eq!(instances[4].snap_paint[1], 5);

    target.release_bucket(second);
    target.begin_stage();
    add(&mut target, gradient(6.0, 2));
    let third = target.commit_stage(QuadBucketSpan::default());
    assert_eq!(third.paint.start, 1);
    assert_eq!(third.paint_stops.start, 0);
    assert_eq!(third.instances.start, 0);
}

#[test]
fn staged_polygon_rows_are_packed_and_relocated_with_their_headers() {
    let (device, _) = quad_paint_test_device();
    let pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    target.begin_frame(1.0);

    let polygon = |offset: f32, count: usize| -> (QuadPaintData, [[f32; 4]; 4]) {
        let mut points = [[0.0; 2]; 8];
        for (index, point) in points.iter_mut().take(count).enumerate() {
            let index = index as f32;
            *point = [offset + index * 0.1, offset + index * 0.05];
        }
        let packed = scene_paint::clip::pack_polygon(&points, count as u8);
        let paint = QuadPaintData {
            flags: PAINT_POLYGON,
            polygon_count: count as u32,
            poly0: packed[0],
            poly1: packed[1],
            poly2: packed[2],
            poly3: packed[3],
            ..Default::default()
        };
        (paint, packed)
    };
    let add = |target: &mut QuadPipelineTarget, paint: QuadPaintData| {
        let paint_index = target.intern_paint_slot(paint);
        let mut instance = SolidInstance::zeroed();
        instance.snap_paint = [0, paint_index];
        target.push_instance_row(None, instance);
    };

    let (first_paint, first_packed) = polygon(0.0, 4);
    let (second_paint, second_packed) = polygon(1.0, 5);
    target.begin_stage();
    add(&mut target, first_paint);
    add(&mut target, second_paint);
    let first = target.commit_stage(QuadBucketSpan::default());
    assert_eq!(first.paint_rows.start, 0);
    assert_eq!(first.paint_rows.len, 8);
    assert_eq!(first.paint_rows.cap, 8);
    let headers = target.paint.pending();
    assert_eq!(headers[1].polygon_count, 4);
    assert_eq!(headers[2].polygon_count, (4 << 4) | 5);
    let rows = target.paint_rows.pending();
    assert_eq!(&rows[..4], &first_packed);
    assert_eq!(&rows[4..8], &second_packed);

    target.begin_stage();
    add(&mut target, polygon(2.0, 6).0);
    add(&mut target, polygon(3.0, 3).0);
    add(&mut target, polygon(4.0, 4).0);
    let second = target.commit_stage(first);
    assert_eq!(second.paint_rows.start, 8);
    assert_eq!(second.paint_rows.len, 12);
    assert_eq!(second.paint_rows.cap, 16);
    let headers =
        &target.paint.pending()[second.paint.start as usize..second.paint.start as usize + 3];
    assert_eq!(headers[0].polygon_count, (8 << 4) | 6);
    assert_eq!(headers[1].polygon_count, (12 << 4) | 3);
    assert_eq!(headers[2].polygon_count, (16 << 4) | 4);

    target.release_bucket(second);
    target.begin_stage();
    add(&mut target, polygon(5.0, 3).0);
    let third = target.commit_stage(QuadBucketSpan::default());
    assert_eq!(third.paint_rows.start, 0);
    assert_eq!(third.paint_rows.len, 4);
    assert_eq!(third.paint_rows.cap, 4);
    assert_eq!(
        target.paint.pending()[third.paint.start as usize].polygon_count,
        3
    );
}

#[test]
fn staged_presentation_masks_move_with_their_headers_and_preserve_url_bits() {
    let (device, _) = quad_paint_test_device();
    let pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    target.begin_frame(1.0);
    let masked = |slot: f32| QuadPaintData {
        flags: PAINT_PRESENTATION_MASK | PAINT_URL,
        url_tex_index: 1,
        presentation0: [slot, 1.0, 0.0, 0.0],
        target0: [slot * 4.0, 2.0, 20.0, 12.0],
        ..Default::default()
    };

    target.begin_stage();
    for slot in 0..2 {
        target.intern_paint_slot(masked(slot as f32));
    }
    let first = target.commit_stage(QuadBucketSpan::default());
    assert_eq!(first.paint_rows.start, 0);
    assert_eq!(first.paint_rows.len, 8);
    assert_eq!(first.paint_rows.cap, 8);
    assert_eq!(
        target.paint.pending()[first.paint.start as usize].url_tex_index,
        1 | 4
    );
    assert_eq!(
        target.paint.pending()[first.paint.start as usize + 1].url_tex_index,
        1 | 4 | (4 << 3)
    );

    target.begin_stage();
    for slot in 2..5 {
        target.intern_paint_slot(masked(slot as f32));
    }
    let second = target.commit_stage(first);
    assert_eq!(second.paint_rows.start, 8);
    assert_eq!(second.paint_rows.len, 12);
    assert_eq!(second.paint_rows.cap, 16);
    let headers =
        &target.paint.pending()[second.paint.start as usize..second.paint.start as usize + 3];
    assert_eq!(headers[0].url_tex_index, 1 | 4 | (8 << 3));
    assert_eq!(headers[1].url_tex_index, 1 | 4 | (12 << 3));
    assert_eq!(headers[2].url_tex_index, 1 | 4 | (16 << 3));
}

/// A target drawing no quad still learns its size: the uniforms are written
/// before the frame is found empty, and nothing else is.
#[cfg(test)]
#[test]
fn an_empty_frame_at_a_new_size_writes_the_uniforms_alone() {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let first = quad_buffer_events(
        &mut pipeline,
        &mut target,
        &device,
        &queue,
        4,
        0,
        None,
        None,
    );
    assert_eq!(first.len(), 4, "{first:?}");
    let url_cache = UrlTextureCache::default();
    let mut empty_frame = |size: [u32; 2]| {
        target.begin_frame(1.0);
        let sink = GpuWorkSink::new();
        pipeline.upload(
            &mut target,
            &device,
            &queue,
            &url_cache,
            size,
            1.0,
            Some(&sink),
        );
        sink.buffer_events()
    };
    assert_eq!(empty_frame([4096, 4096]), []);
    let resized = empty_frame([640, 480]);
    assert!(
        matches!(
            resized[..],
            [BufferEvent::Write {
                usage,
                offset: 0,
                len,
                ..
            }] if usage.contains(wgpu::BufferUsages::UNIFORM)
                && len == std::mem::size_of::<Uniforms>()
        ),
        "{resized:?}"
    );
    assert_eq!(empty_frame([640, 480]), []);
}

/// What sits beside each buffer is sized by the busiest frame too: the
/// per-instance vectors, and the table that interns paint rows. A snap that
/// replaces a buffer gives their room back with it, and not before.
#[cfg(test)]
#[test]
fn a_snap_gives_back_the_room_beside_each_buffer() {
    use scene_paint::util::SHRINK_IDLE_FRAMES;

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut frame = |target: &mut QuadPipelineTarget, plain, gradients| {
        quad_buffer_events(
            &mut pipeline,
            target,
            &device,
            &queue,
            plain,
            gradients,
            None,
            None,
        )
    };
    // A buffer that grows leaves them the room they have.
    frame(&mut target, 100, 0);
    target.pending_urls.reserve(5000);
    frame(&mut target, 2000, 100);
    assert!(target.pending_urls.capacity() >= 5000);
    target.pending_materials.reserve(2000);
    let interned = target.paint_intern.capacity();
    assert!(interned >= 100);
    for _ in 1..SHRINK_IDLE_FRAMES {
        frame(&mut target, 100, 3);
        assert!(target.pending_urls.capacity() >= 2000);
        assert!(target.pending_materials.capacity() >= 2000);
        assert_eq!(target.paint_intern.capacity(), interned);
        assert_eq!(target.paint_intern.len(), 3);
    }
    // The window elapses: 256 instances, 16 paint rows and their stop table.
    let snapped = frame(&mut target, 100, 3);
    assert_eq!(
        snapped
            .iter()
            .filter(|event| event.starts_with("replace"))
            .count(),
        3
    );
    assert_eq!(target.pending_urls.capacity(), 256);
    assert_eq!(target.pending_materials.capacity(), 256);
    assert!(target.paint_intern.is_empty());
    assert!(target.paint_intern.capacity() < interned);
}

/// The bind groups a target keeps per image name its paint buffer and the
/// image's view: they go when either is replaced, and stay otherwise.
#[cfg(test)]
#[test]
fn image_bind_groups_follow_the_paint_buffer_and_the_published_images() {
    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let url_cache = UrlTextureCache::default();
    let mut frame = |target: &mut QuadPipelineTarget, gradients: usize| {
        quad_buffer_events(
            &mut pipeline,
            target,
            &device,
            &queue,
            1,
            gradients,
            None,
            None,
        );
        // Name an image on the frame's first quad and bind it.
        target.pending_urls[0] = Some("tile.png".to_string());
        pipeline.upload(target, &device, &queue, &url_cache, [4096, 4096], 1.0, None);
        (
            target.url_bind_groups["tile.png"].clone(),
            target.fallback_bind_group.clone().expect("fallback bound"),
        )
    };
    let first = frame(&mut target, 3);
    assert_eq!(
        frame(&mut target, 3),
        first,
        "a stable frame keeps its bindings"
    );

    target.invalidate_image_bindings();
    let republished = frame(&mut target, 3);
    assert_ne!(republished.0, first.0, "a published image is bound anew");
    assert_eq!(republished.1, first.1, "the fallback names no image");

    // Seventeen paint rows outgrow the first sixteen.
    let grown = frame(&mut target, 20);
    assert_ne!(
        grown.0, republished.0,
        "the image binding names the new paint buffer"
    );
    assert_ne!(grown.1, republished.1, "and so does the fallback");
    assert_eq!(frame(&mut target, 20), grown);
}

/// When a target's image bind groups are dropped and built again, frame by
/// frame: with the paint buffer they name or the image they sample, and
/// with nothing else.
#[cfg(test)]
#[test]
fn image_bind_groups_are_rebuilt_only_with_the_paint_buffer_or_a_published_image() {
    use crate::scene_paint::util::SHRINK_IDLE_FRAMES;

    let idle = SHRINK_IDLE_FRAMES as usize;
    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let url_cache = UrlTextureCache::default();
    let mut held: (Option<wgpu::BindGroup>, Option<wgpu::BindGroup>) = (None, None);
    // (name, plain quads, gradients, an image was published first, frames)
    let steps = [
        ("first", 1, 3, false, 2),
        ("published", 1, 3, true, 1),
        ("after it", 1, 3, false, 1),
        ("grown", 1, 200, false, 2),
        ("fewer", 1, 3, false, idle + 1),
        ("grown again", 1, 200, false, 2),
        ("no image", 0, 0, false, idle + 1),
        ("published, no image", 0, 0, true, 1),
        ("again", 1, 3, false, 2),
    ];
    let mut trace: Vec<String> = Vec::new();
    for (name, plain, gradients, published, frames) in steps {
        let mut last: Option<(String, usize)> = None;
        for _ in 0..frames {
            if published {
                target.invalidate_image_bindings();
            }
            quad_buffer_events(
                &mut pipeline,
                &mut target,
                &device,
                &queue,
                plain,
                gradients,
                None,
                None,
            );
            if plain + gradients > 0 {
                // Name an image on the frame's first quad and bind it.
                target.pending_urls[0] = Some("tile.png".to_string());
                pipeline.upload(
                    &mut target,
                    &device,
                    &queue,
                    &url_cache,
                    [4096, 4096],
                    1.0,
                    None,
                );
            }
            let now = (
                target.fallback_bind_group.clone(),
                target.url_bind_groups.get("tile.png").cloned(),
            );
            let say = |was: &Option<wgpu::BindGroup>, is: &Option<wgpu::BindGroup>| match (was, is)
            {
                (_, None) => "none",
                (Some(was), Some(is)) if was == is => "kept",
                _ => "new",
            };
            let line = format!(
                "fallback {}, image {}",
                say(&held.0, &now.0),
                say(&held.1, &now.1)
            );
            held = now;
            match &mut last {
                Some((same, count)) if *same == line => *count += 1,
                _ => {
                    if let Some((line, count)) = last.take() {
                        trace.push(format!("{name} x{count}: {line}"));
                    }
                    last = Some((line, 1));
                }
            }
        }
        if let Some((line, count)) = last {
            trace.push(format!("{name} x{count}: {line}"));
        }
    }
    assert_eq!(
        trace,
        [
            "first x1: fallback new, image new",
            "first x1: fallback kept, image kept",
            "published x1: fallback kept, image new",
            "after it x1: fallback kept, image kept",
            "grown x1: fallback new, image new",
            "grown x1: fallback kept, image kept",
            "fewer x59: fallback kept, image kept",
            "fewer x1: fallback new, image new",
            "fewer x61: fallback kept, image kept",
            "grown again x1: fallback new, image new",
            "grown again x1: fallback kept, image kept",
            "no image x119: fallback kept, image kept",
            "no image x1: fallback new, image none",
            "no image x1: fallback kept, image none",
            "published, no image x1: fallback kept, image none",
            "again x1: fallback new, image new",
            "again x1: fallback kept, image kept",
        ]
    );
}

#[cfg(test)]
#[test]
fn plain_rounded_uniform_border_and_outer_shadow_quads_share_slot_zero() {
    use nana_ui_core::PaintColor;

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut url_cache = UrlTextureCache::default();
    assert_eq!(target.paint.capacity(), INITIAL_PAINT_CAPACITY);

    target.begin_frame(1.0);
    for i in 0..1000u32 {
        // Transform motion id is vertex-only and must not force a QuadPaintData slot.
        target.set_motion((if i % 2 == 0 { 0 } else { 3 }, 0), [10.0, 10.0]);
        let color = PaintColor::srgb([(i % 7) as f32 / 6.0, 0.3, 0.7, 1.0]);
        let border = PaintColor::srgb([0.1, 0.2, 0.3, 1.0]);
        let idx = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut url_cache,
                LogicalRect {
                    x: (i % 20) as f32 * 4.0,
                    y: (i / 20) as f32 * 4.0,
                    width: 32.0,
                    height: 24.0,
                },
                LogicalRect {
                    x: 0.0,
                    y: 0.0,
                    width: 400.0,
                    height: 400.0,
                },
                scene_paint::clip::FragmentClip::PASS,
                scene_paint::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                Some(color),
                Some(border),
                2.0,
                [6.0; 4],
                Some(ComponentElevation {
                    offset_x: 1.0,
                    offset_y: 2.0,
                    blur_radius: 4.0,
                    spread_radius: 1.0,
                    color: PaintColor::srgb([0.0, 0.0, 0.0, 0.5]),
                    inset: false,
                }),
                1.0,
                &QuadSurfacePaint::default(),
            )
            .expect("plain quad pushed");
        assert_eq!(idx, i);
        assert_eq!(target.paint_index_of(idx), 0);
    }
    assert_eq!(target.pending_len(), 1000);
    assert_eq!(target.paint.len(), 1);
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [400, 400],
        1.0,
        None,
    );
    assert_eq!(target.paint.capacity(), INITIAL_PAINT_CAPACITY);
}

#[cfg(test)]
#[test]
fn identical_extended_quads_intern_and_materials_never_use_slot_zero() {
    use nana_ui_core::{
        CssGradient, GradientStop, LinearGradient, MaterialProgram, MaterialRef, PaintColor,
        PresentationMask, PresentationMaskSample, PresentationMaskSpace,
    };

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut url_cache = UrlTextureCache::default();
    let clip = LogicalRect {
        x: 0.0,
        y: 0.0,
        width: 256.0,
        height: 256.0,
    };
    let bounds = LogicalRect {
        x: 8.0,
        y: 8.0,
        width: 48.0,
        height: 32.0,
    };
    let grad_surface = QuadSurfacePaint {
        background_image: Some(BackgroundImage::Gradient(CssGradient::Linear(
            LinearGradient {
                angle_deg: 90.0,
                stops: vec![
                    GradientStop {
                        position: 0.0,
                        color: [1.0, 0.0, 0.0, 1.0].into(),
                    },
                    GradientStop {
                        position: 1.0,
                        color: [0.0, 0.0, 1.0, 1.0].into(),
                    },
                ],
            },
        ))),
        ..Default::default()
    };

    target.begin_frame(1.0);
    for _ in 0..10 {
        let idx = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut url_cache,
                bounds,
                clip,
                scene_paint::clip::FragmentClip::PASS,
                scene_paint::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                None,
                None,
                0.0,
                [0.0; 4],
                None,
                1.0,
                &grad_surface,
            )
            .unwrap();
        assert_eq!(target.paint_index_of(idx), 1);
    }
    assert_eq!(target.paint.len(), 2);

    let dashed_surface = QuadSurfacePaint {
        border_styles: [1, 1, 1, 1],
        ..Default::default()
    };
    for _ in 0..5 {
        let idx = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut url_cache,
                bounds,
                clip,
                scene_paint::clip::FragmentClip::PASS,
                scene_paint::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                None,
                Some(PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
                2.0,
                [0.0; 4],
                None,
                1.0,
                &dashed_surface,
            )
            .unwrap();
        assert_eq!(target.paint_index_of(idx), 2);
    }
    assert_eq!(target.paint.len(), 3);

    // Per-side border colors, outline, and motion opacity must allocate non-zero slots.
    let per_side_surface = QuadSurfacePaint {
        border_widths: [2.0; 4],
        border_colors: [
            Some([1.0, 0.0, 0.0, 1.0].into()),
            Some([0.0, 1.0, 0.0, 1.0].into()),
            Some([0.0, 0.0, 1.0, 1.0].into()),
            Some([1.0, 1.0, 0.0, 1.0].into()),
        ],
        ..Default::default()
    };
    let per_side_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            scene_paint::clip::FragmentClip::PASS,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            None,
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &per_side_surface,
        )
        .unwrap();
    assert_ne!(target.paint_index_of(per_side_idx), 0);

    let outline_surface = QuadSurfacePaint {
        outline_width: 2.0,
        outline_color: Some([1.0, 1.0, 0.0, 1.0].into()),
        ..Default::default()
    };
    let outline_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            scene_paint::clip::FragmentClip::PASS,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            None,
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &outline_surface,
        )
        .unwrap();
    assert_ne!(target.paint_index_of(outline_idx), 0);

    target.set_motion((0, 7), [0.0, 0.0]);
    let opacity_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            scene_paint::clip::FragmentClip::PASS,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &QuadSurfacePaint::default(),
        )
        .unwrap();
    target.set_motion((0, 0), [0.0, 0.0]);
    let opacity_paint = target.paint_index_of(opacity_idx);
    assert_ne!(opacity_paint, 0);
    assert_eq!(target.paint.pending()[opacity_paint as usize]._pad_tail1, 7);

    // Custom background_material, border_material, and presentation_masks must never use slot 0.
    let mat = MaterialRef::new(MaterialProgram::new(
        "// slot_check\nfn material(i:MaterialInput)->vec4<f32>{return vec4<f32>(0.,1.,0.,1.);}",
    ));
    let bg_mat_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            scene_paint::clip::FragmentClip::PASS,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &QuadSurfacePaint {
                background_material: Some(mat.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_ne!(target.paint_index_of(bg_mat_idx), 0);

    let br_mat_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            scene_paint::clip::FragmentClip::PASS,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            None,
            Some(PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
            2.0,
            [0.0; 4],
            None,
            1.0,
            &QuadSurfacePaint {
                border_material: Some(mat.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_ne!(target.paint_index_of(br_mat_idx), 0);

    let masked_surface = QuadSurfacePaint {
        presentation_masks: vec![PresentationMaskSample {
            mask: PresentationMask {
                material: mat,
                space: PresentationMaskSpace::Target,
                start: std::time::Duration::ZERO,
                duration: std::time::Duration::from_secs(1),
            },
            progress: 0.4,
            target: nana_ui_core::LogicalRect::new(4.0, 4.0, 40.0, 24.0),
        }],
        ..Default::default()
    };
    let masked_a = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            scene_paint::clip::FragmentClip::PASS,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([0.2, 0.4, 0.8, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &masked_surface,
        )
        .unwrap();
    let masked_b = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            scene_paint::clip::FragmentClip::PASS,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([0.2, 0.4, 0.8, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &masked_surface,
        )
        .unwrap();
    let masked_paint = target.paint_index_of(masked_a);
    assert_ne!(masked_paint, 0);
    assert_eq!(target.paint_index_of(masked_b), masked_paint);
    let paint = &target.paint.pending()[masked_paint as usize];
    assert_ne!(paint.flags & PAINT_PRESENTATION_MASK, 0);
    let mask_start = (paint.url_tex_index >> 3) as usize;
    let masks = target.paint_rows.pending();
    assert_eq!(masks[mask_start], [0.4, 1.0, 0.0, 0.0]);
    assert_eq!(masks[mask_start + 2], [4.0, 4.0, 40.0, 24.0]);
    assert_eq!(masks[mask_start + 1], [0.0; 4]);
    assert_eq!(masks[mask_start + 3], [0.0; 4]);
}

#[cfg(feature = "runtime-wgsl")]
#[cfg(test)]
#[test]
fn presentation_masks_read_parameters_and_target_at_nonzero_pool_offsets() {
    use nana_ui_core::{
        MaterialProgram, MaterialRef, PaintColor, PresentationMask, PresentationMaskSample,
        PresentationMaskSpace,
    };
    use std::time::Duration;

    let (device, queue) = quad_paint_test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut pipeline = QuadPipeline::new(&device, format);
    let mut target = pipeline.new_target(&device);
    let mut url_cache = UrlTextureCache::default();
    let motion = scene_paint::motion::dummy_motion_bind_group(
        &device,
        pipeline.motion_layout(),
        "nana-ui test motion",
    );
    let material = MaterialRef::new(MaterialProgram::new(
        "fn material(i:MaterialInput)->vec4<f32>{\
         return vec4<f32>(i.progress,i.uv.x,i.size.x/32.,\
         i.progress*clamp(i.uv.x+0.5,0.,1.));}",
    ));
    let target_rect = |x| nana_ui_core::LogicalRect {
        x,
        y: 0.0,
        width: 32.0,
        height: 32.0,
    };

    target.begin_frame(1.0);
    let mut paint_indices = Vec::new();
    let cases: [(f32, Vec<(f32, f32)>); 2] = [
        (4.0, vec![(0.8, 0.0), (0.4, 4.0)]),
        (60.0, vec![(0.75, 0.0)]),
    ];
    for (x, masks) in cases {
        let surface = QuadSurfacePaint {
            presentation_masks: masks
                .into_iter()
                .map(|(progress, target_x)| PresentationMaskSample {
                    mask: PresentationMask {
                        material: material.clone(),
                        space: PresentationMaskSpace::Target,
                        start: Duration::ZERO,
                        duration: Duration::from_secs(1),
                    },
                    progress,
                    target: target_rect(target_x),
                })
                .collect(),
            ..Default::default()
        };
        let instance = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut url_cache,
                LogicalRect {
                    x,
                    y: 8.0,
                    width: 24.0,
                    height: 24.0,
                },
                LogicalRect {
                    x: 0.0,
                    y: 0.0,
                    width: 96.0,
                    height: 48.0,
                },
                scene_paint::clip::FragmentClip::PASS,
                scene_paint::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                Some(PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
                None,
                0.0,
                [0.0; 4],
                None,
                1.0,
                &surface,
            )
            .unwrap();
        paint_indices.push(target.paint_index_of(instance));
    }
    assert_ne!(paint_indices[0], paint_indices[1]);
    assert_eq!(
        target.paint.pending()[paint_indices[0] as usize].url_tex_index >> 3,
        0
    );
    assert_eq!(
        target.paint.pending()[paint_indices[1] as usize].url_tex_index >> 3,
        4
    );
    assert!(target.pending_materials.iter().all(|entry| entry.2));
    assert!(
        pipeline
            .material_pipelines
            .values()
            .all(|pipeline| pipeline.is_some()),
        "mask material pipeline failed to compile"
    );

    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [96, 48],
        1.0,
        None,
    );
    let (tex, view) = scene_paint::tests::test_copy_target(&device, format, 96, 48);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("quad presentation mask pool offsets"),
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
            &target,
            &mut pass,
            0..target.pending_len(),
            PhysicalRect {
                x: 0,
                y: 0,
                width: 96,
                height: 48,
            },
            &motion,
            None,
        );
    }
    let pixels = scene_paint::tests::readback_rgba(&device, &queue, encoder, &tex, 96, 48);
    let pixel = |x: usize, y: usize| -> [u8; 4] {
        let at = (y * 96 + x) * 4;
        pixels[at..at + 4].try_into().unwrap()
    };
    let first = pixel(16, 20);
    let second = pixel(72, 20);
    assert!(
        (50..=58).contains(&first[3]),
        "both slots should use their own params and targets: {first:?}"
    );
    assert!(
        (160..=174).contains(&second[3]),
        "the next paint should read its nonzero pool row: {second:?}"
    );
}

#[cfg(test)]
#[test]
fn plain_fast_path_matches_extended_path_pixel_for_pixel() {
    use nana_ui_core::PaintColor;

    let (device, queue) = quad_paint_test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut pipeline = QuadPipeline::new(&device, format);
    let url_cache = UrlTextureCache::default();
    let motion = scene_paint::motion::dummy_motion_bind_group(
        &device,
        pipeline.motion_layout(),
        "nana-ui test motion",
    );
    let mut render_with_paint_index = |force_extended: bool| -> Vec<u8> {
        let mut target = pipeline.new_target(&device);
        let mut cache = UrlTextureCache::default();
        target.begin_frame(1.0);
        let idx = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut cache,
                LogicalRect {
                    x: 12.0,
                    y: 12.0,
                    width: 40.0,
                    height: 36.0,
                },
                LogicalRect {
                    x: 0.0,
                    y: 0.0,
                    width: 64.0,
                    height: 64.0,
                },
                scene_paint::clip::FragmentClip::PASS,
                scene_paint::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                Some(PaintColor::srgb([0.2, 0.5, 0.9, 0.85])),
                Some(PaintColor::srgb([0.9, 0.2, 0.3, 1.0])),
                3.0,
                [8.0, 12.0, 4.0, 10.0],
                Some(ComponentElevation {
                    offset_x: 2.0,
                    offset_y: 3.0,
                    blur_radius: 5.0,
                    spread_radius: 1.0,
                    color: PaintColor::srgb([0.0, 0.0, 0.0, 0.6]),
                    inset: false,
                }),
                0.9,
                &QuadSurfacePaint::default(),
            )
            .unwrap();
        assert_eq!(target.paint_index_of(idx), 0);
        if force_extended {
            let border = pack_color(Some(PaintColor::srgb([0.9, 0.2, 0.3, 1.0])), 0.9);
            let slot = QuadPaintData {
                border_color_right: border,
                border_color_bottom: border,
                border_color_left: border,
                ..Default::default()
            };
            let paint_idx = intern_paint(
                target.paint.pending_mut(),
                target.paint_stops.pending_mut(),
                target.paint_rows.pending_mut(),
                &mut target.paint_intern,
                slot,
            );
            assert_eq!(paint_idx, 1);
            target.instances.pending_mut()[idx as usize].snap_paint[1] = paint_idx;
        }
        pipeline.upload(
            &mut target,
            &device,
            &queue,
            &url_cache,
            [64, 64],
            1.0,
            None,
        );
        let (tex, view) = scene_paint::tests::test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("quad fast vs extended"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pipeline.draw(
                &target,
                &mut pass,
                0..target.pending_len(),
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
        scene_paint::tests::readback_rgba(&device, &queue, encoder, &tex, 64, 64)
    };
    let fast_px = render_with_paint_index(false);
    let extended_px = render_with_paint_index(true);
    assert_eq!(fast_px, extended_px);
}

#[cfg(test)]
#[test]
fn polygon_clip_reads_vertices_from_the_shared_pool() {
    use nana_ui_core::PaintColor;

    let (device, queue) = quad_paint_test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut pipeline = QuadPipeline::new(&device, format);
    let mut target = pipeline.new_target(&device);
    let mut url_cache = UrlTextureCache::default();
    let motion = scene_paint::motion::dummy_motion_bind_group(
        &device,
        pipeline.motion_layout(),
        "nana-ui test motion",
    );
    let surface = QuadSurfacePaint {
        polygon_clip: Some(vec![[0.0, 0.0], [56.0, 0.0], [0.0, 56.0]]),
        ..Default::default()
    };

    target.begin_frame(1.0);
    let index = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            LogicalRect {
                x: 4.0,
                y: 4.0,
                width: 56.0,
                height: 56.0,
            },
            LogicalRect {
                x: 0.0,
                y: 0.0,
                width: 64.0,
                height: 64.0,
            },
            scene_paint::clip::FragmentClip::PASS,
            scene_paint::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &surface,
        )
        .expect("polygon quad pushed");
    assert_eq!(index, 0);
    assert_ne!(target.paint_index_of(index), 0);
    assert_eq!(target.paint_rows.pending().len(), 4);

    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        None,
    );
    let (tex, view) = scene_paint::tests::test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("quad polygon clip"),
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
            &target,
            &mut pass,
            0..target.pending_len(),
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
    let pixels = scene_paint::tests::readback_rgba(&device, &queue, encoder, &tex, 64, 64);
    let pixel = |x: usize, y: usize| -> [u8; 4] {
        let at = (y * 64 + x) * 4;
        pixels[at..at + 4].try_into().unwrap()
    };
    let inside = pixel(12, 12);
    let outside = pixel(48, 48);
    assert!(inside[0] > 200 && inside[3] > 200, "{inside:?}");
    assert_eq!(outside, [0, 0, 0, 0]);
}

#[cfg(test)]
#[test]
fn pack_paint_sets_mask_flag() {
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient};
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        mask: Some(MaskImage::Gradient(CssGradient::Linear(LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
                GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
            ],
        }))),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_ne!(paint.flags & PAINT_MASK, 0, "flags={}", paint.flags);
    assert_eq!(paint.mask_stop_count, 2);
}

#[test]
fn analytic_gradient_stops_are_premultiplied_linear_sc_rgb() {
    use nana_ui_core::{GradientStop, PaintColor};

    let stops = [
        GradientStop {
            position: 0.0,
            color: PaintColor::Srgb {
                rgba: [0.5, 0.25, 0.0, 0.5],
            },
        },
        GradientStop {
            position: 1.0,
            color: PaintColor::LinearScRgb {
                channels: [2.0, -1.0, 0.5],
                alpha: 0.25,
            },
        },
    ];
    let (_, colors, _) = pack_css_stop_arrays(&stops, stops_interpolate_in_srgb(&stops));
    let first = scene_paint::color::pack_paint_color(stops[0].color);
    assert_eq!(
        colors[0],
        [
            first[0] * first[3],
            first[1] * first[3],
            first[2] * first[3],
            first[3],
        ]
    );
    assert_eq!(colors[1], [0.5, -0.25, 0.125, 0.25]);
}

#[test]
fn border_image_gradient_uses_explicit_stop_color_space() {
    use nana_ui_core::{GradientStop, PaintColor};

    let explicit = GradientStop {
        position: 0.0,
        color: PaintColor::Oklch {
            l: 0.72,
            c: 0.19,
            h: Some(42.0),
            alpha: 0.65,
        },
    };
    let expected = scene_paint::color::pack_paint_color(explicit.color);
    let resolved = pack_paint_color(explicit.color);
    for (actual, expected) in resolved.into_iter().zip(expected) {
        assert!((actual - expected).abs() <= 1.0e-6);
    }

    let srgb = GradientStop {
        position: 0.0,
        color: [0.5, 0.5, 0.5, 1.0].into(),
    };
    let srgb_expected = scene_paint::color::pack_linear(srgb.color.to_srgb());
    assert_eq!(pack_paint_color(srgb.color), srgb_expected);
}

#[test]
fn border_image_linear_gradient_keeps_extended_channels_until_upload() {
    use nana_ui_core::{GradientStop, LinearGradient, PaintColor};

    let gradient = LinearGradient {
        angle_deg: 90.0,
        stops: vec![
            GradientStop {
                position: 0.0,
                color: PaintColor::LinearScRgb {
                    channels: [-1.5, 8.0, 0.25],
                    alpha: 0.25,
                },
            },
            GradientStop {
                position: 1.0,
                color: PaintColor::LinearScRgb {
                    channels: [-0.5, 4.0, 1.5],
                    alpha: 1.5,
                },
            },
        ],
    };
    let pixels = rasterize_linear_gradient(&gradient, 2);
    assert_eq!(pixels.len(), 4);
    assert!(pixels.iter().all(|pixel| pixel[0] < 0.0));
    assert!(pixels.iter().all(|pixel| pixel[1] > 1.0));
    assert!(pixels.iter().all(|pixel| pixel[3] <= 1.0));
    assert!(pixels.iter().any(|pixel| pixel[3] < 1.0));
}

#[test]
fn border_image_gradient_cache_key_tracks_explicit_stop_values() {
    use nana_ui_core::{GradientStop, LinearGradient, PaintColor};

    let mut first = LinearGradient {
        angle_deg: 90.0,
        stops: vec![GradientStop {
            position: 0.0,
            color: PaintColor::Oklch {
                l: 0.7,
                c: 0.18,
                h: Some(35.0),
                alpha: 1.0,
            },
        }],
    };
    let first_key = linear_gradient_cache_key(&first);
    first.stops[0].color = PaintColor::Oklch {
        l: 0.7,
        c: 0.18,
        h: Some(36.0),
        alpha: 1.0,
    };
    assert_ne!(first_key, linear_gradient_cache_key(&first));
}

#[test]
fn border_image_gradient_cache_key_includes_all_rasterized_stops() {
    use nana_ui_core::{GradientStop, LinearGradient};

    let mut first = LinearGradient {
        angle_deg: 90.0,
        stops: (0..9)
            .map(|index| GradientStop {
                position: index as f32 / 8.0,
                color: [index as f32 / 8.0, 0.25, 0.5, 1.0].into(),
            })
            .collect(),
    };
    let first_key = linear_gradient_cache_key(&first);
    first.stops[8].color = [0.75, 0.25, 0.5, 1.0].into();
    assert_ne!(first_key, linear_gradient_cache_key(&first));
}

#[cfg(test)]
#[test]
fn pack_paint_resolves_radial_mask_px_center_against_used_box() {
    use nana_ui_core::{CssGradient, GradientStop, LengthSpec, RadialGradient};
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        mask: Some(MaskImage::Gradient(CssGradient::Radial(RadialGradient {
            circle: true,
            center: [LengthSpec::Px(10.0), LengthSpec::Px(20.0)],
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
                GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
            ],
        }))),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        200.0,
        100.0,
    );
    assert_ne!(paint.flags & PAINT_MASK_RADIAL, 0, "flags={}", paint.flags);
    assert!((paint.mask_center_x - 0.05).abs() < 1e-5);
    assert!((paint.mask_center_y - 0.20).abs() < 1e-5);
    let missing = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        0.0,
        100.0,
    );
    assert_eq!(missing.flags & PAINT_MASK, 0, "zero width must fail closed");
}

#[cfg(test)]
#[test]
fn pack_paint_sets_hue_rotate() {
    use nana_ui_core::ColorFilter;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        filter: Some(ColorFilter {
            hue_rotate_deg: 90.0,
            ..Default::default()
        }),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_ne!(paint.flags & PAINT_FILTER, 0, "flags={}", paint.flags);
    assert!((paint.filter_hue - 90.0).abs() < 0.01);
}

#[cfg(test)]
#[test]
fn pack_paint_sets_invert_and_opacity() {
    use nana_ui_core::ColorFilter;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        filter: Some(ColorFilter {
            invert: 1.0,
            opacity: 0.5,
            ..Default::default()
        }),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_ne!(paint.flags & PAINT_FILTER, 0);
    assert!((paint.filter_invert - 1.0).abs() < 0.01);
    assert!((paint.filter_opacity - 0.5).abs() < 0.01);
}

#[cfg(test)]
#[test]
fn pack_paint_packs_dashed_border_styles() {
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        border_styles: [1, 2, 1, 0],
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_eq!(paint.border_styles, 1 | (2 << 2) | (1 << 4));
}

#[cfg(test)]
#[test]
fn url_dest_for_uv_maps_source_slice() {
    let dest = url_dest_for_uv(0.25, 0.0, 0.75, 0.5);
    let uv0_x = (0.0 - dest[0]) / dest[2];
    let uv1_x = (1.0 - dest[0]) / dest[2];
    let uv0_y = (0.0 - dest[1]) / dest[3];
    let uv1_y = (1.0 - dest[1]) / dest[3];
    assert!((uv0_x - 0.25).abs() < 1.0e-5);
    assert!((uv1_x - 0.75).abs() < 1.0e-5);
    assert!((uv0_y - 0.0).abs() < 1.0e-5);
    assert!((uv1_y - 0.5).abs() < 1.0e-5);
}

#[cfg(test)]
#[test]
fn pack_paint_sets_mask_url_flag_from_png_alpha() {
    use nana_ui_core::MaskImage;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let url = alpha_split_png_data_url();
    let surface = QuadSurfacePaint {
        mask: Some(MaskImage::Url(url)),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_ne!(paint.flags & PAINT_MASK, 0, "flags={}", paint.flags);
    assert_ne!(paint.flags & PAINT_MASK_URL, 0, "flags={}", paint.flags);
}

#[cfg(test)]
#[test]
fn pack_paint_ignores_unloadable_mask_url() {
    use nana_ui_core::MaskImage;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        mask: Some(MaskImage::Url("nana-missing-mask-image-xyz.png".into())),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_eq!(
        paint.flags & PAINT_MASK,
        0,
        "unloadable url must not fake a mask"
    );
    assert_eq!(paint.flags & PAINT_MASK_URL, 0);
}

#[cfg(test)]
fn alpha_split_png_data_url() -> String {
    let mut img = image::RgbaImage::new(64, 64);
    for y in 0..64 {
        for x in 0..64 {
            let a = if x < 32 { 255 } else { 0 };
            img.put_pixel(x, y, image::Rgba([255, 255, 255, a]));
        }
    }
    let mut bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Png,
    )
    .expect("encode mask png");
    use base64::Engine as _;
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

#[test]
fn a_surface_material_fits_the_default_binding_limits() {
    let (device, _) = quad_paint_test_device();
    let pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let material = &pipeline.material_device.layout;
    scene_paint::material::assert_default_limits_take(
        &device,
        &[
            &pipeline.bind_layout,
            &pipeline.motion_layout,
            material,
            material,
        ],
    );
}
