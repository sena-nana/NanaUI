#![allow(clippy::too_many_arguments)] // Flat extracted-node fixtures mirror the public projection fields.
use std::sync::Arc;

use crate::SceneGpuPrepareContext;

use nana_ui_core::{ButtonKind, LengthSpec, OverflowSpec, PaintTransform, SemanticColorRole};
use nana_ui_runtime::{
    AppContext, Avatar, Button as RuntimeButton, ComputedStyle, DocumentId, GpuTextureView,
    HoverCard, LayoutBox, MutationQueue, NodeKind, NodeStyle, StableNodeId, TextContent,
};
use nana_ui_scene::StrokePattern;
use nana_ui_scene::{
    AffineTransform, ClipRegion, ScenePrimitiveKind, SceneRect, StrokeCap, UiScene,
};
use nana_ui_scene_ir::{CustomPassNode, ExtractedNode, SceneGpuNode as IrSceneGpuNode};

use super::*;
use crate::HostTextureRegistry;

#[path = "group_composite_tests.rs"]
mod group_composite_tests;

#[test]
fn scene_renderers_share_static_pipelines_across_painters() {
    let host = crate::test_gpu::context();
    let gpu = __framework::adopt(
        __framework::adapter(&host).clone(),
        __framework::device(&host).clone(),
        __framework::queue(&host).clone(),
    );
    let before = gpu.policy().stats();
    let first = SceneWgpuPainter::new_with_presentation(
        &gpu,
        crate::ScenePresentationProfile::raw_linear(nana_gpu::GpuTextureFormat::RGBA8_UNORM),
    );
    let second = SceneWgpuPainter::new_with_presentation(
        &gpu,
        crate::ScenePresentationProfile::raw_linear(nana_gpu::GpuTextureFormat::RGBA8_UNORM),
    );
    assert_eq!(
        first.core.quads.cached_pipeline(),
        second.core.quads.cached_pipeline()
    );
    assert_eq!(
        first.core.icons.cached_pipeline(),
        second.core.icons.cached_pipeline()
    );
    assert_eq!(
        first.core.meshes.cached_pipeline(),
        second.core.meshes.cached_pipeline()
    );
    let after = gpu.policy().stats();
    assert!(after.pipeline_registry_hits > before.pipeline_registry_hits);
    assert!(after.pipeline_registry_misses > before.pipeline_registry_misses);
}

#[derive(Debug)]
struct FillClipRenderer {
    pipeline: wgpu::RenderPipeline,
}

impl FillClipRenderer {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nana-ui.test.fill.shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(
                r#"
                    @vertex
                    fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
                        var positions = array<vec2<f32>, 3>(
                            vec2<f32>(-1.0, -1.0),
                            vec2<f32>(3.0, -1.0),
                            vec2<f32>(-1.0, 3.0),
                        );
                        return vec4<f32>(positions[index], 0.0, 1.0);
                    }

                    @fragment
                    fn fs_main() -> @location(0) vec4<f32> {
                        return vec4<f32>(1.0, 0.0, 0.0, 1.0);
                    }
                    "#,
            )),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.test.fill.pipeline"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("nana-ui.test.fill.pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline }
    }
}

impl SceneGpuRenderer for FillClipRenderer {
    fn prepare(&self, _node: &SceneGpuNode, _context: SceneGpuPrepareContext<'_>) {}

    fn render(&self, node: &SceneGpuNode, mut context: SceneGpuRenderContext<'_>) {
        if context.bounds.width == 0 || context.bounds.height == 0 {
            return;
        }
        let pass_context = SceneGpuPassContext {
            gpu: context.gpu,
            target_format: context.target_format,
            presentation: context.presentation,
            bounds: context.bounds,
            clip: context.clip,
            dest_size: context.dest_size,
            gpu_work: context.gpu_work,
        };
        context.with_pass("nana-ui.test.fill", |pass| {
            self.draw_in_pass(node, pass, pass_context);
        });
    }

    fn draw_in_pass(
        &self,
        _node: &SceneGpuNode,
        pass: &mut ScenePass<'_, '_>,
        context: SceneGpuPassContext<'_>,
    ) -> bool {
        if context.clip.width == 0 || context.clip.height == 0 {
            return false;
        }
        pass.set_scissor(context.clip);
        let pass = pass.raw();
        pass.set_pipeline(&self.pipeline);
        pass.draw(0..3, 0..1);
        true
    }
}

#[test]
fn empty_scene_validates() {
    let resolved = validate_scene(
        &UiScene::new(),
        None,
        None,
        crate::test_gpu::context().generation(),
    )
    .unwrap();
    assert!(resolved.resources.is_empty());
    assert!(resolved.renderers.is_empty());
    assert!(resolved.cacheable);
}

#[test]
fn validate_scene_rejects_unregistered_host_texture() {
    let mut context = AppContext::new();
    let button = context
        .create_component(DocumentId::new(1).unwrap(), RuntimeButton::new("Preview"))
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        button.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 40.0,
        },
    );
    layout.set_custom_render(
        button.stable_id(),
        Some(IrSceneGpuNode::host_texture("preview")),
    );
    context.commit_mutations(layout).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(
        context.world().extract_nodes(&work.render_extraction),
        work.render_removals,
    );
    assert!(matches!(
        validate_scene(&scene, None, None, crate::test_gpu::context().generation()),
        Err(ScenePaintError::CustomPrimitive(_))
    ));
    assert!(matches!(
        validate_scene(
            &scene,
            Some(&HostTextureRegistry::new()),
            None,
            crate::test_gpu::context().generation()
        ),
        Err(ScenePaintError::MissingCustomResource(_))
    ));
}

#[test]
fn paint_records_gpu_work_only_after_encode_and_submit() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    assert!(painter.last_gpu_work().is_none());

    let skipped = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [0, 0],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let target = test_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui gpu work skip"),
    });
    painter
        .paint_encoder(&UiScene::new(), &mut encoder, &target, skipped, None, None)
        .unwrap();
    assert!(painter.last_gpu_work().is_none());
    assert!(painter.last_gpu_timings().is_none());

    let (scene, registry) = hosted_preview_scene(&device);
    let policy_uploads_before = crate::test_gpu::context().policy().stats().upload_bytes;
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.1, 0.1, 0.1, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui gpu work encode"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    let observed = painter
        .last_gpu_work()
        .expect("encoded frame records GPU work");
    assert!(
        observed.gpu_upload_bytes > 0,
        "host texture / quad write_buffer must be counted"
    );
    assert!(observed.draw_calls > 0);
    assert!(observed.draw_batches > 0);
    assert!(
        crate::test_gpu::context().policy().stats().upload_bytes > policy_uploads_before,
        "scene uploads must be visible through the shared GPU policy"
    );
    let timings = painter
        .last_gpu_timings()
        .expect("encoded frame times GPU stages");
    assert!(timings.submit.is_zero());
    queue.submit([encoder.finish()]);
    painter.record_submit(
        &crate::test_gpu::context()
            .begin_frame("record submit")
            .submit(),
    );
    let submitted = painter.last_gpu_timings().unwrap();
    assert!(
        !submitted.encode.is_zero()
            || !submitted.gpu_upload.is_zero()
            || !submitted.batch.is_zero()
    );
    assert_eq!(
        painter.last_gpu_work().unwrap().gpu_upload_bytes,
        observed.gpu_upload_bytes
    );
}

#[test]
fn frame_uploads_paint_the_same_pixels_as_direct_queue_writes() {
    let (device, queue) = test_device();
    // The flush count below is this context's: on the shared one it would
    // count other tests' frames too.
    let gpu = crate::test_gpu::private_context();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let scene = labeled_selected_button_scene();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let read = |texture: &wgpu::Texture| {
        readback_rgba(
            &device,
            &queue,
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame upload readback"),
            }),
            texture,
            64,
            64,
        )
    };

    let (direct_texture, direct_view) = test_copy_target(&device, format, 64, 64);
    let mut direct = SceneWgpuPainter::for_test(format);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("direct writes"),
    });
    direct
        .paint_encoder(&scene, &mut encoder, &direct_view, viewport, None, None)
        .unwrap();
    queue.submit([encoder.finish()]);
    let expected = read(&direct_texture);

    let (framed_texture, framed_view) = test_copy_target(&device, format, 64, 64);
    let target = __framework::render_target(&gpu, framed_view, format, [64, 64]);
    let mut framed = SceneWgpuPainter::new_with_presentation(
        &gpu,
        crate::ScenePresentationProfile::raw_linear(__framework::format_from_wgpu(format)),
    );
    // Twice: the second frame writes only what changed, through the same
    // recorder, and must still match.
    for _ in 0..2 {
        let before = gpu.policy().stats();
        let mut frame = gpu.begin_frame("framed paint");
        framed
            .paint(crate::PaintRequest::new(
                &scene.clone(),
                &mut frame,
                &target,
                viewport,
            ))
            .unwrap();
        frame.submit();
        let after = gpu.policy().stats();
        assert!(after.upload_flushes - before.upload_flushes <= 1);
        assert_eq!(read(&framed_texture), expected);
    }
}

#[test]
fn text_shape_cache_hits_on_repaint_with_identical_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    // Use a label unique to this test so earlier tests in the binary cannot
    // pre-warm the shared NativeTextEngine layout cache for the same key.
    let scene = labeled_selected_button_scene_with_label("ShapeCacheProbe");
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);

    let paint_once = |painter: &mut SceneWgpuPainter, scene: &UiScene| -> Vec<u8> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui shape cache test"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        readback_rgba(
            &device,
            &queue,
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nana-ui shape cache readback"),
            }),
            &texture,
            64,
            64,
        )
    };

    let first = paint_once(&mut painter, &scene);
    let (hits_after_first, misses_after_first, _) = painter.text_shape_cache_stats();
    assert!(
        misses_after_first > 0,
        "labeled button scene contains text that must shape once"
    );
    assert_eq!(hits_after_first, 0);

    // A clone carries the same text under a fresh scene instance, so the
    // frame is rebatched and the shaping cache is the only thing that can
    // save the work.
    let second = paint_once(&mut painter, &scene.clone());
    let (hits_after_second, misses_after_second, _) = painter.text_shape_cache_stats();
    assert_eq!(
        misses_after_second, misses_after_first,
        "repaint of an unchanged scene must not reshape any paragraph"
    );
    assert!(
        hits_after_second >= misses_after_first,
        "every paragraph from the first frame must be a cache hit on repaint"
    );
    assert_eq!(
        first, second,
        "cached shaping must produce identical pixels"
    );
}

#[test]
fn repaint_of_an_unchanged_scene_reblits_dest_without_rebatching() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let scene = labeled_selected_button_scene();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);

    let paint_once = |painter: &mut SceneWgpuPainter| -> Vec<u8> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui unchanged repaint"),
        });
        painter
            .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        readback_rgba(
            &device,
            &queue,
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nana-ui unchanged repaint readback"),
            }),
            &texture,
            64,
            64,
        )
    };

    let first = paint_once(&mut painter);
    let encoded = painter
        .core
        .last_dest_pass_counts
        .expect("first frame encodes the scene");
    assert!(
        encoded.color > 0 && encoded.blit == 1,
        "first frame must paint the scene into dest, got {encoded:?}"
    );
    assert!(
        painter.last_gpu_work().unwrap().draw_calls > 0,
        "first frame must issue draws"
    );

    let second = paint_once(&mut painter);
    let reused = painter
        .core
        .last_dest_pass_counts
        .expect("repaint still encodes the blit");
    assert_eq!(
        (reused.color, reused.blit),
        (0, 1),
        "unchanged scene and viewport must only re-blit dest, got {reused:?}"
    );
    let work = painter.last_gpu_work().unwrap();
    assert_eq!(
        work.gpu_upload_bytes, 0,
        "reused frame must not re-upload quads or meshes"
    );
    assert_eq!(
        first, second,
        "re-blitting dest must produce the same pixels as encoding it"
    );

    // A scene change gives up the reuse and paints again.
    let mut changed = scene.clone();
    changed.apply_delta(
        [colored_quad_node(
            99,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0, 1.0, 0.0, 1.0],
        )],
        [],
    );
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui changed repaint"),
    });
    painter
        .paint_encoder(&changed, &mut encoder, &view, viewport, None, None)
        .unwrap();
    queue.submit([encoder.finish()]);
    let repainted = painter
        .core
        .last_dest_pass_counts
        .expect("changed scene encodes again");
    assert!(
        repainted.color > 0,
        "a changed scene must give up the reuse and repaint dest, got {repainted:?}"
    );
    let pixels = readback_rgba(
        &device,
        &queue,
        device.create_command_encoder(&Default::default()),
        &texture,
        64,
        64,
    );
    assert!(
        is_green_slot(pixel(&pixels, 64, 32, 32)),
        "the new panel covers the earlier label in document order"
    );
}

#[test]
fn paint_draws_node_inserted_by_in_place_apply_delta() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [colored_quad_node(
            1,
            0.0,
            0.0,
            32.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
        )],
        [],
    );
    let first_instance = scene.instance_id();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);

    let paint = |painter: &mut SceneWgpuPainter, scene: &UiScene| -> Vec<u8> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui in-place delta paint"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        readback_rgba(&device, &queue, encoder, &texture, 64, 64)
    };

    let first = paint(&mut painter, &scene);
    let left = pixel(&first, 64, 8, 32);
    let right = pixel(&first, 64, 48, 32);
    assert!(
        is_red_slot(left),
        "first paint must draw the existing quad, got {left:?}"
    );
    assert!(
        right[0] < 40 && right[1] < 40 && right[2] < 40,
        "right half must stay clear before the inserted node, got {right:?}"
    );

    scene.apply_delta(
        [colored_quad_node(
            2,
            32.0,
            0.0,
            32.0,
            64.0,
            [0.0, 1.0, 0.0, 1.0],
        )],
        [],
    );
    assert_ne!(
        scene.instance_id(),
        first_instance,
        "in-place apply_delta must refresh instance so the painter cannot reuse the stale op stream"
    );

    let second = paint(&mut painter, &scene);
    let left = pixel(&second, 64, 8, 32);
    let right = pixel(&second, 64, 48, 32);
    assert!(
        is_red_slot(left),
        "existing quad must still draw after the in-place insert, got {left:?}"
    );
    assert!(
        is_green_slot(right),
        "new primitive must be encoded after in-place apply_delta, got {right:?}"
    );
}

fn graph_canvas_stroke_node(
    value: u64,
    edges: Vec<(Vec<[f32; 2]>, [f32; 4])>,
    background: [f32; 4],
) -> ExtractedNode {
    let mut node = extracted_div(
        value,
        &[],
        0.0,
        0.0,
        64.0,
        64.0,
        nana_ui_core::LayoutStyle::default(),
        Some(background),
    );
    let layout = nana_ui_widgets::GraphCanvasLayout {
        nodes: Vec::new(),
        separators: Vec::new(),
        ports: Vec::new(),
        port_labels: Vec::new(),
        edges,
        edge_labels: Vec::new(),
        grid: Vec::new(),
        background,
        grid_color: [0.0, 0.0, 0.0, 0.0],
        separator_color: [0.0, 0.0, 0.0, 0.0],
        ..Default::default()
    };
    node.widget_paint = Some(Arc::new(
        layout.to_widget_paint(node.layout, node.chrome_radii),
    ));
    node
}

#[test]
fn graph_canvas_stroke_paints_capsule_coverage_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let background = [0.0, 0.0, 1.0, 1.0];
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(
                vec![[8.0, 32.0], [56.0, 32.0], [56.0, 12.0]],
                [1.0, 0.0, 0.0, 1.0],
            )],
            background,
        )],
        [],
    );
    assert!(
        scene
            .primitives()
            .any(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Stroke { .. })),
        "GraphCanvas edges must extract as Stroke, not quads"
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui articulated stroke"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    // The 1.6px line is centred on a pixel boundary: each row it straddles
    // is 0.8 covered.
    let midline = pixel(&pixels, 64, 32, 32);
    assert!(
        (195..=213).contains(&midline[0]),
        "horizontal capsule midline must ink 0.8 of the row, got {midline:?}"
    );
    let join = pixel(&pixels, 64, 56, 32);
    assert!(
        join[0] > 120,
        "articulated join must keep the shared endpoint disc, got {join:?}"
    );
    let far = pixel(&pixels, 64, 32, 8);
    assert!(
        is_blue_slot(far),
        "pixels outside the 1.6px capsule must stay GraphCanvas fill, got {far:?}"
    );
    let covering_corner = pixel(&pixels, 64, 32, 28);
    assert!(
        covering_corner[2] > 120 && covering_corner[0] < 80,
        "covering-quad corners 4px off the 0.8px radius must be discarded, got {covering_corner:?}"
    );
    drop(texture);
}

#[test]
fn a_thin_stroke_ramps_over_one_device_pixel_at_any_phase() {
    // A 1.6px line (radius 0.8) on both parities of pixel row and between,
    // and on a diagonal. A ramp taken from `dpdx` of the distance collapses
    // where both sides of the centre line share a 2x2 quad, and a smoothstep
    // one inks more than the line covers; every pixel near it must be the
    // one device pixel linear ramp over its distance to the line.
    let (device, queue) = test_device();
    let (sin, cos) = 30f32.to_radians().sin_cos();
    let lines = [
        [[8.0, 32.0], [56.0, 32.0]],
        [[8.0, 33.0], [56.0, 33.0]],
        [[8.0, 32.25], [56.0, 32.25]],
        [[8.0, 33.25], [56.0, 33.25]],
        [[8.0, 32.5], [56.0, 32.5]],
        [
            [32.0 - 24.0 * cos, 32.0 - 24.0 * sin],
            [32.0 + 24.0 * cos, 32.0 + 24.0 * sin],
        ],
    ];
    for [a, b] in lines {
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let mut scene = UiScene::new();
        scene.apply_delta(
            [graph_canvas_stroke_node(
                1,
                vec![(vec![a, b], [1.0, 0.0, 0.0, 1.0])],
                [0.0, 0.0, 0.0, 1.0],
            )],
            [],
        );
        let pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0, 64.0],
            [64, 64],
            1.0,
        );
        let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        let length = dx.hypot(dy);
        let [tx, ty] = [dx / length, dy / length];
        for py in 0..64 {
            for px in 0..64 {
                let [vx, vy] = [px as f32 + 0.5 - a[0], py as f32 + 0.5 - a[1]];
                let along = vx * tx + vy * ty;
                // Away from the round ends, where the line is its side.
                if along < 4.0 || along > length - 4.0 {
                    continue;
                }
                let outside = (vx * ty - vy * tx).abs() - 0.8;
                if outside.abs() > 1.2 {
                    continue;
                }
                let expected = (0.5 - outside).clamp(0.0, 1.0) * 255.0;
                let red = f32::from(pixel(&pixels, 64, px, py)[0]);
                assert!(
                    (red - expected).abs() <= 8.0,
                    "line {a:?}-{b:?}: ({px},{py}) is {outside:+.3} px from its edge, \
                     expected red {expected:.0}, got {red}"
                );
            }
        }
    }
}

#[test]
fn graph_canvas_stroke_antialiases_silhouette_on_dest() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(vec![[16.0, 32.0], [48.0, 32.0]], [1.0, 0.0, 0.0, 1.0])],
            [0.0, 0.0, 1.0, 1.0],
        )],
        [],
    );
    let (texture, view) = test_copy_target(&device, format, 256, 256);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [256, 256],
        scale_factor: 4.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui stroke coverage"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("encoded frame records dest passes");
    assert_eq!(
        counts.color, 1,
        "stroke-only frames must render through one single-sampled dest pass, got {counts:?}"
    );
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 256, 256);
    drop(texture);
    // A column crossing the 1.6px capsule at 4× scale must pass through
    // intermediate stroke/fill blends. WebGPU evaluates the fragment at the
    // pixel center and the hull is padded past the silhouette, so MSAA
    // itself cannot provide that blend — only analytic coverage can.
    let mut soft = 0;
    for y in 0..256u32 {
        let color = pixel(&pixels, 256, 128, y);
        let stroke_share = f32::from(color[0]) / 255.0;
        if stroke_share > 0.1 && stroke_share < 0.9 {
            soft += 1;
        }
    }
    assert!(
        soft >= 2,
        "MSAA-path stroke silhouette must blend into the fill on both edges, got {soft} soft pixels"
    );
}

#[test]
fn graph_canvas_stroke_paints_round_end_caps_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(vec![[16.0, 32.0], [48.0, 32.0]], [1.0, 0.0, 0.0, 1.0])],
            [0.0, 0.0, 1.0, 1.0],
        )],
        [],
    );
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [256, 256],
        4.0,
    );
    let midline = pixel(&pixels, 256, 128, 128);
    assert!(
        is_red_slot(midline),
        "4× physical midline must ink the 1.6px capsule, got {midline:?}"
    );
    let start_cap = pixel(&pixels, 256, 62, 128);
    assert!(
        start_cap[0] > 120,
        "round cap 0.5 logical px before the start must stay inside the disc, got {start_cap:?}"
    );
    let end_cap = pixel(&pixels, 256, 194, 128);
    assert!(
        end_cap[0] > 120,
        "round cap 0.5 logical px past the end must stay inside the disc, got {end_cap:?}"
    );
    let beyond_cap = pixel(&pixels, 256, 48, 128);
    assert!(
        is_blue_slot(beyond_cap),
        "4 logical px before the start must stay GraphCanvas fill, got {beyond_cap:?}"
    );
    let far_normal = pixel(&pixels, 256, 128, 112);
    assert!(
        is_blue_slot(far_normal),
        "4 logical px off the 0.8px radius must stay fill, got {far_normal:?}"
    );
}

#[test]
fn tapered_stroke_paints_uneven_capsule_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(vec![[8.0, 32.0], [56.0, 32.0]], [1.0, 0.0, 0.0, 1.0])],
            [0.0, 0.0, 1.0, 1.0],
        )],
        [],
    );
    let primitive = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Stroke { .. }))
        .expect("extracted stroke");
    assert!(scene.replace_primitive_kind(
        primitive.id,
        ScenePrimitiveKind::Stroke {
            points: vec![[8.0, 32.0], [56.0, 32.0]],
            width: 2.0,
            color: [1.0, 0.0, 0.0, 1.0].into(),
            widths: vec![12.0, 4.0],
            cap: StrokeCap::Round,
            pattern: None,
        },
    ));
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    let thick_end = pixel(&pixels, 64, 8, 32);
    assert!(
        is_red_slot(thick_end),
        "6px radius at the start must ink, got {thick_end:?}"
    );
    let thick_side = pixel(&pixels, 64, 8, 28);
    assert!(
        thick_side[0] > 120,
        "4px off the start must stay inside the 6px disc, got {thick_side:?}"
    );
    let thin_side = pixel(&pixels, 64, 56, 28);
    assert!(
        is_blue_slot(thin_side),
        "4px off the 2px end must stay fill, got {thin_side:?}"
    );
    let thin_mid = pixel(&pixels, 64, 56, 32);
    assert!(
        thin_mid[0] > 120,
        "2px radius end midline must ink, got {thin_mid:?}"
    );
}

#[test]
fn non_uniform_affine_stroke_covers_stretched_ellipse_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let mut canvas = graph_canvas_stroke_node(
        1,
        vec![(vec![[24.0, 32.0], [40.0, 32.0]], [1.0, 0.0, 0.0, 1.0])],
        [0.0, 0.0, 1.0, 1.0],
    );
    // scale-x 2, scale-y 0.5 about the 64×64 node center. Local disc r=4
    // becomes an ellipse 8 × 2, not a min-axis disc of 2. Affine reaches
    // push_stroke via ScenePrimitive.transform (same path as Quad/Mesh).
    Arc::make_mut(&mut canvas.source_style.layout)
        .transforms
        .transform = Some(PaintTransform {
        a: 2.0,
        b: 0.0,
        c: 0.0,
        d: 0.5,
        e: 0.0,
        f: 0.0,
    });
    scene.apply_delta([canvas], []);
    let stroke_id = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Stroke { .. }))
        .expect("extracted stroke")
        .id;
    let draw = scene.draw_primitive(stroke_id).expect("drawn stroke");
    let [a, b, c, d, ..] = draw.transform.0;
    assert!(
        (a - 2.0).abs() < 1e-5 && b.abs() < 1e-5 && c.abs() < 1e-5 && (d - 0.5).abs() < 1e-5,
        "stroke must keep the non-uniform node affine, got {:?}",
        draw.transform.0
    );
    assert!(scene.replace_primitive_kind(
        stroke_id,
        ScenePrimitiveKind::Stroke {
            points: vec![[24.0, 32.0], [40.0, 32.0]],
            width: 8.0,
            color: [1.0, 0.0, 0.0, 1.0].into(),
            widths: Vec::new(),
            cap: StrokeCap::Round,
            pattern: None,
        },
    ));
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    // World start is (16, 32). 4px left sits outside the old min-axis
    // disc (radius 2) and inside the true ellipse (rx 8).
    let stretched = pixel(&pixels, 64, 12, 32);
    assert!(
        is_red_slot(stretched),
        "stretched-axis sample must ink the ellipse, got {stretched:?}"
    );
    let outside = pixel(&pixels, 64, 4, 32);
    assert!(
        is_blue_slot(outside),
        "12px left of the start must stay GraphCanvas fill, got {outside:?}"
    );
    let squashed_ink = pixel(&pixels, 64, 16, 33);
    assert!(
        squashed_ink[0] > 120,
        "1px off the start along the squashed axis must ink the ellipse, got {squashed_ink:?}"
    );
    let squashed_out = pixel(&pixels, 64, 16, 36);
    assert!(
        is_blue_slot(squashed_out),
        "4px off the start along the squashed axis must stay fill, got {squashed_out:?}"
    );
    // AA-fringe evenness along the rim is not asserted (fwidth thresholds
    // are flaky). The stretched/squashed ink+outside pair is the covering
    // check that the 1/σ_min pad reached the GPU.
}

#[test]
fn butt_stroke_cuts_round_end_caps_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(vec![[16.0, 32.0], [48.0, 32.0]], [1.0, 0.0, 0.0, 1.0])],
            [0.0, 0.0, 1.0, 1.0],
        )],
        [],
    );
    let primitive = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Stroke { .. }))
        .expect("extracted stroke");
    assert!(scene.replace_primitive_kind(
        primitive.id,
        ScenePrimitiveKind::Stroke {
            points: vec![[16.0, 32.0], [48.0, 32.0]],
            width: 8.0,
            color: [1.0, 0.0, 0.0, 1.0].into(),
            widths: Vec::new(),
            cap: StrokeCap::Butt,
            pattern: None,
        },
    ));
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [256, 256],
        4.0,
    );
    let midline = pixel(&pixels, 256, 128, 128);
    assert!(
        is_red_slot(midline),
        "butt midline must ink the 8px stroke, got {midline:?}"
    );
    let past_start = pixel(&pixels, 256, 58, 128);
    assert!(
        is_blue_slot(past_start),
        "1.5 logical px before a butt start must stay fill, got {past_start:?}"
    );
    let start_edge = pixel(&pixels, 256, 64, 128);
    assert!(
        start_edge[0] > 80,
        "the butt start cut must still ink on the endpoint, got {start_edge:?}"
    );
}

#[test]
fn square_stroke_extends_flat_caps_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(vec![[16.0, 32.0], [48.0, 32.0]], [1.0, 0.0, 0.0, 1.0])],
            [0.0, 0.0, 1.0, 1.0],
        )],
        [],
    );
    let primitive = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Stroke { .. }))
        .expect("extracted stroke");
    assert!(scene.replace_primitive_kind(
        primitive.id,
        ScenePrimitiveKind::Stroke {
            points: vec![[16.0, 32.0], [48.0, 32.0]],
            width: 8.0,
            color: [1.0, 0.0, 0.0, 1.0].into(),
            widths: Vec::new(),
            cap: StrokeCap::Square,
            pattern: None,
        },
    ));
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [256, 256],
        4.0,
    );
    let outside_round = pixel(&pixels, 256, 52, 116);
    assert!(
        is_red_slot(outside_round),
        "square cap must ink the half-width box past the start, got {outside_round:?}"
    );
    let past_square = pixel(&pixels, 256, 44, 128);
    assert!(
        is_blue_slot(past_square),
        "beyond the square extension must stay fill, got {past_square:?}"
    );
}

#[test]
fn dashed_stroke_skips_gaps_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(vec![[8.0, 32.0], [56.0, 32.0]], [1.0, 0.0, 0.0, 1.0])],
            [0.0, 0.0, 1.0, 1.0],
        )],
        [],
    );
    let primitive = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Stroke { .. }))
        .expect("extracted stroke");
    assert!(scene.replace_primitive_kind(
        primitive.id,
        ScenePrimitiveKind::Stroke {
            points: vec![[8.0, 32.0], [56.0, 32.0]],
            width: 8.0,
            color: [1.0, 0.0, 0.0, 1.0].into(),
            widths: Vec::new(),
            cap: StrokeCap::Butt,
            pattern: Some(Box::new(StrokePattern {
                dash: vec![8.0, 8.0],
                dash_offset: 0.0,
                path_length: 0.0,
                colors: Vec::new(),
            })),
        },
    ));
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    let dash = pixel(&pixels, 64, 12, 32);
    assert!(
        is_red_slot(dash),
        "first 8px on-dash must ink, got {dash:?}"
    );
    let gap = pixel(&pixels, 64, 20, 32);
    assert!(
        is_blue_slot(gap),
        "8px off-dash gap must stay fill, got {gap:?}"
    );
    let next = pixel(&pixels, 64, 28, 32);
    assert!(is_red_slot(next), "second on-dash must ink, got {next:?}");
}

#[test]
fn sdf_dashed_border_skips_gaps_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [extracted_div(
            1,
            &[],
            0.0,
            0.0,
            80.0,
            80.0,
            nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
                    border: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                border_width: Some(4.0),
                border_style: Some(nana_ui_core::BorderStyle::Dashed),
                ..nana_ui_core::LayoutStyle::default()
            },
            Some([1.0, 1.0, 1.0, 1.0]),
        )],
        [],
    );
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [80.0, 80.0],
        [80, 80],
        1.0,
    );
    // w=4 → dash 12, gap 8, period 20. Sample the top ring, away from corners.
    let dash = pixel(&pixels, 80, 10, 2);
    assert!(
        is_red_slot(dash),
        "dashed on-segment must stroke, got {dash:?}"
    );
    let gap = pixel(&pixels, 80, 16, 2);
    assert!(
        gap[0] > 200 && gap[1] > 200 && gap[2] > 200,
        "dashed gap must show fill, got {gap:?}"
    );
}

#[test]
fn sdf_dotted_border_skips_gaps_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [extracted_div(
            1,
            &[],
            0.0,
            0.0,
            80.0,
            80.0,
            nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
                    border: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                border_width: Some(4.0),
                border_style: Some(nana_ui_core::BorderStyle::Dotted),
                ..nana_ui_core::LayoutStyle::default()
            },
            Some([1.0, 1.0, 1.0, 1.0]),
        )],
        [],
    );
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [80.0, 80.0],
        [80, 80],
        1.0,
    );
    // w=4 → round dots period 8, radius 2, on the top centerline.
    let on = pixel(&pixels, 80, 40, 2);
    assert!(is_red_slot(on), "dotted center must stroke, got {on:?}");
    let off = pixel(&pixels, 80, 44, 2);
    assert!(
        off[0] > 200 && off[1] > 200 && off[2] > 200,
        "dotted gap must show fill, got {off:?}"
    );
}

#[test]
fn dash_ends_and_dot_rims_stay_one_device_pixel_under_transform_scale() {
    // An 80px box with a 4px red border on white, scaled 0.6 about its centre:
    // local x lands at device 16 + 0.6x, and device row 17 is local y 2.5,
    // mid-border on the top side.
    let scale = 0.6;
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    for style in [
        nana_ui_core::BorderStyle::Dashed,
        nana_ui_core::BorderStyle::Dotted,
    ] {
        let white = [1.0, 1.0, 1.0, 1.0];
        let layout = nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(white)),
                border: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            border_width: Some(4.0),
            border_style: Some(style),
            transforms: nana_ui_core::TransformStyle {
                transform: scale_transform(scale),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        let node = extracted_div(1, &[], 0.0, 0.0, 80.0, 80.0, layout, Some(white));
        let mut scene = UiScene::new();
        scene.apply_delta([node], []);
        let pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [80.0, 80.0],
            [80, 80],
            1.0,
        );
        for x in 22..58 {
            let along = (x as f32 + 0.5 - 16.0) / scale;
            // The shader's signed distance, in local px: dashes 12 on 8 off,
            // dots of radius 2 every 8, the top centreline at local y 2.
            let local = if style == nana_ui_core::BorderStyle::Dashed {
                let t = along.rem_euclid(20.0);
                if t < 12.0 {
                    -t.min(12.0 - t)
                } else {
                    (t - 12.0).min(20.0 - t)
                }
            } else {
                let nearest = (along / 8.0).round() * 8.0;
                (along - nearest).hypot(0.5) - 2.0
            };
            let cover = (0.5 - local * scale).clamp(0.0, 1.0);
            let expected = (1.0 - cover) * 255.0;
            let green = f32::from(pixel(&pixels, 80, x, 17)[1]);
            assert!(
                (green - expected).abs() <= 16.0,
                "{style:?}: ({x},17) is {:+.3} device px from the edge, \
                 expected green {expected:.0}, got {green}",
                local * scale
            );
        }
    }
}

#[test]
fn per_point_stroke_colors_paint_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(
                vec![[8.0, 32.0], [32.0, 32.0], [56.0, 32.0]],
                [1.0, 0.0, 0.0, 1.0],
            )],
            [0.0, 0.0, 1.0, 1.0],
        )],
        [],
    );
    let primitive = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Stroke { .. }))
        .expect("extracted stroke");
    assert!(scene.replace_primitive_kind(
        primitive.id,
        ScenePrimitiveKind::Stroke {
            points: vec![[8.0, 32.0], [32.0, 32.0], [56.0, 32.0]],
            width: 8.0,
            color: [1.0, 0.0, 0.0, 1.0].into(),
            widths: Vec::new(),
            cap: StrokeCap::Butt,
            pattern: Some(Box::new(StrokePattern {
                dash: Vec::new(),
                dash_offset: 0.0,
                path_length: 0.0,
                colors: vec![
                    [1.0, 0.0, 0.0, 1.0],
                    [0.0, 1.0, 0.0, 1.0],
                    [0.0, 1.0, 0.0, 1.0],
                ],
            })),
        },
    ));
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    let red = pixel(&pixels, 64, 16, 32);
    assert!(
        is_red_slot(red),
        "first segment midpoint color must stay red, got {red:?}"
    );
    let green = pixel(&pixels, 64, 48, 32);
    assert!(
        is_green_slot(green),
        "second segment must use the green start color, got {green:?}"
    );
}

#[test]
fn graph_canvas_diagonal_stroke_paints_capsule_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(
            1,
            vec![(vec![[8.0, 8.0], [56.0, 56.0]], [1.0, 0.0, 0.0, 1.0])],
            [0.0, 0.0, 1.0, 1.0],
        )],
        [],
    );
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    let midline = pixel(&pixels, 64, 32, 32);
    assert!(
        is_red_slot(midline),
        "diagonal capsule midline must ink, got {midline:?}"
    );
    let far = pixel(&pixels, 64, 8, 56);
    assert!(
        is_blue_slot(far),
        "pixels far from the diagonal must stay GraphCanvas fill, got {far:?}"
    );
    let off_normal = pixel(&pixels, 64, 32, 28);
    assert!(
        off_normal[2] > 120 && off_normal[0] < 80,
        "4px off the diagonal must discard covering-quad corners, got {off_normal:?}"
    );
}

#[test]
fn graph_canvas_stroke_respects_ancestor_overflow_clip_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let mut canvas = graph_canvas_stroke_node(
        3,
        vec![(vec![[8.0, 32.0], [56.0, 32.0]], [1.0, 0.0, 0.0, 1.0])],
        [0.0, 1.0, 0.0, 1.0],
    );
    canvas.parent = Some(StableNodeId::new(2).unwrap());
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 1.0, 1.0]),
            overflow_parent(2, &[3], 20.0, 20.0, 24.0, 24.0, None),
            canvas,
        ],
        [],
    );
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    // A 1.6px line centred on a pixel boundary covers 0.8 of the row.
    let inside_stroke = pixel(&pixels, 64, 32, 32);
    assert!(
        (195..=213).contains(&inside_stroke[0]),
        "stroke inside the overflow clip must ink, got {inside_stroke:?}"
    );
    let inside_fill = pixel(&pixels, 64, 32, 26);
    assert!(
        is_green_slot(inside_fill),
        "GraphCanvas fill inside the clip and off the 1.6px stroke must stay green, got {inside_fill:?}"
    );
    let leaked_start = pixel(&pixels, 64, 8, 32);
    assert!(
        is_blue_slot(leaked_start),
        "stroke past the ancestor clip must not ink, got {leaked_start:?}"
    );
    let leaked_end = pixel(&pixels, 64, 56, 32);
    assert!(
        is_blue_slot(leaked_end),
        "stroke past the far clip edge must not ink, got {leaked_end:?}"
    );
}

#[test]
fn spinner_ticks_paint_capsule_coverage_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let mut spinner = extracted_div(
        2,
        &[],
        0.0,
        0.0,
        64.0,
        64.0,
        nana_ui_core::LayoutStyle::default(),
        None,
    );
    let mut spinner_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text();
    spinner_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: nana_ui_runtime::LayoutBox {
                    x: 20.0,
                    y: 20.0,
                    width: 24.0,
                    height: 24.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Spinner { phase: 0 },
                color: Some([1.0, 0.0, 0.0, 1.0].into()),
                align_to_adjacent_text: false,
            },
        ),
    );
    spinner.widget_paint = Some(Arc::new(spinner_paint));
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 1.0, 1.0]),
            spinner,
        ],
        [],
    );
    assert!(
        scene
            .primitives()
            .any(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Spinner { .. })),
        "Spinner visual must extract as Spinner capsules"
    );
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    let tick = pixel(&pixels, 64, 40, 32);
    assert!(
        tick[0] > 120,
        "phase-0 east tick midline (40,32) must ink, got {tick:?}"
    );
    let hub = pixel(&pixels, 64, 32, 32);
    assert!(
        is_blue_slot(hub),
        "spinner hub is inside the ring, not a tick, got {hub:?}"
    );
    let far = pixel(&pixels, 64, 8, 16);
    assert!(
        is_blue_slot(far),
        "pixels outside the centered 24px spinner must stay the sibling fill, got {far:?}"
    );
}

#[test]
fn graph_canvas_stroke_gpu_upload_scales_with_segment_count() {
    let _gpu_guard = crate::test_gpu::lock();
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    // Compare cold uploads. Reusing the previous scene's buffers measures only
    // changed byte ranges, so subtracting a cold fill baseline is not valid.
    let cold_work = |scene: UiScene| {
        let mut painter = SceneWgpuPainter::for_test(format);
        encode_scene_gpu_work(&device, &queue, &mut painter, &scene)
    };
    let fill = cold_work(graph_canvas_scene(Vec::new()));
    let work_16 = cold_work(graph_canvas_scene(l_stroke_edges(16)));
    let work_32 = cold_work(graph_canvas_scene(l_stroke_edges(32)));
    let work_64 = cold_work(graph_canvas_scene(l_stroke_edges(64)));
    let mesh_16 = work_16
        .gpu_upload_bytes
        .saturating_sub(fill.gpu_upload_bytes);
    let mesh_32 = work_32
        .gpu_upload_bytes
        .saturating_sub(fill.gpu_upload_bytes);
    let mesh_64 = work_64
        .gpu_upload_bytes
        .saturating_sub(fill.gpu_upload_bytes);
    // Isolation still includes the interned clip palette: every L-stroke
    // shares one FragmentClip, so GpuClip bytes stay constant.
    let instance_32 = mesh_32.saturating_sub(super::mesh::GPU_CLIP_BYTES);
    let instance_64 = mesh_64.saturating_sub(super::mesh::GPU_CLIP_BYTES);
    let instance_16 = mesh_16.saturating_sub(super::mesh::GPU_CLIP_BYTES);
    assert_eq!(instance_32, instance_16 * 2);
    assert!(instance_32 > 0, "strokes must add mesh instance bytes");
    assert_eq!(
        instance_64,
        instance_32 * 2,
        "doubling GraphCanvas edges must double isolated mesh instance bytes"
    );
    assert_eq!(
        work_32.draw_calls.saturating_sub(fill.draw_calls),
        1,
        "consecutive same-scissor Stroke primitives batch into one mesh draw"
    );
    assert_eq!(
        work_64.draw_calls.saturating_sub(fill.draw_calls),
        1,
        "64 batched GraphCanvas edges still issue one mesh draw"
    );
}

#[test]
fn graph_canvas_stroke_skips_identical_instance_upload() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let scene = graph_canvas_scene(l_stroke_edges(16));
    let first = encode_scene_gpu_work(&device, &queue, &mut painter, &scene);
    let second = encode_scene_gpu_work(&device, &queue, &mut painter, &scene.clone());
    assert!(
        second.gpu_upload_bytes < first.gpu_upload_bytes,
        "rebuilding the same stroke instances must skip the mesh upload, first {} second {}",
        first.gpu_upload_bytes,
        second.gpu_upload_bytes
    );
}

fn graph_canvas_scene(edges: Vec<(Vec<[f32; 2]>, [f32; 4])>) -> UiScene {
    let mut scene = UiScene::new();
    scene.apply_delta(
        [graph_canvas_stroke_node(1, edges, [0.0, 0.0, 1.0, 1.0])],
        [],
    );
    scene
}

fn l_stroke_edges(count: usize) -> Vec<(Vec<[f32; 2]>, [f32; 4])> {
    (0..count)
        .map(|index| {
            let x = 8.0 + (index % 8) as f32 * 6.0;
            let y = 8.0 + (index / 8) as f32 * 6.0;
            (
                vec![[x, y], [x + 4.0, y], [x + 4.0, y + 4.0]],
                [1.0, 0.0, 0.0, 1.0],
            )
        })
        .collect()
}

pub(super) fn paint_scene_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    painter: &mut SceneWgpuPainter,
    scene: &UiScene,
    logical_size: [f32; 2],
    physical_size: [u32; 2],
    scale_factor: f32,
) -> Vec<u8> {
    let viewport = ScenePaintViewport {
        logical_size,
        physical_size,
        scale_factor,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(
        device,
        wgpu::TextureFormat::Rgba8Unorm,
        physical_size[0],
        physical_size[1],
    );
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui articulated stroke probe"),
    });
    painter
        .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(
        device,
        queue,
        encoder,
        &texture,
        physical_size[0],
        physical_size[1],
    );
    drop(texture);
    pixels
}

fn encode_scene_gpu_work(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    painter: &mut SceneWgpuPainter,
    scene: &UiScene,
) -> crate::GpuWorkObservation {
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let target = test_target(device, wgpu::TextureFormat::Rgba8Unorm, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui articulated stroke work"),
    });
    painter
        .paint_encoder(scene, &mut encoder, &target, viewport, None, None)
        .unwrap();
    queue.submit([encoder.finish()]);
    painter
        .last_gpu_work()
        .expect("encoded GraphCanvas frame records GPU work")
}

#[test]
fn rotated_clip_does_not_paint_sibling_in_aabb_outside_rect() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            colored_quad_node(1, 8.0, 8.0, 16.0, 16.0, [0.0, 0.0, 1.0, 1.0]),
            rotated_overflow_parent(2, &[3], 16.0, 16.0, 32.0, 32.0),
            colored_quad_child(3, 2, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    let (probe_x, probe_y) = aabb_outside_rotated_overflow_probe();

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui rotated clip sibling"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let sibling = pixel(&pixels, 64, probe_x, probe_y);
    let inside = pixel(&pixels, 64, 32, 32);
    assert!(
        is_blue_slot(sibling),
        "rotated overflow must not cover sibling in AABB-outside-rect, pixel ({probe_x},{probe_y})={sibling:?}"
    );
    assert!(
        is_red_slot(inside),
        "rotated clip interior must still paint the overflowing child, got {inside:?}"
    );
    drop(texture);
}

#[test]
fn rotated_clip_does_not_paint_text_sibling_in_aabb_outside_rect() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            colored_quad_node(1, 8.0, 8.0, 16.0, 16.0, [0.0, 0.0, 1.0, 1.0]),
            rotated_overflow_parent(2, &[3], 16.0, 16.0, 32.0, 32.0),
            overflowing_text_child(3, 2, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    let (probe_x, probe_y) = aabb_outside_rotated_overflow_probe();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui rotated clip text sibling"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let sibling = pixel(&pixels, 64, probe_x, probe_y);
    let inside = pixel(&pixels, 64, 32, 32);
    assert!(
        is_blue_slot(sibling),
        "rotated overflow must not cover sibling with text in AABB-outside-rect, pixel ({probe_x},{probe_y})={sibling:?}"
    );
    assert!(
        inside[0] > 40,
        "rotated clip interior must still paint overflowing text, got {inside:?}"
    );
    drop(texture);
}

#[test]
fn rotated_clip_does_not_paint_host_texture_sibling_in_aabb_outside_rect() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            colored_quad_node(1, 8.0, 8.0, 16.0, 16.0, [0.0, 0.0, 1.0, 1.0]),
            rotated_overflow_parent(2, &[3], 16.0, 16.0, 32.0, 32.0),
            host_texture_child(3, 2, 0.0, 0.0, 64.0, 64.0, "layer"),
        ],
        [],
    );
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::RED);
    let registry = register_host_texture("layer", &view, 64, 64);
    let (probe_x, probe_y) = aabb_outside_rotated_overflow_probe();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, target_view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui rotated clip host texture sibling"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let sibling = pixel(&pixels, 64, probe_x, probe_y);
    let inside = pixel(&pixels, 64, 32, 32);
    assert!(
        is_blue_slot(sibling),
        "rotated overflow must not cover sibling with HostTexture in AABB-outside-rect, pixel ({probe_x},{probe_y})={sibling:?}"
    );
    assert!(
        is_red_slot(inside),
        "rotated clip interior must still sample HostTexture, got {inside:?}"
    );
    drop(view);
    drop(texture);
}

#[test]
fn nested_rotated_clips_reject_quad_inside_inner_outside_outer() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let mut inner = overflow_parent(3, &[4], 0.0, 0.0, 64.0, 64.0, None);
    inner.parent = Some(StableNodeId::new(2).unwrap());
    scene.apply_delta(
        [
            colored_quad_node(1, 8.0, 8.0, 16.0, 16.0, [0.0, 0.0, 1.0, 1.0]),
            rotated_overflow_parent(2, &[3], 16.0, 16.0, 32.0, 32.0),
            inner,
            colored_quad_child(4, 3, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    let child = scene
        .primitives()
        .find(|primitive| {
            matches!(
                primitive.kind,
                ScenePrimitiveKind::Quad {
                    background: Some(nana_ui_core::PaintColor::Srgb {
                        rgba: [1.0, 0.0, 0.0, 1.0]
                    }),
                    ..
                }
            )
        })
        .expect("overflowing child quad")
        .id;
    let child = scene
        .draw_primitive(child)
        .expect("overflowing child quad draw");
    assert!(
        super::clip::rotated_fragment_clips(
            &child.clips,
            super::clip::PaintOrigin::from(super::clip::paint_origin([0.0, 0.0], [0.0, 0.0]))
        )
        .len()
            >= 2,
        "child must carry two 45° parallelograms, got {:?}",
        child.clips
    );
    let (probe_x, probe_y) = nested_rotated_overflow_probe(&child.clips);

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui nested rotated clip"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("encoded frame records dest passes");
    assert!(
        counts.group >= 1,
        "two rotated clips must dest-composite the extra parallelogram, got {counts:?}"
    );
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let probe = pixel(&pixels, 64, probe_x, probe_y);
    let inside = pixel(&pixels, 64, 32, 32);
    assert!(
        !is_red_slot(probe),
        "nested extra clip must reject inner-inside/outer-outside, pixel ({probe_x},{probe_y})={probe:?}"
    );
    assert!(
        is_red_slot(inside),
        "intersection of both 45° clips must still paint, got {inside:?}"
    );
    drop(texture);
}

#[test]
fn rotated_clip_does_not_paint_custom_in_aabb_outside_rect() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            colored_quad_node(1, 8.0, 8.0, 16.0, 16.0, [0.0, 0.0, 1.0, 1.0]),
            rotated_overflow_parent(2, &[3], 16.0, 16.0, 32.0, 32.0),
            custom_render_child(3, 2, 0.0, 0.0, 64.0, 64.0, "test.fill"),
        ],
        [],
    );
    let mut renderers = SceneGpuRendererRegistry::new();
    renderers.insert(
        "test.fill",
        Arc::new(FillClipRenderer::new(&device, format)),
    );
    let (probe_x, probe_y) = aabb_outside_rotated_overflow_probe();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui rotated clip custom"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &view,
            viewport,
            None,
            Some(&renderers),
        )
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("encoded frame records dest passes");
    assert!(
        counts.group >= 1,
        "rotated Custom must dest-wrap fragment clip, got {counts:?}"
    );
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let sibling = pixel(&pixels, 64, probe_x, probe_y);
    let inside = pixel(&pixels, 64, 32, 32);
    assert!(
        is_blue_slot(sibling),
        "Custom AABB scissor must not leak rotated overflow, pixel ({probe_x},{probe_y})={sibling:?}"
    );
    assert!(
        is_red_slot(inside),
        "rotated clip interior must still paint Custom, got {inside:?}"
    );
    drop(texture);
}

#[test]
fn axis_aligned_clips_do_not_dest_wrap() {
    let origin = super::clip::PaintOrigin::from(super::clip::paint_origin([0.0, 0.0], [0.0, 0.0]));
    let aligned = [ClipRegion::axis_aligned(
        SceneRect {
            x: 10.0,
            y: 10.0,
            width: 20.0,
            height: 20.0,
        },
        AffineTransform::IDENTITY,
    )];
    let rotated = {
        let k = std::f32::consts::FRAC_1_SQRT_2;
        [ClipRegion::axis_aligned(
            SceneRect {
                x: 16.0,
                y: 16.0,
                width: 32.0,
                height: 32.0,
            },
            AffineTransform::from_matrix(
                PaintTransform {
                    a: k,
                    b: k,
                    c: -k,
                    d: k,
                    ..PaintTransform::default()
                }
                .around_center(16.0, 16.0, 32.0, 32.0),
            ),
        )]
    };
    let custom = ScenePrimitiveKind::Custom {
        node: CustomPassNode::new("test.fill", "slot", 1),
        mask: None,
    };
    let quad = ScenePrimitiveKind::Quad {
        background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
        border_color: None,
        border_width: 0.0,
        corner_radius: [0.0; 4],
        shadow: None,
        surface: Box::default(),
    };
    assert!(clip_dests_for(&custom, &aligned, origin).is_empty());
    assert!(clip_dests_for(&quad, &aligned, origin).is_empty());
    assert_eq!(clip_dests_for(&custom, &rotated, origin).len(), 1);
    assert!(
        clip_dests_for(&quad, &rotated, origin).is_empty(),
        "single rotated clip stays in Quad vertex attrs"
    );
    assert_eq!(
        super::clip::fragment_clip(&aligned, origin),
        super::clip::FragmentClip::PASS
    );

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            overflow_parent(1, &[2], 0.0, 0.0, 64.0, 64.0, None),
            colored_quad_child(2, 1, 8.0, 8.0, 48.0, 48.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let target = test_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui axis-aligned clip no dest wrap"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &target, viewport, None, None)
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("encoded frame records dest passes");
    assert_eq!(
        counts.group, 0,
        "axis-aligned overflow must stay PASS fragment_clip, got {counts:?}"
    );
    assert_eq!(
        counts.color, 1,
        "axis-aligned clip must stay in one dest color pass without dest-group wrap, got {counts:?}"
    );
    queue.submit([encoder.finish()]);
}

#[test]
fn mesh_polygon_clip_stays_in_gpu_clip_not_dest() {
    let origin = super::clip::PaintOrigin::from(super::clip::paint_origin([0.0, 0.0], [0.0, 0.0]));
    let polygon = [ClipRegion::polygon(
        SceneRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        },
        AffineTransform::IDENTITY,
        vec![[0.0, 0.0], [64.0, 0.0], [32.0, 64.0]],
    )];
    let stroke = ScenePrimitiveKind::Stroke {
        points: vec![[8.0, 32.0], [56.0, 32.0]],
        width: 8.0,
        color: [1.0, 0.0, 0.0, 1.0].into(),
        widths: Vec::new(),
        cap: StrokeCap::Round,
        pattern: None,
    };
    let quad = ScenePrimitiveKind::Quad {
        background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
        border_color: None,
        border_width: 0.0,
        corner_radius: [0.0; 4],
        shadow: None,
        surface: Box::default(),
    };
    assert_eq!(
        clip_dests_for(&quad, &polygon, origin).len(),
        1,
        "quads dest-wrap ancestor polygon (vertex locations full)"
    );
    assert!(
        clip_dests_for(&stroke, &polygon, origin).is_empty(),
        "mesh GpuClip owns the innermost polygon; no dest pass"
    );
    let inset_and_polygon = [
        ClipRegion::rounded(
            SceneRect {
                x: 0.0,
                y: 0.0,
                width: 64.0,
                height: 64.0,
            },
            AffineTransform::IDENTITY,
            16.0,
        ),
        polygon[0].clone(),
    ];
    let mesh_dests = clip_dests_for(&stroke, &inset_and_polygon, origin);
    assert_eq!(
        mesh_dests.len(),
        1,
        "mesh dest must keep displaced inset(round) when GpuClip owns the polygon"
    );
    assert!(
        mesh_dests[0].corner_radius > 0.0 && mesh_dests[0].polygon_count < 3,
        "mesh dest is the inset(round), not a second polygon, got {mesh_dests:?}"
    );
    assert_eq!(
        clip_dests_for(&quad, &inset_and_polygon, origin).len(),
        2,
        "quads dest-wrap inset(round) and the polygon"
    );
}

#[test]
fn translucent_parent_composites_overlapping_children_as_a_group() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            translucent_parent(1, &[2, 3], 0.0, 0.0, 64.0, 32.0, 0.5),
            colored_quad_child(2, 1, 0.0, 0.0, 40.0, 32.0, [1.0, 0.0, 0.0, 1.0]),
            colored_quad_child(3, 1, 24.0, 0.0, 40.0, 32.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    assert_eq!(
        scene
            .opacity_groups(nana_ui_runtime::StableNodeId::new(2).unwrap())
            .to_vec(),
        vec![nana_ui_scene::OpacityGroup {
            node: nana_ui_runtime::StableNodeId::new(1).unwrap(),
            opacity: 0.5,
            filter: nana_ui_core::ColorFilter::default(),
            mix_blend: nana_ui_core::MixBlendMode::Normal,
            inset_shadow: None,
            edge_fade: None,
            motion_streak: [0.0, 0.0],
            filter_motion_id: 0,
            opacity_motion_id: 0,
        }]
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 32.0],
        physical_size: [64, 32],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 32);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui group opacity paint"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("encoded frame records dest passes");
    assert!(
        counts.group >= 1,
        "overlapping translucent children must use a group layer, got {counts:?}"
    );
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 32);
    let left = pixel(&pixels, 64, 8, 16);
    let overlap = pixel(&pixels, 64, 32, 16);
    let right = pixel(&pixels, 64, 56, 16);
    assert!(
        left[0] > 90 && left[0] < 160 && left[1] < 40 && left[2] < 40,
        "non-overlap must be parent opacity over black, got {left:?}"
    );
    assert!(
        right[0] > 90 && right[0] < 160 && right[1] < 40 && right[2] < 40,
        "non-overlap must be parent opacity over black, got {right:?}"
    );
    let overlap_delta = (overlap[0] as i16 - left[0] as i16).unsigned_abs();
    assert!(
        overlap_delta < 20 && overlap[1] < 40 && overlap[2] < 40,
        "group opacity must not darken overlapping children, left={left:?} overlap={overlap:?}"
    );
    drop(texture);
}

#[test]
fn drop_shadow_samples_dest_group_alpha_not_box_shadow_quads() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let shadow_srgb = [0.5, 0.5, 0.5, 1.0];
    scene.apply_delta(
        [extracted_div(
            1,
            &[],
            8.0,
            8.0,
            16.0,
            16.0,
            nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                paint: nana_ui_core::PaintStyle {
                    filter: Some(nana_ui_core::ColorFilter {
                        drop_shadow: Some(nana_ui_core::FilterDropShadow {
                            offset_x: 16.0,
                            offset_y: 0.0,
                            blur_radius: 0.0,
                            color: shadow_srgb.into(),
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            },
            Some([1.0, 0.0, 0.0, 1.0]),
        )],
        [],
    );
    assert_eq!(
        scene
            .opacity_groups(nana_ui_runtime::StableNodeId::new(1).unwrap())
            .len(),
        1,
        "drop-shadow must isolate a dest-group"
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui drop-shadow dest-group paint"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("encoded frame records dest passes");
    assert!(
        counts.group >= 1,
        "drop-shadow must composite via dest-group, got {counts:?}"
    );
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let fill = pixel(&pixels, 64, 12, 16);
    let shadow = pixel(&pixels, 64, 32, 16);
    let left = pixel(&pixels, 64, 4, 16);
    let linearized = super::color::to_rgba8(super::color::pack_linear(shadow_srgb));
    let raw_srgb = super::color::to_rgba8(shadow_srgb);
    assert!(
        fill[0] > 200 && fill[1] < 40 && fill[2] < 40,
        "source silhouette must stay red, got {fill:?}"
    );
    assert!(
        (shadow[0] as i16 - linearized[0] as i16).unsigned_abs() < 20
            && (shadow[1] as i16 - linearized[1] as i16).unsigned_abs() < 20
            && (shadow[2] as i16 - linearized[2] as i16).unsigned_abs() < 20,
        "mid-channel drop-shadow must pack_linear like box-shadow, got {shadow:?} expected {linearized:?}"
    );
    assert!(
        (shadow[0] as i16 - raw_srgb[0] as i16).unsigned_abs() > 40,
        "raw sRGB gray must not pass as linearized, got {shadow:?} raw {raw_srgb:?}"
    );
    assert!(
        left[0] < 20 && left[1] < 20 && left[2] < 20,
        "no box-shadow geometry left of the silhouette, got {left:?}"
    );
    drop(texture);
}

#[test]
fn drop_shadow_dest_group_follows_scene_origin() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [extracted_div(
            1,
            &[],
            40.0,
            8.0,
            16.0,
            16.0,
            nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                paint: nana_ui_core::PaintStyle {
                    filter: Some(nana_ui_core::ColorFilter {
                        drop_shadow: Some(nana_ui_core::FilterDropShadow {
                            offset_x: 16.0,
                            offset_y: 0.0,
                            blur_radius: 0.0,
                            color: [0.5, 0.5, 0.5, 1.0].into(),
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            },
            Some([1.0, 0.0, 0.0, 1.0]),
        )],
        [],
    );
    // A view of the scene from x = 32: the node lands at dest x 8..24 and
    // its shadow at 24..40.
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [32.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui drop-shadow scene origin"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let fill = pixel(&pixels, 64, 16, 16);
    let shadow = pixel(&pixels, 64, 32, 16);
    assert!(
        fill[0] > 200 && fill[1] < 40 && fill[2] < 40,
        "the filtered node must paint at its dest position, got {fill:?}"
    );
    assert!(
        shadow[1] > 40 && shadow[1] == shadow[2],
        "its drop-shadow must paint beside it, got {shadow:?}"
    );
    drop(texture);
}

#[test]
fn outline_and_shadow_spread_stay_css_px_at_hidpi() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [extracted_div(
            1,
            &[],
            24.0,
            24.0,
            16.0,
            16.0,
            nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    outline: Some(nana_ui_core::PaintColor::srgb([0.0, 1.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                paint: nana_ui_core::PaintStyle {
                    outline: nana_ui_core::OutlineSpec {
                        width: 2.0,
                        style: nana_ui_core::OutlineStyle::Solid,
                    },
                    box_shadows: vec![nana_ui_core::BoxShadowSpec {
                        offset_x: 0.0,
                        offset_y: 0.0,
                        blur_radius: 0.0,
                        spread_radius: 4.0,
                        color: [0.0, 0.0, 1.0, 1.0].into(),
                        inset: false,
                    }],
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            },
            Some([1.0, 0.0, 0.0, 1.0]),
        )],
        [],
    );

    let assert_band = |label: &str, pixels: &[u8], width: u32, scale: f32| {
        let sx = |logical: f32| (logical * scale).floor() as u32;
        let fill = pixel(pixels, width, sx(32.0), sx(32.0));
        let outline = pixel(pixels, width, sx(23.0), sx(32.0));
        let spread = pixel(pixels, width, sx(21.0), sx(32.0));
        let beyond = pixel(pixels, width, sx(19.5), sx(32.0));
        assert!(
            is_red_slot(fill),
            "{label} fill must stay red, got {fill:?}"
        );
        assert!(
            is_green_slot(outline),
            "{label} 2px outline must cover 1 CSS px outside the box, got {outline:?}"
        );
        assert!(
            is_blue_slot(spread),
            "{label} spread 4px must cover 3 CSS px outside the box, got {spread:?}"
        );
        assert!(
            beyond[0] < 20 && beyond[1] < 20 && beyond[2] < 20,
            "{label} must not enlarge spread at HiDPI (4.5 CSS px outside), got {beyond:?}"
        );
    };

    let one_x = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    assert_band("1x", &one_x, 64, 1.0);
    let two_x = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [128, 128],
        2.0,
    );
    assert_band("2x", &two_x, 128, 2.0);
}

#[test]
fn host_texture_paints_in_document_order_with_runtime_button() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let (scene, registry, texture, overlay_fill) =
        runtime_button_over_host_texture_scene(&device, &queue, format);
    assert!(
        overlay_fill[3] > 0.99,
        "Selected Button theme fill must be opaque, got {overlay_fill:?}"
    );
    let (target, target_view) = test_copy_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui runtime button order paint"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    assert_mixed_gpu_pass_counts(&painter);
    let order = scene
        .primitives()
        .map(|primitive| match &primitive.kind {
            ScenePrimitiveKind::Quad { .. } => "quad",
            ScenePrimitiveKind::HostTexture { .. } => "host-texture",
            ScenePrimitiveKind::Text { .. } => "text",
            _ => "other",
        })
        .collect::<Vec<_>>();
    assert!(
        order.iter().filter(|kind| **kind == "host-texture").count() == 1
            && order.contains(&"quad"),
        "runtime tree must emit background/overlay quads and one host texture, got {order:?}"
    );
    let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
    let background = pixel(&pixels, 64, 32, 8);
    let texture_only = pixel(&pixels, 64, 32, 18);
    let foreground = pixel(&pixels, 64, 32, 36);
    assert!(
        is_danger_fill(background),
        "background quad below the texture must stay the Danger fill, got {background:?} order={order:?}"
    );
    assert!(
        is_green_slot(texture_only),
        "texture-only band should stay green, got {texture_only:?} order={order:?}"
    );
    assert!(
        !is_green_slot(foreground) && !is_danger_fill(foreground),
        "Selected Button fill must paint over the host texture, got {foreground:?} order={order:?} fill={overlay_fill:?}"
    );
    drop(texture);
}

#[test]
fn two_host_texture_layers_paint_with_opaque_chrome_between() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let (scene, registry, layers) =
        two_host_texture_layers_with_chrome_scene(&device, &queue, format);
    let (target, target_view) = test_copy_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui layered host texture paint"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    assert_mixed_gpu_pass_counts(&painter);
    let custom = scene
        .primitives()
        .filter(|primitive| matches!(primitive.kind, ScenePrimitiveKind::HostTexture { .. }))
        .count();
    assert_eq!(custom, 2, "layered scene must sample two HostTexture nodes");
    let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
    let background_only = pixel(&pixels, 64, 32, 8);
    let chrome = pixel(&pixels, 64, 32, 20);
    let foreground = pixel(&pixels, 64, 32, 36);
    assert!(
        is_blue_slot(background_only),
        "bg-only region must stay the background texture, got {background_only:?}"
    );
    assert!(
        !is_blue_slot(chrome) && !is_red_slot(chrome),
        "chrome not covered by the foreground texture must stay the Button fill, got {chrome:?}"
    );
    assert!(
        is_red_slot(foreground),
        "foreground HostTexture must cover chrome where they overlap, got {foreground:?}"
    );
    drop(layers);
}

#[test]
fn geometry_and_text_share_single_sampled_dest_pass() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let scene = labeled_selected_button_scene();
    let has_text = scene
        .primitives()
        .any(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Text { .. }));
    let has_quad = scene
        .primitives()
        .any(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Quad { .. }));
    assert!(
        has_text && has_quad,
        "Selected Button must emit fill + label"
    );
    let has_gpu = scene.primitives().any(|primitive| {
        matches!(
            primitive.kind,
            ScenePrimitiveKind::HostTexture { .. }
                | ScenePrimitiveKind::InlineGpu { .. }
                | ScenePrimitiveKind::Custom { .. }
        )
    });
    assert!(!has_gpu);
    let target = test_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui single-sampled quad and text"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &target, viewport, None, None)
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("encoded frame records dest passes");
    assert_eq!(
        counts.color, 1,
        "Quad/Mesh and Text must share one single-sampled dest color pass, got {counts:?}"
    );
    assert_eq!(
        counts.blit, 1,
        "dest→window blit is one extra pass, got {counts:?}"
    );
    queue.submit([encoder.finish()]);
}

#[test]
fn paint_accepts_rotation_and_letter_spacing() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(
            document,
            RuntimeButton::new("Hi")
                .kind(ButtonKind::Selected)
                .layout(square_button_layout()),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, button.stable_id(), 8.0, 16.0, 48.0, 32.0);
    let mut style = nana_ui_runtime::NodeStyle {
        layout: square_button_layout(),
        ..Default::default()
    };
    let layout_mut = Arc::make_mut(&mut style.layout);
    layout_mut.transforms.transform = Some(nana_ui_core::PaintTransform {
        a: 0.0,
        b: 1.0,
        c: -1.0,
        d: 0.0,
        e: 0.0,
        f: 0.0,
    });
    layout_mut.text_ext.letter_spacing = Some(0.5);
    layout_mut.text_ext.font_family = Some("Noto Sans SC".into());
    layout.set_style(button.stable_id(), style);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);
    validate_scene(&scene, None, None, crate::test_gpu::context().generation())
        .expect("rotation and tracking must validate");
    let target = test_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui affine tracking paint"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &target, viewport, None, None)
        .expect("supported affine and tracking must paint");
    queue.submit([encoder.finish()]);
}

#[test]
fn letter_spacing_changes_painted_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let tight = labeled_selected_button_scene();
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(
            document,
            RuntimeButton::new("Hi")
                .kind(ButtonKind::Selected)
                .layout(square_button_layout()),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, button.stable_id(), 8.0, 16.0, 48.0, 32.0);
    let mut style = nana_ui_runtime::NodeStyle {
        layout: square_button_layout(),
        ..Default::default()
    };
    Arc::make_mut(&mut style.layout).text_ext.letter_spacing = Some(8.0);
    layout.set_style(button.stable_id(), style);
    context.commit_mutations(layout).unwrap();
    let tracked = commit_scene(&mut context);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let paint = |painter: &mut SceneWgpuPainter, scene: &UiScene| -> Vec<u8> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui tracking paint"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        readback_rgba(&device, &queue, encoder, &texture, 64, 64)
    };
    let first = paint(&mut painter, &tight);
    let second = paint(&mut painter, &tracked);
    assert_ne!(
        first, second,
        "8px letter-spacing must change painted pixels versus default tracking"
    );
    drop(texture);
}

#[test]
fn painted_extent_reports_the_fitted_device_pixels_not_the_layout_box() {
    // 消费方按「这张宿主纹理实际被画到多少设备像素」准备内容(超分、
    // 重新解码)。布局盒不是这个数:`ContentFit` 会把 64x32 的源按比例
    // 放进 64x64 的盒子里,缩放因子还要再乘一遍。
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let preview = context
        .create_component(document, GpuTextureView::new("layer").contain())
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, preview.stable_id(), 0.0, 0.0, 64.0, 64.0);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);
    let view = solid_texture_view(&device, &queue, format, 64, 32, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 32);
    assert_eq!(
        registry.painted_extent("layer"),
        None,
        "还没画过就没有绘制尺寸可报"
    );
    let (_target, target_view) = test_copy_target(&device, format, 128, 128);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [128, 128],
        scale_factor: 2.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui host texture painted extent"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    queue.submit(std::iter::once(encoder.finish()));
    assert_eq!(
        registry.painted_extent("layer"),
        Some([128, 64]),
        "64x32 的源 contain 进 64x64 的盒子是 64x32 逻辑像素,2 倍缩放后是 128x64"
    );
    registry.remove("layer");
    assert_eq!(
        registry.painted_extent("layer"),
        None,
        "slot 被移除后不该留下上一帧的绘制尺寸"
    );
}

#[test]
fn painted_extent_is_the_largest_consumer_of_a_shared_slot_in_any_paint_order() {
    // 同一个 slot 被两个不同尺寸的节点采样:纹理只有一份,它的需求要满足
    // 大的那个,且与谁后画无关;大的那个缩小后,下一次全新绘制随之回落。
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let (_target, target_view) = test_copy_target(&device, format, 128, 128);
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 128.0],
        physical_size: [128, 128],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    for large_first in [true, false] {
        let mut painter = SceneWgpuPainter::for_test(format);
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let first = context
            .create_component(document, GpuTextureView::new("cover"))
            .unwrap();
        let second = context
            .create_component(document, GpuTextureView::new("cover"))
            .unwrap();
        let (large, small) = if large_first {
            (first, second)
        } else {
            (second, first)
        };
        let mut layout = MutationQueue::new();
        write_box(&mut layout, large.stable_id(), 0.0, 0.0, 96.0, 96.0);
        write_box(&mut layout, small.stable_id(), 100.0, 100.0, 24.0, 24.0);
        context.commit_mutations(layout).unwrap();
        let registry = register_host_texture("cover", &view, 64, 64);
        let paint = |painter: &mut SceneWgpuPainter, scene: &UiScene| {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nana-ui shared slot painted extent"),
            });
            painter
                .paint_encoder(
                    scene,
                    &mut encoder,
                    &target_view,
                    viewport,
                    Some(&registry),
                    None,
                )
                .unwrap();
            queue.submit(std::iter::once(encoder.finish()));
        };
        let scene = commit_scene(&mut context);
        paint(&mut painter, &scene);
        assert_eq!(registry.painted_extent("cover"), Some([96, 96]));

        let seen = registry.painted_revision();
        let mut layout = MutationQueue::new();
        write_box(&mut layout, large.stable_id(), 0.0, 0.0, 48.0, 48.0);
        context.commit_mutations(layout).unwrap();
        let scene = commit_scene(&mut context);
        paint(&mut painter, &scene);
        assert_eq!(registry.painted_extent("cover"), Some([48, 48]));
        let mut changed = Vec::new();
        registry.painted_changes_since(seen, &mut changed);
        assert_eq!(changed, vec![std::sync::Arc::<str>::from("cover")]);

        drop(painter);
        assert_eq!(
            registry.painted_extent("cover"),
            None,
            "画家没了,它登记的需求随之撤回"
        );
    }
}

#[cfg(feature = "wgpu-interop")]
#[test]
fn host_texture_wrapped_with_an_srgb_view_is_decoded_when_sampled() {
    // 计算着色器只能写 `Rgba8Unorm` 存储纹理,内容却是 sRGB 编码的;场景必须
    // 按 `Rgba8UnormSrgb` 采样同一份字节才会解码。按默认视图包装会把编码值
    // 当线性值,画面整体发白。
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nana-ui srgb view probe"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &[128u8, 128, 128, 255].repeat(16),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(16),
            rows_per_image: Some(4),
        },
        wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
    );
    let gpu = crate::test_gpu::context();
    assert!(
        nana_gpu::GpuTexture::from_wgpu_with_view_format(
            &gpu,
            texture.clone(),
            wgpu::TextureFormat::Bgra8UnormSrgb,
        )
        .is_err(),
        "只能换 sRGB/线性两种写法,不能换存储格式"
    );
    let wrapped = nana_gpu::GpuTexture::from_wgpu_with_view_format(
        &gpu,
        texture,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    )
    .unwrap();
    let registry = HostTextureRegistry::new();
    registry.register(
        "layer",
        crate::HostTexture::new(&wrapped),
        4,
        4,
        crate::HostTextureAlphaMode::Opaque,
    );
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let preview = context
        .create_component(document, GpuTextureView::new("layer"))
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, preview.stable_id(), 0.0, 0.0, 16.0, 16.0);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);
    let (target, target_view) = test_copy_target(&device, format, 16, 16);
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui srgb view paint"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            ScenePaintViewport {
                logical_size: [16.0, 16.0],
                physical_size: [16, 16],
                scale_factor: 1.0,
                scene_origin: [0.0, 0.0],
                target_origin: [0.0, 0.0],
                clear_color: [0.0, 0.0, 0.0, 1.0],
                clear: true,
            },
            Some(&registry),
            None,
        )
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &target, 16, 16);
    let center = ((8 * 16 + 8) * 4) as usize;
    // sRGB 128 解码为线性约 0.216,写进线性目标约 55。
    assert!(
        (50..=60).contains(&pixels[center]),
        "sampled {} instead of the decoded ~55",
        pixels[center]
    );
}

#[test]
fn host_texture_rounded_clip_matches_sibling_quad_not_fitted_dest() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let preview = context
        .create_component(
            document,
            GpuTextureView::new("layer")
                .with_corner_radius(32.0)
                .contain(),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, preview.stable_id(), 0.0, 0.0, 64.0, 64.0);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);
    let view = solid_texture_view(&device, &queue, format, 64, 32, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 32);
    let (target, target_view) = test_copy_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui host texture rounded clip"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
    let center = pixel(&pixels, 64, 32, 32);
    let dest_corner = pixel(&pixels, 64, 2, 18);
    assert!(
        is_green_slot(center),
        "contain dest center must stay inside the sibling Quad circle, got {center:?}"
    );
    assert!(
        dest_corner[1] < 40,
        "letterboxed dest corner is outside the 32px node circle and must not round the dest, got {dest_corner:?}"
    );
    drop(view);
}

#[test]
fn host_texture_clips_each_corner_with_its_own_radius() {
    // 只圆顶部两角:底部两角必须保持直角,不能取四角最大值一起圆掉。
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let preview = context
        .create_component(
            document,
            GpuTextureView::new("layer").with_corner_radii([24.0, 24.0, 0.0, 0.0]),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, preview.stable_id(), 0.0, 0.0, 64.0, 64.0);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 64);
    let (target, target_view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui host texture per-corner clip"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            ScenePaintViewport {
                logical_size: [64.0, 64.0],
                physical_size: [64, 64],
                scale_factor: 1.0,
                scene_origin: [0.0, 0.0],
                target_origin: [0.0, 0.0],
                clear_color: [0.0, 0.0, 0.0, 1.0],
                clear: true,
            },
            Some(&registry),
            None,
        )
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
    for (x, y) in [(1, 1), (62, 1)] {
        let corner = pixel(&pixels, 64, x, y);
        assert!(
            corner[1] < 40,
            "top corner ({x},{y}) must be clipped, got {corner:?}"
        );
    }
    for (x, y) in [(1, 62), (62, 62)] {
        let corner = pixel(&pixels, 64, x, y);
        assert!(
            is_green_slot(corner),
            "bottom corner ({x},{y}) stays square, got {corner:?}"
        );
    }
    drop(view);
}

/// A 64px circle (`overflow: hidden`, radius 32) at the origin around `child`,
/// which covers it edge to edge.
fn rounded_clip_around(child: ExtractedNode) -> [ExtractedNode; 2] {
    let parent = extracted_div(
        1,
        &[child.id.get()],
        0.0,
        0.0,
        64.0,
        64.0,
        nana_ui_core::LayoutStyle {
            overflow_x: OverflowSpec::Hidden,
            overflow_y: OverflowSpec::Hidden,
            border_radius: Some(32.0),
            ..nana_ui_core::LayoutStyle::default()
        },
        None,
    );
    [parent, child]
}

/// The pixels inside, on and outside the 64px circle's curve.
fn rounded_clip_edge_samples(pixels: &[u8]) -> ([u8; 4], [u8; 4], [u8; 4]) {
    // Pixel (6, 12) has its center 0.1px outside the circle: a binary test
    // clears it, a one-pixel ramp keeps about 40%. (1, 1) is well outside,
    // (32, 32) well inside.
    (
        pixel(pixels, 64, 32, 32),
        pixel(pixels, 64, 6, 12),
        pixel(pixels, 64, 1, 1),
    )
}

#[test]
fn child_quad_is_antialiased_by_its_parents_rounded_clip() {
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let mut scene = UiScene::new();
    scene.apply_delta(
        rounded_clip_around(colored_quad_child(
            2,
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0, 1.0, 0.0, 1.0],
        )),
        [],
    );
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    let (inside, edge, outside) = rounded_clip_edge_samples(&pixels);
    assert_eq!(inside[1], 255, "inside the clip, got {inside:?}");
    assert!(
        (40..=200).contains(&edge[1]),
        "a pixel on the clip's curve must be partially covered, got {edge:?}"
    );
    assert_eq!(outside[1], 0, "outside the clip, got {outside:?}");
}

#[test]
fn a_rounded_clip_edge_stays_one_device_pixel_under_an_anisotropic_transform() {
    // A round `overflow: hidden` parent under `rotate(30deg) scale(1.6, 0.6)`
    // clipping a larger green child, a quad or a texture: the clip's edge is
    // the only one in sight. Its ramp must be one device pixel across the
    // ellipse's own normal, which an isotropic `1 / sqrt|det|` gets wrong by
    // up to the square root of the anisotropy.
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("fill", &view, 64, 64);
    let (sin, cos) = 30f32.to_radians().sin_cos();
    let [a, b, c, d] = [cos * 1.6, sin * 1.6, -sin * 0.6, cos * 0.6];
    let parent = |child: u64| {
        let mut parent = extracted_div(
            1,
            &[child],
            16.0,
            16.0,
            32.0,
            32.0,
            nana_ui_core::LayoutStyle {
                overflow_x: OverflowSpec::Hidden,
                overflow_y: OverflowSpec::Hidden,
                border_radius: Some(16.0),
                ..nana_ui_core::LayoutStyle::default()
            },
            None,
        );
        Arc::make_mut(&mut parent.source_style.layout)
            .transforms
            .transform = Some(PaintTransform {
            a,
            b,
            c,
            d,
            ..PaintTransform::default()
        });
        parent
    };
    let children = [
        colored_quad_child(2, 1, 8.0, 8.0, 48.0, 48.0, [0.0, 1.0, 0.0, 1.0]),
        host_texture_child(2, 1, 8.0, 8.0, 48.0, 48.0, "fill"),
    ];
    for (kind, child) in ["quad", "texture"].into_iter().zip(children) {
        let mut scene = UiScene::new();
        scene.apply_delta([parent(2), child], []);
        let (target, target_view) = test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        SceneWgpuPainter::for_test(format)
            .paint_encoder(
                &scene,
                &mut encoder,
                &target_view,
                ScenePaintViewport {
                    logical_size: [64.0, 64.0],
                    physical_size: [64, 64],
                    scale_factor: 1.0,
                    scene_origin: [0.0, 0.0],
                    target_origin: [0.0, 0.0],
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    clear: true,
                },
                Some(&registry),
                None,
            )
            .unwrap();
        let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
        let det = a * d - b * c;
        let inverse = [d / det, -b / det, -c / det, a / det];
        for py in 0..64 {
            for px in 0..64 {
                let [sx, sy] = [px as f32 + 0.5 - 32.0, py as f32 + 0.5 - 32.0];
                let [lx, ly] = [
                    inverse[0] * sx + inverse[2] * sy,
                    inverse[1] * sx + inverse[3] * sy,
                ];
                let length = lx.hypot(ly).max(1e-6);
                let [nx, ny] = [lx / length, ly / length];
                // First order: the local distance over its screen gradient, M⁻ᵀ n.
                let gradient =
                    (inverse[0] * nx + inverse[1] * ny).hypot(inverse[2] * nx + inverse[3] * ny);
                let outside = (length - 16.0) / gradient;
                if outside.abs() > 1.2 {
                    continue;
                }
                let expected = (0.5 - outside).clamp(0.0, 1.0) * 255.0;
                let green = f32::from(pixel(&pixels, 64, px, py)[1]);
                assert!(
                    (green - expected).abs() <= 8.0,
                    "{kind} clipped: ({px},{py}) is {outside:+.3} px from the clip's rim, \
                     expected green {expected:.0}, got {green}"
                );
            }
        }
    }
    drop(view);
}

#[test]
fn rectangle_and_polygon_clip_edges_stay_one_device_pixel_under_a_transform() {
    // Under `rotate(20deg) scale(1.3, 0.8)`: a rectangular `overflow: hidden`
    // parent clipping a larger quad or texture, a `clip-path: polygon()`
    // parent clipping a larger quad, and a quad clipped by its own polygon.
    // Every edge is the clip's, compared with a one device pixel ramp over
    // its exact distance.
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("fill", &view, 64, 64);
    let green = [0.0, 1.0, 0.0, 1.0];
    let (sin, cos) = 20f32.to_radians().sin_cos();
    let [a, b, c, d] = [cos * 1.3, sin * 1.3, -sin * 0.8, cos * 0.8];
    let transform = Some(PaintTransform {
        a,
        b,
        c,
        d,
        ..PaintTransform::default()
    });
    let on_screen = |points: &[[f32; 2]]| -> Vec<[f32; 2]> {
        points
            .iter()
            .map(|[x, y]| {
                let [u, v] = [x - 32.0, y - 32.0];
                [32.0 + a * u + c * v, 32.0 + b * u + d * v]
            })
            .collect()
    };
    let square = on_screen(&[[16.0, 16.0], [48.0, 16.0], [48.0, 48.0], [16.0, 48.0]]);
    let triangle = on_screen(&[[16.0, 16.0], [48.0, 16.0], [32.0, 48.0]]);
    let mut rectangle = extracted_div(
        1,
        &[2],
        16.0,
        16.0,
        32.0,
        32.0,
        nana_ui_core::LayoutStyle {
            overflow_x: OverflowSpec::Hidden,
            overflow_y: OverflowSpec::Hidden,
            ..nana_ui_core::LayoutStyle::default()
        },
        None,
    );
    Arc::make_mut(&mut rectangle.source_style.layout)
        .transforms
        .transform = transform;
    let mut polygon = clip_path_polygon_parent(1, &[2], 16.0, 16.0, 32.0, 32.0);
    Arc::make_mut(&mut polygon.source_style.layout)
        .transforms
        .transform = transform;
    let mut own = clip_path_polygon_parent(1, &[], 16.0, 16.0, 32.0, 32.0);
    own.style = Arc::new(ComputedStyle {
        background: Some(green),
        ..ComputedStyle::default()
    });
    let layout = Arc::make_mut(&mut own.source_style.layout);
    layout.paint_colors.background = Some(nana_ui_core::PaintColor::srgb(green));
    layout.transforms.transform = transform;
    let quad_child = colored_quad_child(2, 1, 8.0, 8.0, 48.0, 48.0, green);
    let texture_child = host_texture_child(2, 1, 8.0, 8.0, 48.0, 48.0, "fill");
    type Case<'a> = (&'a str, Vec<ExtractedNode>, &'a [[f32; 2]]);
    let cases: [Case; 4] = [
        (
            "rectangle clip, quad",
            vec![rectangle.clone(), quad_child.clone()],
            &square,
        ),
        (
            "rectangle clip, texture",
            vec![rectangle, texture_child],
            &square,
        ),
        ("polygon clip, quad", vec![polygon, quad_child], &triangle),
        ("own polygon", vec![own], &triangle),
    ];
    for (label, nodes, corners) in cases {
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        let (target, target_view) = test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        SceneWgpuPainter::for_test(format)
            .paint_encoder(
                &scene,
                &mut encoder,
                &target_view,
                ScenePaintViewport {
                    logical_size: [64.0, 64.0],
                    physical_size: [64, 64],
                    scale_factor: 1.0,
                    scene_origin: [0.0, 0.0],
                    target_origin: [0.0, 0.0],
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    clear: true,
                },
                Some(&registry),
                None,
            )
            .unwrap();
        let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
        for py in 0..64 {
            for px in 0..64 {
                let outside = convex_polygon_distance([px as f32 + 0.5, py as f32 + 0.5], corners);
                if outside.abs() > 1.2 {
                    continue;
                }
                let expected = (0.5 - outside).clamp(0.0, 1.0) * 255.0;
                let green = f32::from(pixel(&pixels, 64, px, py)[1]);
                assert!(
                    (green - expected).abs() <= 8.0,
                    "{label}: ({px},{py}) is {outside:+.3} px from the edge, \
                     expected green {expected:.0}, got {green}"
                );
            }
        }
    }
    drop(view);
}

#[cfg(feature = "charts")]
mod chart_gpu {
    //! Chart marks on the GPU: every edge one device pixel of ramp, a
    //! translucent line painted once where its segments overlap, slices and
    //! area cells without seams, and arrays kept while nothing changes.
    use super::*;
    use nana_ui_charts::hit::ItemRegion;
    use nana_ui_charts::*;

    const SIZE: f32 = 128.0;

    /// A chart filling a `SIZE` box at `(x, y)`, its layout and its paint
    /// over black. Motion is off so the first frame is the last.
    fn paint(option: ChartOption, at: [f32; 2], scale: f32) -> (Vec<u8>, Arc<ChartLayout>) {
        let option = option.animation(Animation::disabled());
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let chart = context
            .create_component(document, nana_ui_widgets::Chart::new(option))
            .unwrap();
        let mut layout = MutationQueue::new();
        write_box(&mut layout, chart.stable_id(), at[0], at[1], SIZE, SIZE);
        context.commit_mutations(layout).unwrap();
        let scene = commit_scene(&mut context);
        let layout = nana_ui_widgets::Chart::layout(context.world(), chart.stable_id())
            .expect("chart geometry");
        let (device, queue) = test_device();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let side = ((SIZE + at[0].max(at[1])) * scale).ceil() as u32 + 2;
        let logical = side as f32 / scale;
        let pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [logical, logical],
            [side, side],
            scale,
        );
        (pixels, layout)
    }

    fn side(pixels: &[u8]) -> u32 {
        ((pixels.len() / 4) as f64).sqrt() as u32
    }

    /// A bare plot: no axes, labels, split lines or tooltip.
    fn bare() -> ChartOption {
        ChartOption::new()
            .grid(Grid {
                left: Some(Length::Px(0.0)),
                right: Some(Length::Px(0.0)),
                top: Some(Length::Px(0.0)),
                bottom: Some(Length::Px(0.0)),
                contain_label: false,
            })
            .tooltip(Tooltip::hidden())
            .x_axis(Axis::value().show(false).split_line(false))
            .y_axis(Axis::value().show(false).split_line(false))
    }

    fn white(alpha: f32) -> ChartColor {
        ChartColor::Rgba([1.0, 1.0, 1.0, alpha])
    }

    fn brightest(pixels: &[u8]) -> u8 {
        pixels.chunks(4).map(|p| p[0]).max().unwrap()
    }

    #[test]
    fn a_translucent_line_is_painted_once_where_its_segments_meet() {
        let line = |points: Vec<[f64; 2]>| {
            bare().series(
                LineSeries::new("l", points)
                    .color(white(0.5))
                    .width(8.0)
                    .symbol(Symbol::None, 0.0),
            )
        };
        let (straight, _) = paint(line(vec![[0.0, 0.5], [1.0, 0.5]]), [0.0, 0.0], 1.0);
        let reference = brightest(&straight);
        assert!(reference > 40, "the straight line inks: {reference}");
        // Short segments a fraction of the width, turning sharply.
        let zigzag: Vec<[f64; 2]> = (0..40)
            .map(|i| [i as f64 / 39.0, if i % 2 == 0 { 0.45 } else { 0.55 }])
            .collect();
        let (pixels, _) = paint(line(zigzag), [0.0, 0.0], 1.0);
        let peak = brightest(&pixels);
        assert!(
            peak <= reference + 2,
            "overlapping segments blended twice: {peak} over a single {reference}"
        );
    }

    #[test]
    fn line_edges_ramp_over_one_device_pixel_at_any_scale() {
        for scale in [1.0_f32, 2.0] {
            let option = bare().series(
                LineSeries::new("l", vec![[0.0, 0.5], [1.0, 0.5]])
                    .color(white(1.0))
                    .width(3.0)
                    .symbol(Symbol::None, 0.0),
            );
            let (pixels, _) = paint(option, [0.3, 0.3], scale);
            let width = side(&pixels);
            let column = width / 2;
            let partial = (0..width)
                .map(|y| pixel(&pixels, width, column, y)[0])
                .filter(|v| *v > 8 && *v < 247)
                .count();
            // One partial pixel above the line and one below.
            assert!(
                (1..=3).contains(&partial),
                "scale {scale}: {partial} partly covered pixels across the edge"
            );
        }
    }

    #[test]
    fn bar_edges_ramp_and_their_insides_are_solid() {
        let option = ChartOption::new()
            .tooltip(Tooltip::hidden())
            .x_axis(Axis::category(["a", "b"]).show(false))
            .y_axis(Axis::value().show(false).split_line(false))
            .series(BarSeries::new("b", [1.0, 0.6]).color(white(1.0)));
        let (pixels, layout) = paint(option, [0.37, 0.61], 1.0);
        let width = side(&pixels);
        let bar = layout
            .marks
            .shapes
            .iter()
            .find(|s| s.kind() == ShapeKind::Rect as u32 && s.meta[2] == 0)
            .expect("a bar")
            .to;
        let (x0, x1) = (bar[0] + 0.37, bar[2] + 0.37);
        let y = ((bar[1] + bar[3]) * 0.5 + 0.61) as u32;
        let inside = pixel(&pixels, width, ((x0 + x1) * 0.5) as u32, y)[0];
        assert!(inside >= 250, "a bar's inside is solid: {inside}");
        let outside = pixel(&pixels, width, (x0 - 2.0) as u32, y)[0];
        assert!(outside <= 4, "left of the bar is clear: {outside}");
        // The pixel the edge cuts is covered by about the part it covers.
        let edge = x0.floor() as u32;
        let cover = 1.0 - (x0 - x0.floor());
        let got = pixel(&pixels, width, edge, y)[0] as f32 / 255.0;
        assert!(
            got > 0.02 && got < 0.98 && (got - cover).abs() < 0.35,
            "edge pixel {got} for coverage {cover}"
        );
    }

    #[test]
    fn a_pie_slice_is_one_solid_colour_across_its_whole_sweep() {
        let option = ChartOption::new().tooltip(Tooltip::hidden()).series(
            PieSeries::new(
                "p",
                [
                    PieItem::new("a", 5.0).color(ChartColor::Rgba([1.0, 0.0, 0.0, 1.0])),
                    PieItem::new("b", 3.0).color(ChartColor::Rgba([0.0, 1.0, 0.0, 1.0])),
                    PieItem::new("c", 2.0).color(ChartColor::Rgba([0.0, 0.0, 1.0, 1.0])),
                ],
            )
            .ring(0.4, 0.9)
            .label(PieLabelPosition::None),
        );
        let at = [4.3, 6.7];
        let (pixels, layout) = paint(option, at, 1.0);
        let width = side(&pixels);
        let slice_at = |x: f32, y: f32| {
            layout.hit.items.iter().position(|item| match item.region {
                // The hit region reaches past the ring for the hover
                // growth; draw only the ring itself.
                ItemRegion::Sector {
                    center,
                    start,
                    end,
                    inner,
                    outer,
                } => ItemRegion::Sector {
                    center,
                    start,
                    end,
                    inner,
                    outer: outer - nana_ui_charts::hit::EMPHASIS_GROWTH,
                }
                .contains([x - at[0], y - at[1]]),
                region => region.contains([x - at[0], y - at[1]]),
            })
        };
        let mut solid: [Option<[u8; 4]>; 3] = [None; 3];
        let mut checked = [0; 3];
        for py in 0..width {
            for px in 0..width {
                let [x, y] = [px as f32 + 0.5, py as f32 + 0.5];
                let Some(slice) = slice_at(x, y) else {
                    continue;
                };
                // Well clear of the gaps and the ring's edges.
                let clear = (0..8).all(|step| {
                    let angle = step as f32 * std::f32::consts::FRAC_PI_4;
                    slice_at(x + 3.0 * angle.cos(), y + 3.0 * angle.sin()) == Some(slice)
                });
                if !clear {
                    continue;
                }
                let got = pixel(&pixels, width, px, py);
                let colour = *solid[slice].get_or_insert(got);
                assert!(
                    got.iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= 2),
                    "slice {slice}: ({px},{py}) is {got:?}, the rest of it {colour:?}"
                );
                checked[slice] += 1;
            }
        }
        assert!(checked.iter().all(|&count| count > 150), "{checked:?}");
        // The gap between slices is clear.
        assert!(solid.iter().all(Option::is_some));
    }

    #[test]
    fn area_cells_meet_without_seams() {
        let points: Vec<[f64; 2]> = (0..60)
            .map(|i| {
                let t = i as f64 / 59.0;
                [t, 0.6 + 0.3 * (t * 9.0).sin()]
            })
            .collect();
        let option = bare().series(
            LineSeries::new("a", points)
                .color(white(0.0))
                .width(0.0)
                .symbol(Symbol::None, 0.0)
                .area(AreaStyle {
                    color: Some(white(0.5)),
                    opacity: 1.0,
                    gradient: false,
                }),
        );
        let (pixels, layout) = paint(option, [0.5, 0.5], 1.0);
        let width = side(&pixels);
        let plot = layout.plot.expect("plot");
        // Just above the base, every column is covered once.
        let row = (plot[3] - 3.0) as u32;
        let values: Vec<u8> = (plot[0] as u32 + 2..plot[2] as u32 - 1)
            .map(|x| pixel(&pixels, width, x, row)[0])
            .collect();
        let first = values[0];
        assert!(first > 40, "the area inks: {first}");
        assert!(
            values.iter().all(|v| v.abs_diff(first) <= 2),
            "a seam between cells: {values:?}"
        );
    }

    #[test]
    fn radar_and_gauge_draw() {
        let radar = ChartOption::new()
            .tooltip(Tooltip::hidden())
            .radar(RadarCoord::new([
                RadarIndicator::new("a").max(1.0),
                RadarIndicator::new("b").max(1.0),
                RadarIndicator::new("c").max(1.0),
            ]))
            .series(
                RadarSeries::new("r", [RadarItem::new("x", vec![1.0, 0.5, 0.8])])
                    .area(AreaStyle::default()),
            );
        let (pixels, _) = paint(radar, [0.0, 0.0], 1.0);
        assert!(brightest(&pixels) > 40);
        let gauge = ChartOption::new()
            .tooltip(Tooltip::hidden())
            .series(GaugeSeries::new("g", 40.0));
        let (pixels, _) = paint(gauge, [0.0, 0.0], 1.0);
        assert!(brightest(&pixels) > 40);
    }

    /// Timings and upload volumes for the chart paths that run often. Not
    /// a gate: run with `--release -- --ignored --nocapture` and read.
    #[test]
    #[ignore = "measurement; run in release with --nocapture"]
    fn chart_cost_probe() {
        use std::time::Instant;
        let theme_option = ChartOption::new();
        let palette = nana_ui_core::SemanticPalette::dark();
        let lay = |option: &ChartOption| {
            let theme = ChartTheme::new(&palette, option, |_| [0.5; 4]);
            layout(&LayoutInput {
                option,
                size: [800.0, 400.0],
                theme: &theme,
                measure: &ApproximateMeasure,
                state: &ChartViewState::default(),
            })
        };
        let _ = theme_option;
        let time = |label: &str, runs: u32, mut work: Box<dyn FnMut()>| {
            work();
            let started = Instant::now();
            for _ in 0..runs {
                work();
            }
            let each = started.elapsed() / runs;
            eprintln!("{label}: {each:?}");
        };
        let scatter: Vec<[f64; 2]> = (0..100_000)
            .map(|i| {
                let t = i as f64 * 0.001;
                [
                    t.sin() * 100.0 + (i % 97) as f64,
                    t.cos() * 50.0 + (i % 89) as f64,
                ]
            })
            .collect();
        let scatter_option = ChartOption::new()
            .x_axis(Axis::value())
            .y_axis(Axis::value())
            .series(ScatterSeries::new("s", scatter).symbol(Symbol::Circle, 3.0));
        time(
            "layout scatter 100k",
            5,
            Box::new(|| {
                let _ = lay(&scatter_option);
            }),
        );
        let long: Vec<f64> = (0..100_000).map(|i| (i as f64 * 0.01).sin()).collect();
        let long_option = ChartOption::new()
            .x_axis(Axis::category((0..100_000).map(|i| i.to_string())).show(false))
            .y_axis(Axis::value())
            .series(
                LineSeries::new("l", long)
                    .sampling(Sampling::MinMax)
                    .symbol(Symbol::None, 0.0),
            );
        time(
            "layout line 100k min-max",
            5,
            Box::new(|| {
                let _ = lay(&long_option);
            }),
        );
        let stream = |offset: usize| {
            ChartOption::new()
                .animation(Animation::disabled())
                .x_axis(Axis::category(
                    (offset..offset + 600).map(|i| i.to_string()),
                ))
                .y_axis(Axis::value())
                .series(
                    LineSeries::new(
                        "frame ms",
                        (offset..offset + 600)
                            .map(|i| 16.0 + (i as f64 * 0.3).sin() * 3.0)
                            .collect::<Vec<_>>(),
                    )
                    .symbol(Symbol::None, 0.0),
                )
        };
        let mut offset = 0;
        time(
            "layout stream 600 (one append)",
            200,
            Box::new(move || {
                offset += 1;
                let _ = lay(&stream(offset));
            }),
        );
        let hover_layout = lay(&stream(0));
        let hover_option = stream(0);
        let mut x = 0.0_f32;
        time(
            "hover_at (axis trigger, 600 points)",
            10_000,
            Box::new(move || {
                x = (x + 7.0) % 800.0;
                let _ = hover_layout.hover_at(&hover_option, [x, 200.0]);
            }),
        );
        let scatter_hover = lay(&scatter_option);
        let scatter_option_ref = scatter_option.clone();
        let mut y = 0.0_f32;
        time(
            "hover_at (item trigger, 100k symbols)",
            200,
            Box::new(move || {
                y = (y + 3.0) % 400.0;
                let _ = scatter_hover.hover_at(&scatter_option_ref, [400.0, y]);
            }),
        );

        // The painter: a chart in motion, a frame where only time moved,
        // and a streaming append.
        let (device, queue) = test_device();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let chart = context
            .create_component(document, nana_ui_widgets::Chart::new(stream(0)))
            .unwrap();
        let mut boxes = MutationQueue::new();
        write_box(&mut boxes, chart.stable_id(), 0.0, 0.0, 64.0, 64.0);
        context.commit_mutations(boxes).unwrap();
        let scene = commit_scene(&mut context);
        let first = encode_scene_gpu_work(&device, &queue, &mut painter, &scene);
        let still = encode_scene_gpu_work(&device, &queue, &mut painter, &scene);
        eprintln!("painter first frame: {first:?}");
        eprintln!("painter frame, nothing changed: {still:?}");
        context
            .update_component(chart, |chart, _| chart.set_option(stream(1)))
            .unwrap();
        let scene = commit_scene(&mut context);
        let appended = encode_scene_gpu_work(&device, &queue, &mut painter, &scene);
        eprintln!("painter frame after one append: {appended:?}");
    }

    /// The shaders sample a transition the way `MarkTransition::progress`
    /// says: a bar half way through its entry is as tall as the CPU curve.
    #[test]
    fn a_bar_mid_entry_is_as_tall_as_the_cpu_easing_says() {
        let option = ChartOption::new()
            .animation(Animation {
                duration: 1.0,
                easing: nana_ui_core::Easing::EaseOutCubic,
                ..Animation::default()
            })
            .tooltip(Tooltip::hidden())
            .x_axis(Axis::category(["a"]).show(false))
            .y_axis(Axis::value().show(false).split_line(false))
            .series(BarSeries::new("b", [1.0]).color(white(1.0)));
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let chart = context
            .create_component(document, nana_ui_widgets::Chart::new(option))
            .unwrap();
        let mut boxes = MutationQueue::new();
        write_box(&mut boxes, chart.stable_id(), 0.0, 0.0, SIZE, SIZE);
        context.commit_mutations(boxes).unwrap();
        let mut scene = commit_scene(&mut context);
        let layout = nana_ui_widgets::Chart::layout(context.world(), chart.stable_id())
            .expect("chart geometry");
        let motion = layout.marks.transition.expect("entry motion");
        let bar = layout
            .marks
            .shapes
            .iter()
            .find(|s| s.kind() == ShapeKind::Rect as u32 && s.meta[2] == 0)
            .unwrap();
        let (device, queue) = test_device();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        for at in [0.25_f32, 0.5, 0.8] {
            let now = motion.start + std::time::Duration::from_secs_f32(at);
            scene.apply_presentation(context.world().presentation_store(), now, None);
            let t = motion.progress(now);
            let top = bar.from[1] + (bar.to[1] - bar.from[1]) * t;
            let pixels = paint_scene_rgba(
                &device,
                &queue,
                &mut painter,
                &scene,
                [SIZE, SIZE],
                [SIZE as u32, SIZE as u32],
                1.0,
            );
            // The column's coverage sums to the painted height.
            let column = ((bar.to[0] + bar.to[2]) * 0.5) as u32;
            let painted: f32 = (0..SIZE as u32)
                .map(|y| pixel(&pixels, SIZE as u32, column, y)[0] as f32 / 255.0)
                .sum();
            let expected = bar.to[3] - top;
            assert!(
                (painted - expected).abs() < 0.75,
                "at {at}s the bar is {painted}px, the CPU curve says {expected}px"
            );
        }
    }

    #[test]
    fn an_unchanged_chart_uploads_nothing_the_second_time() {
        let option = ChartOption::new()
            .animation(Animation::disabled())
            .x_axis(Axis::category(["a", "b", "c"]))
            .y_axis(Axis::value())
            .series(LineSeries::new("l", [1.0, 3.0, 2.0]));
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let chart = context
            .create_component(document, nana_ui_widgets::Chart::new(option))
            .unwrap();
        let mut layout = MutationQueue::new();
        write_box(&mut layout, chart.stable_id(), 0.0, 0.0, 64.0, 64.0);
        context.commit_mutations(layout).unwrap();
        let scene = commit_scene(&mut context);
        let (device, queue) = test_device();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let first = encode_scene_gpu_work(&device, &queue, &mut painter, &scene);
        assert!(first.gpu_upload_bytes > 0);
        // A clone is a new scene instance: the batch is rebuilt, the chart's
        // arrays are not sent again.
        let again = encode_scene_gpu_work(&device, &queue, &mut painter, &scene.clone());
        assert!(
            again.gpu_upload_bytes < first.gpu_upload_bytes / 4,
            "{again:?} after {first:?}"
        );
    }

    fn mount_styled_chart(
        option: ChartOption,
    ) -> (
        AppContext,
        DocumentId,
        nana_ui_runtime::Entity<nana_ui_widgets::Chart>,
        Arc<ChartLayout>,
    ) {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mut style = NodeStyle::default();
        let lay = Arc::make_mut(&mut style.layout);
        lay.width = Some(LengthSpec::Px(SIZE));
        lay.height = Some(LengthSpec::Px(SIZE));
        let chart = context
            .create_component(document, nana_ui_widgets::Chart::new(option).style(style))
            .unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(SIZE, SIZE))
            .unwrap();
        context.rebuild_hit_test(document);
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        context
            .shape_text(&work.text, &mut crate::NanaTextShaper::default())
            .unwrap();
        let layout = nana_ui_widgets::Chart::layout(context.world(), chart.stable_id())
            .expect("chart geometry");
        (context, document, chart, layout)
    }

    fn paint_chart_at(
        context: &AppContext,
        chart_id: StableNodeId,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        painter: &mut SceneWgpuPainter,
        now: std::time::Duration,
    ) -> Vec<u8> {
        let mut scene = UiScene::new();
        scene.apply_delta(context.world().extract_nodes(&[chart_id]), []);
        scene.apply_presentation(context.world().presentation_store(), now, None);
        paint_scene_rgba(
            device,
            queue,
            painter,
            &scene,
            [SIZE, SIZE],
            [SIZE as u32, SIZE as u32],
            1.0,
        )
    }

    #[test]
    fn mark_line_draws_over_series_and_widens_on_hover() {
        use nana_ui_charts::hit::MarkRegion;
        let option = bare().series(
            LineSeries::new("s", vec![[0.0, 0.2], [1.0, 0.2]])
                .color(ChartColor::Rgba([0.0, 0.0, 0.0, 0.0]))
                .width(0.0)
                .symbol(Symbol::None, 0.0)
                .mark_line(
                    MarkLine::new([MarkLineItem::y(0.5)])
                        .color(white(1.0))
                        .width(1.0)
                        .line_type(LineType::Solid)
                        .label(false),
                ),
        );
        let (mut context, document, chart, layout) = mount_styled_chart(option);
        let MarkRegion::Line { a, b } = layout.hit.marks[0].region else {
            panic!("expected mark line hit");
        };
        let (mid_x, mid_y) = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5);
        let col = mid_x as u32;
        let (device, queue) = test_device();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);

        let unhovered = paint_chart_at(
            &context,
            chart.stable_id(),
            &device,
            &queue,
            &mut painter,
            std::time::Duration::from_secs(1),
        );
        let base_coverage: f32 = (0..SIZE as u32)
            .map(|y| pixel(&unhovered, SIZE as u32, col, y)[0] as f32 / 255.0)
            .sum();
        assert!(
            (base_coverage - 1.0).abs() < 0.6,
            "1px mark line coverage {base_coverage}"
        );

        let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
        input
            .pointer(
                &mut context,
                nana_ui_input::PointerPhase::Move,
                mid_x,
                mid_y,
            )
            .unwrap();
        let hovered = paint_chart_at(
            &context,
            chart.stable_id(),
            &device,
            &queue,
            &mut painter,
            std::time::Duration::from_secs(1),
        );
        let hover_coverage: f32 = (0..SIZE as u32)
            .map(|y| pixel(&hovered, SIZE as u32, col, y)[0] as f32 / 255.0)
            .sum();
        assert!(
            hover_coverage > base_coverage + 1.4,
            "hovered mark line should thicken by ~2px: base={base_coverage}, hover={hover_coverage}"
        );
    }

    #[test]
    fn mark_area_draws_under_series_and_deepens_on_hover() {
        use nana_ui_charts::hit::MarkRegion;
        let option = bare().series(
            LineSeries::new("s", vec![[0.0, 0.5], [1.0, 0.5]])
                .color(ChartColor::Rgba([0.0, 0.0, 1.0, 1.0]))
                .width(6.0)
                .symbol(Symbol::None, 0.0)
                .mark_area(
                    MarkArea::new([MarkAreaItem::y(0.2, 0.8)])
                        .color(ChartColor::Rgba([1.0, 0.0, 0.0, 1.0]))
                        .opacity(0.25)
                        .label(false),
                ),
        );
        let (mut context, document, chart, layout) = mount_styled_chart(option);
        let MarkRegion::Area(rect) = layout.hit.marks[0].region else {
            panic!("expected mark area hit");
        };
        let cx = ((rect[0] + rect[2]) * 0.5) as u32;
        let line_y = ((rect[1] + rect[3]) * 0.5) as u32;
        let area_only_y = (rect[1] + 8.0) as u32;
        let (device, queue) = test_device();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);

        let before = paint_chart_at(
            &context,
            chart.stable_id(),
            &device,
            &queue,
            &mut painter,
            std::time::Duration::from_secs(1),
        );
        // The solid blue series draws over the red mark area.
        let on_line = pixel(&before, SIZE as u32, cx, line_y);
        assert!(on_line[2] > 240 && on_line[0] < 10, "{on_line:?}");
        let area_before = pixel(&before, SIZE as u32, cx, area_only_y)[0];
        assert!(area_before > 30 && area_before < 120, "{area_before}");

        let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
        input
            .pointer(
                &mut context,
                nana_ui_input::PointerPhase::Move,
                cx as f32,
                area_only_y as f32,
            )
            .unwrap();
        let after = paint_chart_at(
            &context,
            chart.stable_id(),
            &device,
            &queue,
            &mut painter,
            std::time::Duration::from_secs(1),
        );
        let area_after = pixel(&after, SIZE as u32, cx, area_only_y)[0];
        assert!(
            area_after > area_before + 30,
            "hovered mark area should deepen: before={area_before}, after={area_after}"
        );
    }

    #[test]
    fn candlestick_boxplot_and_heatmap_draw_on_gpu() {
        let candlestick = ChartOption::new()
            .tooltip(Tooltip::hidden())
            .x_axis(Axis::category(["a", "b"]).show(false))
            .y_axis(Axis::value().show(false).split_line(false))
            .series(
                CandlestickSeries::new("k", [[10.0, 80.0, 5.0, 90.0], [80.0, 20.0, 15.0, 85.0]])
                    .up_color(ChartColor::Rgba([0.0, 1.0, 0.0, 1.0]))
                    .down_color(ChartColor::Rgba([1.0, 0.0, 0.0, 1.0])),
            );
        let (pixels, _) = paint(candlestick, [0.0, 0.0], 1.0);
        assert!(pixels.chunks(4).any(|p| p[1] > 200 && p[0] < 20));
        assert!(pixels.chunks(4).any(|p| p[0] > 200 && p[1] < 20));

        let boxplot = ChartOption::new()
            .tooltip(Tooltip::hidden())
            .x_axis(Axis::category(["a"]).show(false))
            .y_axis(Axis::value().show(false).split_line(false))
            .series(
                BoxplotSeries::new("b", [[10.0, 30.0, 50.0, 70.0, 90.0]])
                    .color(ChartColor::Rgba([0.2, 0.6, 1.0, 1.0])),
            );
        let (pixels, _) = paint(boxplot, [0.0, 0.0], 1.0);
        assert!(pixels.chunks(4).any(|p| p[2] > 200));

        let heatmap = ChartOption::new()
            .tooltip(Tooltip::hidden())
            .x_axis(Axis::category(["x0", "x1"]).show(false))
            .y_axis(Axis::category(["y0", "y1"]).show(false))
            .series(
                HeatmapSeries::new("h", [[0.0, 0.0, 0.0], [1.0, 1.0, 100.0]])
                    .range(0.0, 100.0)
                    .colors([
                        ChartColor::Rgba([0.0, 0.0, 1.0, 1.0]),
                        ChartColor::Rgba([1.0, 0.0, 0.0, 1.0]),
                    ]),
            );
        let (pixels, _) = paint(heatmap, [0.0, 0.0], 1.0);
        assert!(pixels.chunks(4).any(|p| p[2] > 200 && p[0] < 20));
        assert!(pixels.chunks(4).any(|p| p[0] > 200 && p[2] < 20));
    }
}

#[test]
fn child_host_texture_is_antialiased_by_its_parents_rounded_clip() {
    // A host texture takes the frame off MSAA: the clip's own ramp is the
    // only thing that can smooth this edge.
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        rounded_clip_around(host_texture_child(2, 1, 0.0, 0.0, 64.0, 64.0, "layer")),
        [],
    );
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 64);
    let (target, target_view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui host texture under a rounded parent clip"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            ScenePaintViewport {
                logical_size: [64.0, 64.0],
                physical_size: [64, 64],
                scale_factor: 1.0,
                scene_origin: [0.0, 0.0],
                target_origin: [0.0, 0.0],
                clear_color: [0.0, 0.0, 0.0, 1.0],
                clear: true,
            },
            Some(&registry),
            None,
        )
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
    let (inside, edge, outside) = rounded_clip_edge_samples(&pixels);
    assert!(is_green_slot(inside), "inside the clip, got {inside:?}");
    assert!(
        (40..=200).contains(&edge[1]),
        "a pixel on the clip's curve must be partially covered, got {edge:?}"
    );
    assert_eq!(outside[1], 0, "outside the clip, got {outside:?}");
    drop(view);
}

#[test]
fn custom_node_is_cut_by_its_parents_rounded_clip() {
    // A renderer draws its whole region; the rounding is the painter's.
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        rounded_clip_around(custom_render_child(2, 1, 0.0, 0.0, 64.0, 64.0, "test.fill")),
        [],
    );
    let mut renderers = SceneGpuRendererRegistry::new();
    renderers.insert(
        "test.fill",
        Arc::new(FillClipRenderer::new(&device, format)),
    );
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui custom under a rounded parent clip"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &view,
            ScenePaintViewport {
                logical_size: [64.0, 64.0],
                physical_size: [64, 64],
                scale_factor: 1.0,
                scene_origin: [0.0, 0.0],
                target_origin: [0.0, 0.0],
                clear_color: [0.0, 0.0, 0.0, 1.0],
                clear: true,
            },
            None,
            Some(&renderers),
        )
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let (inside, edge, outside) = rounded_clip_edge_samples(&pixels);
    assert!(is_red_slot(inside), "inside the clip, got {inside:?}");
    assert!(
        (40..=200).contains(&edge[0]),
        "a pixel on the clip's curve must be partially covered, got {edge:?}"
    );
    assert_eq!(outside[0], 0, "outside the clip, got {outside:?}");
    drop(texture);
}

/// 64×64 纯绿宿主纹理 `face`,按 `component` 画在黑底上,读回像素。
fn paint_green_face<C: nana_ui_runtime::ComponentView>(component: C) -> Vec<u8> {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let entity = context.create_component(document, component).unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, entity.stable_id(), 0.0, 0.0, 64.0, 64.0);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("face", &view, 64, 64);
    let (target, target_view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui green face"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            ScenePaintViewport {
                logical_size: [64.0, 64.0],
                physical_size: [64, 64],
                scale_factor: 1.0,
                scene_origin: [0.0, 0.0],
                target_origin: [0.0, 0.0],
                clear_color: [0.0, 0.0, 0.0, 1.0],
                clear: true,
            },
            Some(&registry),
            None,
        )
        .unwrap();
    readback_rgba(&device, &queue, encoder, &target, 64, 64)
}

#[test]
fn avatar_edge_keeps_its_antialiasing_under_its_own_overflow_clip() {
    let pixels = paint_green_face(Avatar::new("face").size(64.0));
    // 像素中心在圆外 0.1px:自身 overflow 的硬裁剪会把它清成 0。
    let edge = pixel(&pixels, 64, 6, 12);
    assert!(
        (40..=200).contains(&edge[1]),
        "edge pixel just outside the circle must be partially covered, got {edge:?}"
    );
}

#[test]
fn hover_card_image_trigger_is_round_without_a_surface_quad() {
    // 菜单面的触发节点不出底色 Quad,圆角只能来自节点自身。
    let pixels = paint_green_face(
        HoverCard::new()
            .trigger_image("face", "account")
            .trigger_size(64.0),
    );
    assert!(is_green_slot(pixel(&pixels, 64, 32, 32)));
    let corner = pixel(&pixels, 64, 2, 2);
    assert!(corner[1] < 8, "corner outside the circle, got {corner:?}");
}

/// `(label, logical box, transform scale, scale factor)`: the box's inscribed
/// circle, scaled about its centre, in a 64 logical px target.
type ScaledCircle = (&'static str, [f32; 4], f32, f32);

const SCALED_CIRCLES: [ScaledCircle; 3] = [
    ("scale(0.5)", [0.0, 0.0, 64.0, 64.0], 0.5, 1.0),
    ("scale(0.5) at 150%", [0.0, 0.0, 64.0, 64.0], 0.5, 1.5),
    ("scale(2)", [24.0, 24.0, 16.0, 16.0], 2.0, 1.0),
];

/// Which side of a [`ScaledCircle`]'s rim is painted green.
#[derive(Clone, Copy)]
enum Painted {
    Inside,
    Outside,
}

/// Every pixel near the circle's rim against a one device pixel ramp,
/// `0.5 - (distance - radius)`, mirrored when the outside is painted; a ramp
/// of `1 / scale` px misses it by a quarter of the range a third of a pixel
/// from the rim.
fn assert_one_pixel_rim(
    pixels: &[u8],
    (label, [x, y, w, h], scale, factor): ScaledCircle,
    painted: Painted,
) {
    let center = [(x + w * 0.5) * factor, (y + h * 0.5) * factor];
    let radius = w.min(h) * 0.5 * scale * factor;
    let side = (64.0 * factor) as u32;
    for py in 0..side {
        for px in 0..side {
            let from_rim =
                (px as f32 + 0.5 - center[0]).hypot(py as f32 + 0.5 - center[1]) - radius;
            if from_rim.abs() > 1.5 {
                continue;
            }
            let from_rim = match painted {
                Painted::Inside => from_rim,
                Painted::Outside => -from_rim,
            };
            let expected = (0.5 - from_rim).clamp(0.0, 1.0) * 255.0;
            let green = f32::from(pixel(pixels, side, px, py)[1]);
            assert!(
                (green - expected).abs() <= 16.0,
                "{label}: ({px},{py}) is {from_rim:+.3} px from the rim, \
                 expected green {expected:.0}, got {green}"
            );
        }
    }
}

fn scale_transform(scale: f32) -> Option<PaintTransform> {
    Some(PaintTransform {
        a: scale,
        d: scale,
        ..PaintTransform::default()
    })
}

#[test]
fn rounded_quad_edge_stays_one_device_pixel_under_transform_scale() {
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let green = [0.0, 1.0, 0.0, 1.0];
    for circle @ (_, [x, y, w, h], scale, factor) in SCALED_CIRCLES {
        let mut scene = UiScene::new();
        let style = nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(green)),
                ..Default::default()
            }
            .into(),
            border_radius: Some(w.min(h) * 0.5),
            transforms: nana_ui_core::TransformStyle {
                transform: scale_transform(scale),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        scene.apply_delta([extracted_div(1, &[], x, y, w, h, style, Some(green))], []);
        let side = (64.0 * factor) as u32;
        let pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0, 64.0],
            [side, side],
            factor,
        );
        assert_one_pixel_rim(&pixels, circle, Painted::Inside);
    }
}

#[test]
fn rounded_host_texture_edge_stays_one_device_pixel_under_scale_and_fractional_dpi() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 64);
    // The box's left edge at device x = 3.75: the pixel centred a quarter
    // pixel outside, past the fitted dest quad, keeps its quarter coverage.
    let fractional = ("150%, fractional edge", [2.5, 2.5, 30.0, 30.0], 1.0, 1.5);
    for circle @ (_, [x, y, w, h], scale, factor) in SCALED_CIRCLES.into_iter().chain([fractional])
    {
        let mut context = AppContext::new();
        let mut style = NodeStyle::default();
        Arc::make_mut(&mut style.layout).transforms.transform = scale_transform(scale);
        let preview = context
            .create_component(
                DocumentId::new(1).unwrap(),
                GpuTextureView::new("layer")
                    .style(style)
                    .with_corner_radius(w.min(h) * 0.5),
            )
            .unwrap();
        let mut layout = MutationQueue::new();
        write_box(&mut layout, preview.stable_id(), x, y, w, h);
        context.commit_mutations(layout).unwrap();
        let scene = commit_scene(&mut context);
        let side = (64.0 * factor) as u32;
        let (target, target_view) = test_copy_target(&device, format, side, side);
        let mut encoder = device.create_command_encoder(&Default::default());
        SceneWgpuPainter::for_test(format)
            .paint_encoder(
                &scene,
                &mut encoder,
                &target_view,
                ScenePaintViewport {
                    logical_size: [64.0, 64.0],
                    physical_size: [side, side],
                    scale_factor: factor,
                    scene_origin: [0.0, 0.0],
                    target_origin: [0.0, 0.0],
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    clear: true,
                },
                Some(&registry),
                None,
            )
            .unwrap();
        let pixels = readback_rgba(&device, &queue, encoder, &target, side, side);
        assert_one_pixel_rim(&pixels, circle, Painted::Inside);
    }
    drop(view);
}

/// Signed device px from `p` to the convex polygon `corners`: the exact
/// distance a one device pixel ramp is measured against.
fn convex_polygon_distance(p: [f32; 2], corners: &[[f32; 2]]) -> f32 {
    let n = corners.len();
    let (mut outside, mut inside, mut nearest_side) = (f32::INFINITY, true, f32::INFINITY);
    let orientation = (0..n)
        .map(|i| {
            let [a, b] = [corners[i], corners[(i + 1) % n]];
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f32>()
        .signum();
    for i in 0..n {
        let [a, b] = [corners[i], corners[(i + 1) % n]];
        let side = [b[0] - a[0], b[1] - a[1]];
        let to_p = [p[0] - a[0], p[1] - a[1]];
        let length = side[0].hypot(side[1]);
        let t = ((to_p[0] * side[0] + to_p[1] * side[1]) / (length * length)).clamp(0.0, 1.0);
        outside = outside.min((to_p[0] - side[0] * t).hypot(to_p[1] - side[1] * t));
        let across = (side[0] * to_p[1] - side[1] * to_p[0]) * orientation / length;
        inside &= across >= 0.0;
        nearest_side = nearest_side.min(across.abs());
    }
    if inside { -nearest_side } else { outside }
}

/// The local point `mat` projects onto `screen`, and there the Jacobian of
/// the projection (columns: screen per local x, per local y), by Newton.
fn unproject(mat: nana_ui_core::PaintMat4, screen: [f32; 2]) -> ([f32; 2], [[f32; 2]; 2]) {
    let jacobian = |[x, y]: [f32; 2]| {
        let step = 1e-2;
        let at = mat.project_xy(x, y).unwrap();
        let along_x = mat.project_xy(x + step, y).unwrap();
        let along_y = mat.project_xy(x, y + step).unwrap();
        (
            at,
            [
                [(along_x[0] - at[0]) / step, (along_x[1] - at[1]) / step],
                [(along_y[0] - at[0]) / step, (along_y[1] - at[1]) / step],
            ],
        )
    };
    let mut local = screen;
    for _ in 0..30 {
        let (at, [jx, jy]) = jacobian(local);
        let [rx, ry] = [screen[0] - at[0], screen[1] - at[1]];
        let det = jx[0] * jy[1] - jy[0] * jx[1];
        local[0] += (jy[1] * rx - jy[0] * ry) / det;
        local[1] += (jx[0] * ry - jx[1] * rx) / det;
    }
    (local, jacobian(local).1)
}

#[test]
fn rounded_edges_stay_one_device_pixel_under_perspective() {
    // A round quad and a round texture under `perspective(120px) rotateY`:
    // interpolated affinely per triangle, the shape bends along the quad's
    // diagonal. Each pixel near the rim is compared with a one device pixel
    // ramp over the local distance through the projection's Jacobian there.
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 64);
    let green = [0.0, 1.0, 0.0, 1.0];
    for degrees in [30f32, 55.0] {
        let mat = nana_ui_core::PaintMat4::perspective(120.0)
            .expect("finite distance")
            .then(nana_ui_core::PaintMat4::rotate_y(degrees.to_radians()));
        let mut quad = colored_quad_node(1, 16.0, 16.0, 32.0, 32.0, green);
        let layout = Arc::make_mut(&mut quad.source_style.layout);
        layout.border_radius = Some(16.0);
        layout.transforms.transform_3d = Some(mat);
        let mut quad_scene = UiScene::new();
        quad_scene.apply_delta([quad], []);
        let mut context = AppContext::new();
        let mut style = NodeStyle::default();
        Arc::make_mut(&mut style.layout).transforms.transform_3d = Some(mat);
        let preview = context
            .create_component(
                DocumentId::new(1).unwrap(),
                GpuTextureView::new("layer")
                    .style(style)
                    .with_corner_radius(16.0),
            )
            .unwrap();
        let mut layout = MutationQueue::new();
        write_box(&mut layout, preview.stable_id(), 16.0, 16.0, 32.0, 32.0);
        context.commit_mutations(layout).unwrap();
        let texture_scene = commit_scene(&mut context);
        let projection = mat.around_origin(16.0, 16.0, 16.0, 16.0);
        for (kind, scene) in [("quad", &quad_scene), ("texture", &texture_scene)] {
            let (target, target_view) = test_copy_target(&device, format, 64, 64);
            let mut encoder = device.create_command_encoder(&Default::default());
            SceneWgpuPainter::for_test(format)
                .paint_encoder(
                    scene,
                    &mut encoder,
                    &target_view,
                    ScenePaintViewport {
                        logical_size: [64.0, 64.0],
                        physical_size: [64, 64],
                        scale_factor: 1.0,
                        scene_origin: [0.0, 0.0],
                        target_origin: [0.0, 0.0],
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        clear: true,
                    },
                    Some(&registry),
                    None,
                )
                .unwrap();
            let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
            for py in 0..64 {
                for px in 0..64 {
                    let ([lx, ly], [jx, jy]) =
                        unproject(projection, [px as f32 + 0.5, py as f32 + 0.5]);
                    let [vx, vy] = [lx - 32.0, ly - 32.0];
                    let length = vx.hypot(vy).max(1e-6);
                    let [nx, ny] = [vx / length, vy / length];
                    // The rim distance's screen gradient: J⁻ᵀ n.
                    let det = jx[0] * jy[1] - jy[0] * jx[1];
                    let gradient =
                        ((jy[1] * nx - jx[1] * ny) / det).hypot((jx[0] * ny - jy[0] * nx) / det);
                    let outside = (length - 16.0) / gradient;
                    if outside.abs() > 1.2 {
                        continue;
                    }
                    let expected = (0.5 - outside).clamp(0.0, 1.0) * 255.0;
                    let green = f32::from(pixel(&pixels, 64, px, py)[1]);
                    assert!(
                        (green - expected).abs() <= 8.0,
                        "{kind} under rotateY({degrees}deg): ({px},{py}) is {outside:+.3} px \
                         from the rim, expected green {expected:.0}, got {green}"
                    );
                }
            }
        }
    }
    drop(view);
}

#[test]
fn square_edges_stay_one_device_pixel_under_any_affine_transform() {
    // A square green quad and a square green texture filling the same box,
    // off the pixel grid, rotated, 10:1 anisotropic, skewed to a 30° corner,
    // and at 150%. Every pixel near the edge, corners included, is compared
    // with a one device pixel ramp over its exact distance to the shape.
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 64);
    let green = [0.0, 1.0, 0.0, 1.0];
    let turn = |degrees: f32, sx: f32, sy: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [cos * sx, sin * sx, -sin * sy, cos * sy]
    };
    let cases = [
        ("scale(0.45)", [0.0, 0.0, 64.0], turn(0.0, 0.45, 0.45), 1.0),
        (
            "rotate(30deg)",
            [16.0, 16.0, 32.0],
            turn(30.0, 1.0, 1.0),
            1.0,
        ),
        (
            "rotate(10deg) scale(3, 0.3)",
            [22.0, 22.0, 20.0],
            turn(10.0, 3.0, 0.3),
            1.0,
        ),
        (
            "skewX(60deg)",
            [22.4, 22.4, 20.0],
            [1.0, 0.0, 60f32.to_radians().tan(), 1.0],
            1.0,
        ),
        ("150%", [2.5, 2.5, 30.0], turn(0.0, 1.0, 1.0), 1.5),
    ];
    for (label, [x, y, w], [a, b, c, d], factor) in cases {
        let transform = PaintTransform {
            a,
            b,
            c,
            d,
            ..PaintTransform::default()
        };
        let [cx, cy, h] = [x + w * 0.5, y + w * 0.5, w * 0.5];
        let corners = [[-h, -h], [h, -h], [h, h], [-h, h]]
            .map(|[u, v]| [(cx + a * u + c * v) * factor, (cy + b * u + d * v) * factor]);
        let style = nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(green)),
                ..Default::default()
            }
            .into(),
            transforms: nana_ui_core::TransformStyle {
                transform: Some(transform),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        let mut quad = UiScene::new();
        quad.apply_delta([extracted_div(1, &[], x, y, w, w, style, Some(green))], []);
        let mut context = AppContext::new();
        let mut node_style = NodeStyle::default();
        Arc::make_mut(&mut node_style.layout).transforms.transform = Some(transform);
        let preview = context
            .create_component(
                DocumentId::new(1).unwrap(),
                GpuTextureView::new("layer").style(node_style),
            )
            .unwrap();
        let mut layout = MutationQueue::new();
        write_box(&mut layout, preview.stable_id(), x, y, w, w);
        context.commit_mutations(layout).unwrap();
        let texture = commit_scene(&mut context);
        // A quad under a pure translation snaps to whole pixels by design;
        // only the texture keeps its box's fractional edge there.
        let translated = [a, b, c, d] == [1.0, 0.0, 0.0, 1.0];
        let scenes = [("quad", &quad), ("texture", &texture)];
        for (kind, scene) in scenes.into_iter().skip(usize::from(translated)) {
            let side = (64.0 * factor) as u32;
            let (target, target_view) = test_copy_target(&device, format, side, side);
            let mut encoder = device.create_command_encoder(&Default::default());
            SceneWgpuPainter::for_test(format)
                .paint_encoder(
                    scene,
                    &mut encoder,
                    &target_view,
                    ScenePaintViewport {
                        logical_size: [64.0, 64.0],
                        physical_size: [side, side],
                        scale_factor: factor,
                        scene_origin: [0.0, 0.0],
                        target_origin: [0.0, 0.0],
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        clear: true,
                    },
                    Some(&registry),
                    None,
                )
                .unwrap();
            let pixels = readback_rgba(&device, &queue, encoder, &target, side, side);
            for py in 0..side {
                for px in 0..side {
                    let center = [px as f32 + 0.5, py as f32 + 0.5];
                    let outside = convex_polygon_distance(center, &corners);
                    if outside.abs() > 1.5 {
                        continue;
                    }
                    let expected = (0.5 - outside).clamp(0.0, 1.0) * 255.0;
                    let green = f32::from(pixel(&pixels, side, px, py)[1]);
                    assert!(
                        (green - expected).abs() <= 8.0,
                        "{kind} under {label}: ({px},{py}) is {outside:+.3} px from the edge, \
                         expected green {expected:.0}, got {green}"
                    );
                }
            }
        }
    }
    drop(view);
}

#[test]
fn unblurred_shadow_and_outline_edges_stay_one_device_pixel_under_transform_scale() {
    // Each circle is the outer edge of a band `w / 8` wide around a smaller
    // round box: a black box's spread shadow, or a green box's green outline.
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let green = [0.0, 1.0, 0.0, 1.0];
    for outline in [false, true] {
        for circle @ (_, [x, y, w, h], scale, factor) in SCALED_CIRCLES {
            let band = w / 8.0;
            let (fill, paint) = if outline {
                let outline = nana_ui_core::OutlineSpec {
                    width: band,
                    style: nana_ui_core::OutlineStyle::Solid,
                };
                let paint = nana_ui_core::PaintStyle {
                    outline,
                    ..Default::default()
                };
                (green, paint)
            } else {
                let shadow = nana_ui_core::BoxShadowSpec {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    blur_radius: 0.0,
                    spread_radius: band,
                    color: green.into(),
                    inset: false,
                };
                let paint = nana_ui_core::PaintStyle {
                    box_shadows: vec![shadow],
                    ..Default::default()
                };
                ([0.0, 0.0, 0.0, 1.0], paint)
            };
            let mut layout = nana_ui_core::LayoutStyle {
                border_radius: Some(w.min(h) * 0.5 - band),
                transforms: nana_ui_core::TransformStyle {
                    transform: scale_transform(scale),
                    ..Default::default()
                }
                .into(),
                paint: paint.into(),
                ..Default::default()
            }
            .background(fill);
            if outline {
                layout = layout.outline_color(green);
            }
            let [x, y, w, h] = [x + band, y + band, w - band * 2.0, h - band * 2.0];
            let node = extracted_div(1, &[], x, y, w, h, layout, Some(fill));
            let mut scene = UiScene::new();
            scene.apply_delta([node], []);
            let side = (64.0 * factor) as u32;
            let pixels = paint_scene_rgba(
                &device,
                &queue,
                &mut painter,
                &scene,
                [64.0, 64.0],
                [side, side],
                factor,
            );
            assert_one_pixel_rim(&pixels, circle, Painted::Inside);
        }
    }
}

#[test]
fn inset_shadow_spread_shrinks_its_shape_inside_the_box() {
    // CSS `inset 0 0 0 <spread>`: a band that wide inside each round black
    // box, so the circle is the box's shrunk by the spread, painted outside.
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let black = [0.0, 0.0, 0.0, 1.0];
    for (label, [x, y, w, h], scale, factor) in SCALED_CIRCLES {
        let spread = w / 8.0;
        let shadow = nana_ui_core::BoxShadowSpec {
            offset_x: 0.0,
            offset_y: 0.0,
            blur_radius: 0.0,
            spread_radius: spread,
            color: [0.0, 1.0, 0.0, 1.0].into(),
            inset: true,
        };
        let layout = nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(black)),
                ..Default::default()
            }
            .into(),
            border_radius: Some(w.min(h) * 0.5),
            transforms: nana_ui_core::TransformStyle {
                transform: scale_transform(scale),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                box_shadows: vec![shadow],
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        let node = extracted_div(1, &[], x, y, w, h, layout, Some(black));
        let mut scene = UiScene::new();
        scene.apply_delta([node], []);
        let side = (64.0 * factor) as u32;
        let pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0, 64.0],
            [side, side],
            factor,
        );
        let hole = [x + spread, y + spread, w - spread * 2.0, h - spread * 2.0];
        assert_one_pixel_rim(&pixels, (label, hole, scale, factor), Painted::Outside);
    }
}

/// A black box at `[x, y, w, h]` with one green `box-shadow`, in a 64 px target.
fn paint_box_shadow(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    [x, y, w, h]: [f32; 4],
    blur_radius: f32,
    spread_radius: f32,
    inset: bool,
) -> Vec<u8> {
    let black = [0.0, 0.0, 0.0, 1.0];
    let shadow = nana_ui_core::BoxShadowSpec {
        offset_x: 0.0,
        offset_y: 0.0,
        blur_radius,
        spread_radius,
        color: [0.0, 1.0, 0.0, 1.0].into(),
        inset,
    };
    let layout = nana_ui_core::LayoutStyle {
        paint_colors: nana_ui_core::PaintColorSlots {
            background: Some(nana_ui_core::PaintColor::srgb(black)),
            ..Default::default()
        }
        .into(),
        paint: nana_ui_core::PaintStyle {
            box_shadows: vec![shadow],
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([extracted_div(1, &[], x, y, w, h, layout, Some(black))], []);
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    paint_scene_rgba(
        device,
        queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    )
}

#[test]
fn blurred_shadow_is_full_strength_its_blur_inside_its_edge() {
    // A 4 px blur: full strength 4 px inside the shape's edge, half on it,
    // none 4 px past it. Spread 12 puts the outer shape's left edge at x 8
    // and the inset one's at x 20.
    let (device, queue) = test_device();
    let outer = paint_box_shadow(&device, &queue, [20.0, 20.0, 24.0, 24.0], 4.0, 12.0, false);
    let inset = paint_box_shadow(&device, &queue, [8.0, 8.0, 48.0, 48.0], 4.0, 12.0, true);
    // Each shape's left edge, and which way from it is away from the paint.
    for (label, pixels, columns, edge, away) in [
        ("outer", &outer, 0..20, 8.0, -1.0),
        ("inset", &inset, 9..32, 20.0, 1.0),
    ] {
        for px in columns {
            let t = (((px as f32 + 0.5 - edge) * away + 4.0) / 8.0).clamp(0.0, 1.0);
            let expected = (1.0 - t * t * (3.0 - 2.0 * t)) * 255.0;
            let green = f32::from(pixel(pixels, 64, px, 32)[1]);
            assert!(
                (green - expected).abs() <= 3.0,
                "{label}: x {px} expected green {expected:.0}, got {green}"
            );
        }
    }
}

#[test]
fn a_shadow_thinner_than_its_blur_peaks_below_full_strength() {
    // 2.5 px above a 2 px strip with an 8 px blur: the ramp's 0.273 of the
    // Gaussian's peak, erf(2 / (√2·8)) ≈ 0.197.
    let (device, queue) = test_device();
    let pixels = paint_box_shadow(&device, &queue, [8.0, 31.0, 48.0, 2.0], 8.0, 0.0, false);
    let expected = 0.197 * 0.273 * 255.0;
    let green = f32::from(pixel(&pixels, 64, 32, 28)[1]);
    assert!(
        (green - expected).abs() <= 3.0,
        "expected green {expected:.0}, got {green}"
    );
}

#[test]
fn a_blurred_shadow_snaps_as_its_box_does() {
    // A 1.5 px blur grows the quad to a half-pixel edge; snapping that edge
    // slid the 10..30 box half a pixel, with the shadow cut to it.
    let (device, queue) = test_device();
    for inset in [false, true] {
        let pixels = paint_box_shadow(&device, &queue, [10.0, 10.0, 20.0, 20.0], 1.5, 0.0, inset);
        let green = |x| pixel(&pixels, 64, x, 20)[1];
        let row = (4..36).map(green).collect::<Vec<_>>();
        // Symmetric about the box, and clear on the side it does not paint.
        assert!(
            green(9).max(green(10)) > 0
                && (4..36).all(|x| {
                    green(x).abs_diff(green(39 - x)) <= 1
                        && ((10..30).contains(&x) == inset || green(x) == 0)
                }),
            "inset {inset}: x 4..36 green {row:?}"
        );
    }
}

#[test]
fn rounded_overflow_hidden_does_not_clip_own_outer_shadow() {
    let (device, queue) = test_device();
    let black = [0.0, 0.0, 0.0, 1.0];
    let shadow = nana_ui_core::BoxShadowSpec {
        offset_x: 0.0,
        offset_y: 2.0,
        blur_radius: 8.0,
        spread_radius: 0.0,
        color: [0.0, 1.0, 0.0, 1.0].into(),
        inset: false,
    };
    let make_pill = |overflow: nana_ui_core::OverflowSpec| {
        let layout = nana_ui_core::LayoutStyle {
            overflow_x: overflow,
            overflow_y: overflow,
            border_radius: Some(12.0),
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(black)),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                box_shadows: vec![shadow],
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        extracted_div(1, &[], 16.0, 20.0, 32.0, 24.0, layout, Some(black))
    };

    let render = |nodes: Vec<ExtractedNode>| {
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0, 64.0],
            [64, 64],
            1.0,
        )
    };

    let visible_pixels = render(vec![make_pill(nana_ui_core::OverflowSpec::Visible)]);
    let hidden_pixels = render(vec![make_pill(nana_ui_core::OverflowSpec::Hidden)]);
    assert_eq!(
        hidden_pixels, visible_pixels,
        "overflow: hidden must not clip the pill's own outer shadow"
    );
    for (x, y) in [(12, 32), (32, 16), (32, 47)] {
        let p = pixel(&hidden_pixels, 64, x, y);
        assert!(
            p[1] > 10,
            "expected outer green shadow outside pill bounds at ({x}, {y}), got {p:?}"
        );
    }

    // Adding an overflowing red child must still clip the child to the pill's
    // rounded corners while preserving the outer shadow outside the bounding box.
    let mut parent = make_pill(nana_ui_core::OverflowSpec::Hidden);
    parent.children = Arc::new(vec![StableNodeId::new(2).unwrap()]);
    let red = [1.0, 0.0, 0.0, 1.0];
    let child_layout = nana_ui_core::LayoutStyle {
        paint_colors: nana_ui_core::PaintColorSlots {
            background: Some(nana_ui_core::PaintColor::srgb(red)),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    let mut child = extracted_div(2, &[], 12.0, 16.0, 40.0, 32.0, child_layout, Some(red));
    child.parent = Some(StableNodeId::new(1).unwrap());
    let with_child_pixels = render(vec![parent, child]);

    // Inside pill center: red child shows through.
    let center = pixel(&with_child_pixels, 64, 32, 32);
    assert!(
        center[0] > 240 && center[1] < 10,
        "center should show red child, got {center:?}"
    );
    // Just inside bounding box corner (outside the r=12 rounded corner): child
    // is clipped away, only outer shadow remains (no red).
    let corner = pixel(&with_child_pixels, 64, 17, 21);
    assert!(
        corner[0] < 10 && corner[1] > 10,
        "rounded corner outside pill should clip red child while keeping shadow, got {corner:?}"
    );
    // Outside bounding box: outer shadow still renders without red child leak.
    let outside = pixel(&with_child_pixels, 64, 32, 47);
    assert!(
        outside[0] < 10 && outside[1] > 10,
        "outside pill bounds should keep outer shadow without child leak, got {outside:?}"
    );
}

fn hosted_preview_scene(device: &wgpu::Device) -> (UiScene, HostTextureRegistry) {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(document, RuntimeButton::new("刷新预览"))
        .unwrap();
    let preview = context
        .create_component(document, nana_ui_runtime::GpuTextureView::new("preview"))
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        button.stable_id(),
        LayoutBox {
            x: 8.0,
            y: 8.0,
            width: 112.0,
            height: 28.0,
        },
    );
    layout.write_layout(
        preview.stable_id(),
        LayoutBox {
            x: 8.0,
            y: 40.0,
            width: 112.0,
            height: 48.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(
        context.world().extract_nodes(&work.render_extraction),
        work.render_removals,
    );
    let texture = crate::HostTexture::new(&crate::test_gpu::wrap_view(&test_target(
        device,
        wgpu::TextureFormat::Rgba8Unorm,
        64,
        48,
    )));
    let registry = HostTextureRegistry::new();
    registry.register(
        "preview",
        texture,
        64,
        48,
        crate::HostTextureAlphaMode::Premultiplied,
    );
    (scene, registry)
}

/// A GPU view, with a label beside it when `labelled`: the scene cannot be
/// reblitted, so every frame draws, and an unchanged one reuses last frame's
/// batch without flushing the text (#230). Each call of the returned frame
/// paints once and says whether it rebuilt the batch and how many index
/// bytes it wrote.
fn beside_a_gpu_view(
    labelled: bool,
) -> (
    SceneWgpuPainter,
    impl FnMut(&mut SceneWgpuPainter) -> (bool, u64),
) {
    use crate::DefaultGpuViewRenderer;
    use nana_ui_runtime::GpuView;

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let painter = SceneWgpuPainter::for_test(format);
    let mut registry = SceneGpuRendererRegistry::new();
    registry.insert("gpu-view", Arc::new(DefaultGpuViewRenderer::new()));
    let mut view = host_texture_child(2, 1, 0.0, 0.0, 32.0, 32.0, "0");
    view.custom_render = Some(GpuView::new(0).custom_render());
    let mut root = colored_quad_node(1, 0.0, 0.0, 128.0, 96.0, [0.0, 0.0, 1.0, 1.0]);
    let mut nodes = vec![view];
    if labelled {
        nodes.push(overflowing_text_child(
            3, 1, 0.0, 32.0, 128.0, 64.0, [1.0; 4],
        ));
    }
    root.children = Arc::new(nodes.iter().map(|node| node.id).collect());
    nodes.push(root);
    let mut scene = UiScene::new();
    scene.apply_delta(nodes, []);
    let (_, target) = test_copy_target(&device, format, 128, 96);
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let frame = move |painter: &mut SceneWgpuPainter| {
        let before = painter.text_glyph_counters();
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                &scene,
                &mut encoder,
                &target,
                viewport,
                None,
                Some(&registry),
            )
            .unwrap();
        queue.submit([encoder.finish()]);
        let after = painter.text_glyph_counters();
        assert_eq!(
            after.text_pipeline_draws > before.text_pipeline_draws,
            labelled,
            "the label is drawn every frame, and nothing else is text"
        );
        (
            painter.last_gpu_work().expect("painted").batch_rebuilds > 0,
            after.text_index_upload_bytes - before.text_index_upload_bytes,
        )
    };
    (painter, frame)
}

#[test]
fn a_reused_batch_gives_back_the_gaps_of_text_that_stopped_growing() {
    let (mut painter, mut paint) = beside_a_gpu_view(true);
    paint(&mut painter);
    assert_eq!(
        paint(&mut painter),
        (false, 0),
        "an unchanged frame reuses its batch"
    );
    painter.default_target_mut().text.assume_gapped_order();
    let mut reused = 0;
    let settled = loop {
        let frame = paint(&mut painter);
        if frame != (false, 0) {
            break frame;
        }
        reused += 1;
        assert!(reused < 1_000, "the gaps were never given back");
    };
    assert!(
        reused + 2 >= text::SETTLE_FRAMES,
        "only once the text has stood still: {reused} frames"
    );
    assert!(
        settled.0,
        "the frame that gives them back rebuilds its batch"
    );
    assert!(settled.1 > 0, "and rewrites the index table");
    assert!(!painter.default_target().unwrap().text.order_gapped());
    assert_eq!(
        paint(&mut painter),
        (false, 0),
        "after which the batch is reused again"
    );
}

#[test]
fn a_reused_batch_without_text_is_not_rebuilt_for_gaps() {
    // The order held gaps when the text went away. Nothing draws them, so
    // there is nothing to give back, and the batch must keep being reused
    // rather than rebuilt every frame for a flush with no text to repack.
    let (mut painter, mut paint) = beside_a_gpu_view(false);
    painter.default_target_mut().text.assume_gapped_order();
    let rebuilds = (0..300).filter(|_| paint(&mut painter).0).count();
    assert_eq!(rebuilds, 1, "only the first frame builds a batch");
}

/// A label beside a GPU view. The view keeps every frame off the retained
/// dest, so a repaint either reuses the prepared batch or rebuilds it.
fn label_beside_a_gpu_view(label: &str) -> UiScene {
    use nana_ui_runtime::GpuView;

    let mut view = host_texture_child(2, 1, 0.0, 0.0, 32.0, 32.0, "0");
    view.custom_render = Some(GpuView::new(0).custom_render());
    let mut text = overflowing_text_child(3, 1, 0.0, 32.0, 128.0, 64.0, [1.0; 4]);
    text.text = Some(TextContent {
        value: label.into(),
    });
    text.style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([1.0; 4]);
        s.font_size = 14.0;
    }));
    let mut root = colored_quad_node(1, 0.0, 0.0, 128.0, 96.0, [0.0, 0.0, 1.0, 1.0]);
    root.children = Arc::new(vec![view.id, text.id]);
    let mut scene = UiScene::new();
    scene.apply_delta([root, view, text], []);
    scene
}

/// Paints targets of 128x96 `RGBA8_UNORM_SRGB` through `painter` with the
/// GPU-view renderer, returning whether the batch was rebuilt and the pixels.
fn shared_core_painter_frame(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> impl Fn(&mut SceneWgpuPainter, u64, &UiScene) -> (bool, Vec<u8>) {
    let mut registry = SceneGpuRendererRegistry::new();
    registry.insert("gpu-view", Arc::new(crate::DefaultGpuViewRenderer::new()));
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (device, queue) = (device.clone(), queue.clone());
    move |painter, id, scene| {
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let (texture, target) = test_copy_target(&device, format, 128, 96);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_target_encoder(
                RenderTargetId(id),
                scene,
                &mut encoder,
                &target,
                viewport,
                None,
                Some(&registry),
            )
            .unwrap();
        let rebuilt = painter.last_gpu_work().expect("painted").batch_rebuilds > 0;
        (
            rebuilt,
            readback_rgba(&device, &queue, encoder, &texture, 128, 96),
        )
    }
}

#[test]
fn one_painter_paints_every_profile_as_a_painter_of_its_own_would() {
    let (device, queue) = test_device();
    let gpu = crate::test_gpu::context();
    let srgb = ScenePresentationProfile::sdr(GpuTextureFormat::RGBA8_UNORM_SRGB);
    let float = srgb.with_force_float_working();
    assert_ne!(
        srgb.working_format(),
        float.working_format(),
        "the profiles need pipeline sets of their own"
    );
    let paint = shared_core_painter_frame(&device, &queue);
    let scene = label_beside_a_gpu_view("Shared core");
    let mut own_srgb = SceneWgpuPainter::new_with_presentation(&gpu, srgb);
    let mut own_float = SceneWgpuPainter::new_with_presentation(&gpu, float);
    let (_, expected_srgb) = paint(&mut own_srgb, 1, &scene);
    let (_, expected_float) = paint(&mut own_float, 2, &scene);

    let mut shared = SceneWgpuPainter::new_with_presentation(&gpu, srgb);
    assert_eq!(paint(&mut shared, 1, &scene).1, expected_srgb);
    shared.select_presentation(float);
    assert_eq!(shared.working_format(), float.working_format());
    assert_eq!(
        paint(&mut shared, 2, &scene).1,
        expected_float,
        "the second profile paints through its own pipelines"
    );
    shared.select_presentation(srgb);
    assert_eq!(
        paint(&mut shared, 1, &scene),
        (false, expected_srgb),
        "switching back keeps the first target's batch and its pixels"
    );
    assert_eq!(shared.pipeline_sets.len(), 1, "the idle set is kept");

    let one = own_srgb.text_glyph_counters();
    let both = shared.text_glyph_counters();
    assert_eq!(both.glyph_atlas_bytes, one.glyph_atlas_bytes, "one atlas");
    assert_eq!(both.glyph_atlas_pages, one.glyph_atlas_pages);
    assert_eq!(
        both.glyph_raster_cache_bytes, one.glyph_raster_cache_bytes,
        "one raster cache"
    );
    assert_eq!(
        both.glyph_rasterized, one.glyph_rasterized,
        "every glyph is rasterized once for both profiles"
    );
    assert_eq!(
        both.glyph_upload_bytes, one.glyph_upload_bytes,
        "and uploaded once"
    );

    shared.retain_presentations(&[srgb]);
    assert!(shared.pipeline_sets.is_empty(), "an unused set is dropped");
}

#[test]
fn a_glyph_evicted_under_one_profile_rebuilds_the_batch_another_retained() {
    let (device, queue) = test_device();
    let gpu = crate::test_gpu::context();
    let srgb = ScenePresentationProfile::sdr(GpuTextureFormat::RGBA8_UNORM_SRGB);
    let float = srgb.with_force_float_working();
    let paint = shared_core_painter_frame(&device, &queue);
    let mut painter = SceneWgpuPainter::new_with_presentation(&gpu, srgb);
    // One page barely wider than a line of text: the other profile's labels
    // cannot all coexist with this one's glyphs.
    painter.use_small_text_atlas(64, 64 * 64 + 8);
    let first = label_beside_a_gpu_view("abcdefghij");
    let (built, expected) = paint(&mut painter, 1, &first);
    assert!(built);
    assert_eq!(
        paint(&mut painter, 1, &first),
        (false, expected.clone()),
        "an unchanged frame reuses its batch"
    );

    painter.select_presentation(float);
    paint(&mut painter, 2, &first);
    painter.select_presentation(srgb);
    assert_eq!(
        paint(&mut painter, 1, &first),
        (false, expected.clone()),
        "a profile that places nothing new leaves the other's batch valid"
    );

    let epoch = painter.core.text.placement_epoch();
    let before = painter.text_glyph_counters();
    painter.select_presentation(float);
    for label in ["KLMNOPQRST", "UVWXYZ0123", "456789!?@#"] {
        paint(&mut painter, 2, &label_beside_a_gpu_view(label));
    }
    let after = painter.text_glyph_counters();
    assert!(
        after.glyph_atlas_evict > before.glyph_atlas_evict,
        "the fixture evicts glyphs the first target's batch named"
    );
    assert_ne!(
        painter.core.text.placement_epoch(),
        epoch,
        "the other profile's labels moved what the shared atlas holds"
    );
    painter.select_presentation(srgb);
    let (rebuilt, pixels) = paint(&mut painter, 1, &first);
    assert!(
        rebuilt,
        "a batch naming atlas rectangles another profile reused is rebuilt"
    );
    assert_eq!(pixels, expected, "and samples its own glyphs again");
}

fn runtime_button_over_host_texture_scene(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
) -> (UiScene, HostTextureRegistry, wgpu::TextureView, [f32; 4]) {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let background = context
        .create_component(
            document,
            RuntimeButton::new("").style(opaque_fill_style(SemanticColorRole::Danger)),
        )
        .unwrap();
    let preview = context
        .create_component(document, GpuTextureView::new("layer"))
        .unwrap();
    let overlay = context
        .create_component(
            document,
            RuntimeButton::new("")
                .kind(ButtonKind::Selected)
                .layout(square_button_layout()),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, background.stable_id(), 0.0, 0.0, 64.0, 64.0);
    write_box(&mut layout, preview.stable_id(), 0.0, 16.0, 64.0, 32.0);
    write_box(&mut layout, overlay.stable_id(), 8.0, 28.0, 48.0, 24.0);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);
    let overlay_fill = selected_button_fill(&context, overlay.stable_id());
    let view = solid_texture_view(device, queue, format, 64, 32, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 32);
    (scene, registry, view, overlay_fill)
}

fn two_host_texture_layers_with_chrome_scene(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
) -> (UiScene, HostTextureRegistry, [wgpu::TextureView; 2]) {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let background = context
        .create_component(document, GpuTextureView::new("bg"))
        .unwrap();
    let chrome = context
        .create_component(
            document,
            RuntimeButton::new("")
                .kind(ButtonKind::Selected)
                .layout(square_button_layout()),
        )
        .unwrap();
    let foreground = context
        .create_component(document, GpuTextureView::new("fg"))
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, background.stable_id(), 0.0, 0.0, 64.0, 64.0);
    write_box(&mut layout, chrome.stable_id(), 8.0, 16.0, 48.0, 24.0);
    write_box(&mut layout, foreground.stable_id(), 16.0, 28.0, 32.0, 28.0);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);
    let fill = selected_button_fill(&context, chrome.stable_id());
    assert!(
        fill[3] > 0.99,
        "Selected chrome Button fill must be opaque, got {fill:?}"
    );
    let bg = solid_texture_view(device, queue, format, 64, 64, wgpu::Color::BLUE);
    let fg = solid_texture_view(device, queue, format, 32, 28, wgpu::Color::RED);
    let registry = HostTextureRegistry::new();
    register_into(&registry, "bg", &bg, 64, 64);
    register_into(&registry, "fg", &fg, 32, 28);
    (scene, registry, [bg, fg])
}

/// A labeled button under a rotation, so its text takes the affine glyph
/// path rather than the axis-aligned instanced one.
fn rotated_label_scene() -> UiScene {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let button = context
        .create_component(
            document,
            RuntimeButton::new("Hi").kind(ButtonKind::Selected).layout({
                let mut style = (*square_button_layout()).clone();
                style.transforms.transform = Some(PaintTransform {
                    a: k,
                    b: k,
                    c: -k,
                    d: k,
                    ..PaintTransform::default()
                });
                Arc::new(style)
            }),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, button.stable_id(), 8.0, 16.0, 48.0, 32.0);
    context.commit_mutations(layout).unwrap();
    commit_scene(&mut context)
}

#[test]
fn text_counters_see_every_window_and_survive_one_closing() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let scene = rotated_label_scene();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (_first, first_view) = test_copy_target(&device, format, 64, 64);
    let (_second, second_view) = test_copy_target(&device, format, 64, 64);
    let paint = |painter: &mut SceneWgpuPainter, id: u64, view: &wgpu::TextureView| {
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_target_encoder(
                RenderTargetId(id),
                &scene.clone(),
                &mut encoder,
                view,
                viewport,
                None,
                None,
            )
            .unwrap();
        queue.submit([encoder.finish()]);
    };
    paint(&mut painter, 1, &first_view);
    let one = painter.text_glyph_counters();
    paint(&mut painter, 2, &second_view);
    let two = painter.text_glyph_counters();
    // The retained half of the counters lives per window. Read through the
    // painter, a second window's entries and rebuilds are not invisible just
    // because the last `paint_target` put the first one's state away.
    assert_eq!(one.text_gpu_entries_active, 1);
    assert_eq!(
        two.text_gpu_entries_active, 2,
        "each window holds its own entry"
    );
    assert_eq!(
        two.text_instance_rebuilds,
        one.text_instance_rebuilds + 1,
        "and the second window's build is counted"
    );
    assert_eq!(
        two.glyph_rasterized, one.glyph_rasterized,
        "while the glyphs themselves are shared"
    );
    painter.remove_target(RenderTargetId(1));
    let closed = painter.text_glyph_counters();
    assert_eq!(
        closed.text_gpu_entries_active, 1,
        "the closed window's entry is gone"
    );
    assert_eq!(
        closed.text_instance_rebuilds, two.text_instance_rebuilds,
        "but what it did is still counted: totals never run backwards"
    );
    assert_eq!(
        closed.text_gpu_entries_destroyed,
        two.text_gpu_entries_destroyed + 1
    );
}

#[test]
fn affine_text_allocates_no_gpu_resources_across_repaints_with_identical_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let scene = rotated_label_scene();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);

    let paint_once = |painter: &mut SceneWgpuPainter, scene: &UiScene| -> Vec<u8> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui affine cache test"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        readback_rgba(
            &device,
            &queue,
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nana-ui affine cache readback"),
            }),
            &texture,
            64,
            64,
        )
    };

    let first = paint_once(&mut painter, &scene);
    let warm = painter.text_glyph_counters();
    assert!(
        warm.glyph_rasterized > 0,
        "the first paint of a rotated label must rasterize its glyphs"
    );
    assert!(
        warm.glyph_upload_regions > 0,
        "and upload them to the atlas"
    );

    // Clones carry the same label under a fresh scene instance, so every frame
    // is rebatched and the shared caches are what have to absorb it. A rotated
    // label used to allocate a texture, a bind group and a vertex buffer per
    // distinct transform; now it re-rasterizes nothing, re-uploads nothing and
    // allocates nothing.
    for _ in 0..4 {
        let repaint = paint_once(&mut painter, &scene.clone());
        assert_eq!(
            first, repaint,
            "reused glyph atlas entries must produce identical pixels"
        );
        assert_eq!(
            painter
                .last_gpu_work()
                .expect("encoded frame")
                .gpu_buffer_reallocations,
            0,
            "static affine text must not create GPU resources per frame"
        );
    }
    let steady = painter.text_glyph_counters();
    assert_eq!(
        steady.glyph_rasterized, warm.glyph_rasterized,
        "a repainted rotated label must not re-rasterize a glyph"
    );
    assert_eq!(
        steady.glyph_upload_regions, warm.glyph_upload_regions,
        "nor re-upload one"
    );
    assert_eq!(
        steady.glyph_resolve_requests, warm.glyph_resolve_requests,
        "a repaint must not resolve a glyph: the entry already holds them"
    );
    assert!(
        steady.text_gpu_entries_reused >= warm.text_gpu_entries_reused + 4,
        "every repaint must be answered by the retained entry"
    );
    assert_eq!(
        steady.text_instance_rebuilds, warm.text_instance_rebuilds,
        "and rebuild no instance"
    );
    assert_eq!(steady.glyph_atlas_evict, 0);
    assert_eq!(steady.atlas_stale_handle_rejects, 0);
}

fn labeled_selected_button_scene() -> UiScene {
    labeled_selected_button_scene_with_label("Hi")
}

fn labeled_selected_button_scene_with_label(label: &str) -> UiScene {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(
            document,
            RuntimeButton::new(label)
                .kind(ButtonKind::Selected)
                .layout(square_button_layout()),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, button.stable_id(), 8.0, 16.0, 48.0, 32.0);
    context.commit_mutations(layout).unwrap();
    commit_scene(&mut context)
}

fn nested_rotated_overflow_probe(clips: &[ClipRegion]) -> (u32, u32) {
    let origin = super::clip::PaintOrigin::from(super::clip::paint_origin([0.0, 0.0], [0.0, 0.0]));
    let aabb = super::clip::intersect_clips(
        super::clip::LogicalRect::viewport([0.0, 0.0], [64.0, 64.0]),
        clips,
        origin,
    )
    .unwrap();
    let rotated = super::clip::rotated_fragment_clips(clips, origin);
    let inner = *rotated.last().expect("nested probe needs a rotated clip");
    for y in 0..64u32 {
        for x in 0..64u32 {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if px >= aabb.x
                && py >= aabb.y
                && px < aabb.x + aabb.width
                && py < aabb.y + aabb.height
                && super::clip::point_in_fragment_clip(px, py, inner)
                && !super::clip::point_in_fragment_clips(px, py, &rotated)
            {
                return (x, y);
            }
        }
    }
    panic!(
        "nested clips must include a pixel inside the inner parallelogram but outside the outer"
    );
}

fn aabb_outside_rotated_overflow_probe() -> (u32, u32) {
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let clips = [ClipRegion::axis_aligned(
        SceneRect {
            x: 16.0,
            y: 16.0,
            width: 32.0,
            height: 32.0,
        },
        AffineTransform::from_matrix(
            PaintTransform {
                a: k,
                b: k,
                c: -k,
                d: k,
                ..PaintTransform::default()
            }
            .around_center(16.0, 16.0, 32.0, 32.0),
        ),
    )];
    let origin = super::clip::PaintOrigin::from(super::clip::paint_origin([0.0, 0.0], [0.0, 0.0]));
    let aabb = super::clip::intersect_clips(
        super::clip::LogicalRect::viewport([0.0, 0.0], [64.0, 64.0]),
        &clips,
        origin,
    )
    .unwrap();
    let frag = super::clip::fragment_clip(&clips, origin);
    for y in 8..24 {
        for x in 8..24 {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if px >= aabb.x
                && py >= aabb.y
                && px < aabb.x + aabb.width
                && py < aabb.y + aabb.height
                && !super::clip::point_in_fragment_clip(px, py, frag)
            {
                return (x, y);
            }
        }
    }
    panic!("sibling must overlap a pixel inside the rotated AABB but outside the parallelogram");
}

fn rotated_overflow_parent(
    value: u64,
    children: &[u64],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> ExtractedNode {
    let k = std::f32::consts::FRAC_1_SQRT_2;
    overflow_parent(
        value,
        children,
        x,
        y,
        width,
        height,
        Some(PaintTransform {
            a: k,
            b: k,
            c: -k,
            d: k,
            ..PaintTransform::default()
        }),
    )
}

fn overflow_parent(
    value: u64,
    children: &[u64],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    transform: Option<PaintTransform>,
) -> ExtractedNode {
    ExtractedNode {
        extracted_layout: None,
        custom_paint: None,
        chrome_radii: nana_ui_core::ChromeRadii::default(),
        id: StableNodeId::new(value).unwrap(),
        kind: Arc::new(NodeKind::Element { tag: "div".into() }),
        parent: None,
        visual_parent: None,
        overlay_visual_parent: None,
        children: Arc::new(
            children
                .iter()
                .copied()
                .map(|child| StableNodeId::new(child).unwrap())
                .collect(),
        ),
        layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        local_layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        layout_frame: nana_ui_runtime::LayoutFrame::Page,
        scroll_offset: nana_ui_runtime::ScrollOffset::default(),
        source_style: NodeStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                overflow_x: OverflowSpec::Hidden,
                overflow_y: OverflowSpec::Hidden,
                transforms: nana_ui_core::TransformStyle {
                    transform,
                    ..Default::default()
                }
                .into(),
                ..nana_ui_core::LayoutStyle::default()
            }),
            ..NodeStyle::default()
        }
        .into(),
        style: Arc::new(ComputedStyle::default()),
        text: None,
        text_metrics: None,
        text_layout: None,
        text_preserve_lines: false,
        z_index: 0,
        focused: false,
        editable: false,
        text_spans: Vec::new(),
        widget_paint: None,
        custom_render: None,
        drop_hover: None,
        document_text_selection: Vec::new(),
        document_text_selection_color: [0.0; 4],
        compositor: Default::default(),
        rich_text: None,
        rich_editor: None,
        glyph_presentation: None,
    }
}

fn translucent_parent(
    value: u64,
    children: &[u64],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    opacity: f32,
) -> ExtractedNode {
    ExtractedNode {
        extracted_layout: None,
        custom_paint: None,
        chrome_radii: nana_ui_core::ChromeRadii::default(),
        id: StableNodeId::new(value).unwrap(),
        kind: Arc::new(NodeKind::Element { tag: "div".into() }),
        parent: None,
        visual_parent: None,
        overlay_visual_parent: None,
        children: Arc::new(
            children
                .iter()
                .copied()
                .map(|child| StableNodeId::new(child).unwrap())
                .collect(),
        ),
        layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        local_layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        layout_frame: nana_ui_runtime::LayoutFrame::Page,
        scroll_offset: nana_ui_runtime::ScrollOffset::default(),
        source_style: NodeStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                opacity: Some(opacity),
                ..nana_ui_core::LayoutStyle::default()
            }),
            ..NodeStyle::default()
        }
        .into(),
        style: Arc::new(ComputedStyle::default()),
        text: None,
        text_metrics: None,
        text_layout: None,
        text_preserve_lines: false,
        z_index: 0,
        focused: false,
        editable: false,
        text_spans: Vec::new(),
        widget_paint: None,
        custom_render: None,
        drop_hover: None,
        document_text_selection: Vec::new(),
        document_text_selection_color: [0.0; 4],
        compositor: Default::default(),
        rich_text: None,
        rich_editor: None,
        glyph_presentation: None,
    }
}

pub(super) fn overflowing_text_child(
    value: u64,
    parent: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: [f32; 4],
) -> ExtractedNode {
    ExtractedNode {
        extracted_layout: None,
        custom_paint: None,
        chrome_radii: nana_ui_core::ChromeRadii::default(),
        id: StableNodeId::new(value).unwrap(),
        kind: Arc::new(NodeKind::Text),
        parent: Some(StableNodeId::new(parent).unwrap()),
        visual_parent: None,
        overlay_visual_parent: None,
        children: Arc::new(Vec::new()),
        layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        local_layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        layout_frame: nana_ui_runtime::LayoutFrame::Page,
        scroll_offset: nana_ui_runtime::ScrollOffset::default(),
        source_style: NodeStyle::default().into(),
        style: Arc::new(ComputedStyle::with(|s| {
            s.color = Some(color);
            s.font_size = 64.0;
        })),
        text: Some(TextContent {
            value: "██".into()
        }),
        text_metrics: None,
        text_layout: None,
        text_preserve_lines: false,
        z_index: 0,
        focused: false,
        editable: false,
        text_spans: Vec::new(),
        widget_paint: None,
        custom_render: None,
        drop_hover: None,
        document_text_selection: Vec::new(),
        document_text_selection_color: [0.0; 4],
        compositor: Default::default(),
        rich_text: None,
        rich_editor: None,
        glyph_presentation: None,
    }
}

fn custom_render_child(
    value: u64,
    parent: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    renderer: &str,
) -> ExtractedNode {
    let mut node = host_texture_child(value, parent, x, y, width, height, "slot");
    node.custom_render = Some(IrSceneGpuNode::custom_pass(renderer, "slot", 1));
    node
}

fn host_texture_child(
    value: u64,
    parent: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    resource: &str,
) -> ExtractedNode {
    ExtractedNode {
        extracted_layout: None,
        custom_paint: None,
        chrome_radii: nana_ui_core::ChromeRadii::default(),
        id: StableNodeId::new(value).unwrap(),
        kind: Arc::new(NodeKind::Element { tag: "div".into() }),
        parent: Some(StableNodeId::new(parent).unwrap()),
        visual_parent: None,
        overlay_visual_parent: None,
        children: Arc::new(Vec::new()),
        layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        local_layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        layout_frame: nana_ui_runtime::LayoutFrame::Page,
        scroll_offset: nana_ui_runtime::ScrollOffset::default(),
        source_style: NodeStyle::default().into(),
        style: Arc::new(ComputedStyle::default()),
        text: None,
        text_metrics: None,
        text_layout: None,
        text_preserve_lines: false,
        z_index: 0,
        focused: false,
        editable: false,
        text_spans: Vec::new(),
        widget_paint: None,
        custom_render: Some(IrSceneGpuNode::host_texture(resource)),
        drop_hover: None,
        document_text_selection: Vec::new(),
        document_text_selection_color: [0.0; 4],
        compositor: Default::default(),
        rich_text: None,
        rich_editor: None,
        glyph_presentation: None,
    }
}

fn colored_quad_child(
    value: u64,
    parent: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: [f32; 4],
) -> ExtractedNode {
    let mut node = colored_quad_node(value, x, y, width, height, color);
    node.parent = Some(StableNodeId::new(parent).unwrap());
    node
}

fn extracted_div(
    value: u64,
    children: &[u64],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    layout: nana_ui_core::LayoutStyle,
    background: Option<[f32; 4]>,
) -> ExtractedNode {
    ExtractedNode {
        extracted_layout: None,
        custom_paint: None,
        chrome_radii: nana_ui_core::ChromeRadii::default(),
        id: StableNodeId::new(value).unwrap(),
        kind: Arc::new(NodeKind::Element { tag: "div".into() }),
        parent: None,
        visual_parent: None,
        overlay_visual_parent: None,
        children: Arc::new(
            children
                .iter()
                .copied()
                .map(|child| StableNodeId::new(child).unwrap())
                .collect(),
        ),
        layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        local_layout: LayoutBox {
            x,
            y,
            width,
            height,
        },
        layout_frame: nana_ui_runtime::LayoutFrame::Page,
        scroll_offset: nana_ui_runtime::ScrollOffset::default(),
        source_style: NodeStyle {
            layout: Arc::new(layout),
            ..NodeStyle::default()
        }
        .into(),
        style: Arc::new(ComputedStyle {
            background,
            ..ComputedStyle::default()
        }),
        text: None,
        text_metrics: None,
        text_layout: None,
        text_preserve_lines: false,
        z_index: 0,
        focused: false,
        editable: false,
        text_spans: Vec::new(),
        widget_paint: None,
        custom_render: None,
        drop_hover: None,
        document_text_selection: Vec::new(),
        document_text_selection_color: [0.0; 4],
        compositor: Default::default(),
        rich_text: None,
        rich_editor: None,
        glyph_presentation: None,
    }
}

pub(super) fn colored_quad_node(
    value: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: [f32; 4],
) -> ExtractedNode {
    extracted_div(
        value,
        &[],
        x,
        y,
        width,
        height,
        nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(color)),
                ..Default::default()
            }
            .into(),
            ..nana_ui_core::LayoutStyle::default()
        },
        Some(color),
    )
}

fn commit_scene(context: &mut AppContext) -> UiScene {
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut crate::NanaTextShaper::default())
        .unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(
        context.world().extract_nodes(&work.render_extraction),
        work.render_removals,
    );
    scene
}

fn selected_button_fill(context: &AppContext, id: nana_ui_runtime::StableNodeId) -> [f32; 4] {
    let work = context.world().extract_nodes(&[id]);
    match work[0]
        .widget_paint
        .as_deref()
        .and_then(|paint| paint.root_surface.as_ref())
        .and_then(|surface| surface.background)
        .flatten()
    {
        Some(fill) => fill.to_srgb(),
        other => panic!("expected opaque Button root_surface fill, got {other:?}"),
    }
}

fn write_box(
    queue: &mut MutationQueue,
    id: nana_ui_runtime::StableNodeId,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) {
    queue.write_layout(
        id,
        LayoutBox {
            x,
            y,
            width,
            height,
        },
    );
}

fn square_button_layout() -> Arc<nana_ui_core::LayoutStyle> {
    Arc::new(nana_ui_core::LayoutStyle {
        border_radius: Some(0.0),
        border_width: Some(0.0),
        padding_left: Some(LengthSpec::Px(0.0)),
        padding_right: Some(LengthSpec::Px(0.0)),
        padding_top: Some(LengthSpec::Px(0.0)),
        padding_bottom: Some(LengthSpec::Px(0.0)),
        min_height: Some(LengthSpec::Px(0.0)),
        ..nana_ui_core::LayoutStyle::default()
    })
}

fn opaque_fill_style(background: SemanticColorRole) -> NodeStyle {
    let mut style = NodeStyle {
        layout: square_button_layout(),
        ..NodeStyle::default()
    };
    style.set_background(Some(background));
    style
}

fn register_host_texture(
    resource: &str,
    view: &wgpu::TextureView,
    width: u32,
    height: u32,
) -> HostTextureRegistry {
    let registry = HostTextureRegistry::new();
    register_into(&registry, resource, view, width, height);
    registry
}

fn register_into(
    registry: &HostTextureRegistry,
    resource: &str,
    view: &wgpu::TextureView,
    width: u32,
    height: u32,
) {
    registry.register(
        resource,
        crate::HostTexture::new(&crate::test_gpu::wrap_view(view)),
        width,
        height,
        crate::HostTextureAlphaMode::Premultiplied,
    );
}

fn assert_mixed_gpu_pass_counts(painter: &SceneWgpuPainter) {
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("encoded frame records dest passes");
    assert_eq!(
        counts.color, 1,
        "HostTexture composition must stay in one dest color pass, not 1+N textures, got {counts:?}"
    );
    assert_eq!(
        counts.blit, 0,
        "eligible linear mixed GPU frames must paint directly to target without dest blit, got {counts:?}"
    );
}

fn solid_texture_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    color: wgpu::Color,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nana-ui scene order fill"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui scene order fill"),
    });
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("nana-ui scene order fill"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(color),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    queue.submit([encoder.finish()]);
    view
}

pub(super) fn test_copy_target(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nana-ui scene order target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

pub(super) fn readback_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut encoder: wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let unpadded = width as usize * 4;
    let padded = unpadded.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("nana-ui scene order readback"),
        size: (padded * height as usize) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let submission = queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            // A software adapter compiles the path shaders inside the draw:
            // WARP on a CI runner takes about ten seconds for the first one.
            timeout: Some(std::time::Duration::from_secs(15)),
        })
        .expect("document-order readback poll");
    let mapped = slice
        .get_mapped_range()
        .expect("document-order readback must be mapped");
    let mut pixels = Vec::with_capacity(unpadded * height as usize);
    for row in mapped.chunks_exact(padded) {
        pixels.extend_from_slice(&row[..unpadded]);
    }
    pixels
}

fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        pixels[index],
        pixels[index + 1],
        pixels[index + 2],
        pixels[index + 3],
    ]
}

fn is_green_slot(color: [u8; 4]) -> bool {
    color[1] > 180 && color[0] < 40 && color[2] < 40
}

fn is_blue_slot(color: [u8; 4]) -> bool {
    color[2] > 180 && color[0] < 40 && color[1] < 40
}

fn is_red_slot(color: [u8; 4]) -> bool {
    color[0] > 180 && color[1] < 40 && color[2] < 40
}

fn is_danger_fill(color: [u8; 4]) -> bool {
    color[0] > 150 && color[1] < 80 && color[2] < 80
}

fn test_target(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("nana-ui scene gpu work target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

pub(super) fn test_device() -> (wgpu::Device, wgpu::Queue) {
    crate::test_gpu::device()
}

fn paint_surface_quad_node(
    value: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    background: [f32; 4],
    surface: nana_ui_scene::QuadSurfacePaint,
) -> ExtractedNode {
    extracted_div(
        value,
        &[],
        x,
        y,
        width,
        height,
        nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(background)),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                background_layers: surface
                    .background_image
                    .into_iter()
                    .chain(surface.background_layers)
                    .collect(),
                content_image: surface.content_image.clone(),
                mask: surface.mask.clone(),
                border_image: surface.border_image.clone(),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        Some(background),
    )
}

fn frost_quad_node_with_fill(
    value: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    fill: [f32; 4],
    filter: nana_ui_core::BackdropFilter,
) -> ExtractedNode {
    extracted_div(
        value,
        &[],
        x,
        y,
        width,
        height,
        nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(fill)),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                backdrop_filter: Some(filter),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        Some(fill),
    )
}

fn clip_path_inset_round_parent(
    value: u64,
    children: &[u64],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    inset_px: f32,
    round_px: f32,
) -> ExtractedNode {
    extracted_div(
        value,
        children,
        x,
        y,
        width,
        height,
        nana_ui_core::LayoutStyle {
            border_radius: Some(0.0),
            paint: nana_ui_core::PaintStyle {
                clip_path: Some(nana_ui_core::ClipPath::Inset(nana_ui_core::ClipInset {
                    top: LengthSpec::Px(inset_px),
                    right: LengthSpec::Px(inset_px),
                    bottom: LengthSpec::Px(inset_px),
                    left: LengthSpec::Px(inset_px),
                    round: Some(LengthSpec::Px(round_px)),
                })),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        None,
    )
}

fn clip_path_circle_parent(
    value: u64,
    children: &[u64],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> ExtractedNode {
    extracted_div(
        value,
        children,
        x,
        y,
        width,
        height,
        nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                clip_path: Some(nana_ui_core::ClipPath::Circle(nana_ui_core::ClipCircle {
                    radius: nana_ui_core::ClipShapeRadius::ClosestSide,
                    cx: LengthSpec::Percent(50.0),
                    cy: LengthSpec::Percent(50.0),
                })),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        None,
    )
}

fn clip_path_polygon_parent(
    value: u64,
    children: &[u64],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> ExtractedNode {
    extracted_div(
        value,
        children,
        x,
        y,
        width,
        height,
        nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                clip_path: Some(nana_ui_core::ClipPath::Polygon(vec![
                    nana_ui_core::ClipPoint {
                        x: LengthSpec::Percent(0.0),
                        y: LengthSpec::Percent(0.0),
                    },
                    nana_ui_core::ClipPoint {
                        x: LengthSpec::Percent(100.0),
                        y: LengthSpec::Percent(0.0),
                    },
                    nana_ui_core::ClipPoint {
                        x: LengthSpec::Percent(50.0),
                        y: LengthSpec::Percent(100.0),
                    },
                ])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        None,
    )
}

fn clip_path_inset_round_parent_rotated(
    value: u64,
    children: &[u64],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    round_px: f32,
    transform: nana_ui_core::PaintTransform,
) -> ExtractedNode {
    let mut node =
        clip_path_inset_round_parent(value, children, x, y, width, height, 0.0, round_px);
    Arc::make_mut(&mut node.source_style.layout)
        .transforms
        .transform = Some(transform);
    node
}

fn frost_quad_child(
    value: u64,
    parent: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    fill: [f32; 4],
    filter: nana_ui_core::BackdropFilter,
) -> ExtractedNode {
    let mut node = frost_quad_node_with_fill(value, x, y, width, height, fill, filter);
    node.parent = Some(StableNodeId::new(parent).unwrap());
    node
}

fn frost_quad_node_with_fill_and_transform(
    value: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    fill: [f32; 4],
    filter: nana_ui_core::BackdropFilter,
    transform: nana_ui_core::PaintTransform,
) -> ExtractedNode {
    let mut node = frost_quad_node_with_fill(value, x, y, width, height, fill, filter);
    Arc::make_mut(&mut node.source_style.layout)
        .transforms
        .transform = Some(transform);
    node
}

#[test]
fn backdrop_blurs_content_behind_frost_panel() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let frost = nana_ui_core::BackdropFilter {
        blur_radius: 8.0,
        saturate: 1.0,
    };
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 64.0, 128.0, [1.0, 0.0, 0.0, 1.0]),
            colored_quad_node(2, 64.0, 0.0, 192.0, 128.0, [0.0, 1.0, 0.0, 1.0]),
            frost_quad_node_with_fill(3, 48.0, 48.0, 32.0, 32.0, [0.0, 0.0, 0.0, 0.0], frost),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [256.0, 128.0],
        physical_size: [256, 128],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 256, 128);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui frost blur split"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 256, 128);
    let center = pixel(&pixels, 256, 64, 64);
    assert!(
        center[0] > 40 && center[1] > 40,
        "frost center on red/green split must blend both channels, got {center:?}"
    );
    let dest_center = pixel(&pixels, 256, 128, 64);
    assert!(
        dest_center[1] > 180 && dest_center[0] < 40,
        "dest-center UV without frost must stay pure green, got {dest_center:?}"
    );
    drop(texture);
}

/// The normal distribution's cumulative function, to a few parts in ten
/// thousand (Abramowitz–Stegun 7.1.26 on erf).
fn normal_cdf(z: f32) -> f32 {
    let x = (z.abs() / std::f32::consts::SQRT_2) as f64;
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let poly = t
        * (0.254829592
            + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    let erf = 1.0 - poly * (-x * x).exp();
    let half = 0.5 * erf as f32;
    if z < 0.0 { 0.5 - half } else { 0.5 + half }
}

/// CSS `blur(r)` makes `r` the gaussian's standard deviation. Across a hard
/// black / white edge a frosted row must therefore follow the normal CDF
/// with σ = r device pixels, and climb it smoothly: a kernel that steps
/// over texels sums shifted copies of the edge and leaves a staircase of
/// bands. Six pixels is blurred at full resolution, 24 on a shrunk copy.
#[test]
fn backdrop_blur_is_the_css_standard_deviation_and_does_not_band() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (width, height) = (512u32, 64u32);
    let edge = 256.0;
    for (radius, tolerance) in [(6.0_f32, 0.03_f32), (24.0, 0.04)] {
        let mut painter = SceneWgpuPainter::for_test(format);
        let mut scene = UiScene::new();
        let frost = nana_ui_core::BackdropFilter {
            blur_radius: radius,
            saturate: 1.0,
        };
        scene.apply_delta(
            [
                colored_quad_node(1, 0.0, 0.0, edge, height as f32, [0.0, 0.0, 0.0, 1.0]),
                colored_quad_node(2, edge, 0.0, edge, height as f32, [1.0, 1.0, 1.0, 1.0]),
                frost_quad_node_with_fill(
                    3,
                    16.0,
                    16.0,
                    width as f32 - 32.0,
                    32.0,
                    [0.0, 0.0, 0.0, 0.0],
                    frost,
                ),
            ],
            [],
        );
        let viewport = ScenePaintViewport {
            logical_size: [width as f32, height as f32],
            physical_size: [width, height],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let (texture, view) = test_copy_target(&device, format, width, height);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui frost blur profile"),
        });
        painter
            .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        let pixels = readback_rgba(&device, &queue, encoder, &texture, width, height);
        let reach = (3.0 * radius) as u32;
        let row = (edge as u32 - reach..edge as u32 + reach)
            .map(|x| pixel(&pixels, width, x, 32)[0])
            .collect::<Vec<_>>();
        for (index, value) in row.iter().enumerate() {
            let x = edge as u32 - reach + index as u32;
            let expected = normal_cdf((x as f32 + 0.5 - edge) / radius);
            let actual = *value as f32 / 255.0;
            assert!(
                (actual - expected).abs() <= tolerance,
                "blur({radius}px) at {x}: {actual} against the σ = {radius} profile {expected}; row {row:?}"
            );
        }
        // The steepest step of the profile is at the edge: φ(0) / σ of the
        // range per pixel. A banded blur steps several times that at once.
        let steepest = 255.0 * 0.398_942_3 / radius;
        for pair in row.windows(2) {
            let step = pair[1] as f32 - pair[0] as f32;
            assert!(
                (-1.0..=steepest * 1.5 + 2.0).contains(&step),
                "blur({radius}px) must climb smoothly, stepped {step} in {row:?}"
            );
        }
        drop(texture);
    }
}

/// CSS applies an element's `opacity` to its backdrop-filter image as well
/// as its background: a frosted surface at half opacity lays half its blur
/// over what is behind it. A fading scrim blurs in as it darkens instead of
/// snapping its blur on.
#[test]
fn a_surfaces_opacity_fades_its_backdrop_blur_too() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (width, height) = (256u32, 64u32);
    let edge = 128.0;
    let radius = 6.0_f32;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let mut frost = frost_quad_node_with_fill(
        3,
        16.0,
        16.0,
        width as f32 - 32.0,
        32.0,
        [0.0, 0.0, 0.0, 0.0],
        nana_ui_core::BackdropFilter {
            blur_radius: radius,
            saturate: 1.0,
        },
    );
    Arc::make_mut(&mut frost.source_style.layout).opacity = Some(0.5);
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, edge, height as f32, [0.0, 0.0, 0.0, 1.0]),
            colored_quad_node(2, edge, 0.0, edge, height as f32, [1.0, 1.0, 1.0, 1.0]),
            frost,
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [width as f32, height as f32],
        physical_size: [width, height],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, width, height);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui frost at half opacity"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, width, height);
    for x in [edge as u32 - radius as u32, edge as u32 + radius as u32 - 1] {
        let sharp = if (x as f32) < edge { 0.0 } else { 1.0 };
        let blurred = normal_cdf((x as f32 + 0.5 - edge) / radius);
        let expected = 0.5 * blurred + 0.5 * sharp;
        let actual = pixel(&pixels, width, x, 32)[0] as f32 / 255.0;
        assert!(
            (actual - expected).abs() <= 0.03,
            "at {x}: {actual}, half the blur {blurred} over {sharp} is {expected}"
        );
    }
    drop(texture);
}

#[test]
fn backdrop_two_frost_panels_use_independent_regions() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let desaturate = nana_ui_core::BackdropFilter {
        blur_radius: 4.0,
        saturate: 0.0,
    };
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 128.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
            colored_quad_node(2, 128.0, 0.0, 128.0, 64.0, [0.0, 1.0, 0.0, 1.0]),
            frost_quad_node_with_fill(3, 16.0, 16.0, 32.0, 32.0, [0.0, 0.0, 0.0, 0.0], desaturate),
            frost_quad_node_with_fill(4, 208.0, 16.0, 32.0, 32.0, [0.0, 0.0, 0.0, 0.0], desaturate),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [256.0, 64.0],
        physical_size: [256, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 256, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui frost independent regions"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 256, 64);
    let left = pixel(&pixels, 256, 32, 32);
    let right = pixel(&pixels, 256, 224, 32);
    assert!(
        left[1] > 30 && left[2] > 30 && left[0] < 120,
        "left frost over red with saturate(0) must gray out, got {left:?}"
    );
    assert!(
        right[0] > 100 && right[2] > 100 && right[1] > 150,
        "right frost over green with saturate(0) must stay green-weighted, got {right:?}"
    );
    assert!(
        left[0] + 40 < right[0],
        "independent frost regions must not last-write-wins, left={left:?} right={right:?}"
    );
    drop(texture);
}

#[test]
fn backdrop_first_dest_command_survives_transparent_quad() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let desaturate = nana_ui_core::BackdropFilter {
        blur_radius: 6.0,
        saturate: 0.0,
    };
    scene.apply_delta(
        [
            frost_quad_node_with_fill(1, 16.0, 16.0, 32.0, 32.0, [0.0, 0.0, 0.0, 0.0], desaturate),
            colored_quad_node(2, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 0.0, 0.0]),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui frost survives transparent quad"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let center = pixel(&pixels, 64, 32, 32);
    assert!(
        center[2] < 80 && center[0] > 8 && center[1] > 8,
        "frost over clear blue must survive a later transparent quad, got {center:?}"
    );
    let rb_delta = center[0]
        .abs_diff(center[1])
        .max(center[1].abs_diff(center[2]));
    assert!(
        rb_delta < 40,
        "saturate(0) over blue must stay near-neutral, got {center:?}"
    );
    drop(texture);
}

#[test]
fn backdrop_filter_encodes_copy_blur_and_composite_passes() {
    let (device, _queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [frost_quad_node_with_fill(
            1,
            8.0,
            8.0,
            48.0,
            48.0,
            [1.0, 1.0, 1.0, 0.35],
            nana_ui_core::BackdropFilter {
                blur_radius: 12.0,
                saturate: 1.0,
            },
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.1, 0.1, 0.1, 1.0],
        clear: true,
    };
    let view = test_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui frost dest path"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("frost frame records dest passes");
    assert!(
        counts.backdrop >= 3,
        "frost must encode copy+blur+composite passes, got {counts:?}"
    );
    drop(encoder);
}

#[test]
fn inset_round_clip_corners_are_transparent_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            clip_path_inset_round_parent(1, &[2], 0.0, 0.0, 64.0, 64.0, 0.0, 32.0),
            colored_quad_child(2, 1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui inset round clip"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let corner = pixel(&pixels, 64, 2, 2);
    assert!(
        corner[2] > 180 && corner[0] < 80,
        "FragmentClip inset(0) round 32px must cut sharp child corners to clear blue; \
             AABB-only scissor would stay red, got {corner:?}"
    );
    let center = pixel(&pixels, 64, 32, 32);
    assert!(
        center[0] > 200 && center[1] < 40,
        "sharp red child interior must stay opaque red under rounded FragmentClip, got {center:?}"
    );
    drop(texture);
}

#[test]
fn circle_clip_path_cuts_child_corners_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            clip_path_circle_parent(1, &[2], 0.0, 0.0, 64.0, 64.0),
            colored_quad_child(2, 1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui circle clip"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let corner = pixel(&pixels, 64, 2, 2);
    assert!(
        corner[2] > 180 && corner[0] < 80,
        "circle() must clip square corners to clear, not a silent AABB, got {corner:?}"
    );
    let center = pixel(&pixels, 64, 32, 32);
    assert!(
        center[0] > 200 && center[1] < 40,
        "circle interior must stay child-red, got {center:?}"
    );
    drop(texture);
}

#[test]
fn polygon_clip_path_cuts_child_corners_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            clip_path_polygon_parent(1, &[2], 0.0, 0.0, 64.0, 64.0),
            colored_quad_child(2, 1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    let child = scene
        .primitive(nana_ui_scene::PrimitiveId {
            node: StableNodeId::new(2).unwrap(),
            slot: 0,
        })
        .expect("child quad");
    assert!(
        child
            .clips
            .iter()
            .any(|clip| clip.polygon_points().is_some_and(|p| p.len() >= 3)),
        "ancestor polygon clip must reach child primitive clips"
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui polygon ancestor clip"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let lower_left = pixel(&pixels, 64, 4, 60);
    assert!(
        lower_left[0] < 80,
        "polygon clip must cut child fill outside the triangle; AABB-only would stay red at {lower_left:?}"
    );
    let center = pixel(&pixels, 64, 32, 24);
    assert!(
        center[0] > 200 && center[1] < 40,
        "triangle interior must stay opaque red, got {center:?}"
    );
    drop(texture);
}

#[test]
fn perspective_rotate_y_paints_trapezoid_on_gpu() {
    let mat = nana_ui_core::PaintMat4::perspective(800.0)
        .expect("d")
        .then(nana_ui_core::PaintMat4::rotate_y(30_f32.to_radians()));
    let x = 28.0;
    let y = 40.0;
    let width = 200.0;
    let height = 80.0;
    let corners = mat
        .around_origin(x, y, width * 0.5, height * 0.5)
        .projected_corners(x, y, width, height)
        .expect("corners");
    let mut node = colored_quad_node(1, x, y, width, height, [1.0, 0.0, 0.0, 1.0]);
    Arc::make_mut(&mut node.source_style.layout)
        .transforms
        .transform_3d = Some(mat);
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta([node], []);
    let viewport = ScenePaintViewport {
        logical_size: [256.0, 160.0],
        physical_size: [256, 160],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 256, 160);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui perspective rotateY trapezoid"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .expect("planar 3D must paint in the existing quad pass");
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 256, 160);
    let pivoted = mat.around_origin(x, y, width * 0.5, height * 0.5);
    let left_pt = pivoted
        .project_xy(x + width * 0.2, y + height * 0.5)
        .expect("left interior");
    let right_pt = pivoted
        .project_xy(x + width * 0.8, y + height * 0.5)
        .expect("right interior");
    let left_x = left_pt[0].round().clamp(1.0, 254.0) as u32;
    let right_x = right_pt[0].round().clamp(1.0, 254.0) as u32;
    let left_span = painted_column_span(&pixels, 256, 160, left_x);
    let right_span = painted_column_span(&pixels, 256, 160, right_x);
    assert!(
        (left_span as i32 - right_span as i32).abs() > 4,
        "GPU rotateY+perspective must paint a trapezoid, left_span={left_span} right_span={right_span} left_x={left_x} right_x={right_x} corners={corners:?}"
    );
    drop(texture);
}

fn painted_column_span(pixels: &[u8], width: u32, height: u32, x: u32) -> u32 {
    let mut min_y = height;
    let mut max_y = 0;
    let mut any = false;
    for y in 0..height {
        let color = pixel(pixels, width, x, y);
        if color[0] > 80 {
            any = true;
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    assert!(any, "expected painted pixels in column {x}");
    max_y - min_y + 1
}

#[test]
fn parent_perspective_and_backface_visibility_render_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);

    let paint_card = |painter: &mut SceneWgpuPainter, deg: f32, backface_hidden: bool| {
        let mut context = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let mut stage_style = NodeStyle::default();
        {
            let layout = Arc::make_mut(&mut stage_style.layout);
            layout.transforms.css_perspective = Some(300.0);
            layout.transforms.perspective_origin = Some(nana_ui_core::TransformOrigin {
                x: nana_ui_core::LengthSpec::Px(128.0),
                y: nana_ui_core::LengthSpec::Px(80.0),
            });
        }
        let stage = context
            .create_component(doc, nana_ui_runtime::Stack::row(0.0).style(stage_style))
            .unwrap();
        let mut card_style = NodeStyle::default();
        {
            let layout = Arc::make_mut(&mut card_style.layout);
            layout.paint_colors.background =
                Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]));
            layout.transforms.transform_3d =
                Some(nana_ui_core::PaintMat4::rotate_y(deg.to_radians()));
            if backface_hidden {
                layout.transforms.backface_visibility = nana_ui_core::BackfaceVisibility::Hidden;
            }
        }
        let card = context
            .create_component(doc, nana_ui_runtime::Stack::row(0.0).style(card_style))
            .unwrap();
        let mut queue_mut = MutationQueue::new();
        queue_mut.insert(stage.stable_id(), card.stable_id(), None);
        write_box(&mut queue_mut, stage.stable_id(), 0.0, 0.0, 256.0, 160.0);
        write_box(&mut queue_mut, card.stable_id(), 28.0, 40.0, 200.0, 80.0);
        context.commit_mutations(queue_mut).unwrap();
        let scene = commit_scene(&mut context);

        let viewport = ScenePaintViewport {
            logical_size: [256.0, 160.0],
            physical_size: [256, 160],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let (texture, view) = test_copy_target(&device, format, 256, 160);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("parent perspective + backface"),
        });
        painter
            .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
            .expect("paint");
        readback_rgba(&device, &queue, encoder, &texture, 256, 160)
    };

    // 45° under parent `perspective(300px)`: must paint a trapezoid (left span > right span).
    let front_pixels = paint_card(&mut painter, 45.0, true);
    let left_span = painted_column_span(&front_pixels, 256, 160, 72);
    let right_span = painted_column_span(&front_pixels, 256, 160, 172);
    assert!(
        left_span > right_span + 6,
        "parent perspective must flare left edge relative to right: left={left_span} right={right_span}"
    );

    // 180° with `backface-visibility: hidden`: all pixels stay clear black.
    let back_pixels = paint_card(&mut painter, 180.0, true);
    assert!(
        back_pixels.as_chunks::<4>().0.iter().all(|px| px[0] == 0),
        "backface-visibility: hidden at 180deg must not paint red pixels"
    );
}

#[test]
fn rotated_inset_round_clip_keeps_corner_radius_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let k = std::f32::consts::FRAC_1_SQRT_2;
    scene.apply_delta(
        [
            clip_path_inset_round_parent_rotated(
                1,
                &[2],
                0.0,
                0.0,
                64.0,
                64.0,
                24.0,
                nana_ui_core::PaintTransform {
                    a: k,
                    b: k,
                    c: -k,
                    d: k,
                    ..Default::default()
                },
            ),
            colored_quad_child(2, 1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
        ],
        [],
    );
    // around_center(rotate 45°, box 0,0,64,64), k = 1/sqrt(2):
    //   scene_x = k*lx - k*ly + 32
    //   scene_y = k*lx + k*ly + 32(1-sqrt(2))   // ~ -13.255
    // Diamond vertices ~ (32,-13.3), (77.3,32), (32,77.3), (-13.3,32) sit
    // outside a 64x64 origin-0 viewport. dest = scene - scene_origin, so a
    // 96x96 view at origin (-16,-16) puts the top vertex at dest ~ (48, 2.7).
    //
    // Probe dest (48, 8): pixel center (48.5, 8.5) -> scene (32.5, -7.5) ->
    // local ~ (4.42, 3.72). Inside the sharp [0,64]^2 diamond (r=0 stays
    // child-red) and outside the r=24 rounded-box SDF (dist to corner
    // circle (24,24) ~ 28.2 > 24 -> dest/clear blue). Viewport (2,2)
    // inverse-maps to local ~ (-10.4, 32), already outside the diamond.
    let viewport = ScenePaintViewport {
        logical_size: [96.0, 96.0],
        physical_size: [96, 96],
        scale_factor: 1.0,
        scene_origin: [-16.0, -16.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 96, 96);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui rotated inset round clip"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 96, 96);
    let cutlet = pixel(&pixels, 96, 48, 8);
    assert!(
        cutlet[2] > 180 && cutlet[0] < 80,
        "rotated inset(round) must SDF-round in the rotated frame, not zero radius; got {cutlet:?}"
    );
    let interior = pixel(&pixels, 96, 48, 48);
    assert!(
        interior[0] > 200 && interior[1] < 40,
        "diamond interior must stay child-red under rounded FragmentClip, got {interior:?}"
    );
    drop(texture);
}

#[test]
fn host_texture_under_inset_round_ancestor_clips_corners() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            clip_path_inset_round_parent(1, &[2], 0.0, 0.0, 64.0, 64.0, 0.0, 32.0),
            host_texture_child(2, 1, 0.0, 0.0, 64.0, 64.0, "layer"),
        ],
        [],
    );
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("layer", &view, 64, 64);
    let (texture, target_view) = test_copy_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui host texture inset round ancestor"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let corner = pixel(&pixels, 64, 2, 2);
    assert!(
        corner[2] > 180 && corner[1] < 80,
        "HostTexture overflow clip must inherit ancestor inset(round) radius; got {corner:?}"
    );
    drop(texture);
    drop(view);
}

#[test]
fn rotated_backdrop_filter_mixes_dest_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let frost = nana_ui_core::BackdropFilter {
        blur_radius: 8.0,
        saturate: 1.0,
    };
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
            colored_quad_node(2, 64.0, 0.0, 64.0, 64.0, [0.0, 0.0, 1.0, 1.0]),
            frost_quad_node_with_fill_and_transform(
                3,
                48.0,
                16.0,
                32.0,
                32.0,
                [0.0, 0.0, 0.0, 0.0],
                frost,
                nana_ui_core::PaintTransform {
                    a: k,
                    b: k,
                    c: -k,
                    d: k,
                    ..Default::default()
                },
            ),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 64.0],
        physical_size: [128, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 128, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui rotated frost"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let counts = painter
        .core
        .last_dest_pass_counts
        .expect("rotated frost records dest passes");
    assert!(
        counts.backdrop >= 3,
        "rotated backdrop must encode copy+blur+composite, got {counts:?}"
    );
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 128, 64);
    let center = pixel(&pixels, 128, 64, 32);
    assert!(
        center[0] > 30 && center[2] > 30,
        "rotated frost centered on the red/blue edge must mix dest samples, got {center:?}"
    );
    // 45° around (64,32): diamond tips ≈ (64, 9.37), (86.63, 32), (64, 54.63),
    // (41.37, 32). Unrotated AABB is [48,80]×[16,48]. Dest (64, 12) sits
    // inside the diamond and outside that AABB; AABB composite would skip it.
    let tip = pixel(&pixels, 128, 64, 12);
    assert!(
        tip[0] > 20 && tip[2] > 20,
        "rotated frost must cover the diamond tip outside the unrotated AABB; \
             AABB composite would leave a pure dest color, got {tip:?}"
    );
    drop(texture);
}

#[test]
fn scrolled_backdrop_filter_samples_where_the_quad_is_drawn() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let mut scroller = overflow_parent(2, &[3], 0.0, 0.0, 64.0, 64.0, None);
    scroller.scroll_offset = nana_ui_runtime::ScrollOffset { x: 0.0, y: 24.0 };
    // saturate(0) turns the red under the panel gray, so the pixels the
    // backdrop composites are the ones that lose their red.
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
            scroller,
            frost_quad_child(
                3,
                2,
                8.0,
                40.0,
                48.0,
                16.0,
                [0.0, 0.0, 0.0, 0.0],
                nana_ui_core::BackdropFilter {
                    blur_radius: 4.0,
                    saturate: 0.0,
                },
            ),
        ],
        [],
    );
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    // Scrolled up 24, the panel is drawn over y 16..32, not its layout 40..56.
    let drawn = pixel(&pixels, 64, 32, 24);
    assert!(
        drawn[1] > 30 && drawn[2] > 30,
        "the scrolled panel must gray the red it is drawn over, got {drawn:?}"
    );
    let layout = pixel(&pixels, 64, 32, 48);
    assert!(
        layout[0] > 200 && layout[1] < 10 && layout[2] < 10,
        "the panel's unscrolled layout box must stay red, got {layout:?}"
    );
}

#[test]
fn frost_under_ancestor_polygon_clips_outside_triangle_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let frost = nana_ui_core::BackdropFilter {
        blur_radius: 8.0,
        saturate: 0.0,
    };
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
            clip_path_polygon_parent(2, &[3], 0.0, 0.0, 64.0, 64.0),
            frost_quad_child(3, 2, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 0.0, 0.0], frost),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui frost ancestor polygon"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let inside = pixel(&pixels, 64, 32, 24);
    assert!(
        inside[0] < 180 && (inside[0] as i16 - inside[1] as i16).abs() < 50,
        "frost saturate(0) must gray dest inside the ancestor triangle, got {inside:?}"
    );
    let outside = pixel(&pixels, 64, 4, 60);
    assert!(
        outside[0] > 200 && outside[1] < 80,
        "ancestor polygon must clip frost; AABB-only composite would desaturate {outside:?}"
    );
    drop(texture);
}

#[test]
fn gradient_white_to_transparent_source_over_red() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let gradient_surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 180.0,
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                ],
            }),
        )),
        ..Default::default()
    };
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
            paint_surface_quad_node(
                2,
                0.0,
                0.0,
                64.0,
                64.0,
                [0.0, 0.0, 0.0, 0.0],
                gradient_surface,
            ),
        ],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui gradient source-over"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let center = pixel(&pixels, 64, 32, 32);
    assert!(
        center[0] > 200 && center[1] < 180 && center[2] < 180,
        "white→transparent gradient must source-over red (pink), not replace with black {center:?}"
    );
    drop(texture);
}

#[test]
fn mask_linear_fade_scales_rgb_with_alpha() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let masked_surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 0.0,
                stops: vec![nana_ui_core::GradientStop {
                    position: 0.0,
                    color: [1.0, 0.0, 0.0, 1.0].into(),
                }],
            }),
        )),
        mask: Some(nana_ui_core::MaskImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 90.0,
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                ],
            }),
        )),
        ..Default::default()
    };
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
            masked_surface,
        )],
        [],
    );
    let primitive = scene
        .primitive(nana_ui_scene::PrimitiveId {
            node: StableNodeId::new(1).unwrap(),
            slot: 0,
        })
        .expect("masked quad primitive");
    match &primitive.kind {
        nana_ui_scene::ScenePrimitiveKind::Quad { surface, .. } => {
            assert!(
                surface.mask.is_some(),
                "mask must travel on quad surface {surface:?}"
            );
        }
        other => panic!("expected quad primitive, got {other:?}"),
    }
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui mask fade"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let left = pixel(&pixels, 64, 4, 32);
    let right = pixel(&pixels, 64, 56, 32);
    assert!(
        left[0] > 200 && left[1] < 40 && left[2] < 40,
        "masked quad left must stay red {left:?}"
    );
    assert!(
        right[2] > 180 && right[0] < 80,
        "mask fade must reveal clear blue, not opaque red {right:?}"
    );
    drop(texture);
}

#[test]
fn host_texture_mask_linear_fade_samples_in_document_order() {
    let pixels = paint_masked_host_texture(nana_ui_core::MaskImage::Gradient(
        nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                nana_ui_core::GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
                nana_ui_core::GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
            ],
        }),
    ));
    let left = pixel(&pixels, 64, 4, 32);
    let right = pixel(&pixels, 64, 56, 32);
    assert!(
        left[0] > 200 && left[1] < 40 && left[2] < 40,
        "masked HostTexture left must stay red {left:?}"
    );
    assert!(
        right[2] > 180 && right[0] < 80,
        "HostTexture mask fade must reveal clear blue, not opaque red {right:?}"
    );
}

/// A 64 × 64 HostTexture of solid red under `mask`, over a frame cleared to
/// blue.
fn paint_masked_host_texture(mask: nana_ui_core::MaskImage) -> Vec<u8> {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut node = extracted_div(
        1,
        &[],
        0.0,
        0.0,
        64.0,
        64.0,
        nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                mask: Some(mask),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        None,
    );
    node.custom_render = Some(IrSceneGpuNode::host_texture("layer"));
    let mut scene = UiScene::new();
    scene.apply_delta([node], []);
    let primitive = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::HostTexture { .. }))
        .expect("host texture primitive");
    match &primitive.kind {
        ScenePrimitiveKind::HostTexture { mask, .. } => {
            assert!(mask.is_some(), "mask must travel onto the host texture");
        }
        other => panic!("expected host texture, got {other:?}"),
    }
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::RED);
    let registry = register_host_texture("layer", &view, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, target_view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui masked host texture"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    readback_rgba(&device, &queue, encoder, &texture, 64, 64)
}

fn alpha_split_mask_png_data_url() -> String {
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
fn mask_url_alpha_scales_quad_in_document_order() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let masked_surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 0.0,
                stops: vec![nana_ui_core::GradientStop {
                    position: 0.0,
                    color: [1.0, 0.0, 0.0, 1.0].into(),
                }],
            }),
        )),
        mask: Some(nana_ui_core::MaskImage::Url(alpha_split_mask_png_data_url())),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
            masked_surface,
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui mask url alpha"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let left = pixel(&pixels, 64, 4, 32);
    let right = pixel(&pixels, 64, 56, 32);
    assert!(
        left[0] > 200 && left[1] < 40 && left[2] < 40,
        "url-mask quad left must stay red (image alpha=1) {left:?}"
    );
    assert!(
        right[2] > 180 && right[0] < 80,
        "url-mask uses image alpha, not luminance: right must reveal clear blue {right:?}"
    );
    drop(texture);
}

#[test]
fn host_texture_mask_url_alpha_samples_in_document_order() {
    check_host_texture_url_mask(false);
}

#[test]
fn async_host_texture_mask_rebinds_after_image_completion() {
    check_host_texture_url_mask(true);
}

fn check_host_texture_url_mask(remote: bool) {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    painter.set_resource_fetch_host(Some(super::image_url::loopback_fetch_host()));
    let uploads = super::url_texture_cache::UPLOADS.with(std::cell::Cell::get);
    let mask = alpha_split_mask_png_data_url();
    let server = remote.then(|| {
        use base64::Engine;
        LocalPngServer::serve(
            base64::engine::general_purpose::STANDARD
                .decode(mask.split_once(',').unwrap().1)
                .unwrap(),
        )
    });
    let mask = server.as_ref().map_or(mask, |server| server.url.clone());
    let (wake, awoken) = std::sync::mpsc::channel();
    painter.set_image_waker(Arc::new(move || {
        let _ = wake.send(());
    }));
    let mut node = extracted_div(
        1,
        &[],
        0.0,
        0.0,
        64.0,
        64.0,
        nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                mask: Some(nana_ui_core::MaskImage::Url(mask)),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        None,
    );
    node.custom_render = Some(IrSceneGpuNode::host_texture("layer"));
    let mut scene = UiScene::new();
    scene.apply_delta([node], []);
    let view = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::RED);
    let registry = register_host_texture("layer", &view, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, target_view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui host texture mask url"),
    });
    painter
        .paint_encoder(
            &scene,
            &mut encoder,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    if remote {
        let first = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
        assert!(
            pixel(&first, 64, 56, 32)[0] > 200,
            "pending mask has not been applied yet"
        );
        // The quad and the HostTexture share one URL cache, so a single
        // fetch serves both; keep painting until nothing is pending.
        loop {
            awoken
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("every pending image fetch wakes the painter");
            encoder = device.create_command_encoder(&Default::default());
            painter
                .paint_encoder(
                    &scene,
                    &mut encoder,
                    &target_view,
                    viewport,
                    Some(&registry),
                    None,
                )
                .unwrap();
            if !painter.has_pending_images() {
                break;
            }
        }
    }
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let left = pixel(&pixels, 64, 4, 32);
    let right = pixel(&pixels, 64, 56, 32);
    assert!(
        left[0] > 200 && left[1] < 40 && left[2] < 40,
        "url-mask HostTexture left must stay red {left:?}"
    );
    assert!(
        right[2] > 180 && right[0] < 80,
        "HostTexture url-mask uses image alpha; right must reveal clear blue {right:?}"
    );
    assert_eq!(
        super::url_texture_cache::UPLOADS.with(std::cell::Cell::get) - uploads,
        1,
        "the quad and the HostTexture mask share one fetch, decode and upload"
    );
    drop(view);
    drop(texture);
}

#[test]
fn mask_url_unloadable_is_ignored_not_gradient() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let masked_surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 0.0,
                stops: vec![nana_ui_core::GradientStop {
                    position: 0.0,
                    color: [1.0, 0.0, 0.0, 1.0].into(),
                }],
            }),
        )),
        mask: Some(nana_ui_core::MaskImage::Url(
            "nana-missing-mask-image-xyz.png".into(),
        )),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
            masked_surface,
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui mask url ignored"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let left = pixel(&pixels, 64, 4, 32);
    let right = pixel(&pixels, 64, 56, 32);
    assert!(
        left[0] > 200 && left[1] < 40 && left[2] < 40,
        "unloadable mask url must not hide the fill {left:?}"
    );
    assert!(
        right[0] > 200 && right[1] < 40 && right[2] < 40,
        "unloadable mask url must not pretend to be a gradient fade {right:?}"
    );
    drop(texture);
}

#[test]
fn mask_linear_six_stops_uses_stop_five_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let masked_surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 0.0,
                stops: vec![nana_ui_core::GradientStop {
                    position: 0.0,
                    color: [1.0, 0.0, 0.0, 1.0].into(),
                }],
            }),
        )),
        mask: Some(nana_ui_core::MaskImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 180.0,
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 0.2,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 0.4,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 0.6,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 0.8,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                ],
            }),
        )),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
            masked_surface,
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 1.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui six-stop mask"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let upper = pixel(&pixels, 64, 32, 8);
    let lower = pixel(&pixels, 64, 32, 56);
    assert!(
        upper[0] > 200 && upper[1] < 40 && upper[2] < 40,
        "top must stay unmasked red before stop 5, got {upper:?}"
    );
    assert!(
        lower[2] > 180 && lower[0] < 80,
        "bottom must hide via stop 5+ mask alpha, not stay red {lower:?}"
    );
    drop(texture);
}

#[test]
fn radial_gradient_center_differs_from_linear_edge() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let radial = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Radial(nana_ui_core::RadialGradient {
                circle: true,
                center: [nana_ui_core::LengthSpec::Percent(50.0); 2],
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: [1.0, 0.0, 0.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: [0.0, 0.0, 1.0, 1.0].into(),
                    },
                ],
            }),
        )),
        ..Default::default()
    };
    let linear = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 90.0,
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: [1.0, 0.0, 0.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: [0.0, 0.0, 1.0, 1.0].into(),
                    },
                ],
            }),
        )),
        ..Default::default()
    };
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };

    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0, 0.0, 0.0, 0.0],
            radial,
        )],
        [],
    );
    let (radial_tex, radial_view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui radial gradient"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &radial_view, viewport, None, None)
        .unwrap();
    let radial_pixels = readback_rgba(&device, &queue, encoder, &radial_tex, 64, 64);
    let radial_center = pixel(&radial_pixels, 64, 32, 32);
    let radial_corner = pixel(&radial_pixels, 64, 4, 4);

    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            2,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0, 0.0, 0.0, 0.0],
            linear,
        )],
        [],
    );
    let (linear_tex, linear_view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui linear gradient"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &linear_view, viewport, None, None)
        .unwrap();
    let linear_pixels = readback_rgba(&device, &queue, encoder, &linear_tex, 64, 64);
    let linear_left = pixel(&linear_pixels, 64, 4, 32);
    let linear_right = pixel(&linear_pixels, 64, 60, 32);

    assert!(
        radial_center[0] > 200 && radial_center[2] < 80,
        "radial center must be red, got {radial_center:?}"
    );
    // The corner is most of the way to blue in sRGB; the target stores
    // linear values, so that reads below 200.
    assert!(
        radial_corner[2] > 160 && radial_corner[0] < 80,
        "radial corner must be blue, got {radial_corner:?}"
    );
    assert!(
        linear_left[0] > 200 && linear_left[2] < 80,
        "linear left must be red, got {linear_left:?}"
    );
    assert!(
        linear_right[2] > 200 && linear_right[0] < 80,
        "linear right must be blue, got {linear_right:?}"
    );
    drop(radial_tex);
    drop(linear_tex);
}

#[test]
fn linear_gradient_five_stops_uses_stop_five_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 180.0,
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: [1.0, 0.0, 0.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 0.2,
                        color: [1.0, 0.0, 0.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 0.4,
                        color: [1.0, 0.0, 0.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 0.6,
                        color: [1.0, 0.0, 0.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 0.8,
                        color: [0.0, 0.0, 1.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: [0.0, 0.0, 1.0, 1.0].into(),
                    },
                ],
            }),
        )),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0, 0.0, 0.0, 0.0],
            surface,
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui five-stop gradient"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let upper = pixel(&pixels, 64, 32, 8);
    let lower = pixel(&pixels, 64, 32, 56);
    assert!(
        upper[0] > 200 && upper[2] < 80,
        "top must stay red before stop 5, got {upper:?}"
    );
    assert!(
        lower[2] > 200 && lower[0] < 80,
        "bottom must reach blue from stop 5+, got {lower:?}"
    );
    drop(texture);
}

fn blue_tile_fixture_png() -> (std::path::PathBuf, std::path::PathBuf) {
    static FIXTURE: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    FIXTURE
        .get_or_init(|| {
            let fixture_dir =
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
            std::fs::create_dir_all(&fixture_dir).expect("fixture dir");
            let png_path = fixture_dir.join("blue-tile.png");
            if !png_path.exists() {
                let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 255, 255]));
                img.save(&png_path).expect("write fixture png");
            }
            (fixture_dir, png_path)
        })
        .clone()
}

fn paint_url_quad_and_sample_center(
    url: String,
    fetch_host: Option<nana_ui_platform::SharedFetchHost>,
) -> [u8; 4] {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    painter.set_resource_fetch_host(fetch_host);
    let surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
            url,
            nana_ui_core::BackgroundImageFit::Stretch,
        )),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0, 0.0, 0.0, 0.0],
            surface,
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui url png"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    queue.submit([encoder.finish()]);
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while painter.has_pending_images() {
        assert!(Instant::now() < deadline, "image did not complete");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
    }
    let encoder = device.create_command_encoder(&Default::default());
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    let sample = pixel(&pixels, 64, 32, 32);
    drop(texture);
    sample
}

/// A window whose document is closed mid-request while the remaining window
/// never rebuilds a batch, so nothing but the close itself can reclaim it.
#[test]
fn closing_a_window_cancels_its_image_requests_and_releases_its_fetch_host() {
    // Connections queue in the backlog and are never answered, so the request
    // stays in flight until something cancels it.
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let url = format!("http://{}/stalled.png", listener.local_addr().unwrap());
    let closing = super::image_url::loopback_fetch_host();
    let released = Arc::downgrade(&closing);
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0; 4],
            nana_ui_scene::QuadSurfacePaint {
                background_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
                    url,
                    nana_ui_core::BackgroundImageFit::Stretch,
                )),
                ..Default::default()
            },
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0; 2],
        physical_size: [64; 2],
        scale_factor: 1.0,
        scene_origin: [0.0; 2],
        target_origin: [0.0; 2],
        clear_color: [0.0; 4],
        clear: true,
    };
    let (_texture, view) = test_copy_target(&device, format, 64, 64);
    for (id, host) in [(1, Some(closing)), (2, None)] {
        painter.set_resource_fetch_host(host);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_target_encoder(
                RenderTargetId(id),
                &scene,
                &mut encoder,
                &view,
                viewport,
                None,
                None,
            )
            .unwrap();
        queue.submit([encoder.finish()]);
    }
    assert!(
        painter.has_pending_images(),
        "the request must be in flight"
    );

    painter.remove_target(RenderTargetId(1));

    assert!(
        !painter.has_pending_images(),
        "closing must stop the document's requests without waiting for expiry"
    );
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while released.upgrade().is_some() {
        assert!(
            Instant::now() < deadline,
            "the closed document's host must be released once its worker is cancelled"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    drop(listener);
}

/// Records every URL a document's egress is asked for, then lets `inner` decide.
#[derive(Debug)]
struct RecordingFetchHost {
    inner: nana_ui_platform::SharedFetchHost,
    requests: std::sync::Mutex<Vec<String>>,
}

impl RecordingFetchHost {
    fn new(inner: nana_ui_platform::SharedFetchHost) -> Arc<Self> {
        Arc::new(Self {
            inner,
            requests: std::sync::Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl nana_ui_platform::FetchHost for RecordingFetchHost {
    fn fetch(
        &self,
        request: nana_ui_platform::FetchRequest,
    ) -> Result<nana_ui_platform::FetchResponse, nana_ui_platform::FetchError> {
        self.requests.lock().unwrap().push(request.url.clone());
        self.inner.fetch(request)
    }

    fn fetch_cancellable(
        &self,
        request: nana_ui_platform::FetchRequest,
        cancellation: nana_ui_platform::FetchCancellation,
    ) -> Result<nana_ui_platform::FetchResponse, nana_ui_platform::FetchError> {
        self.requests.lock().unwrap().push(request.url.clone());
        self.inner.fetch_cancellable(request, cancellation)
    }

    fn policy(&self) -> &nana_ui_platform::FetchPolicy {
        self.inner.policy()
    }
}

/// Two documents share one painter, as windows of one surface format do. The
/// strict one paints first and the permissive one second, then both repaint
/// after the permissive load has landed in the shared cache.
#[test]
fn url_images_go_only_through_the_fetch_host_of_the_document_being_painted() {
    let (_, path) = blue_tile_fixture_png();
    let server = LocalPngServer::serve(std::fs::read(path).unwrap());
    let strict = RecordingFetchHost::new(nana_ui_platform::shared_fetch_host(
        nana_ui_platform::NativeFetchHost::new(nana_ui_platform::FetchPolicy::default()),
    ));
    let permissive = RecordingFetchHost::new(super::image_url::loopback_fetch_host());
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0; 4],
            nana_ui_scene::QuadSurfacePaint {
                background_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
                    server.url.clone(),
                    nana_ui_core::BackgroundImageFit::Stretch,
                )),
                ..Default::default()
            },
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0; 2],
        physical_size: [64; 2],
        scale_factor: 1.0,
        scene_origin: [0.0; 2],
        target_origin: [0.0; 2],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (strict_texture, strict_view) = test_copy_target(&device, format, 64, 64);
    let (permissive_texture, permissive_view) = test_copy_target(&device, format, 64, 64);
    let documents: [(u64, nana_ui_platform::SharedFetchHost, &wgpu::TextureView); 2] = [
        (1, strict.clone(), &strict_view),
        (2, permissive.clone(), &permissive_view),
    ];
    let paint_both = |painter: &mut SceneWgpuPainter| {
        for (id, host, view) in &documents {
            painter.set_resource_fetch_host(Some(host.clone()));
            let mut encoder = device.create_command_encoder(&Default::default());
            painter
                .paint_target_encoder(
                    RenderTargetId(*id),
                    &scene,
                    &mut encoder,
                    view,
                    viewport,
                    None,
                    None,
                )
                .unwrap();
            queue.submit([encoder.finish()]);
        }
    };

    paint_both(&mut painter);
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while painter.has_pending_images() {
        assert!(Instant::now() < deadline, "images did not settle");
        std::thread::sleep(std::time::Duration::from_millis(5));
        paint_both(&mut painter);
    }
    paint_both(&mut painter);

    let encoder = device.create_command_encoder(&Default::default());
    let strict_pixels = readback_rgba(&device, &queue, encoder, &strict_texture, 64, 64);
    let encoder = device.create_command_encoder(&Default::default());
    let permissive_pixels = readback_rgba(&device, &queue, encoder, &permissive_texture, 64, 64);
    assert!(
        is_blue_slot(pixel(&permissive_pixels, 64, 32, 32)),
        "the permissive document loads its image whichever document came first"
    );
    assert!(
        !is_blue_slot(pixel(&strict_pixels, 64, 32, 32)),
        "the strict document must not show an image only another policy admitted"
    );
    assert_eq!(
        permissive.requests(),
        std::slice::from_ref(&server.url),
        "only the permissive document's request may reach its host"
    );
    assert_eq!(
        strict.requests(),
        std::slice::from_ref(&server.url),
        "the strict document's request is decided by its own policy"
    );
}

struct LocalPngServer {
    url: String,
    shutdown: std::sync::mpsc::Sender<()>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LocalPngServer {
    fn serve(png: Vec<u8>) -> Self {
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .expect("bind 127.0.0.1");
        let addr = listener.local_addr().expect("local addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let (shutdown, rx) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            loop {
                if rx.try_recv().is_ok() {
                    break;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        use std::io::{Read, Write};
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                            .unwrap();
                        let mut buf = [0u8; 1024];
                        let mut request = Vec::new();
                        while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                            match stream.read(&mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(read) => request.extend_from_slice(&buf[..read]),
                            }
                        }
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            png.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&png);
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://{addr}/blue-tile.png"),
            shutdown,
            handle: Some(handle),
        }
    }
}

impl Drop for LocalPngServer {
    fn drop(&mut self) {
        let _ = self.shutdown.send(());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn background_image_file_url_paints_fixture_png() {
    let (fixture_dir, png_path) = blue_tile_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let file_url = nana_ui_core::url_jail::path_to_file_url(&png_path);
    let sample = paint_url_quad_and_sample_center(file_url, None);
    super::image_url::reset_test_url_base();
    assert!(
        sample[2] > 200 && sample[0] < 80,
        "file url png must paint blue tile, got {sample:?}"
    );
}

#[test]
fn background_image_http_url_paints_fixture_png() {
    let (_fixture_dir, png_path) = blue_tile_fixture_png();
    let png = std::fs::read(&png_path).expect("read fixture png");
    let server = LocalPngServer::serve(png);
    let sample = paint_url_quad_and_sample_center(
        server.url.clone(),
        Some(super::image_url::loopback_fetch_host()),
    );
    assert!(
        sample[2] > 200 && sample[0] < 80,
        "http url png must paint blue tile, got {sample:?}"
    );
}

#[test]
fn more_http_images_than_fetch_slots_eventually_paint() {
    let (_, path) = blue_tile_fixture_png();
    let server = LocalPngServer::serve(std::fs::read(path).unwrap());
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    painter.set_resource_fetch_host(Some(super::image_url::loopback_fetch_host()));
    let (wake, awoken) = std::sync::mpsc::channel();
    painter.set_image_waker(Arc::new(move || {
        let _ = wake.send(());
    }));
    let mut scene = UiScene::new();
    scene.apply_delta(
        (0..9).map(|id| {
            paint_surface_quad_node(
                id + 1,
                (id % 3) as f32 * 20.0,
                (id / 3) as f32 * 20.0,
                20.0,
                20.0,
                [0.0; 4],
                nana_ui_scene::QuadSurfacePaint {
                    background_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
                        format!("{}?id={id}", server.url),
                        nana_ui_core::BackgroundImageFit::Stretch,
                    )),
                    ..Default::default()
                },
            )
        }),
        [],
    );
    let mut pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0; 2],
        [64; 2],
        1.0,
    );
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while painter.has_pending_images() {
        awoken
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0; 2],
            [64; 2],
            1.0,
        );
    }
    for id in 0..9 {
        assert!(pixel(&pixels, 64, (id % 3) * 20 + 10, (id / 3) * 20 + 10)[2] > 200);
    }
}

#[test]
fn slow_http_image_returns_before_response_and_invalidates_cached_dest_on_completion() {
    use std::{
        io::{Read, Write},
        sync::mpsc,
        time::Duration,
    };
    let (_, path) = blue_tile_fixture_png();
    let png = std::fs::read(path).unwrap();
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let url = format!("http://{}/image.png", listener.local_addr().unwrap());
    let (release, gated) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut request = Vec::new();
        let mut chunk = [0; 256];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
        }
        assert!(
            request.windows(4).any(|window| window == b"\r\n\r\n"),
            "HTTP request headers must be complete"
        );
        gated
            .recv_timeout(Duration::from_secs(10))
            .expect("paint waited for the HTTP response");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            png.len()
        )
        .unwrap();
        stream.write_all(&png).unwrap();
    });
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    painter.set_resource_fetch_host(Some(super::image_url::loopback_fetch_host()));
    let (wake, awoken) = mpsc::channel();
    painter.set_image_waker(Arc::new(move || {
        let _ = wake.send(());
    }));
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0; 4],
            nana_ui_scene::QuadSurfacePaint {
                background_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
                    url,
                    nana_ui_core::BackgroundImageFit::Stretch,
                )),
                ..Default::default()
            },
        )],
        [],
    );
    let before = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0; 2],
        [64; 2],
        1.0,
    );
    assert!(painter.has_pending_images());
    assert!(pixel(&before, 64, 32, 32)[2] < 80);
    release.send(()).unwrap();
    awoken
        .recv_timeout(Duration::from_secs(5))
        .expect("image completion must wake an idle host");
    assert!(painter.has_image_updates());
    let after = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0; 2],
        [64; 2],
        1.0,
    );
    assert!(
        pixel(&after, 64, 32, 32)[2] > 200,
        "unchanged scene must paint the completed image"
    );
    assert!(!painter.has_pending_images());
    server.join().unwrap();
}

#[test]
fn async_http_image_rebinds_each_render_target_after_shared_completion() {
    use std::{
        io::{Read, Write},
        sync::mpsc,
        time::Duration,
    };
    let (_, path) = blue_tile_fixture_png();
    let png = std::fs::read(path).unwrap();
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let url = format!("http://{}/image.png", listener.local_addr().unwrap());
    let (release, gated) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut request = Vec::new();
        let mut chunk = [0; 256];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
        }
        assert!(request.windows(4).any(|window| window == b"\r\n\r\n"));
        gated
            .recv_timeout(Duration::from_secs(10))
            .expect("paint waited for the HTTP response");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            png.len()
        )
        .unwrap();
        stream.write_all(&png).unwrap();
    });

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    painter.set_resource_fetch_host(Some(super::image_url::loopback_fetch_host()));
    let (wake, awoken) = mpsc::channel();
    painter.set_image_waker(Arc::new(move || {
        let _ = wake.send(());
    }));
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0; 4],
            nana_ui_scene::QuadSurfacePaint {
                background_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
                    url,
                    nana_ui_core::BackgroundImageFit::Stretch,
                )),
                ..Default::default()
            },
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0; 2],
        physical_size: [64; 2],
        scale_factor: 1.0,
        scene_origin: [0.0; 2],
        target_origin: [0.0; 2],
        clear_color: [0.0; 4],
        clear: true,
    };
    let (first_texture, first_view) = test_copy_target(&device, format, 64, 64);
    let (second_texture, second_view) = test_copy_target(&device, format, 64, 64);
    for (id, target) in [(1, &first_view), (2, &second_view)] {
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_target_encoder(
                RenderTargetId(id),
                &scene,
                &mut encoder,
                target,
                viewport,
                None,
                None,
            )
            .unwrap();
        queue.submit([encoder.finish()]);
    }
    assert!(painter.has_pending_images());

    release.send(()).unwrap();
    awoken
        .recv_timeout(Duration::from_secs(5))
        .expect("image completion must wake both target owners");

    let mut encoder = device.create_command_encoder(&Default::default());
    painter
        .paint_target_encoder(
            RenderTargetId(1),
            &scene,
            &mut encoder,
            &first_view,
            viewport,
            None,
            None,
        )
        .unwrap();
    let first_pixels = readback_rgba(&device, &queue, encoder, &first_texture, 64, 64);
    assert!(is_blue_slot(pixel(&first_pixels, 64, 32, 32)));

    let mut encoder = device.create_command_encoder(&Default::default());
    painter
        .paint_target_encoder(
            RenderTargetId(2),
            &scene,
            &mut encoder,
            &second_view,
            viewport,
            None,
            None,
        )
        .unwrap();
    let second_pixels = readback_rgba(&device, &queue, encoder, &second_texture, 64, 64);
    assert!(is_blue_slot(pixel(&second_pixels, 64, 32, 32)));
    server.join().unwrap();
}

fn red_tile_fixture_png() -> std::path::PathBuf {
    let fixture_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::create_dir_all(&fixture_dir).expect("fixture dir");
    let png_path = fixture_dir.join("red-tile.png");
    if !png_path.exists() {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
        img.save(&png_path).expect("write red fixture png");
    }
    png_path
}

fn stripe_tile_fixture_png() -> std::path::PathBuf {
    let fixture_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::create_dir_all(&fixture_dir).expect("fixture dir");
    let png_path = fixture_dir.join("stripe-tile.png");
    if !png_path.exists() {
        let mut img = image::RgbaImage::new(8, 8);
        for (x, _y, pixel) in img.enumerate_pixels_mut() {
            *pixel = if x < 4 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            };
        }
        img.save(&png_path).expect("write stripe fixture png");
    }
    png_path
}

fn paint_surface_sample(
    surface: nana_ui_scene::QuadSurfacePaint,
    logical: [f32; 2],
    physical: [u32; 2],
    fill: [f32; 4],
    sample_x: u32,
    sample_y: u32,
) -> [u8; 4] {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1, 0.0, 0.0, logical[0], logical[1], fill, surface,
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: logical,
        physical_size: physical,
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, physical[0], physical[1]);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui image layer png"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, physical[0], physical[1]);
    let sample = pixel(&pixels, physical[0], sample_x, sample_y);
    drop(texture);
    sample
}

#[test]
fn img_src_content_image_paints_fixture_png() {
    let (fixture_dir, png_path) = blue_tile_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let surface = nana_ui_scene::QuadSurfacePaint {
        content_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
            png_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("blue-tile.png")
                .to_string(),
            nana_ui_core::BackgroundImageFit::Stretch,
        )),
        ..Default::default()
    };
    let sample = paint_surface_sample(
        surface,
        [64.0, 64.0],
        [64, 64],
        [0.0, 0.0, 0.0, 1.0],
        32,
        32,
    );
    super::image_url::reset_test_url_base();
    assert!(
        sample[2] > 200 && sample[0] < 80,
        "img src must paint through content_image, got {sample:?}"
    );
}

#[cfg(feature = "svg")]
#[test]
fn inline_svg_data_url_paints_through_content_image() {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><path d=\"M0 0 H8 V8 H0 Z\" fill=\"#00ff00\"/></svg>";
    use base64::Engine as _;
    let url = format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg.as_bytes())
    );
    let surface = nana_ui_scene::QuadSurfacePaint {
        content_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
            url,
            nana_ui_core::BackgroundImageFit::Stretch,
        )),
        ..Default::default()
    };
    let sample = paint_surface_sample(surface, [8.0, 8.0], [8, 8], [0.0, 0.0, 0.0, 1.0], 4, 4);
    assert!(
        sample[1] > 200 && sample[0] < 80 && sample[2] < 80,
        "inline svg path must paint via the url texture cache, got {sample:?}"
    );
}

#[test]
fn object_fit_contain_letterboxes_on_wide_box() {
    let (fixture_dir, png_path) = blue_tile_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let surface = nana_ui_scene::QuadSurfacePaint {
        content_image: Some(nana_ui_core::BackgroundImage::Url {
            url: png_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("blue-tile.png")
                .to_string(),
            fit: nana_ui_core::BackgroundImageFit::Contain,
            size_width: None,
            size_height: None,
            position: nana_ui_core::BackgroundPosition::center(),
            repeat: nana_ui_core::BackgroundRepeat::NoRepeat,
            sampling: nana_ui_core::ImageSampling::Resample,
        }),
        ..Default::default()
    };
    let fill = [1.0, 0.0, 0.0, 1.0];
    let center = paint_surface_sample(surface.clone(), [64.0, 32.0], [64, 32], fill, 32, 16);
    let edge = paint_surface_sample(surface, [64.0, 32.0], [64, 32], fill, 2, 16);
    super::image_url::reset_test_url_base();
    assert!(
        center[2] > 200 && center[0] < 80,
        "contain center must sample the image, got {center:?}"
    );
    assert!(
        edge[0] > 200 && edge[2] < 80,
        "contain letterbox must keep background, got {edge:?}"
    );
}

#[test]
fn two_layer_background_paints_top_over_bottom() {
    let (fixture_dir, blue_path) = blue_tile_fixture_png();
    let red_path = red_tile_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Url {
            url: red_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("red-tile.png")
                .to_string(),
            fit: nana_ui_core::BackgroundImageFit::Auto,
            size_width: None,
            size_height: None,
            position: nana_ui_core::BackgroundPosition::default(),
            repeat: nana_ui_core::BackgroundRepeat::NoRepeat,
            sampling: nana_ui_core::ImageSampling::Resample,
        }),
        background_layers: vec![nana_ui_core::BackgroundImage::url_with_fit(
            blue_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("blue-tile.png")
                .to_string(),
            nana_ui_core::BackgroundImageFit::Stretch,
        )],
        ..Default::default()
    };
    let top_left = paint_surface_sample(
        surface.clone(),
        [64.0, 64.0],
        [64, 64],
        [0.0, 0.0, 0.0, 1.0],
        4,
        4,
    );
    let far = paint_surface_sample(
        surface,
        [64.0, 64.0],
        [64, 64],
        [0.0, 0.0, 0.0, 1.0],
        48,
        48,
    );
    super::image_url::reset_test_url_base();
    assert!(
        top_left[0] > 200 && top_left[2] < 80,
        "8px auto red layer must cover the top-left, got {top_left:?}"
    );
    assert!(
        far[2] > 200 && far[0] < 80,
        "stretch blue layer must show outside the red tile, got {far:?}"
    );
}

#[test]
fn background_repeat_x_tiles_stripe() {
    let fixture_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let stripe = stripe_tile_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Url {
            url: stripe
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("stripe-tile.png")
                .to_string(),
            fit: nana_ui_core::BackgroundImageFit::Auto,
            size_width: None,
            size_height: None,
            position: nana_ui_core::BackgroundPosition::default(),
            repeat: nana_ui_core::BackgroundRepeat::RepeatX,
            sampling: nana_ui_core::ImageSampling::Resample,
        }),
        ..Default::default()
    };
    let left = paint_surface_sample(
        surface.clone(),
        [16.0, 8.0],
        [16, 8],
        [0.0, 0.0, 0.0, 1.0],
        2,
        4,
    );
    let mid = paint_surface_sample(surface, [16.0, 8.0], [16, 8], [0.0, 0.0, 0.0, 1.0], 10, 4);
    super::image_url::reset_test_url_base();
    assert!(
        left[0] > 200 && left[2] < 80,
        "first tile left must be red, got {left:?}"
    );
    assert!(
        mid[0] > 200 && mid[2] < 80,
        "second tile left must be red from repeat-x, got {mid:?}"
    );
}

#[test]
fn default_background_repeat_tiles_sized_url() {
    let (fixture_dir, png_path) = blue_tile_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Url {
            url: png_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("blue-tile.png")
                .to_string(),
            fit: nana_ui_core::BackgroundImageFit::Length,
            size_width: Some(nana_ui_core::LengthSpec::Px(32.0)),
            size_height: None,
            position: nana_ui_core::BackgroundPosition::default(),
            repeat: nana_ui_core::BackgroundRepeat::Repeat,
            sampling: nana_ui_core::ImageSampling::Resample,
        }),
        ..Default::default()
    };
    let first = paint_surface_sample(
        surface.clone(),
        [64.0, 32.0],
        [64, 32],
        [1.0, 0.0, 0.0, 1.0],
        8,
        16,
    );
    let tiled = paint_surface_sample(
        surface,
        [64.0, 32.0],
        [64, 32],
        [1.0, 0.0, 0.0, 1.0],
        40,
        16,
    );
    super::image_url::reset_test_url_base();
    assert!(
        first[2] > 200 && first[0] < 80,
        "first 32px tile must be the image, got {first:?}"
    );
    assert!(
        tiled[2] > 200 && tiled[0] < 80,
        "unspecified repeat + size 32px must tile, got {tiled:?}"
    );
}

#[test]
fn background_repeat_space_does_not_paint_as_repeat() {
    let (fixture_dir, png_path) = blue_tile_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Url {
            url: png_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("blue-tile.png")
                .to_string(),
            fit: nana_ui_core::BackgroundImageFit::Length,
            size_width: Some(nana_ui_core::LengthSpec::Px(32.0)),
            size_height: None,
            position: nana_ui_core::BackgroundPosition::default(),
            repeat: nana_ui_core::BackgroundRepeat::Unsupported,
            sampling: nana_ui_core::ImageSampling::Resample,
        }),
        ..Default::default()
    };
    let first = paint_surface_sample(surface, [64.0, 32.0], [64, 32], [1.0, 0.0, 0.0, 1.0], 8, 16);
    super::image_url::reset_test_url_base();
    assert!(
        first[0] > 200 && first[2] < 80,
        "space/unsupported must fail-closed the url layer (fill red), not tile blue, got {first:?}"
    );
}

#[test]
fn mask_image_url_reuses_jail_texture() {
    let (fixture_dir, png_path) = blue_tile_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let surface = nana_ui_scene::QuadSurfacePaint {
        mask: Some(nana_ui_core::MaskImage::Url(
            png_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("blue-tile.png")
                .to_string(),
        )),
        ..Default::default()
    };
    let sample = paint_surface_sample(surface, [16.0, 16.0], [16, 16], [1.0, 0.0, 0.0, 1.0], 8, 8);
    super::image_url::reset_test_url_base();
    assert!(
        sample[0] > 200 && sample[2] < 80,
        "opaque mask url must keep the fill, got {sample:?}"
    );
}

fn nine_slice_fixture_png() -> (std::path::PathBuf, std::path::PathBuf) {
    let fixture_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::create_dir_all(&fixture_dir).expect("fixture dir");
    let png_path = fixture_dir.join("nine-slice.png");
    if !png_path.exists() {
        let mut img = image::RgbaImage::new(8, 8);
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            let region_x = if x < 2 {
                0
            } else if x < 6 {
                1
            } else {
                2
            };
            let region_y = if y < 2 {
                0
            } else if y < 6 {
                1
            } else {
                2
            };
            *pixel = match (region_x, region_y) {
                (0, 0) => image::Rgba([255, 0, 0, 255]),
                (1, 0) => image::Rgba([0, 255, 0, 255]),
                (2, 0) => image::Rgba([0, 0, 255, 255]),
                (0, 1) => image::Rgba([0, 255, 255, 255]),
                (1, 1) => image::Rgba([255, 255, 255, 255]),
                (2, 1) => image::Rgba([255, 0, 255, 255]),
                (0, 2) => image::Rgba([255, 255, 0, 255]),
                (1, 2) => image::Rgba([0, 0, 0, 255]),
                _ => image::Rgba([128, 128, 128, 255]),
            };
        }
        img.save(&png_path).expect("write nine-slice png");
    }
    (fixture_dir, png_path)
}

fn paint_layout_sample(
    layout: nana_ui_core::LayoutStyle,
    logical: [f32; 2],
    sample_x: u32,
    sample_y: u32,
) -> [u8; 4] {
    let fill = layout.background_srgb().unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [extracted_div(
            1,
            &[],
            0.0,
            0.0,
            logical[0],
            logical[1],
            layout,
            Some(fill),
        )],
        [],
    );
    let physical = [logical[0] as u32, logical[1] as u32];
    let viewport = ScenePaintViewport {
        logical_size: logical,
        physical_size: physical,
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, physical[0], physical[1]);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui layout sample"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, physical[0], physical[1]);
    let sample = pixel(&pixels, physical[0], sample_x, sample_y);
    drop(texture);
    sample
}

#[test]
fn four_side_solid_borders_still_paint() {
    let layout = nana_ui_core::LayoutStyle {
        border_sides: nana_ui_core::BorderSides {
            top_width: Some(6.0),
            right_width: Some(6.0),
            bottom_width: Some(6.0),
            left_width: Some(6.0),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    }
    .background([0.1, 0.1, 0.1, 1.0])
    .border_top_color([1.0, 0.0, 0.0, 1.0])
    .border_right_color([0.0, 1.0, 0.0, 1.0])
    .border_bottom_color([0.0, 0.0, 1.0, 1.0])
    .border_left_color([1.0, 1.0, 0.0, 1.0]);
    let top = paint_layout_sample(layout.clone(), [40.0, 40.0], 20, 2);
    let right = paint_layout_sample(layout.clone(), [40.0, 40.0], 38, 20);
    let bottom = paint_layout_sample(layout.clone(), [40.0, 40.0], 20, 38);
    let left = paint_layout_sample(layout, [40.0, 40.0], 2, 20);
    assert!(
        top[0] > 200 && top[1] < 80,
        "top must stay red, got {top:?}"
    );
    assert!(
        right[1] > 200 && right[0] < 80,
        "right must stay green, got {right:?}"
    );
    assert!(
        bottom[2] > 200 && bottom[0] < 80,
        "bottom must stay blue, got {bottom:?}"
    );
    assert!(
        left[0] > 200 && left[1] > 200 && left[2] < 80,
        "left must stay yellow, got {left:?}"
    );
}

#[test]
fn border_image_url_nine_slice_paints_corners_and_fill() {
    let (fixture_dir, png_path) = nine_slice_fixture_png();
    super::set_background_image_url_base(fixture_dir);
    let url = png_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("nine-slice.png")
        .to_string();
    let surface = nana_ui_scene::QuadSurfacePaint {
        border_image: Some(nana_ui_core::BorderImageSpec {
            source: nana_ui_core::BackgroundImage::url(url),
            slice: [nana_ui_core::BorderImageSlice::Number(2.0); 4],
            fill: true,
        }),
        ..Default::default()
    };
    let tl = paint_surface_sample(
        surface.clone(),
        [40.0, 40.0],
        [40, 40],
        [0.1, 0.1, 0.1, 1.0],
        1,
        1,
    );
    let top = paint_surface_sample(
        surface.clone(),
        [40.0, 40.0],
        [40, 40],
        [0.1, 0.1, 0.1, 1.0],
        20,
        1,
    );
    let left = paint_surface_sample(
        surface.clone(),
        [40.0, 40.0],
        [40, 40],
        [0.1, 0.1, 0.1, 1.0],
        1,
        20,
    );
    let center = paint_surface_sample(
        surface.clone(),
        [40.0, 40.0],
        [40, 40],
        [0.1, 0.1, 0.1, 1.0],
        20,
        20,
    );
    let br = paint_surface_sample(
        surface,
        [40.0, 40.0],
        [40, 40],
        [0.1, 0.1, 0.1, 1.0],
        38,
        38,
    );
    super::image_url::reset_test_url_base();
    assert!(
        tl[0] > 200 && tl[1] < 80,
        "tl slice must be red, got {tl:?}"
    );
    assert!(
        top[1] > 200 && top[0] < 80,
        "top slice must be green, got {top:?}"
    );
    assert!(
        left[1] > 200 && left[2] > 200 && left[0] < 80,
        "left slice must be cyan, got {left:?}"
    );
    assert!(
        center[0] > 200 && center[1] > 200 && center[2] > 200,
        "fill center must be white, got {center:?}"
    );
    assert!(
        br[0] > 80 && br[0] < 180 && br[1] > 80 && br[1] < 180,
        "br slice must be gray, got {br:?}"
    );
}

/// An opaque white nine-slice under `transform`, painted on black: the
/// pixels of an 80x60 target.
fn paint_white_nine_slice(transform: nana_ui_core::PaintTransform) -> Vec<u8> {
    let fixture_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::create_dir_all(&fixture_dir).expect("fixture dir");
    let png_path = fixture_dir.join("nine-slice-white.png");
    if !png_path.exists() {
        image::RgbaImage::from_pixel(40, 40, image::Rgba([255; 4]))
            .save(&png_path)
            .expect("write white nine-slice png");
    }
    super::set_background_image_url_base(fixture_dir);
    let surface = nana_ui_scene::QuadSurfacePaint {
        border_image: Some(nana_ui_core::BorderImageSpec {
            source: nana_ui_core::BackgroundImage::url("nine-slice-white.png".to_string()),
            slice: [nana_ui_core::BorderImageSlice::Number(14.0); 4],
            fill: true,
        }),
        ..Default::default()
    };
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    let mut node = paint_surface_quad_node(1, 10.3, 10.3, 60.0, 40.0, [0.0; 4], surface);
    Arc::make_mut(&mut node.source_style.layout)
        .transforms
        .transform = Some(transform);
    scene.apply_delta([node], []);
    let viewport = ScenePaintViewport {
        logical_size: [80.0, 60.0],
        physical_size: [80, 60],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 80, 60);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui nine-slice seams"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 80, 60);
    super::image_url::reset_test_url_base();
    pixels
}

/// The darkest pixel `inset` px inside the bounds of what `pixels` painted.
fn darkest_inside(pixels: &[u8], inset: u32) -> (u8, [u32; 4]) {
    let lit = |x: u32, y: u32| pixel(pixels, 80, x, y)[0] > 128;
    let xs = (0..80).filter(|x| (0..60).any(|y| lit(*x, y)));
    let ys = (0..60).filter(|y| (0..80).any(|x| lit(x, *y)));
    let (x0, x1) = (xs.clone().min().unwrap(), xs.max().unwrap());
    let (y0, y1) = (ys.clone().min().unwrap(), ys.max().unwrap());
    let darkest = (y0 + inset..=y1 - inset)
        .flat_map(|y| (x0 + inset..=x1 - inset).map(move |x| (x, y)))
        .map(|(x, y)| pixel(pixels, 80, x, y)[0])
        .min()
        .unwrap();
    (darkest, [x0, y0, x1, y1])
}

/// A scaled box is not snapped to the pixel grid, and its slice lines fall
/// inside pixels: the tiles on either side must still cover them whole.
#[test]
fn border_image_nine_slice_has_no_seams_when_scaled() {
    for scale in [0.37, 0.61, 0.83, 1.3] {
        let pixels = paint_white_nine_slice(nana_ui_core::PaintTransform {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: scale,
            e: 0.4,
            f: 0.7,
        });
        let (darkest, bounds) = darkest_inside(&pixels, 2);
        assert!(
            darkest >= 250,
            "scale {scale}: a slice line shows the backdrop ({darkest}) inside {bounds:?}"
        );
    }
}

#[test]
fn border_image_nine_slice_has_no_seams_when_rotated() {
    let (sin, cos) = 5.0_f32.to_radians().sin_cos();
    let pixels = paint_white_nine_slice(nana_ui_core::PaintTransform {
        a: cos,
        b: sin,
        c: -sin,
        d: cos,
        e: 0.0,
        f: 0.0,
    });
    let (darkest, bounds) = darkest_inside(&pixels, 9);
    assert!(
        darkest >= 250,
        "a slice line shows the backdrop ({darkest}) inside {bounds:?}"
    );
}

#[test]
fn empty_border_image_does_not_paint_nine_slice() {
    let layout = nana_ui_core::LayoutStyle {
        paint_colors: nana_ui_core::PaintColorSlots {
            background: Some(nana_ui_core::PaintColor::srgb([0.1, 0.1, 0.1, 1.0])),
            ..Default::default()
        }
        .into(),
        paint: nana_ui_core::PaintStyle {
            border_image: None,
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    let center = paint_layout_sample(layout, [40.0, 40.0], 20, 20);
    assert!(
        center[0] < 80 && center[1] < 80 && center[2] < 80,
        "border_image: None must not 9-slice-fill white, got {center:?}"
    );
}

#[test]
fn border_image_linear_gradient_nine_slice_paints() {
    let surface = nana_ui_scene::QuadSurfacePaint {
        border_image: Some(nana_ui_core::BorderImageSpec {
            source: nana_ui_core::BackgroundImage::Gradient(nana_ui_core::CssGradient::Linear(
                nana_ui_core::LinearGradient {
                    angle_deg: 180.0,
                    stops: vec![
                        nana_ui_core::GradientStop {
                            position: 0.0,
                            color: [1.0, 0.0, 0.0, 1.0].into(),
                        },
                        nana_ui_core::GradientStop {
                            position: 1.0,
                            color: [0.0, 0.0, 1.0, 1.0].into(),
                        },
                    ],
                },
            )),
            slice: [nana_ui_core::BorderImageSlice::Percent(25.0); 4],
            fill: true,
        }),
        ..Default::default()
    };
    let top = paint_surface_sample(
        surface.clone(),
        [40.0, 40.0],
        [40, 40],
        [0.0, 0.0, 0.0, 1.0],
        20,
        4,
    );
    let bottom = paint_surface_sample(
        surface,
        [40.0, 40.0],
        [40, 40],
        [0.0, 0.0, 0.0, 1.0],
        20,
        36,
    );
    assert!(
        top[0] > 180 && top[2] < 80,
        "gradient top slice must stay red, got {top:?}"
    );
    assert!(
        bottom[2] > 180 && bottom[0] < 80,
        "gradient bottom slice must stay blue, got {bottom:?}"
    );
}

#[test]
fn texture_content_reuses_prepared_ui_and_replacement_rebinds() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let source = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    let registry = register_host_texture("live", &source, 64, 64);
    let mut scene = UiScene::new();
    let mut node = host_texture_child(1, 99, 0.0, 0.0, 64.0, 64.0, "live");
    node.parent = None;
    scene.apply_delta([node], []);
    let mut painter = SceneWgpuPainter::for_test(format);
    let (texture, target) = test_copy_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let paint = |painter: &mut SceneWgpuPainter| {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        painter
            .paint_encoder(
                &scene,
                &mut encoder,
                &target,
                viewport,
                Some(&registry),
                None,
            )
            .unwrap();
        readback_rgba(&device, &queue, encoder, &texture, 64, 64)
    };
    assert!(is_green_slot(pixel(&paint(&mut painter), 64, 32, 32)));
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &source,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::RED),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
    }
    queue.submit([encoder.finish()]);
    registry.slot("live").invalidate().unwrap();
    assert!(is_red_slot(pixel(&paint(&mut painter), 64, 32, 32)));
    let work = painter.last_gpu_work().unwrap();
    assert_eq!(work.gpu_upload_bytes, 0);
    assert!(painter.last_gpu_timings().unwrap().batch.is_zero());
    let replacement = solid_texture_view(&device, &queue, format, 64, 64, wgpu::Color::GREEN);
    registry
        .get("live")
        .unwrap()
        .texture
        .replace_texture(&crate::test_gpu::wrap_view(&replacement));
    assert!(is_green_slot(pixel(&paint(&mut painter), 64, 32, 32)));
    registry.remove("live");
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    assert!(matches!(
        painter.paint_encoder(
            &scene,
            &mut encoder,
            &target,
            viewport,
            Some(&registry),
            None
        ),
        Err(ScenePaintError::MissingCustomResource(_))
    ));
    assert!(painter.last_gpu_work().is_none());
    assert!(painter.last_gpu_timings().is_none());
}

#[test]
fn same_format_targets_retain_independent_composition() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut red = UiScene::new();
    red.apply_delta(
        [colored_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
        )],
        [],
    );
    let mut green = UiScene::new();
    green.apply_delta(
        [colored_quad_node(
            2,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0, 1.0, 0.0, 1.0],
        )],
        [],
    );
    let (texture, target) = test_copy_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    for (id, scene, is_red) in [
        (1, &red, true),
        (2, &green, false),
        (1, &red, true),
        (2, &green, false),
    ] {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        painter
            .paint_target_encoder(
                RenderTargetId(id),
                scene,
                &mut encoder,
                &target,
                viewport,
                None,
                None,
            )
            .unwrap();
        let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
        assert_eq!(is_red_slot(pixel(&pixels, 64, 32, 32)), is_red);
    }
    assert!(painter.last_gpu_timings().unwrap().batch.is_zero());
    painter.remove_target(RenderTargetId(1));
    painter.remove_target(RenderTargetId(2));
    assert!(painter.targets.is_empty());
}

#[test]
fn local_color_update_uploads_changed_ranges_and_paints_latest_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut scene = UiScene::new();
    scene.apply_delta(
        (1..=100).map(|id| colored_quad_node(id, 0.0, 0.0, 64.0, 64.0, [0.0, 1.0, 0.0, 1.0])),
        [],
    );
    let (texture, target) = test_copy_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0; 4],
        clear: true,
    };
    let mut encoder = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder(&scene, &mut encoder, &target, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    assert!(is_green_slot(pixel(&pixels, 64, 32, 32)));
    let initial = painter.last_gpu_work().unwrap().gpu_upload_bytes;
    scene.apply_delta(
        [colored_quad_node(
            100,
            0.0,
            0.0,
            64.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
        )],
        [],
    );
    let mut encoder = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder(&scene, &mut encoder, &target, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    assert!(is_red_slot(pixel(&pixels, 64, 32, 32)));
    assert!(painter.last_gpu_work().unwrap().gpu_upload_bytes < initial / 4);
}

#[test]
fn quad_color_batch_uploads_only_changed_instances() {
    use crate::gpu_work::GpuWorkSink;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = test_device();
    let mut pipeline = super::quad::QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut url_cache = super::url_texture_cache::UrlTextureCache::default();
    let clip = super::clip::FragmentClip::PASS;
    let bounds =
        |index: usize| super::clip::LogicalRect::from_xywh(index as f32 * 8.0, 0.0, 6.0, 6.0);
    let mut push_batch = |pipeline: &mut super::quad::QuadPipeline,
                          target: &mut super::quad::QuadPipelineTarget,
                          colors: &[[f32; 4]]| {
        target.begin_frame(1.0);
        for (index, color) in colors.iter().enumerate() {
            pipeline.push(
                target,
                &device,
                &queue,
                &mut url_cache,
                bounds(index),
                super::clip::LogicalRect::from_xywh(0.0, 0.0, 128.0, 64.0),
                clip,
                super::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                Some(nana_ui_core::PaintColor::srgb(*color)),
                None,
                0.0,
                [0.0; 4],
                None,
                1.0,
                &QuadSurfacePaint::default(),
            );
        }
        let sink = GpuWorkSink::new();
        pipeline.upload(
            target,
            &device,
            &queue,
            &url_cache,
            [128, 64],
            1.0,
            Some(&sink),
        );
        sink.snapshot()
    };

    let colors = vec![[0.1, 0.2, 0.3, 1.0]; 32];
    let initial = push_batch(&mut pipeline, &mut target, &colors);
    let unchanged = push_batch(&mut pipeline, &mut target, &colors);
    assert!(
        unchanged.gpu_upload_bytes < initial.gpu_upload_bytes,
        "a stable QuadColorBatch must only upload its fixed frame uniform"
    );

    let mut changed_colors = colors;
    changed_colors[5] = [0.9, 0.1, 0.2, 1.0];
    let changed = push_batch(&mut pipeline, &mut target, &changed_colors);
    assert!(
        changed.gpu_upload_bytes > unchanged.gpu_upload_bytes,
        "initial={}, unchanged={}, changed={}",
        initial.gpu_upload_bytes,
        unchanged.gpu_upload_bytes,
        changed.gpu_upload_bytes
    );
    assert!(
        changed.gpu_upload_bytes < initial.gpu_upload_bytes,
        "changing one batch item should upload less than the cold batch: {} vs {}",
        changed.gpu_upload_bytes,
        initial.gpu_upload_bytes
    );
}

#[test]
fn icon_batch_reuses_atlas_and_instance_uploads() {
    use crate::Icons;
    use crate::gpu_work::GpuWorkSink;

    let (device, queue) = test_device();
    let pipeline = super::icon::IconPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let push_batch = |pipeline: &super::icon::IconPipeline,
                      target: &mut super::icon::IconPipelineTarget| {
        super::icon::IconPipeline::begin_frame(target, [128, 64]);
        for index in 0..24 {
            pipeline.prepare(
                target,
                &device,
                &queue,
                super::clip::LogicalRect::from_xywh(index as f32 * 5.0, 4.0, 4.0, 4.0),
                super::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                1.0,
                Icons::Close,
                nana_ui_core::PaintColor::srgb([0.2, 0.4, 0.8, 1.0]),
                1.0,
                super::clip::FragmentClip::PASS,
            );
        }
        let sink = GpuWorkSink::new();
        pipeline.upload(target, &device, &queue, 2.0, Some(&sink));
        sink.snapshot()
    };

    let first = push_batch(&pipeline, &mut target);
    let second = push_batch(&pipeline, &mut target);
    assert!(first.gpu_upload_bytes > 0);
    assert_eq!(
        second.gpu_upload_bytes, 0,
        "a stable IconBatch must reuse its atlas and instance buffer"
    );
}

#[test]
fn an_icon_a_transform_scales_is_rasterized_at_the_size_it_is_seen() {
    // Scaled about its centre onto the 16 px (or 32 px) square an upright icon
    // of that size covers: drawn from the bitmap of its own size, a shrunk
    // glyph would alias and a magnified one blur.
    let (device, queue) = test_device();
    let paint = |size: f32, scale: f32| {
        let at = 32.0 - size * 0.5;
        let mut icon = colored_quad_node(1, at, at, size, size, [0.0; 4]);
        let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
            role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
        };
        paint.push(
            3,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
                nana_ui_runtime::scene_contract::WidgetIcon {
                    bounds: nana_ui_runtime::LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: size,
                        height: size,
                    },
                    glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(crate::Icons::Search),
                    color: Some([1.0; 4].into()),
                    align_to_adjacent_text: true,
                },
            ),
        );
        icon.widget_paint = Some(Arc::new(paint));
        Arc::make_mut(&mut icon.source_style.layout)
            .transforms
            .transform = scale_transform(scale);
        let mut scene = UiScene::new();
        scene.apply_delta([icon], []);
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0; 2],
            [64, 64],
            1.0,
        )
    };
    for (size, scale) in [(32.0, 0.5), (16.0, 2.0)] {
        let (scaled, upright) = (paint(size, scale), paint(size * scale, 1.0));
        let (scaled, upright) = (scaled.as_chunks::<4>().0, upright.as_chunks::<4>().0);
        let differing = scaled
            .iter()
            .zip(upright)
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 24))
            .count();
        let inked = upright.iter().filter(|pixel| pixel[0] > 24).count();
        assert!(inked > 30, "the reference must paint something");
        assert!(
            differing * 20 < inked,
            "a {size} px icon under scale({scale}) must be the {} px glyph: \
             {differing} of {inked} inked pixels differ",
            size * scale
        );
    }
}

#[test]
fn an_icon_squeezed_along_one_axis_keeps_its_ink_at_any_sub_pixel_phase() {
    // As text: rasterized for `scale(1, 0.3)`'s larger scale, the other axis
    // is shrunk 3.3 times further; filtered over each pixel's footprint, the
    // ink the glyph lays down does not depend on its sub-pixel phase.
    let (device, queue) = test_device();
    let ink = |phase: f32| {
        let mut icon = colored_quad_node(1, 16.0, 16.0 + phase, 32.0, 32.0, [0.0; 4]);
        let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
            role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
        };
        paint.push(
            3,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
                nana_ui_runtime::scene_contract::WidgetIcon {
                    bounds: nana_ui_runtime::LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 32.0,
                        height: 32.0,
                    },
                    glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(crate::Icons::Search),
                    color: Some([1.0; 4].into()),
                    align_to_adjacent_text: true,
                },
            ),
        );
        icon.widget_paint = Some(Arc::new(paint));
        Arc::make_mut(&mut icon.source_style.layout)
            .transforms
            .transform = Some(PaintTransform {
            d: 0.3,
            ..PaintTransform::default()
        });
        let mut scene = UiScene::new();
        scene.apply_delta([icon], []);
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0; 2],
            [64, 64],
            1.0,
        );
        pixels
            .chunks(4)
            .map(|pixel| u64::from(pixel[1]))
            .sum::<u64>() as f32
    };
    let inks = [0.0, 0.25, 0.5, 0.75].map(ink);
    let mean = inks.iter().sum::<f32>() / 4.0;
    let spread = inks
        .iter()
        .fold(0.0f32, |spread, ink| spread.max((ink - mean).abs()))
        / mean;
    assert!(
        spread < 0.01,
        "ink varies {:.1}% with the sub-pixel phase: {inks:?}",
        spread * 100.0
    );
}

#[test]
fn a_frosted_panel_edge_stays_one_device_pixel_under_transform_scale() {
    // A round frosted panel over green, desaturated to grey (luminance
    // 0.7152) with no fill of its own: its red channel is 0.7152 of its
    // coverage, whose rim must ramp over one device pixel.
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let filter = nana_ui_core::BackdropFilter {
        blur_radius: 2.0,
        saturate: 0.0,
    };
    for (label, [x, y, w, h], scale, factor) in SCALED_CIRCLES {
        let mut panel = frost_quad_node_with_fill(2, x, y, w, h, [0.0; 4], filter);
        let layout = Arc::make_mut(&mut panel.source_style.layout);
        layout.border_radius = Some(w.min(h) * 0.5);
        layout.transforms.transform = scale_transform(scale);
        let mut scene = UiScene::new();
        scene.apply_delta(
            [
                colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.0, 1.0, 0.0, 1.0]),
                panel,
            ],
            [],
        );
        let side = (64.0 * factor) as u32;
        let pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0, 64.0],
            [side, side],
            factor,
        );
        let center = [(x + w * 0.5) * factor, (y + h * 0.5) * factor];
        let radius = w.min(h) * 0.5 * scale * factor;
        for py in 0..side {
            for px in 0..side {
                let from_rim =
                    (px as f32 + 0.5 - center[0]).hypot(py as f32 + 0.5 - center[1]) - radius;
                if from_rim.abs() > 1.5 {
                    continue;
                }
                let expected = (0.5 - from_rim).clamp(0.0, 1.0) * 0.7152 * 255.0;
                let red = f32::from(pixel(&pixels, side, px, py)[0]);
                assert!(
                    (red - expected).abs() <= 16.0,
                    "{label}: ({px},{py}) is {from_rim:+.3} px from the rim, \
                     expected red {expected:.0}, got {red}"
                );
            }
        }
    }
}

#[test]
fn custom_preparation_reuse_requires_explicit_version_and_tracks_changes() {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    #[derive(Debug, Default)]
    struct Renderer {
        versioned: AtomicBool,
        version: AtomicU64,
        prepared: AtomicUsize,
    }
    impl SceneGpuRenderer for Renderer {
        fn preparation_version(&self, _: &CustomPassNode) -> Option<u64> {
            self.versioned
                .load(Ordering::Relaxed)
                .then(|| self.version.load(Ordering::Relaxed))
        }
        fn prepare(&self, _: &SceneGpuNode, _: SceneGpuPrepareContext<'_>) {
            self.prepared.fetch_add(1, Ordering::Relaxed);
        }
        fn render(&self, _: &SceneGpuNode, _: SceneGpuRenderContext<'_>) {}
    }
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut node = host_texture_child(1, 99, 0.0, 0.0, 64.0, 64.0, "resource");
    node.parent = None;
    node.custom_render = Some(IrSceneGpuNode::custom_pass("versioned", "resource", 1));
    let mut scene = UiScene::new();
    scene.apply_delta([node], []);
    let renderer = Arc::new(Renderer::default());
    let mut registry = SceneGpuRendererRegistry::new();
    registry.insert("versioned", renderer.clone());
    let (_, target) = test_copy_target(&device, format, 64, 64);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0; 4],
        clear: true,
    };
    let mut paint = || {
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                &scene,
                &mut encoder,
                &target,
                viewport,
                None,
                Some(&registry),
            )
            .unwrap();
        queue.submit([encoder.finish()]);
    };
    paint();
    paint();
    assert_eq!(renderer.prepared.load(Ordering::Relaxed), 2);
    renderer.versioned.store(true, Ordering::Relaxed);
    paint();
    paint();
    assert_eq!(renderer.prepared.load(Ordering::Relaxed), 3);
    renderer.version.store(1, Ordering::Relaxed);
    paint();
    assert_eq!(renderer.prepared.load(Ordering::Relaxed), 4);
}

#[test]
fn default_gpu_view_versions_preparation_and_tracks_param_changes() {
    use crate::DefaultGpuViewRenderer;
    use nana_ui_runtime::{GpuView, GpuViewPalette};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut registry = SceneGpuRendererRegistry::new();
    registry.insert("gpu-view", Arc::new(DefaultGpuViewRenderer::new()));

    // A quad sibling makes this the real shape: a shader node inside ordinary
    // UI. batch_rebuilds is recorded from the quad/mesh upload, so a lone
    // custom node would leave the counter silent whether or not the display
    // list was rebuilt.
    let scene_with = |view: &GpuView| {
        let mut node = host_texture_child(2, 1, 0.0, 0.0, 32.0, 32.0, "0");
        node.custom_render = Some(view.custom_render());
        let mut root = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 1.0, 1.0]);
        root.children = Arc::new(vec![StableNodeId::new(2).unwrap()]);
        let mut scene = UiScene::new();
        scene.apply_delta([root, node], []);
        scene
    };
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let paint = |painter: &mut SceneWgpuPainter, scene: &UiScene| {
        let (texture, target) = test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                scene,
                &mut encoder,
                &target,
                viewport,
                None,
                Some(&registry),
            )
            .unwrap();
        let work = painter.last_gpu_work().expect("encoded gpu-view frame");
        let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
        (work, pixels)
    };

    let view = GpuView::new(0).palette(GpuViewPalette {
        background: [0.0, 0.0, 0.0, 1.0],
        accent: [1.0, 1.0, 1.0, 1.0],
    });
    let scene = scene_with(&view);
    let (cold, _) = paint(&mut painter, &scene);
    let (warm, first_pixels) = paint(&mut painter, &scene);
    assert!(
        cold.batch_rebuilds > 0,
        "the first frame must build a batch"
    );
    assert_eq!(
        warm.batch_rebuilds, 0,
        "an unchanged gpu-view node must not rebuild the whole display list"
    );

    // The version must move with `params`, or a palette change would silently
    // reuse the previous frame's uniforms.
    let recolored = view.palette(GpuViewPalette {
        background: [1.0, 0.0, 0.0, 1.0],
        accent: [1.0, 0.0, 0.0, 1.0],
    });
    let recolored_scene = scene_with(&recolored);
    let (_, recolored_pixels) = paint(&mut painter, &recolored_scene);
    assert_ne!(
        first_pixels, recolored_pixels,
        "changing gpu-view params must repaint, not reuse the prepared uniforms"
    );
}

#[test]
fn default_gpu_view_evicts_slots_for_nodes_that_left_the_scene() {
    use crate::DefaultGpuViewRenderer;
    use nana_ui_runtime::GpuView;

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let renderer = Arc::new(DefaultGpuViewRenderer::new());
    let mut registry = SceneGpuRendererRegistry::new();
    registry.insert("gpu-view", renderer.clone());
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (_texture, target) = test_copy_target(&device, format, 64, 64);

    // A scrolling list retires one PrimitiveId per frame. Slots are keyed by
    // that id, so without eviction every id that ever painted keeps a buffer
    // and a bind group alive.
    const FRAMES: u64 = 24;
    for index in 0..FRAMES {
        let id = index + 2;
        let mut node = host_texture_child(id, 1, 0.0, 0.0, 32.0, 32.0, "0");
        node.custom_render = Some(GpuView::new(0).custom_render());
        let mut root = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 1.0, 1.0]);
        root.children = Arc::new(vec![StableNodeId::new(id).unwrap()]);
        let mut scene = UiScene::new();
        scene.apply_delta([root, node], []);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                &scene,
                &mut encoder,
                &target,
                viewport,
                None,
                Some(&registry),
            )
            .unwrap();
        queue.submit([encoder.finish()]);
    }
    // The renderer keeps a few passes of grace so scrolling a node just out of
    // view and back does not rebuild it; what must not happen is growth with
    // the number of ids that ever painted.
    let live = renderer.prepared_slot_count();
    assert!(
        live <= 8,
        "retired gpu-view nodes must not keep their uniform buffers alive: {live} slots after \
         {FRAMES} distinct nodes"
    );
}

#[test]
fn adjacent_icons_batch_into_one_draw_whatever_their_glyphs() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    const SIDE: u32 = 256;
    let glyphs = [
        crate::Icons::About,
        crate::Icons::Add,
        crate::Icons::Appearance,
        crate::Icons::ArrowLeft,
        crate::Icons::ArrowRight,
        crate::Icons::ArrowUp,
        crate::Icons::Bot,
        crate::Icons::ChevronDown,
        crate::Icons::Chart,
        crate::Icons::Close,
        crate::Icons::Eye,
        crate::Icons::Folder,
    ];
    // `vary` picks each icon's glyph and size, so one builder covers a row of
    // identical icons, a toolbar of distinct glyphs, and one glyph at many
    // sizes. All three used to be one atlas texture per `(glyph, size)`.
    let icon_row = |count: u64, vary: &dyn Fn(usize) -> (nana_ui_core::Icon, f32)| {
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        for index in 0..count {
            let id = index + 2;
            children.push(StableNodeId::new(id).unwrap());
            let (glyph, size) = vary(index as usize);
            // No background: an icon node that also paints a quad would put a
            // Quad command between every pair of icons, which is the dense-list
            // shape, not the run this merge is about.
            let mut icon = extracted_div(
                id,
                &[],
                4.0 + index as f32 * 20.0,
                4.0,
                size,
                size,
                nana_ui_core::LayoutStyle::default(),
                None,
            );
            icon.parent = Some(StableNodeId::new(1).unwrap());
            let mut icon_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
                role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
                ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
            };
            icon_paint.push(
                3,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
                    nana_ui_runtime::scene_contract::WidgetIcon {
                        bounds: nana_ui_runtime::LayoutBox {
                            x: 0.0,
                            y: 0.0,
                            width: size,
                            height: size,
                        },
                        glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(glyph),
                        color: Some([1.0; 4].into()),
                        align_to_adjacent_text: true,
                    },
                ),
            );
            icon.widget_paint = Some(Arc::new(icon_paint));
            nodes.push(icon);
        }
        let mut root =
            colored_quad_node(1, 0.0, 0.0, SIDE as f32, SIDE as f32, [0.0, 0.0, 0.2, 1.0]);
        root.children = Arc::new(children);
        let mut scene = UiScene::new();
        nodes.insert(0, root);
        scene.apply_delta(nodes, []);
        scene
    };
    let viewport = ScenePaintViewport {
        logical_size: [SIDE as f32, SIDE as f32],
        physical_size: [SIDE, SIDE],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let paint = |scene: &UiScene| {
        let mut painter = SceneWgpuPainter::for_test(format);
        let (texture, view) = test_copy_target(&device, format, SIDE, SIDE);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        let work = painter.last_gpu_work().expect("encoded icon frame");
        (
            work,
            readback_rgba(&device, &queue, encoder, &texture, SIDE, SIDE),
        )
    };
    let same = |_: usize| (crate::Icons::Close, 16.0);
    let (one, _) = paint(&icon_row(1, &same));
    assert!(one.draw_calls > 0, "the single-icon scene must draw");
    for (label, vary) in [
        (
            "one glyph",
            &same as &dyn Fn(usize) -> (nana_ui_core::Icon, f32),
        ),
        ("distinct glyphs", &|index: usize| {
            (
                [
                    crate::Icons::About,
                    crate::Icons::Add,
                    crate::Icons::Appearance,
                    crate::Icons::ArrowLeft,
                    crate::Icons::ArrowRight,
                    crate::Icons::ArrowUp,
                    crate::Icons::Bot,
                    crate::Icons::ChevronDown,
                    crate::Icons::Chart,
                    crate::Icons::Close,
                    crate::Icons::Eye,
                    crate::Icons::Folder,
                ][index % 12],
                16.0,
            )
        }),
        ("one glyph at distinct sizes", &|index: usize| {
            (crate::Icons::Close, 8.0 + index as f32)
        }),
    ] {
        let (many, pixels) = paint(&icon_row(12, vary));
        assert_eq!(
            many.draw_calls, one.draw_calls,
            "12 adjacent icons ({label}) must collapse into the same single draw as one              icon: {} vs {}",
            many.draw_calls, one.draw_calls
        );
        // One draw is worthless if the shared atlas lost a glyph, so every
        // icon must still ink inside its own cell of the row.
        for index in 0..12u32 {
            let left = 4 + index * 20;
            let mut inked = false;
            for y in 4..24 {
                for x in left..left + 20 {
                    if x < SIDE && pixel(&pixels, SIDE, x, y)[0] > 100 {
                        inked = true;
                    }
                }
            }
            assert!(
                inked,
                "icon {index} ({label}) must paint inside its own slot"
            );
        }
    }
    // Sanity: the glyph list the toolbar case draws from really is distinct.
    let mut pointers: Vec<_> = glyphs.iter().map(|glyph| glyph.as_ptr()).collect();
    pointers.sort();
    pointers.dedup();
    assert_eq!(
        pointers.len(),
        glyphs.len(),
        "the toolbar glyphs must differ"
    );
}

/// `(background quad, label)` rows: the shape overlap-aware batching exists
/// for. Each label sits inside its own row, so no label ever covers a later
/// row's background and every row can join the batch the first row opened.
#[test]
fn quad_and_label_rows_keep_a_constant_draw_count() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    const SIDE: u32 = 224;
    let rows = |count: u64| {
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        let mut id = 2u64;
        for row in 0..count {
            let y = 4.0 + row as f32 * 20.0;
            let mut quad = colored_quad_node(id, 2.0, y, 200.0, 18.0, [0.15, 0.2, 0.4, 1.0]);
            quad.parent = Some(StableNodeId::new(1).unwrap());
            children.push(StableNodeId::new(id).unwrap());
            nodes.push(quad);
            id += 1;
            let mut label = extracted_div(
                id,
                &[],
                6.0,
                y + 1.0,
                190.0,
                16.0,
                nana_ui_core::LayoutStyle::default(),
                None,
            );
            label.parent = Some(StableNodeId::new(1).unwrap());
            label.style = Arc::new(ComputedStyle::with(|s| {
                s.color = Some([1.0, 0.9, 0.2, 1.0]);
                s.font_size = 11.0;
            }));
            label.text = Some(TextContent {
                value: format!("Row {row}").into(),
            });
            children.push(StableNodeId::new(id).unwrap());
            nodes.push(label);
            id += 1;
        }
        let mut root = colored_quad_node(
            1,
            0.0,
            0.0,
            SIDE as f32,
            SIDE as f32,
            [0.05, 0.06, 0.1, 1.0],
        );
        root.children = Arc::new(children);
        nodes.insert(0, root);
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        scene
    };
    let viewport = ScenePaintViewport {
        logical_size: [SIDE as f32, SIDE as f32],
        physical_size: [SIDE, SIDE],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let paint = |scene: &UiScene| {
        let mut painter = SceneWgpuPainter::for_test(format);
        let (texture, view) = test_copy_target(&device, format, SIDE, SIDE);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        let work = painter.last_gpu_work().expect("encoded row frame");
        (
            work,
            readback_rgba(&device, &queue, encoder, &texture, SIDE, SIDE),
        )
    };
    let (one, _) = paint(&rows(1));
    let (many, pixels) = paint(&rows(9));
    assert_eq!(
        many.draw_calls, one.draw_calls,
        "a (quad, label) list must not cost a draw per row: {} rows vs 1 row is {} vs {}",
        9, many.draw_calls, one.draw_calls
    );
    // Every row still paints its own background and its own label.
    let page = pixel(&pixels, SIDE, SIDE - 4, SIDE - 4);
    for row in 0..9u32 {
        let band = 4 + row * 20;
        let mut background = false;
        let mut ink = false;
        for y in band..band + 18 {
            for x in 2..202 {
                let color = pixel(&pixels, SIDE, x, y);
                background |= color != page;
                ink |= color[0] > 150 && color[1] > 130 && color[2] < 120;
            }
        }
        assert!(background, "row {row} must paint its background");
        assert!(ink, "row {row} must paint its label over that background");
    }
}

/// The other half of the contract: a quad that *does* cover earlier text must
/// stay behind it in the list, however many quad batches are open.
#[test]
fn a_quad_over_earlier_text_is_not_folded_ahead_of_it() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    const SIDE: u32 = 128;
    let mut nodes = Vec::new();
    let mut children = Vec::new();
    let mut id = 2u64;
    // Three rows of label, then a scrim over the middle one, then a fourth row.
    for row in 0..4u64 {
        let y = 4.0 + row as f32 * 28.0;
        let mut quad = colored_quad_node(id, 2.0, y, 120.0, 26.0, [0.1, 0.12, 0.3, 1.0]);
        quad.parent = Some(StableNodeId::new(1).unwrap());
        children.push(StableNodeId::new(id).unwrap());
        nodes.push(quad);
        id += 1;
        let mut label = extracted_div(
            id,
            &[],
            6.0,
            y + 4.0,
            110.0,
            20.0,
            nana_ui_core::LayoutStyle::default(),
            None,
        );
        label.parent = Some(StableNodeId::new(1).unwrap());
        label.style = Arc::new(ComputedStyle::with(|s| {
            s.color = Some([1.0, 0.95, 0.1, 1.0]);
            s.font_size = 16.0;
        }));
        label.text = Some(TextContent {
            value: "HHHH".into(),
        });
        children.push(StableNodeId::new(id).unwrap());
        nodes.push(label);
        id += 1;
        if row == 2 {
            // Opaque, and it covers the rows above it.
            let mut scrim = colored_quad_node(id, 0.0, 0.0, 128.0, 92.0, [0.8, 0.05, 0.05, 1.0]);
            scrim.parent = Some(StableNodeId::new(1).unwrap());
            children.push(StableNodeId::new(id).unwrap());
            nodes.push(scrim);
            id += 1;
        }
    }
    let mut root = colored_quad_node(1, 0.0, 0.0, SIDE as f32, SIDE as f32, [0.0, 0.0, 0.0, 1.0]);
    root.children = Arc::new(children);
    nodes.insert(0, root);
    let mut scene = UiScene::new();
    scene.apply_delta(nodes, []);
    let viewport = ScenePaintViewport {
        logical_size: [SIDE as f32, SIDE as f32],
        physical_size: [SIDE, SIDE],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut painter = SceneWgpuPainter::for_test(format);
    let (texture, view) = test_copy_target(&device, format, SIDE, SIDE);
    let mut encoder = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, SIDE, SIDE);
    let label_ink = |pixels: &[u8], top: u32, bottom: u32| {
        (top..bottom)
            .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let color = pixel(pixels, SIDE, *x, *y);
                color[0] > 150 && color[1] > 140 && color[2] < 120
            })
            .count()
    };
    assert_eq!(
        label_ink(&pixels, 0, 92),
        0,
        "the scrim comes after those labels in document order and must cover them"
    );
    assert!(
        label_ink(&pixels, 92, SIDE) > 0,
        "the row below the scrim must still paint its label"
    );
}

/// Folding a quad into an earlier batch can leave glyphs at the end of the
/// Non-overlapping quads separated by a label fold into one draw call inside
/// the single-sampled dest color pass.
#[test]
fn batch_merging_folds_non_overlapping_quads_across_text() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    const SIDE: u32 = 64;
    let mut first = colored_quad_node(2, 2.0, 2.0, 24.0, 12.0, [0.2, 0.3, 0.9, 1.0]);
    first.parent = Some(StableNodeId::new(1).unwrap());
    let mut label = extracted_div(
        3,
        &[],
        2.0,
        18.0,
        60.0,
        14.0,
        nana_ui_core::LayoutStyle::default(),
        None,
    );
    label.parent = Some(StableNodeId::new(1).unwrap());
    label.style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([1.0, 1.0, 1.0, 1.0]);
        s.font_size = 10.0;
    }));
    label.text = Some(TextContent { value: "Hi".into() });
    // Clear of the label, so it folds into the first quad's batch and the
    // merged list ends with the glyphs.
    let mut second = colored_quad_node(4, 2.0, 40.0, 24.0, 12.0, [0.9, 0.3, 0.2, 1.0]);
    second.parent = Some(StableNodeId::new(1).unwrap());
    let mut root = colored_quad_node(1, 0.0, 0.0, SIDE as f32, SIDE as f32, [0.0, 0.0, 0.0, 1.0]);
    root.children = Arc::new(vec![
        StableNodeId::new(2).unwrap(),
        StableNodeId::new(3).unwrap(),
        StableNodeId::new(4).unwrap(),
    ]);
    let mut scene = UiScene::new();
    scene.apply_delta(vec![root, first, label, second], []);
    let viewport = ScenePaintViewport {
        logical_size: [SIDE as f32, SIDE as f32],
        physical_size: [SIDE, SIDE],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut painter = SceneWgpuPainter::for_test(format);
    let target = test_target(&device, format, SIDE, SIDE);
    let mut encoder = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder(&scene, &mut encoder, &target, viewport, None, None)
        .unwrap();
    queue.submit([encoder.finish()]);
    let work = painter.last_gpu_work().expect("encoded frame");
    let counts = painter.core.last_dest_pass_counts.expect("encoded frame");
    assert_eq!(
        work.draw_calls, 3,
        "the two quads must share one draw: quads, glyphs, blit"
    );
    assert_eq!(
        counts.color, 1,
        "quads and glyphs must stay in one single-sampled dest color pass, got {counts:?}"
    );
}

/// A row of touching cells, each with its own background and a short label,
/// is one draw of quads and one of text: a label reaches as far as its line
/// does, not as far as the box that fills its cell.
#[test]
fn labels_of_touching_cells_share_one_draw() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let id = |value: u64| StableNodeId::new(value).unwrap();
    const CELLS: u64 = 6;
    let paint = |align: nana_ui_core::TextAlignSpec| {
        let mut children = Vec::new();
        let mut nodes = Vec::new();
        for index in 0..CELLS {
            let x = index as f32 * 40.0;
            let mut cell =
                colored_quad_node(2 + index * 2, x, 0.0, 40.0, 24.0, [0.2, 0.3, 0.9, 1.0]);
            cell.parent = Some(id(1));
            cell.children = Arc::new(vec![id(3 + index * 2)]);
            children.push(id(2 + index * 2));
            let mut label = extracted_div(
                3 + index * 2,
                &[],
                x,
                4.0,
                40.0,
                16.0,
                nana_ui_core::LayoutStyle {
                    text_align: align,
                    ..Default::default()
                },
                None,
            );
            label.parent = Some(id(2 + index * 2));
            label.style = Arc::new(ComputedStyle::with(|s| {
                s.color = Some([1.0, 1.0, 1.0, 1.0]);
                s.font_size = 10.0;
            }));
            label.text = Some(TextContent { value: "7".into() });
            nodes.push(cell);
            nodes.push(label);
        }
        let mut root = colored_quad_node(1, 0.0, 0.0, 240.0, 24.0, [0.0, 0.0, 0.0, 1.0]);
        root.children = Arc::new(children);
        nodes.insert(0, root);
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        let viewport = ScenePaintViewport {
            logical_size: [240.0, 24.0],
            physical_size: [240, 24],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let mut painter = SceneWgpuPainter::for_test(format);
        let target = test_target(&device, format, 240, 24);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(&scene, &mut encoder, &target, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        painter.last_gpu_work().expect("encoded frame").draw_calls
    };
    use nana_ui_core::TextAlignSpec::{Center, Start};
    for align in [Start, Center] {
        assert_eq!(paint(align), 3, "{align:?}: cells, labels, blit");
    }
}

#[test]
fn open_text_run_survives_shape_cache_eviction() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    const SIDE: u32 = 96;
    // More distinct paragraphs than the shape cache holds. The visible ones
    // open a run that names its shaped buffers; shaping the rest must not
    // evict a buffer the open run still needs.
    const LABELS: u64 = 900;
    let mut nodes = Vec::new();
    let mut children = Vec::new();
    for index in 0..LABELS {
        let id = index + 2;
        children.push(StableNodeId::new(id).unwrap());
        let mut node = extracted_div(
            id,
            &[],
            2.0,
            index as f32 * 12.0,
            90.0,
            12.0,
            nana_ui_core::LayoutStyle::default(),
            None,
        );
        node.parent = Some(StableNodeId::new(1).unwrap());
        node.style = Arc::new(ComputedStyle::with(|s| {
            s.color = Some([1.0, 1.0, 1.0, 1.0]);
            s.font_size = 10.0;
        }));
        node.text = Some(TextContent {
            value: format!("row-{index}").into(),
        });
        nodes.push(node);
    }
    let mut root = colored_quad_node(1, 0.0, 0.0, SIDE as f32, SIDE as f32, [0.0, 0.0, 0.3, 1.0]);
    root.children = Arc::new(children);
    nodes.insert(0, root);
    let mut scene = UiScene::new();
    scene.apply_delta(nodes, []);
    let viewport = ScenePaintViewport {
        logical_size: [SIDE as f32, SIDE as f32],
        physical_size: [SIDE, SIDE],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut painter = SceneWgpuPainter::for_test(format);
    let (texture, view) = test_copy_target(&device, format, SIDE, SIDE);
    let mut encoder = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, SIDE, SIDE);
    for row in 0..8u32 {
        let inked = (row * 12..row * 12 + 12)
            .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
            .any(|(x, y)| {
                let color = pixel(&pixels, SIDE, x, y);
                color[0] > 120 && color[1] > 120 && color[2] > 120
            });
        assert!(
            inked,
            "row {row} must survive the shape-cache pressure from the offscreen rows"
        );
    }
}

#[test]
fn merged_text_run_keeps_document_order_between_overlapping_labels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    const SIDE: u32 = 96;
    // Two solid blocks on the same box: they merge into one run, and the run's
    // glyph order must still be document order or the first label wins.
    let scene_of = |both: bool| {
        let under = overflowing_text_child(2, 1, 4.0, 4.0, 88.0, 88.0, [1.0, 0.0, 0.0, 1.0]);
        let over = overflowing_text_child(3, 1, 4.0, 4.0, 88.0, 88.0, [0.0, 0.0, 1.0, 1.0]);
        let mut root =
            colored_quad_node(1, 0.0, 0.0, SIDE as f32, SIDE as f32, [0.0, 0.0, 0.0, 1.0]);
        let mut nodes = vec![over];
        root.children = Arc::new(if both {
            nodes.insert(0, under);
            vec![StableNodeId::new(2).unwrap(), StableNodeId::new(3).unwrap()]
        } else {
            vec![StableNodeId::new(3).unwrap()]
        });
        nodes.insert(0, root);
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        scene
    };
    let scene = scene_of(true);

    let viewport = ScenePaintViewport {
        logical_size: [SIDE as f32, SIDE as f32],
        physical_size: [SIDE, SIDE],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let paint = |scene: &UiScene| {
        let mut painter = SceneWgpuPainter::for_test(format);
        let (texture, view) = test_copy_target(&device, format, SIDE, SIDE);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        let work = painter.last_gpu_work().expect("encoded frame");
        (
            work,
            readback_rgba(&device, &queue, encoder, &texture, SIDE, SIDE),
        )
    };
    let (lone, _) = paint(&scene_of(false));
    let (both, pixels) = paint(&scene);
    assert_eq!(
        both.draw_calls, lone.draw_calls,
        "the two labels must share one run, or this test says nothing about \
         order inside a merged run"
    );
    let covered = (0..SIDE)
        .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
        .map(|(x, y)| pixel(&pixels, SIDE, x, y))
        .filter(|color| color[0] > 40 || color[2] > 40)
        .collect::<Vec<_>>();
    assert!(
        !covered.is_empty(),
        "the overlapping blocks must paint something"
    );
    assert!(
        covered.iter().all(|color| color[2] >= color[0]),
        "the later label must stay on top inside the merged run"
    );
}

#[test]
fn text_below_the_clip_band_costs_no_draw_and_no_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    const SIDE: u32 = 64;
    // `y` places the label's content box; `None` means "no extra label".
    let scene_with = |extra: &[f32]| {
        let mut nodes = Vec::new();
        let mut children = vec![StableNodeId::new(2).unwrap()];
        let label = |id: u64, y: f32| {
            let mut node = extracted_div(
                id,
                &[],
                2.0,
                y,
                60.0,
                20.0,
                nana_ui_core::LayoutStyle::default(),
                None,
            );
            node.parent = Some(StableNodeId::new(1).unwrap());
            node.style = Arc::new(ComputedStyle::with(|s| {
                s.color = Some([1.0, 1.0, 1.0, 1.0]);
                s.font_size = 16.0;
            }));
            node.text = Some(TextContent { value: "AB".into() });
            node
        };
        nodes.push(label(2, 2.0));
        for (index, y) in extra.iter().enumerate() {
            let id = index as u64 + 3;
            children.push(StableNodeId::new(id).unwrap());
            nodes.push(label(id, *y));
        }
        let mut root = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 1.0, 1.0]);
        root.children = Arc::new(children);
        nodes.insert(0, root);
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        scene
    };
    let viewport = ScenePaintViewport {
        logical_size: [SIDE as f32, SIDE as f32],
        physical_size: [SIDE, SIDE],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let paint = |scene: &UiScene| {
        let mut painter = SceneWgpuPainter::for_test(format);
        let (texture, view) = test_copy_target(&device, format, SIDE, SIDE);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        let work = painter.last_gpu_work().expect("encoded text frame");
        let pixels = readback_rgba(&device, &queue, encoder, &texture, SIDE, SIDE);
        (work, pixels)
    };

    let (lone, lone_pixels) = paint(&scene_with(&[]));
    assert!(lone.draw_calls > 0, "the single-label scene must draw");

    // Eight labels far below the 64px viewport: the resolver drops every one
    // of their layout runs before a glyph is rasterized, so they must cost
    // neither a draw call nor a pixel.
    let (below, below_pixels) = paint(&scene_with(&[
        200.0, 220.0, 240.0, 260.0, 280.0, 300.0, 320.0, 340.0,
    ]));
    assert_eq!(
        below.draw_calls, lone.draw_calls,
        "labels entirely below the clip band must not be prepared or drawn: {} vs {}",
        below.draw_calls, lone.draw_calls
    );
    assert!(
        below_pixels == lone_pixels,
        "labels entirely below the clip band must not change any pixel"
    );

    // One label straddling the bottom edge still has a run in the band, so it
    // must reach the GPU. It shares the first label's scissor and is its
    // document-order neighbour, so it rides the same merged run rather than
    // adding a draw — the ink is what proves it was not dropped.
    let (straddling, straddling_pixels) = paint(&scene_with(&[56.0]));
    assert_eq!(
        straddling.draw_calls, lone.draw_calls,
        "a label crossing the bottom edge merges into the run before it"
    );
    let ink_in_last_rows = |pixels: &[u8]| {
        (SIDE - 6..SIDE)
            .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let color = pixel(pixels, SIDE, *x, *y);
                color[0] > 120 && color[1] > 120
            })
            .count()
    };
    assert_eq!(
        ink_in_last_rows(&lone_pixels),
        0,
        "the baseline scene must leave the bottom rows empty"
    );
    assert!(
        ink_in_last_rows(&straddling_pixels) > 0,
        "a label crossing the bottom edge must still paint ink there"
    );
}

#[test]
fn batched_gpu_view_run_paints_each_node_like_a_lone_node() {
    use crate::DefaultGpuViewRenderer;
    use nana_ui_runtime::{GpuView, GpuViewPalette};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut registry = SceneGpuRendererRegistry::new();
    registry.insert("gpu-view", Arc::new(DefaultGpuViewRenderer::new()));
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let palettes = [
        GpuViewPalette {
            background: [0.9, 0.1, 0.1, 1.0],
            accent: [0.9, 0.4, 0.4, 1.0],
        },
        GpuViewPalette {
            background: [0.1, 0.9, 0.1, 1.0],
            accent: [0.4, 0.9, 0.4, 1.0],
        },
        GpuViewPalette {
            background: [0.1, 0.1, 0.9, 1.0],
            accent: [0.4, 0.4, 0.9, 1.0],
        },
    ];
    // Same geometry either way; only how many of the three are in the scene.
    let scene_of = |which: &[usize]| {
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        for index in which {
            let id = *index as u64 + 2;
            children.push(StableNodeId::new(id).unwrap());
            let mut node =
                host_texture_child(id, 1, *index as f32 * 20.0 + 2.0, 2.0, 16.0, 16.0, "0");
            node.custom_render = Some(
                GpuView::new(0)
                    .palette(palettes[*index])
                    .seed(*index as f32 * 0.25)
                    .custom_render(),
            );
            nodes.push(node);
        }
        let mut root = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 0.0, 1.0]);
        root.children = Arc::new(children);
        nodes.insert(0, root);
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        scene
    };
    let render = |scene: &UiScene| {
        let mut painter = SceneWgpuPainter::for_test(format);
        let (texture, target) = test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                scene,
                &mut encoder,
                &target,
                viewport,
                None,
                Some(&registry),
            )
            .unwrap();
        let work = painter.last_gpu_work().expect("encoded gpu-view frame");
        (
            readback_rgba(&device, &queue, encoder, &texture, 64, 64),
            work,
        )
    };

    let (together, batched_work) = render(&scene_of(&[0, 1, 2]));
    let (_, lone_work) = render(&scene_of(&[0]));
    assert_eq!(
        batched_work.draw_calls, lone_work.draw_calls,
        "three adjacent gpu-view nodes must cost the same draws as one"
    );
    for index in 0..3 {
        let (alone, _) = render(&scene_of(&[index]));
        let x = index as u32 * 20 + 10;
        assert_eq!(
            pixel(&together, 64, x, 10),
            pixel(&alone, 64, x, 10),
            "node {index} must paint the same batched as it does alone"
        );
    }
    assert_ne!(
        pixel(&together, 64, 10, 10),
        pixel(&together, 64, 30, 10),
        "each instance must carry its own palette"
    );
}

#[test]
fn ordinary_ui_and_dedicated_passes_split_a_gpu_view_run() {
    use crate::DefaultGpuViewRenderer;
    use nana_ui_runtime::{GpuView, GpuViewMode};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut registry = SceneGpuRendererRegistry::new();
    registry.insert("gpu-view", Arc::new(DefaultGpuViewRenderer::new()));
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    // `interrupt` names the middle child: a plain gpu-view, one that paints a
    // quad of its own, or one that asked for a dedicated pass.
    let scene_of = |interrupt: &str| {
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        for index in 0..3u64 {
            let id = index + 2;
            children.push(StableNodeId::new(id).unwrap());
            let middle = index == 1;
            let mut node = if middle && interrupt == "quad" {
                colored_quad_child(
                    id,
                    1,
                    index as f32 * 20.0 + 2.0,
                    2.0,
                    16.0,
                    16.0,
                    [1.0, 1.0, 0.0, 1.0],
                )
            } else {
                let mut view = GpuView::new(0);
                if middle && interrupt == "dedicated" {
                    view = view.mode(GpuViewMode::Standalone);
                }
                let mut node =
                    host_texture_child(id, 1, index as f32 * 20.0 + 2.0, 2.0, 16.0, 16.0, "0");
                node.custom_render = Some(view.custom_render());
                node
            };
            node.parent = Some(StableNodeId::new(1).unwrap());
            nodes.push(node);
        }
        let mut root = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.0, 0.0, 0.0, 1.0]);
        root.children = Arc::new(children);
        nodes.insert(0, root);
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        scene
    };
    let draws = |scene: &UiScene| {
        let mut painter = SceneWgpuPainter::for_test(format);
        let target = test_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                scene,
                &mut encoder,
                &target,
                viewport,
                None,
                Some(&registry),
            )
            .unwrap();
        queue.submit([encoder.finish()]);
        painter.last_gpu_work().expect("encoded frame").draw_calls
    };

    let contiguous = draws(&scene_of("none"));
    let split_by_quad = draws(&scene_of("quad"));
    let split_by_dedicated = draws(&scene_of("dedicated"));
    assert!(
        split_by_quad > contiguous,
        "a quad between two gpu-view nodes must end the run: {split_by_quad} vs {contiguous}"
    );
    assert!(
        split_by_dedicated > contiguous,
        "a dedicated-pass node must end the run: {split_by_dedicated} vs {contiguous}"
    );
}

#[test]
fn resource_encoding_failure_discards_the_whole_unsubmitted_frame() {
    use crate::{SceneResourceEncodeContext, SceneResourceProducer, SceneResourceProducerRegistry};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    #[derive(Debug)]
    struct Producer {
        view: wgpu::TextureView,
        fail: Arc<AtomicBool>,
        submissions: Arc<AtomicUsize>,
    }
    impl SceneResourceProducer for Producer {
        fn encode(
            &self,
            used_by: crate::SceneResourceUse<'_>,
            mut context: SceneResourceEncodeContext<'_>,
        ) -> Result<(), String> {
            if used_by.resource().as_ref() == "second" && self.fail.load(Ordering::Relaxed) {
                return Err("production failed".into());
            }
            let _pass = nana_gpu::__framework::encoder(context.frame()).begin_render_pass(
                &wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::RED),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                },
            );
            Ok(())
        }
        fn submitted(&self, _: crate::SceneResourceUse<'_>, _: &nana_gpu::GpuSubmission) {
            self.submissions.fetch_add(1, Ordering::Relaxed);
        }
    }
    let (device, queue) = test_device();
    let (texture, view) = test_copy_target(&device, wgpu::TextureFormat::Rgba8Unorm, 64, 64);
    let fail = Arc::new(AtomicBool::new(true));
    let submissions = Arc::new(AtomicUsize::new(0));
    let producer = Arc::new(Producer {
        view,
        fail: fail.clone(),
        submissions: submissions.clone(),
    });
    let mut registry = SceneResourceProducerRegistry::new();
    registry.insert("first", producer.clone());
    registry.insert("second", producer);
    let mut first = host_texture_child(1, 99, 0.0, 0.0, 64.0, 64.0, "first");
    let mut second = host_texture_child(2, 99, 0.0, 0.0, 64.0, 64.0, "second");
    first.parent = None;
    second.parent = None;
    let mut scene = UiScene::new();
    scene.apply_delta([first, second], []);
    let gpu = crate::test_gpu::context();
    let mut frame = gpu.begin_frame("producer failure");
    assert!(registry.encode_scene(&scene, &mut frame).is_err());
    drop(frame);
    assert_eq!(submissions.load(Ordering::Relaxed), 0);
    let encoder = device.create_command_encoder(&Default::default());
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    assert!(!is_red_slot(pixel(&pixels, 64, 32, 32)));
    fail.store(false, Ordering::Relaxed);
    let mut frame = gpu.begin_frame("producer success");
    let prepared = registry.encode_scene(&scene, &mut frame).unwrap();
    assert_eq!(submissions.load(Ordering::Relaxed), 0);
    prepared.submitted(&frame.submit());
    assert_eq!(submissions.load(Ordering::Relaxed), 2);
    let encoder = device.create_command_encoder(&Default::default());
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    assert!(is_red_slot(pixel(&pixels, 64, 32, 32)));
}

#[test]
fn native_content_opening_preserves_outside_pixels_and_later_overlays_on_gpu() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut native = colored_quad_node(2, 16.0, 16.0, 32.0, 32.0, [0.0; 4]);
    native.custom_render = Some(IrSceneGpuNode::custom_pass(
        nana_ui_scene_ir::NATIVE_CONTENT_RENDERER,
        "browser",
        1,
    ));
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
            native.clone(),
            colored_quad_node(3, 24.0, 24.0, 8.0, 8.0, [0.0, 1.0, 0.0, 1.0]),
        ],
        [],
    );
    let regions = crate::native_content::native_content_regions(
        &scene,
        SceneRect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        },
    )
    .unwrap();
    assert_eq!(regions.len(), 1);
    let mut renderers = SceneGpuRendererRegistry::new();
    renderers.insert(
        nana_ui_scene_ir::NATIVE_CONTENT_RENDERER,
        Arc::new(crate::native_content::NativeContentRenderer::default()),
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0; 2],
        target_origin: [0.0; 2],
        clear_color: [0.0; 4],
        clear: true,
    };
    for attached in [false, true, false] {
        native
            .custom_render
            .as_mut()
            .unwrap()
            .as_custom_pass_mut()
            .unwrap()
            .params = Some(Arc::from([if attached { 1.0 } else { 0.0 }]));
        scene.apply_delta([native.clone()], []);
        let (texture, view) = test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        painter
            .paint_encoder(
                &scene,
                &mut encoder,
                &view,
                viewport,
                None,
                Some(&renderers),
            )
            .unwrap();
        let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
        assert_eq!(pixel(&pixels, 64, 4, 4), [255, 0, 0, 255]);
        assert_eq!(
            pixel(&pixels, 64, 20, 20),
            if attached {
                [0, 0, 0, 0]
            } else {
                [255, 0, 0, 255]
            }
        );
        assert_eq!(pixel(&pixels, 64, 28, 28), [0, 255, 0, 255]);
    }
}

#[test]
fn alternating_live_targets_keep_prepared_geometry_text_and_bindings() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (template, registry, _source, _) =
        runtime_button_over_host_texture_scene(&device, &queue, format);
    let mut painter = SceneWgpuPainter::for_test(format);
    let scenes = (0..16)
        .map(|index| {
            let mut scene = template.clone();
            scene.apply_delta(
                [colored_quad_node(
                    999,
                    0.0,
                    56.0,
                    64.0,
                    8.0,
                    [index as f32 / 15.0, 0.3, 1.0 - index as f32 / 15.0, 1.0],
                )],
                [],
            );
            let mut icon = colored_quad_node(1000, 4.0, 4.0, 16.0, 16.0, [0.0; 4]);
            let mut icon_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
                role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
                ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
            };
            icon_paint.push(
                3,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
                    nana_ui_runtime::scene_contract::WidgetIcon {
                        bounds: nana_ui_runtime::LayoutBox {
                            x: 0.0,
                            y: 0.0,
                            width: 16.0,
                            height: 16.0,
                        },
                        glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                            if index % 2 == 0 {
                                crate::Icons::Search
                            } else {
                                crate::Icons::Close
                            },
                        ),
                        color: Some([1.0; 4].into()),
                        align_to_adjacent_text: true,
                    },
                ),
            );
            icon.widget_paint = Some(Arc::new(icon_paint));
            let mut label = colored_quad_node(1001, 20.0, 2.0, 40.0, 20.0, [0.0; 4]);
            label.text = Some(TextContent {
                value: format!("T{index}").into(),
            });
            Arc::make_mut(&mut label.source_style.layout)
                .transforms
                .transform = Some(PaintTransform {
                a: 0.94,
                b: 0.34,
                c: -0.34,
                d: 0.94,
                ..PaintTransform::default()
            });
            scene.apply_delta(
                [
                    icon,
                    label,
                    frost_quad_node_with_fill(
                        1002,
                        0.0,
                        40.0,
                        64.0,
                        8.0,
                        [1.0, 1.0, 1.0, 0.2],
                        nana_ui_core::BackdropFilter {
                            blur_radius: 2.0 + index as f32 / 8.0,
                            saturate: 1.0,
                        },
                    ),
                ],
                [],
            );
            scene.apply_delta(
                [graph_canvas_stroke_node(
                    1003,
                    vec![(
                        vec![[2.0, 52.0], [10.0 + index as f32, 52.0]],
                        [1.0, 0.0, 0.0, 1.0],
                    )],
                    [0.0; 4],
                )],
                [],
            );
            scene
        })
        .collect::<Vec<_>>();
    let mut reference = Vec::new();
    for round in 0..3 {
        for (index, scene) in scenes.iter().enumerate() {
            let size = 64 + index as u32 * 4;
            let (texture, view) = test_copy_target(&device, format, size, size);
            let viewport = ScenePaintViewport {
                logical_size: [64.0; 2],
                physical_size: [size; 2],
                scale_factor: size as f32 / 64.0,
                scene_origin: [0.0; 2],
                target_origin: [0.0; 2],
                clear_color: [0.0, 0.0, 0.0, 1.0],
                clear: true,
            };
            let mut encoder = device.create_command_encoder(&Default::default());
            painter
                .paint_target_encoder(
                    RenderTargetId(index as u64),
                    scene,
                    &mut encoder,
                    &view,
                    viewport,
                    Some(&registry),
                    None,
                )
                .unwrap();
            let pixels = readback_rgba(&device, &queue, encoder, &texture, size, size);
            if round == 0 {
                reference.push(pixels);
            } else {
                assert_eq!(
                    pixels, reference[index],
                    "target {index} reused different target's GPU storage"
                );
                assert!(
                    painter.last_gpu_timings().unwrap().batch.is_zero(),
                    "target {index} rebuilt commands"
                );
                assert_eq!(
                    painter.last_gpu_work().unwrap().gpu_upload_bytes,
                    0,
                    "target {index} uploaded unchanged geometry"
                );
            }
        }
    }
    for index in 0..16 {
        painter.remove_target(RenderTargetId(index));
    }
    assert!(painter.targets.is_empty());
    assert!(
        painter
            .default_target()
            .and_then(|t| t.cache.prepared_batch.as_ref())
            .is_none(),
        "target commands must not leak into the default painter state"
    );
}

#[test]
fn text_follows_ancestor_compositor_opacity_overlay() {
    use std::time::Duration;

    use nana_ui_core::{
        Easing,
        motion::{AnimatableProperty, MotionTo, MotionValue},
    };
    use nana_ui_runtime::{AnimationId, AnimationSpec, UiWorld};

    let parent = StableNodeId::new(1).unwrap();
    let child = StableNodeId::new(2).unwrap();
    let mut world = UiWorld::new();
    let mut queue = MutationQueue::new();
    queue.create(parent, DocumentId::new(1).unwrap(), NodeKind::Document);
    queue.create(
        child,
        DocumentId::new(1).unwrap(),
        NodeKind::Element { tag: "span".into() },
    );
    queue.insert(parent, child, None);
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            parent,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue).unwrap();
    world.advance_animations(Duration::ZERO);
    let mut extracted = world.extract_nodes(&[parent, child]);
    for node in &mut extracted {
        if node.id == child {
            node.text = Some(TextContent { value: "HI".into() });
            node.style = Arc::new(ComputedStyle::with(|s| {
                s.color = Some([1.0, 1.0, 1.0, 1.0]);
                s.font_size = 28.0;
            }));
            node.layout = LayoutBox {
                x: 4.0,
                y: 8.0,
                width: 56.0,
                height: 40.0,
            };
        }
    }
    let mut scene = UiScene::new();
    scene.apply_delta(extracted, []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(200),
        Some(world.motion_descriptors()),
    );
    let layer = scene
        .compositor_layer(parent)
        .expect("parent opacity layer");
    let text = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Text { .. }))
        .expect("child text primitive");
    let draw = scene.draw_primitive(text.id).expect("text draw");
    let encode =
        scene.compositor_paint_encode(draw.node, &draw.kind, draw.transform, draw.paint_opacity);
    let group = &scene.opacity_groups(draw.node)[0];
    assert_eq!(
        encode.motion_ids,
        (0, 0),
        "grouped Text defers parent fade to its ancestor group"
    );
    assert!(
        (encode.opacity - 1.0).abs() < 1e-5 && (group.opacity - 1.0).abs() < 1e-5,
        "grouped Text and its GPU-faded group keep rest opacity 1.0"
    );
    assert_ne!(group.opacity_motion_id, 0);

    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    let mut brightest = 0u8;
    for chunk in pixels.as_chunks::<4>().0 {
        brightest = brightest.max(chunk[0]).max(chunk[1]).max(chunk[2]);
    }
    assert!(
        brightest > 20,
        "text must paint some ink under the overlay, got {brightest}"
    );
    assert!(
        brightest < 200,
        "text must follow ancestor presentation opacity {}, not logical 1.0; brightest {brightest}",
        layer.opacity
    );
}

#[path = "graph_scale_tests.rs"]
mod graph_scale_tests;

#[path = "key_badge_tests.rs"]
mod key_badge_tests;

#[path = "image_sampling_tests.rs"]
mod image_sampling_tests;

#[path = "corner_shape_tests.rs"]
mod corner_shape_tests;

#[path = "natural_size_tests.rs"]
mod natural_size_tests;

#[path = "replaced_context_tests.rs"]
mod replaced_context_tests;

#[path = "opacity_motion_tests.rs"]
mod opacity_motion_tests;

/// Issue #217: one `Painter` on one node draws a non-rectangular outline —
/// a raised step on the left, a slope down to the lower edge with its
/// concave foot rounded — a layer *beneath* its own fill that the fill
/// partly covers, and a shadow that follows the outline. Ordinary children
/// lay out and paint above all of it.
mod painted_outline {
    use super::*;
    use nana_ui_core::{CardKind, PositionSpec, RadiusTier};
    use nana_ui_runtime::{BoxPaint, Card, PaintContext, PaintPath, PaintShadow, Painter, Stack};

    pub(super) const STEP: f32 = 36.0;
    pub(super) const UNDER_TOP: f32 = 4.0;
    pub(super) const UNDER_INSET: f32 = 10.0;
    /// `tan` of the slope's lean from vertical.
    const SLOPE_LEAN: f32 = 0.84;
    const FOOT_RADIUS: f32 = 18.0;

    pub(super) struct OutlinePainter;

    impl OutlinePainter {
        pub(super) fn tab_right(width: f32) -> f32 {
            width * 0.5
        }

        pub(super) fn foot(width: f32) -> [f32; 2] {
            [Self::tab_right(width) + STEP * SLOPE_LEAN, STEP]
        }

        pub(super) fn outline(cx: &PaintContext<'_>) -> PaintPath {
            let [w, h] = cx.size();
            let outer = cx.radius(RadiusTier::Lg);
            let shoulder = cx.radius(RadiusTier::Md);
            let tab = Self::tab_right(w);
            let foot = Self::foot(w);
            let mut path = PaintPath::new();
            path.move_to(0.0, outer)
                .arc_to(0.0, 0.0, tab, 0.0, outer)
                .arc_to(tab, 0.0, foot[0], foot[1], shoulder)
                // The concave corner where the slope meets the lower edge.
                .arc_to(foot[0], foot[1], w, STEP, FOOT_RADIUS)
                .arc_to(w, STEP, w, h, outer)
                .arc_to(w, h, 0.0, h, outer)
                .arc_to(0.0, h, 0.0, 0.0, outer)
                .close();
            path
        }
    }

    impl Painter for OutlinePainter {
        fn paint(&self, cx: &mut PaintContext<'_>) {
            let [w, _] = cx.size();
            // The layer beneath first: the outline's fill covers its lower part.
            let sm = cx.radius(RadiusTier::Sm);
            cx.rounded_rect(
                LayoutBox {
                    x: w * 0.4,
                    y: UNDER_TOP,
                    width: w * 0.6 - UNDER_INSET,
                    height: STEP + 16.0,
                },
                [sm, sm, 0.0, 0.0],
                BoxPaint::fill(SemanticColorRole::Accent),
            );
            let outline = Self::outline(cx);
            cx.shadow(
                &outline,
                PaintShadow::Custom {
                    color: [0.0, 0.0, 0.0, 0.45].into(),
                    offset: [0.0, 6.0],
                    blur: 12.0,
                    spread: 0.0,
                    inset: false,
                },
            );
            cx.fill_path(&outline, SemanticColorRole::Surface);
        }

        fn paint_key(&self) -> u64 {
            0
        }
    }

    pub(super) fn scene() -> (UiScene, StableNodeId, Vec<StableNodeId>) {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let root = context
            .create_component(
                document,
                Stack::column(0.0).with_layout(|layout| {
                    layout.padding = Some(LengthSpec::Px(24.0));
                    layout.align_items = nana_ui_core::AlignSpec::Start;
                }),
            )
            .unwrap();
        let mut card = Card::new()
            .kind(CardKind::Flat)
            .padding(12.0)
            .painter(OutlinePainter);
        {
            let layout = Arc::make_mut(&mut card.style.layout);
            layout.width = Some(LengthSpec::Px(360.0));
            layout.height = Some(LengthSpec::Px(260.0));
            layout.position = PositionSpec::Relative;
        }
        let card = context.create_component(document, card).unwrap();
        let actions = context
            .create_component(
                document,
                Stack::row(4.0).with_layout(|layout| {
                    layout.position = PositionSpec::Absolute;
                    layout.offset_top = Some(LengthSpec::Px(UNDER_TOP + 4.0));
                    layout.offset_right = Some(LengthSpec::Px(UNDER_INSET + 4.0));
                }),
            )
            .unwrap();
        let first = context
            .create_component(document, RuntimeButton::new("A").kind(ButtonKind::Selected))
            .unwrap();
        let second = context
            .create_component(document, RuntimeButton::new("B").kind(ButtonKind::Selected))
            .unwrap();
        context.append_child(root, card).unwrap();
        context.append_child(card, actions).unwrap();
        context.append_child(actions, first).unwrap();
        context.append_child(actions, second).unwrap();
        let ids = [
            root.stable_id(),
            card.stable_id(),
            actions.stable_id(),
            first.stable_id(),
            second.stable_id(),
        ];
        context.resolve_styles(&ids).unwrap();
        context
            .shape_text(&ids, &mut crate::NanaTextShaper::default())
            .unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(420.0, 330.0))
            .unwrap();
        let mut scene = UiScene::new();
        scene.apply_delta(context.world().extract_document(document), []);
        (
            scene,
            card.stable_id(),
            vec![first.stable_id(), second.stable_id()],
        )
    }
}

fn distance(a: [u8; 4], b: [u8; 4]) -> u32 {
    (0..3).map(|i| a[i].abs_diff(b[i]) as u32).max().unwrap()
}

#[test]
fn one_painter_draws_an_outline_a_layer_beneath_it_and_its_shadow() {
    use painted_outline::*;
    let (scene, card, buttons) = scene();
    let card_bounds = scene.node_bounds(card).unwrap();
    assert_eq!((card_bounds.x, card_bounds.y), (24.0, 24.0));
    // One node paints the whole silhouette; the actions are its children and
    // paint above everything the painter put behind them.
    let order: Vec<_> = scene
        .primitives()
        .map(|p| (p.node, p.kind.clone()))
        .collect();
    let last_card = order.iter().rposition(|(node, _)| *node == card).unwrap();
    let first_button = order
        .iter()
        .position(|(node, _)| buttons.contains(node))
        .unwrap();
    assert!(
        last_card < first_button,
        "the node's own paint precedes its children"
    );
    assert_eq!(
        order
            .iter()
            .filter(|(node, kind)| *node == card && matches!(kind, ScenePrimitiveKind::Path { .. }))
            .count(),
        2,
        "shadow and fill are path meshes; the layer beneath is a quad"
    );

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let (width, height) = (420u32, 330u32);
    let viewport = ScenePaintViewport {
        logical_size: [width as f32, height as f32],
        physical_size: [width, height],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.9, 0.9, 0.9, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, width, height);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui painted outline"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, width, height);
    if let Ok(path) = std::env::var("NANA_UI_PAINTED_OUTLINE_RGBA") {
        std::fs::write(path, &pixels).unwrap();
    }
    let at = |x: f32, y: f32| pixel(&pixels, width, (24.0 + x) as u32, (24.0 + y) as u32);
    let background = pixel(&pixels, width, width - 2, 2);
    let surface = at(180.0, 160.0);
    // Above the action buttons, right of the slope.
    let accent = at(200.0, 10.0);
    assert!(
        distance(surface, background) > 30,
        "{surface:?} vs {background:?}"
    );
    assert!(distance(accent, surface) > 30, "{accent:?} vs {surface:?}");

    assert!(
        distance(at(30.0, 12.0), surface) <= 2,
        "the raised step is filled"
    );
    assert!(
        distance(at(340.0, STEP + 8.0), surface) <= 2,
        "the layer beneath runs on under the fill and the fill covers it"
    );
    let cut_out = at(360.0 - UNDER_INSET / 2.0, 20.0);
    assert!(
        distance(cut_out, surface) > 30 && distance(cut_out, accent) > 30,
        "right of the layer the cut-out is empty, got {cut_out:?}"
    );
    let above_layer = at(260.0, 1.0);
    assert!(
        distance(above_layer, surface) > 30 && distance(above_layer, accent) > 30,
        "above the layer the cut-out is empty, got {above_layer:?}"
    );
    let below = at(180.0, 260.0 + 7.0);
    assert!(
        below[0] + 20 < background[0],
        "the shadow falls under the bottom edge: {below:?} vs {background:?}"
    );
    assert!(
        distance(at(180.0, 260.0 + 40.0), background) <= 2,
        "and fades out"
    );
}

/// Paint one node carrying `painter` at the origin of a `w × h` viewport and
/// read the frame back.
fn paint_one_painter(painter: impl nana_ui_runtime::Painter, w: u32, h: u32) -> Vec<u8> {
    paint_one_painter_with(painter, w, h, |_| {})
}

fn paint_one_painter_with(
    painter: impl nana_ui_runtime::Painter,
    w: u32,
    h: u32,
    configure: impl FnOnce(&mut SceneWgpuPainter),
) -> Vec<u8> {
    paint_one_painter_onto(
        painter,
        w,
        h,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 1.0],
        configure,
    )
}

fn paint_one_painter_onto(
    painter: impl nana_ui_runtime::Painter,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    clear_color: [f32; 4],
    configure: impl FnOnce(&mut SceneWgpuPainter),
) -> Vec<u8> {
    paint_painter_node(
        painter,
        [w as f32, h as f32],
        w,
        h,
        format,
        clear_color,
        configure,
        |_| {},
    )
}

fn paint_one_painter_with_options(
    painter: impl nana_ui_runtime::Painter,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    clear_color: [f32; 4],
    options: super::ScenePaintOptions,
) -> Vec<u8> {
    paint_painter_node_with_options(
        painter,
        [w as f32, h as f32],
        w,
        h,
        format,
        clear_color,
        |_| {},
        options,
        |_| {},
    )
}

/// Paint one `node_size` node carrying `painter`, styled by `style`, at the
/// origin of a `w × h` viewport cleared to black, and read the frame back.
fn paint_styled_painter(
    painter: impl nana_ui_runtime::Painter,
    node_size: [f32; 2],
    w: u32,
    h: u32,
    style: impl FnOnce(&mut nana_ui_core::LayoutStyle),
) -> Vec<u8> {
    paint_painter_node(
        painter,
        node_size,
        w,
        h,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 1.0],
        |_| {},
        style,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Every knob the painter tests turn"
)]
fn paint_painter_node(
    painter: impl nana_ui_runtime::Painter,
    node_size: [f32; 2],
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    clear_color: [f32; 4],
    configure: impl FnOnce(&mut SceneWgpuPainter),
    style: impl FnOnce(&mut nana_ui_core::LayoutStyle),
) -> Vec<u8> {
    paint_painter_node_with_options(
        painter,
        node_size,
        w,
        h,
        format,
        clear_color,
        configure,
        super::ScenePaintOptions::default(),
        style,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Every knob the painter tests turn"
)]
fn paint_painter_node_with_options(
    painter: impl nana_ui_runtime::Painter,
    node_size: [f32; 2],
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    clear_color: [f32; 4],
    configure: impl FnOnce(&mut SceneWgpuPainter),
    options: super::ScenePaintOptions,
    style: impl FnOnce(&mut nana_ui_core::LayoutStyle),
) -> Vec<u8> {
    use nana_ui_runtime::Stack;
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let node = context
        .create_component(
            document,
            Stack::column(0.0)
                .with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(node_size[0]));
                    layout.height = Some(LengthSpec::Px(node_size[1]));
                    style(layout);
                })
                .painter(painter),
        )
        .unwrap();
    let ids = [node.stable_id()];
    context.resolve_styles(&ids).unwrap();
    context
        .layout_document(
            document,
            nana_ui_runtime::LayoutViewport::new(w as f32, h as f32),
        )
        .unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(context.world().extract_document(document), []);
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(format);
    configure(&mut painter);
    let viewport = ScenePaintViewport {
        logical_size: [w as f32, h as f32],
        physical_size: [w, h],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color,
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, w, h);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui one painter"),
    });
    painter
        .paint_encoder_with_options(&scene, &mut encoder, &view, viewport, options, None, None)
        .unwrap();
    readback_rgba(&device, &queue, encoder, &texture, w, h)
}

/// A painter defined by a closure, for tests.
struct PaintFn<F>(F);

impl<F: Fn(&mut nana_ui_runtime::PaintContext<'_>) + Send + Sync + 'static> nana_ui_runtime::Painter
    for PaintFn<F>
{
    fn paint(&self, cx: &mut nana_ui_runtime::PaintContext<'_>) {
        (self.0)(cx);
    }

    fn paint_key(&self) -> u64 {
        0
    }
}

fn full_rect(w: f32, h: f32) -> nana_ui_runtime::PaintPath {
    let mut path = nana_ui_runtime::PaintPath::new();
    path.rect(LayoutBox {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
    });
    path
}

#[test]
fn a_linear_gradient_runs_between_its_stops_on_the_gpu() {
    use nana_ui_runtime::Gradient;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(
                &full_rect(100.0, 20.0),
                Gradient::linear([10.0, 0.0], [90.0, 0.0])
                    .stop(0.0, [1.0, 0.0, 0.0, 1.0])
                    .stop(1.0, [0.0, 0.0, 1.0, 1.0]),
            );
        }),
        100,
        20,
    );
    let at = |x| pixel(&pixels, 100, x, 10);
    assert!(is_red_slot(at(3)), "padded before the start: {:?}", at(3));
    assert!(is_blue_slot(at(96)), "padded past the end: {:?}", at(96));
    let (a, b, c) = (at(30), at(50), at(70));
    assert!(a[0] > b[0] && b[0] > c[0], "red falls: {a:?} {b:?} {c:?}");
    assert!(a[2] < b[2] && b[2] < c[2], "blue rises: {a:?} {b:?} {c:?}");
}

#[test]
fn a_radial_gradient_is_evaluated_per_pixel_under_a_rotation() {
    use nana_ui_runtime::Gradient;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.translate(40.0, 40.0);
            cx.rotate(0.7);
            let mut square = nana_ui_runtime::PaintPath::new();
            square.rect(LayoutBox {
                x: -30.0,
                y: -30.0,
                width: 60.0,
                height: 60.0,
            });
            cx.fill_path(
                &square,
                Gradient::radial([0.0, 0.0], 30.0)
                    .stop(0.0, [1.0, 0.0, 0.0, 1.0])
                    .stop(1.0, [0.0, 0.0, 1.0, 1.0]),
            );
        }),
        80,
        80,
    );
    let at = |x, y| pixel(&pixels, 80, x, y);
    assert!(is_red_slot(at(40, 40)), "centre: {:?}", at(40, 40));
    // The rotated square's corners reach past the radius.
    let far = at(40, 40 + 38);
    assert!(is_blue_slot(far), "past the radius: {far:?}");
    // Equal distances from the centre in different directions agree: the
    // gradient is circular, not interpolated across triangles.
    // Pixel centres (55.5, 40.5) and (40.5, 55.5) are both 15.51 from (40, 40).
    let (east, south) = (at(40 + 15, 40), at(40, 40 + 15));
    assert!(distance(east, south) <= 2, "{east:?} vs {south:?}");
}

#[test]
fn a_dashed_stroke_paints_its_dashes_and_skips_its_gaps() {
    use nana_ui_runtime::StrokeStyle;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            let mut line = nana_ui_runtime::PaintPath::new();
            line.move_to(0.0, 10.0).line_to(100.0, 10.0);
            cx.stroke_path(
                &line,
                StrokeStyle::new(6.0).dash(vec![10.0, 10.0], 0.0),
                [0.0, 1.0, 0.0, 1.0],
            );
        }),
        100,
        20,
    );
    let at = |x| pixel(&pixels, 100, x, 10);
    for x in [5, 25, 45, 65, 85] {
        assert!(is_green_slot(at(x)), "dash at {x}: {:?}", at(x));
    }
    for x in [15, 35, 55, 75, 95] {
        assert_eq!(at(x)[1], 0, "gap at {x}: {:?}", at(x));
    }
}

#[test]
fn a_rotated_path_and_an_image_land_where_the_local_transform_puts_them() {
    let url = green_image_url();
    let pixels = paint_one_painter(
        PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.save();
            cx.translate(30.0, 30.0);
            cx.rotate(std::f32::consts::FRAC_PI_4);
            let mut square = nana_ui_runtime::PaintPath::new();
            square.rect(LayoutBox {
                x: -10.0,
                y: -10.0,
                width: 20.0,
                height: 20.0,
            });
            cx.fill_path(&square, [1.0, 0.0, 0.0, 1.0]);
            cx.restore();
            cx.translate(60.0, 20.0);
            cx.image(
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 20.0,
                    height: 20.0,
                },
                url.clone(),
                nana_ui_runtime::ImageFit::Fill,
                0.0,
            );
        }),
        100,
        60,
    );
    let at = |x, y| pixel(&pixels, 100, x, y);
    // A square turned 45° is a diamond: its tip is past the unturned edge,
    // its bounding box's corner is empty.
    assert!(
        is_red_slot(at(30, 30 + 12)),
        "diamond tip: {:?}",
        at(30, 42)
    );
    assert_eq!(at(30 + 9, 30 + 9)[0], 0, "diamond corner: {:?}", at(39, 39));
    assert!(is_green_slot(at(70, 30)), "image moved: {:?}", at(70, 30));
    assert_eq!(at(10, 30)[1], 0, "nothing at the untranslated spot");
}

#[test]
fn a_conic_gradient_sweeps_clockwise_from_its_start_angle() {
    use nana_ui_runtime::Gradient;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(
                &full_rect(60.0, 60.0),
                Gradient::conic([30.0, 30.0], 0.0)
                    .stop(0.0, [1.0, 0.0, 0.0, 1.0])
                    .stop(1.0, [0.0, 0.0, 1.0, 1.0]),
            );
        }),
        60,
        60,
    );
    let at = |x, y| pixel(&pixels, 60, x, y);
    // Just clockwise of +x (y down) the sweep has barely started; just
    // counter-clockwise of it, it has nearly finished.
    assert!(is_red_slot(at(55, 32)), "{:?}", at(55, 32));
    assert!(is_blue_slot(at(55, 27)), "{:?}", at(55, 27));
}

/// An 8 by 8 opaque green image, as a format every build decodes.
fn green_image_url() -> String {
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 255, 0, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("encode green png");
    use base64::Engine as _;
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn rect_path(x: f32, y: f32, width: f32, height: f32) -> nana_ui_runtime::PaintPath {
    let mut path = nana_ui_runtime::PaintPath::new();
    path.rect(LayoutBox {
        x,
        y,
        width,
        height,
    });
    path
}

#[test]
fn a_layer_composites_its_overlapping_contents_once() {
    use nana_ui_runtime::BlendMode;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.push_layer(0.5, BlendMode::Normal);
            cx.fill_path(&rect_path(0.0, 0.0, 60.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
            cx.fill_path(&rect_path(30.0, 0.0, 60.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
            cx.pop_layer();
            // Per-op opacity, by contrast, stacks where ops overlap.
            cx.set_opacity(0.5);
            cx.fill_path(&rect_path(0.0, 20.0, 60.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
            cx.fill_path(&rect_path(30.0, 20.0, 60.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
        }),
        90,
        40,
    );
    let at = |x, y| pixel(&pixels, 90, x, y);
    assert!(
        distance(at(10, 10), at(45, 10)) <= 2,
        "{:?} {:?}",
        at(10, 10),
        at(45, 10)
    );
    assert!(
        at(10, 10)[0] > 60 && at(10, 10)[0] < 200,
        "half red: {:?}",
        at(10, 10)
    );
    assert!(
        at(45, 30)[0] > at(10, 30)[0] + 20,
        "{:?} {:?}",
        at(45, 30),
        at(10, 30)
    );
}

#[test]
fn a_multiply_blend_darkens_what_is_under_it() {
    use nana_ui_runtime::BlendMode;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(&rect_path(0.0, 0.0, 60.0, 20.0), [1.0, 1.0, 0.0, 1.0]);
            cx.set_blend(BlendMode::Multiply);
            cx.fill_path(&rect_path(30.0, 0.0, 30.0, 20.0), [1.0, 0.0, 1.0, 1.0]);
        }),
        60,
        20,
    );
    let yellow = pixel(&pixels, 60, 10, 10);
    let multiplied = pixel(&pixels, 60, 45, 10);
    assert!(yellow[0] > 200 && yellow[1] > 200, "{yellow:?}");
    // Yellow × magenta = red.
    assert!(is_red_slot(multiplied), "{multiplied:?}");
}

/// The first pixel of a 2×1 transparent sRGB target holding `color`,
/// stored with `encoding`.
fn stored_pixel(color: [f32; 4], encoding: super::AlphaEncoding) -> [u8; 4] {
    let pixels = paint_one_painter_with_options(
        PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(&full_rect(2.0, 1.0), color);
        }),
        2,
        1,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        [0.0; 4],
        super::ScenePaintOptions {
            alpha: encoding,
            ..Default::default()
        },
    );
    [pixels[0], pixels[1], pixels[2], pixels[3]]
}

#[test]
fn gamma_encoding_stores_what_a_window_compositor_blends() {
    use super::AlphaEncoding::{Gamma, Linear};
    let quarter_white = [1.0, 1.0, 1.0, 0.25];
    // enc(0.25) = 137: what a compositor would show as a far brighter veil.
    assert_eq!(stored_pixel(quarter_white, Linear), [137, 137, 137, 64]);
    assert_eq!(stored_pixel(quarter_white, Gamma), [64, 64, 64, 64]);
    let gray = [0.5, 0.5, 0.5, 1.0];
    assert_eq!(stored_pixel(gray, Linear), stored_pixel(gray, Gamma));
}

#[test]
fn presentation_profiles_keep_sdr_direct_and_wide_working_targets_distinct() {
    let sdr = super::ScenePresentationProfile::sdr(nana_gpu::GpuTextureFormat::RGBA8_UNORM_SRGB);
    assert_eq!(
        sdr.working_format(),
        nana_gpu::GpuTextureFormat::RGBA8_UNORM_SRGB
    );
    assert!(!sdr.requires_float_working_target());

    let p3 = super::ScenePresentationProfile::new(
        nana_gpu::GpuTextureFormat::RGBA8_UNORM,
        super::ScenePresentationColorSpace::DisplayP3,
    );
    assert_eq!(
        p3.working_format(),
        nana_gpu::GpuTextureFormat::RGBA16_FLOAT
    );
    assert!(p3.requires_float_working_target());

    let hdr_fallback = sdr.with_force_float_working();
    assert_eq!(
        hdr_fallback.working_format(),
        nana_gpu::GpuTextureFormat::RGBA16_FLOAT
    );
    assert!(hdr_fallback.force_float_working);
}

/// Black text on a white ground, optionally inside a painter layer, painted
/// with subpixel text set to `order`.
fn paint_subpixel_text(order: Option<super::SubpixelOrder>, layered: bool) -> Vec<u8> {
    use nana_ui_runtime::PaintText;
    paint_one_painter_with_options(
        PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(&full_rect(160.0, 40.0), [1.0, 1.0, 1.0, 1.0]);
            if layered {
                cx.push_layer(1.0, nana_ui_runtime::BlendMode::Normal);
            }
            cx.text(
                LayoutBox {
                    x: 4.0,
                    y: 4.0,
                    width: 152.0,
                    height: 32.0,
                },
                PaintText::new("Minimum wHo")
                    .size(15.0)
                    .paint([0.0, 0.0, 0.0, 1.0]),
            );
            if layered {
                cx.pop_layer();
            }
        }),
        160,
        40,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 1.0],
        super::ScenePaintOptions {
            text_aa: order,
            ..Default::default()
        },
    )
}

/// The widest spread between one pixel's color channels.
fn channel_spread(pixels: &[u8]) -> u8 {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]))
        .max()
        .unwrap_or(0)
}

fn device_blends_two_sources() -> bool {
    test_device()
        .0
        .features()
        .contains(wgpu::Features::DUAL_SOURCE_BLENDING)
}

#[test]
fn grayscale_text_paints_equal_channels() {
    let pixels = paint_subpixel_text(None, false);
    assert!(
        pixels.as_chunks::<4>().0.iter().any(|p| p[0] < 128),
        "text was drawn"
    );
    assert!(channel_spread(&pixels) <= 1, "{}", channel_spread(&pixels));
}

#[test]
fn subpixel_text_gives_each_channel_its_own_coverage() {
    if !device_blends_two_sources() {
        return;
    }
    let pixels = paint_subpixel_text(Some(super::SubpixelOrder::Rgb), false);
    assert!(
        pixels.as_chunks::<4>().0.iter().any(|p| p[0] < 128),
        "text was drawn"
    );
    assert!(
        channel_spread(&pixels) > 32,
        "stem edges fringe per subpixel: {}",
        channel_spread(&pixels)
    );
}

#[test]
fn a_bgr_panel_gets_the_rgb_coverage_mirrored() {
    if !device_blends_two_sources() {
        return;
    }
    let rgb = paint_subpixel_text(Some(super::SubpixelOrder::Rgb), false);
    let bgr = paint_subpixel_text(Some(super::SubpixelOrder::Bgr), false);
    for (a, b) in rgb
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bgr.as_chunks::<4>().0.iter())
    {
        assert!(
            a[0].abs_diff(b[2]) <= 1 && a[2].abs_diff(b[0]) <= 1 && a[1].abs_diff(b[1]) <= 1,
            "{a:?} vs {b:?}"
        );
    }
}

#[test]
fn subpixel_text_inside_an_offscreen_group_stays_grayscale() {
    if !device_blends_two_sources() {
        return;
    }
    let pixels = paint_subpixel_text(Some(super::SubpixelOrder::Rgb), true);
    assert!(
        pixels.as_chunks::<4>().0.iter().any(|p| p[0] < 128),
        "text was drawn"
    );
    assert!(channel_spread(&pixels) <= 1, "{}", channel_spread(&pixels));
}

#[test]
fn a_gradient_colours_text_across_its_glyphs() {
    use nana_ui_runtime::{Gradient, PaintText};
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.text(
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 60.0,
                },
                PaintText::new("MMMMMM").size(40.0).paint(
                    Gradient::linear([0.0, 0.0], [200.0, 0.0])
                        .stop(0.0, [1.0, 0.0, 0.0, 1.0])
                        .stop(1.0, [0.0, 0.0, 1.0, 1.0]),
                ),
            );
        }),
        200,
        60,
    );
    // The brightest ink in the left and right thirds.
    let ink = |range: std::ops::Range<u32>| {
        let mut best = [0u8; 4];
        for x in range {
            for y in 0..60 {
                let p = pixel(&pixels, 200, x, y);
                if u32::from(p[0]) + u32::from(p[2]) > u32::from(best[0]) + u32::from(best[2]) {
                    best = p;
                }
            }
        }
        best
    };
    let (left, right) = (ink(0..60), ink(140..200));
    assert!(left[0] > left[2] + 40, "red on the left: {left:?}");
    assert!(right[2] > right[0] + 40, "blue on the right: {right:?}");
}

fn paint_shaped_painter(painter: impl nana_ui_runtime::Painter, w: u32, h: u32) -> Vec<u8> {
    use nana_ui_runtime::Stack;
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let node = context
        .create_component(
            document,
            Stack::column(0.0)
                .with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(w as f32));
                    layout.height = Some(LengthSpec::Px(h as f32));
                })
                .painter(painter),
        )
        .unwrap();
    let ids = [node.stable_id()];
    context.resolve_styles(&ids).unwrap();
    context
        .shape_text(&ids, &mut crate::NanaTextShaper::default())
        .unwrap();
    context
        .layout_document(
            document,
            nana_ui_runtime::LayoutViewport::new(w as f32, h as f32),
        )
        .unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(context.world().extract_document(document), []);
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let viewport = ScenePaintViewport {
        logical_size: [w as f32, h as f32],
        physical_size: [w, h],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, w, h);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui shaped painter"),
    });
    painter
        .paint_encoder_with_options(
            &scene,
            &mut encoder,
            &view,
            viewport,
            super::ScenePaintOptions::default(),
            None,
            None,
        )
        .unwrap();
    readback_rgba(&device, &queue, encoder, &texture, w, h)
}

#[test]
fn paint_text_decorations_overline_and_styles_render_pixels() {
    use nana_ui_core::TextDecorationStyle;
    use nana_ui_runtime::{PaintText, PaintTextDecoration};

    let render_style = |style: TextDecorationStyle| {
        paint_one_painter(
            PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
                cx.text(
                    LayoutBox {
                        x: 8.0,
                        y: 12.0,
                        width: 184.0,
                        height: 64.0,
                    },
                    PaintText::new("MMMM")
                        .size(32.0)
                        .paint([0.05, 0.05, 0.05, 1.0])
                        .decoration(
                            PaintTextDecoration::underline()
                                .with_overline(true)
                                .with_line_through(true)
                                .style(style)
                                .color([1.0, 1.0, 0.0, 1.0])
                                .thickness(3.0),
                        ),
                );
            }),
            200,
            88,
        )
    };

    let solid = render_style(TextDecorationStyle::Solid);
    let double = render_style(TextDecorationStyle::Double);
    let dashed = render_style(TextDecorationStyle::Dashed);
    let dotted = render_style(TextDecorationStyle::Dotted);
    let wavy = render_style(TextDecorationStyle::Wavy);

    let yellow_rows: Vec<u32> = (0..88)
        .filter(|&y| {
            (0..200).any(|x| {
                let p = pixel(&solid, 200, x, y);
                p[0] > 180 && p[1] > 180 && p[2] < 40
            })
        })
        .collect();
    assert!(
        yellow_rows.len() >= 3 && yellow_rows.last().unwrap() - yellow_rows[0] >= 16,
        "expected overline, line-through, and underline rows: {yellow_rows:?}"
    );
    assert_ne!(solid, double);
    assert_ne!(solid, dashed);
    assert_ne!(solid, dotted);
    assert_ne!(solid, wavy);
    assert_ne!(dashed, dotted);
    assert_ne!(dashed, wavy);
}

#[test]
fn paint_text_stroke_and_multi_layer_shadows_render_pixels() {
    use nana_ui_runtime::{
        Gradient, PaintText, PaintTextDecoration, PaintTextShadow, PaintTextStroke,
    };

    // Multi-layer shadows + stroke around dark fill.
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.text(
                LayoutBox {
                    x: 16.0,
                    y: 12.0,
                    width: 140.0,
                    height: 80.0,
                },
                PaintText::new("M")
                    .size(48.0)
                    .paint([0.05, 0.05, 0.05, 1.0])
                    .stroke(PaintTextStroke::new(4.0, [0.0, 1.0, 0.0, 1.0]))
                    .shadow(PaintTextShadow::new([14.0, 0.0], 0.0, [1.0, 0.0, 0.0, 1.0]))
                    .shadow(PaintTextShadow::new([0.0, 14.0], 0.0, [0.0, 0.0, 1.0, 1.0])),
            );
        }),
        160,
        100,
    );
    let mut has_stroke_green = false;
    let mut has_shadow_red = false;
    let mut has_shadow_blue = false;
    for y in 0..100 {
        for x in 0..160 {
            let p = pixel(&pixels, 160, x, y);
            if p[1] > 150 && p[0] < 80 && p[2] < 80 {
                has_stroke_green = true;
            }
            if p[0] > 150 && p[1] < 80 && p[2] < 80 {
                has_shadow_red = true;
            }
            if p[2] > 150 && p[0] < 80 && p[1] < 80 {
                has_shadow_blue = true;
            }
        }
    }
    assert!(has_stroke_green, "expected green stroke outline pixels");
    assert!(has_shadow_red, "expected red first shadow layer pixels");
    assert!(has_shadow_blue, "expected blue second shadow layer pixels");

    // Gradient fill + solid stroke + explicit-color underline stay separated cleanly.
    let layered = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.text(
                LayoutBox {
                    x: 10.0,
                    y: 10.0,
                    width: 180.0,
                    height: 70.0,
                },
                PaintText::new("MMMM")
                    .size(36.0)
                    .paint(
                        Gradient::linear([10.0, 0.0], [190.0, 0.0])
                            .stop(0.0, [1.0, 0.0, 0.0, 1.0])
                            .stop(1.0, [0.0, 0.0, 1.0, 1.0]),
                    )
                    .stroke(
                        PaintTextStroke::new(2.0, [0.0, 1.0, 0.0, 1.0])
                            .placement(nana_ui_core::TextStrokePlacement::Over),
                    )
                    .decoration(
                        PaintTextDecoration::underline()
                            .color([0.0, 1.0, 1.0, 1.0])
                            .thickness(2.0),
                    ),
            );
        }),
        200,
        90,
    );
    let mut has_cyan_underline = false;
    let mut has_green_stroke = false;
    for y in 0..90 {
        for x in 0..200 {
            let p = pixel(&layered, 200, x, y);
            if p[1] > 180 && p[2] > 180 && p[0] < 60 {
                has_cyan_underline = true;
            }
            if p[1] > 150 && p[0] < 80 && p[2] < 80 {
                has_green_stroke = true;
            }
        }
    }
    assert!(has_cyan_underline, "expected explicit cyan underline");
    assert!(has_green_stroke, "expected solid green over-stroke");
}

#[test]
fn text_path_and_boolean_op_shapes_render_filled_pixels() {
    use nana_ui_runtime::{PaintPath, PaintText, StrokeStyle};

    let spec = PaintText::new("HI").size(64.0).letter_spacing(4.0);
    let captured = std::sync::Arc::new(std::sync::Mutex::new(None::<(PaintPath, PaintPath)>));
    let captured_out = std::sync::Arc::clone(&captured);

    let pixels = paint_shaped_painter(
        PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
            // Left half: direct filled glyph outlines from cx.text_path.
            let left_outline = cx.text_path(&spec, [12.0, 12.0], None);
            assert!(!left_outline.is_empty());
            cx.fill_path(&left_outline, [1.0, 0.0, 0.0, 1.0]);

            // Right half: boolean difference (plate - text_path) punched out and filled green.
            let right_outline = cx.text_path(&spec, [120.0, 12.0], None);
            let bounds = right_outline.bounds().unwrap();
            let mut plate = PaintPath::new();
            plate.rect(LayoutBox {
                x: bounds.x - 10.0,
                y: bounds.y - 10.0,
                width: bounds.width + 20.0,
                height: bounds.height + 20.0,
            });
            let punched = plate.difference(&right_outline);
            cx.fill_path(&punched, [0.0, 1.0, 0.0, 1.0]);
            *captured_out.lock().unwrap() = Some((left_outline, right_outline));
        }),
        240,
        100,
    );

    let (left_outline, right_outline) = captured.lock().unwrap().take().unwrap();
    let find_deep_interior = |path: &PaintPath| {
        let b = path.bounds().unwrap();
        let x0 = b.x.floor().max(1.0) as u32;
        let x1 = (b.x + b.width).ceil().min(238.0) as u32;
        let y0 = b.y.floor().max(1.0) as u32;
        let y1 = (b.y + b.height).ceil().min(98.0) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                if path.contains(p) && !path.stroke_contains(p, &StrokeStyle::new(2.0)) {
                    return Some((x, y));
                }
            }
        }
        None
    };

    let (lx, ly) = find_deep_interior(&left_outline).expect("interior pixel in left text_path");
    let left_px = pixel(&pixels, 240, lx, ly);
    assert!(
        left_px[0] > 200 && left_px[1] < 30 && left_px[2] < 30,
        "expected red filled text_path pixel at ({lx}, {ly}): {left_px:?}"
    );
    let corner_px = pixel(&pixels, 240, 2, 2);
    assert_eq!(corner_px[0], 0, "outside text_path should stay clear");

    let (rx, ry) = find_deep_interior(&right_outline).expect("interior pixel in punched text_path");
    let hole_px = pixel(&pixels, 240, rx, ry);
    assert!(
        hole_px[1] < 30,
        "punched text_path cutout should remain clear at ({rx}, {ry}): {hole_px:?}"
    );
    let rb = right_outline.bounds().unwrap();
    let plate_x = (rb.x - 5.0).round().max(0.0) as u32;
    let plate_y = (rb.y - 5.0).round().max(0.0) as u32;
    let plate_px = pixel(&pixels, 240, plate_x, plate_y);
    assert!(
        plate_px[1] > 200 && plate_px[0] < 30,
        "expected green punched plate pixel at ({plate_x}, {plate_y}): {plate_px:?}"
    );
}

#[test]
fn a_curved_clip_cuts_an_image_along_its_curve_and_an_image_can_fill_a_path() {
    let url = green_image_url();
    let pixels = paint_one_painter(
        PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
            let mut disc = nana_ui_runtime::PaintPath::new();
            disc.ellipse(LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 60.0,
                height: 60.0,
            });
            cx.push_clip(&disc);
            cx.image(
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 60.0,
                    height: 60.0,
                },
                url.clone(),
                nana_ui_runtime::ImageFit::Fill,
                0.0,
            );
            cx.pop_clip();
            let mut triangle = nana_ui_runtime::PaintPath::new();
            triangle
                .move_to(70.0, 60.0)
                .line_to(100.0, 0.0)
                .line_to(130.0, 60.0)
                .close();
            cx.fill_path_with_image(
                &triangle,
                LayoutBox {
                    x: 70.0,
                    y: 0.0,
                    width: 60.0,
                    height: 60.0,
                },
                url.clone(),
                nana_ui_runtime::ImageFit::Fill,
            );
        }),
        130,
        60,
    );
    let at = |x, y| pixel(&pixels, 130, x, y);
    assert!(is_green_slot(at(30, 30)), "disc centre: {:?}", at(30, 30));
    assert_eq!(at(3, 3)[1], 0, "outside the disc: {:?}", at(3, 3));
    // Inside the bounding box, 0.4px outside the circle: at most its edge's
    // ramp, where the bounding-box approximation would have painted it.
    assert!(at(8, 8)[1] < 40, "{:?}", at(8, 8));
    assert!(is_green_slot(at(100, 45)), "triangle: {:?}", at(100, 45));
    assert_eq!(at(75, 10)[1], 0, "beside the triangle: {:?}", at(75, 10));
}

#[test]
fn a_clipped_layer_off_the_target_is_skipped_whole_and_one_half_on_is_not() {
    let url = green_image_url();
    let pixels = paint_one_painter(
        PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
            let disc = |x: f32| {
                let mut disc = nana_ui_runtime::PaintPath::new();
                disc.ellipse(LayoutBox {
                    x,
                    y: 0.0,
                    width: 60.0,
                    height: 60.0,
                });
                disc
            };
            // Wholly left of the target, then straddling its left edge.
            for x in [-200.0, -30.0] {
                cx.push_clip(&disc(x));
                cx.image(
                    LayoutBox {
                        x,
                        y: 0.0,
                        width: 60.0,
                        height: 60.0,
                    },
                    url.clone(),
                    nana_ui_runtime::ImageFit::Fill,
                    0.0,
                );
                cx.pop_clip();
            }
            // What follows draws outside any layer, at full strength.
            cx.fill_path(&rect_path(80.0, 20.0, 20.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
        }),
        130,
        60,
    );
    let at = |x, y| pixel(&pixels, 130, x, y);
    assert!(
        is_green_slot(at(10, 30)),
        "the visible half: {:?}",
        at(10, 30)
    );
    assert_eq!(at(28, 5)[1], 0, "outside the disc: {:?}", at(28, 5));
    assert_eq!(at(90, 30), [255, 0, 0, 255], "after the layers");
}

#[test]
fn an_inset_shadow_darkens_inside_the_edge() {
    use nana_ui_runtime::PaintShadow;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            let card = rect_path(10.0, 10.0, 80.0, 40.0);
            cx.fill_path(&card, [1.0, 1.0, 1.0, 1.0]);
            cx.shadow(
                &card,
                PaintShadow::Custom {
                    color: [0.0, 0.0, 0.0, 0.8].into(),
                    offset: [0.0, 0.0],
                    blur: 6.0,
                    spread: 0.0,
                    inset: true,
                },
            );
        }),
        100,
        60,
    );
    let at = |x, y| pixel(&pixels, 100, x, y);
    // Half the shadow on the edge itself, fading inwards over the blur.
    let edge = u32::from(at(10, 30)[0]);
    assert!(edge + 60 < u32::from(at(50, 30)[0]), "edge {edge}");
    assert!(at(10, 30)[0] < at(13, 30)[0] && at(13, 30)[0] < at(16, 30)[0]);
    assert!(
        at(50, 30)[0] > 240,
        "the middle stays white: {:?}",
        at(50, 30)
    );
    assert_eq!(at(5, 30)[0], 0, "nothing outside: {:?}", at(5, 30));
}

#[test]
fn path_fills_and_strokes_ramp_over_one_device_pixel_centred_on_their_edge() {
    // A fringe laid one pixel outside the outline, as it once was, puts the
    // ramp's midpoint half a pixel out and makes every shape half a pixel
    // fatter a side: a 1px stroke reads nearly 2px wide. Centred, each pixel
    // near a filled ellipse's, a filled triangle's or a 2px stroke's edge is
    // the one device pixel linear ramp over its distance to it, taken at
    // each of the frame's four MSAA samples (WebGPU's standard positions).
    // (A circle or rectangle would be drawn as a quad, and a solid stroke
    // up to 1.5px as an analytic capsule.)
    let paint =
        |draw: fn(&mut nana_ui_runtime::PaintContext<'_>)| paint_one_painter(PaintFn(draw), 64, 64);
    let ellipse = paint(|cx| {
        let mut path = nana_ui_runtime::PaintPath::new();
        path.ellipse(LayoutBox {
            x: 12.3,
            y: 20.6,
            width: 40.0,
            height: 24.0,
        });
        cx.fill_path(&path, [1.0, 1.0, 1.0, 1.0]);
    });
    let triangle = paint(|cx| {
        let mut path = nana_ui_runtime::PaintPath::new();
        path.move_to(8.3, 56.6)
            .line_to(30.1, 6.2)
            .line_to(57.7, 50.4)
            .close();
        cx.fill_path(&path, [1.0, 1.0, 1.0, 1.0]);
    });
    let stroke = paint(|cx| {
        let mut path = nana_ui_runtime::PaintPath::new();
        path.move_to(8.0, 20.3).line_to(56.0, 20.3);
        // Over 1.5 px: a thinner solid stroke is an analytic capsule, not a mesh.
        cx.stroke_path(
            &path,
            nana_ui_runtime::StrokeStyle::new(2.0),
            [1.0, 1.0, 1.0, 1.0],
        );
    });
    // First order to the ellipse: its implicit function over its gradient.
    let ellipse_edge = |x: f32, y: f32| {
        let n = [(x - 32.3) / 20.0, (y - 32.6) / 12.0];
        let length = n[0].hypot(n[1]);
        (length - 1.0) * length / (n[0] / 20.0).hypot(n[1] / 12.0)
    };
    let corners = [[8.3, 56.6], [30.1, 6.2], [57.7, 50.4]];
    let triangle_edge = |x: f32, y: f32| convex_polygon_distance([x, y], &corners);
    let stroke_edge = |_: f32, y: f32| (y - 20.3).abs() - 1.0;
    // Near a corner the fringe's miter join is its own approximation, and
    // the stroke ends in caps.
    let everywhere = |_: f32, _: f32| true;
    let off_corners = |x: f32, y: f32| corners.iter().all(|c| (x - c[0]).hypot(y - c[1]) >= 10.0);
    let off_ends = |x: f32, _: f32| (12.0..52.0).contains(&x);
    type Edge<'a> = &'a dyn Fn(f32, f32) -> f32;
    type Keep<'a> = &'a dyn Fn(f32, f32) -> bool;
    let cases: [(&str, &[u8], Edge, Keep); 3] = [
        ("filled ellipse", &ellipse, &ellipse_edge, &everywhere),
        ("filled triangle", &triangle, &triangle_edge, &off_corners),
        ("2px stroke", &stroke, &stroke_edge, &off_ends),
    ];
    for (label, pixels, edge, keep) in cases {
        for py in 0..64 {
            for px in 0..64 {
                let [x, y] = [px as f32 + 0.5, py as f32 + 0.5];
                let outside = edge(x, y);
                if outside.abs() > 1.2 || !keep(x, y) {
                    continue;
                }
                let expected = (0.5 - outside).clamp(0.0, 1.0) * 255.0;
                let green = f32::from(pixel(pixels, 64, px, py)[1]);
                // A curve is flattened to within 0.05px of itself: 13 of 255.
                assert!(
                    (green - expected).abs() <= 14.0,
                    "{label}: ({px},{py}) is {outside:+.3} px from the edge, \
                     expected green {expected:.0}, got {green}"
                );
            }
        }
    }
}

/// An ellipse, a triangle, a 2px stroke and a gradient square turned by
/// the painter: fringes along curves, corners and both gradient kinds.
fn retained_path_shapes(cx: &mut nana_ui_runtime::PaintContext<'_>) {
    let mut ellipse = nana_ui_runtime::PaintPath::new();
    ellipse.ellipse(LayoutBox {
        x: 12.3,
        y: 20.6,
        width: 40.0,
        height: 24.0,
    });
    cx.fill_path(&ellipse, [1.0, 1.0, 1.0, 1.0]);
    let mut triangle = nana_ui_runtime::PaintPath::new();
    triangle
        .move_to(8.3, 56.6)
        .line_to(30.1, 6.2)
        .line_to(57.7, 50.4)
        .close();
    cx.fill_path(&triangle, [0.2, 0.9, 0.4, 0.6]);
    let mut line = nana_ui_runtime::PaintPath::new();
    line.move_to(8.0, 20.3).line_to(56.0, 31.7);
    // Over 1.5 px, so the stroke is a mesh too rather than an analytic capsule.
    cx.stroke_path(
        &line,
        nana_ui_runtime::StrokeStyle::new(3.0),
        [1.0, 0.8, 0.1, 1.0],
    );
    cx.translate(44.0, 44.0);
    cx.rotate(0.4);
    cx.fill_path(
        &rect_path(-12.0, -12.0, 24.0, 24.0),
        nana_ui_runtime::Gradient::linear([-12.0, 0.0], [12.0, 0.0])
            .stop(0.0, [0.1, 0.4, 0.9, 1.0])
            .stop(1.0, [0.9, 0.9, 0.2, 0.7]),
    );
}

#[test]
fn retained_paths_paint_what_cpu_transformed_vertices_did_under_any_scale() {
    // Path vertices stay node-local on the GPU; the vertex stage places them
    // and carries their AA fringe through the node's transform, where the
    // CPU once moved every vertex every frame. Under a node scale of 0.5, 1,
    // 1.5 and 2, and a rotated anisotropic scale, the frame is the one the
    // CPU-moved vertices drew, edges included, to rounding.
    let (sin, cos) = 25f32.to_radians().sin_cos();
    let transforms = [
        ("scale 0.5", scale_transform(0.5)),
        ("scale 1", scale_transform(1.0)),
        ("scale 1.5", scale_transform(1.5)),
        ("scale 2", scale_transform(2.0)),
        (
            "rotate 25deg scale(1.4, 0.7)",
            Some(PaintTransform {
                a: cos * 1.4,
                b: sin * 1.4,
                c: -sin * 0.7,
                d: cos * 0.7,
                ..PaintTransform::default()
            }),
        ),
    ];
    for (label, transform) in transforms {
        let paint = |cpu: bool| {
            paint_painter_node(
                PaintFn(retained_path_shapes),
                [64.0, 64.0],
                96,
                96,
                wgpu::TextureFormat::Rgba8Unorm,
                [0.0, 0.0, 0.0, 1.0],
                |painter| {
                    painter
                        .default_target_mut()
                        .meshes
                        .transform_paths_on_cpu(cpu)
                },
                |layout| layout.transforms.transform = transform,
            )
        };
        let retained = paint(false);
        let reference = paint(true);
        let lit = reference.chunks(4).filter(|p| p[1] > 64).count();
        assert!(
            lit > 200,
            "{label}: the reference drew the shapes ({lit} px)"
        );
        let worst = retained
            .iter()
            .zip(&reference)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(worst <= 2, "{label}: a channel differs by {worst}");
    }
}

#[test]
fn a_scrolled_path_uploads_only_its_draw_and_is_dropped_with_its_scene() {
    // A node's path meshes are written to the GPU once. A frame that only
    // moves them (a scroll) sends the draw's transform, not the vertices;
    // a scene that lets them go frees them on the next frame.
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let node = context
        .create_component(
            document,
            nana_ui_runtime::Stack::column(0.0)
                .with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(64.0));
                    layout.height = Some(LengthSpec::Px(64.0));
                })
                .painter(PaintFn(retained_path_shapes)),
        )
        .unwrap();
    context.resolve_styles(&[node.stable_id()]).unwrap();
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(64.0, 64.0))
        .unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(context.world().extract_document(document), []);
    let mesh_bytes: usize = scene
        .primitives()
        .filter_map(|primitive| match &primitive.kind {
            nana_ui_scene::ScenePrimitiveKind::Path { mesh, .. } => {
                Some(mesh.vertices.len() * 32 + 16 + mesh.indices.len() * 4)
            }
            _ => None,
        })
        .sum();
    assert!(
        mesh_bytes > 4096,
        "the shapes are meshes ({mesh_bytes} bytes)"
    );
    let mut painter = SceneWgpuPainter::for_test(format);
    let target = test_target(&device, format, 64, 64);
    let frame = |painter: &mut SceneWgpuPainter, scene: &UiScene, scroll: f32| {
        let viewport = ScenePaintViewport {
            logical_size: [64.0, 64.0],
            physical_size: [64, 64],
            scale_factor: 1.0,
            scene_origin: [0.0, scroll],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui retained paths"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &target, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        painter.last_gpu_work().expect("a frame records GPU work")
    };
    let first = frame(&mut painter, &scene, 0.0);
    assert!(first.gpu_upload_bytes >= mesh_bytes);
    let retained = painter.resource_counters();
    assert_eq!(retained.path_meshes, 4);
    assert!(retained.path_mesh_bytes as usize >= mesh_bytes);
    for step in 1..4 {
        let scrolled = frame(&mut painter, &scene, step as f32 * 1.7);
        assert!(
            scrolled.gpu_upload_bytes < 1024,
            "scroll {step} sent {} bytes",
            scrolled.gpu_upload_bytes
        );
        assert_eq!(painter.resource_counters().path_meshes, 4);
    }
    drop(scene);
    frame(&mut painter, &UiScene::new(), 0.0);
    assert_eq!(painter.resource_counters().path_meshes, 0);
}

#[test]
fn a_rerecorded_path_with_unchanged_geometry_uploads_no_vertex() {
    // Content that re-records every frame hands the painter new meshes with
    // the geometry the old ones had. They take over the arena ranges the
    // old ones leave, so the frame writes no vertex or index.
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let node = context
        .create_component(
            document,
            nana_ui_runtime::Stack::column(0.0)
                .with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(64.0));
                    layout.height = Some(LengthSpec::Px(64.0));
                })
                .painter(PaintFn(retained_path_shapes)),
        )
        .unwrap();
    context.resolve_styles(&[node.stable_id()]).unwrap();
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(64.0, 64.0))
        .unwrap();
    let record = || {
        let mut scene = UiScene::new();
        scene.apply_delta(context.world().extract_document(document), []);
        scene
    };
    let meshes = |scene: &UiScene| -> Vec<Arc<nana_ui_scene::PathMesh>> {
        scene
            .primitives()
            .filter_map(|primitive| match &primitive.kind {
                nana_ui_scene::ScenePrimitiveKind::Path { mesh, .. } => Some(Arc::clone(mesh)),
                _ => None,
            })
            .collect()
    };
    let mut painter = SceneWgpuPainter::for_test(format);
    let target = test_target(&device, format, 64, 64);
    let frame = |painter: &mut SceneWgpuPainter, scene: &UiScene| {
        let viewport = ScenePaintViewport {
            logical_size: [64.0, 64.0],
            physical_size: [64, 64],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui rerecorded paths"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &target, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        painter.last_gpu_work().expect("a frame records GPU work")
    };
    let mut scene = record();
    let first = frame(&mut painter, &scene);
    let mesh_bytes: usize = meshes(&scene)
        .iter()
        .map(|mesh| mesh.vertices.len() * 32 + 16 + mesh.indices.len() * 4)
        .sum();
    assert!(first.gpu_upload_bytes >= mesh_bytes);
    for step in 1..4 {
        // The old scene, and with it the old meshes, go before the frame,
        // as a re-recording scene replaces them.
        let before = meshes(&scene);
        let rerecorded = record();
        let after = meshes(&rerecorded);
        assert_eq!(after.len(), 4);
        assert!(
            before
                .iter()
                .zip(&after)
                .all(|(old, new)| !Arc::ptr_eq(old, new) && old.vertices == new.vertices),
            "step {step}: new meshes with the old geometry"
        );
        drop(before);
        drop(after);
        scene = rerecorded;
        let work = frame(&mut painter, &scene);
        assert!(
            work.gpu_upload_bytes < 1024,
            "re-record {step} sent {} bytes",
            work.gpu_upload_bytes
        );
        assert_eq!(painter.resource_counters().path_meshes, 4);
        assert_eq!(painter.default_target().unwrap().meshes.path_slots(), 4);
    }
    // Let go for good, a range lingers one frame, then goes with the mesh
    // it kept.
    let kept: Vec<_> = meshes(&scene).iter().map(Arc::downgrade).collect();
    drop(scene);
    frame(&mut painter, &UiScene::new());
    assert_eq!(painter.resource_counters().path_meshes, 0);
    assert_eq!(painter.default_target().unwrap().meshes.path_slots(), 4);
    frame(&mut painter, &UiScene::new());
    assert_eq!(painter.default_target().unwrap().meshes.path_slots(), 0);
    assert!(kept.iter().all(|mesh| mesh.strong_count() == 0));
}

#[test]
fn a_reading_blend_copies_and_composites_only_where_its_group_drew() {
    use nana_ui_runtime::BlendMode;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(&rect_path(0.0, 0.0, 120.0, 40.0), [1.0, 0.5, 0.0, 1.0]);
            // A small circle off the pixel grid: its anti-aliased rim has to
            // land inside the copied area.
            let mut disc = nana_ui_runtime::PaintPath::new();
            disc.ellipse(LayoutBox {
                x: 10.3,
                y: 10.6,
                width: 19.0,
                height: 19.0,
            });
            cx.set_blend(BlendMode::Difference);
            cx.fill_path(&disc, [1.0, 1.0, 1.0, 1.0]);
            cx.set_blend(BlendMode::Normal);
            // A reading blend inside another: the inner one's area is part of
            // the outer one's.
            cx.push_layer(1.0, BlendMode::Exclusion);
            cx.fill_path(&rect_path(60.0, 10.0, 20.0, 20.0), [0.0, 0.0, 1.0, 1.0]);
            cx.set_blend(BlendMode::Difference);
            cx.fill_path(&rect_path(90.0, 10.0, 20.0, 20.0), [1.0, 1.0, 1.0, 1.0]);
            cx.pop_layer();
        }),
        120,
        40,
    );
    let at = |x, y| pixel(&pixels, 120, x, y);
    let orange = at(2, 2);
    assert!(orange[0] > 250 && orange[2] < 5, "{orange:?}");
    // Difference with white inverts the orange: (0, 0.5, 1).
    let inverted = at(20, 20);
    assert!(inverted[0] < 5 && inverted[2] > 250, "{inverted:?}");
    // The rim (the fringe is centred on the outline, at x = 10.3 here)
    // blends by coverage, and just past it nothing moved.
    let rim = at(10, 20);
    assert!(rim[0] < orange[0] && rim[0] > inverted[0], "{rim:?}");
    for p in [(9, 20), (20, 8), (31, 20), (20, 31), (50, 20)] {
        assert_eq!(at(p.0, p.1), orange, "{p:?}");
    }
    // exclusion(orange, blue) = (1, 0.5, 1); the layer's difference with
    // white over a transparent layer is white, then excluded: (0, 0.5, 1).
    let blue = at(70, 20);
    assert!(blue[0] > 250 && blue[2] > 250, "{blue:?}");
    let white = at(100, 20);
    assert!(white[0] < 5 && white[2] > 250, "{white:?}");
    assert_eq!(at(85, 20), orange, "between the two");
}

#[test]
fn blend_modes_that_read_the_backdrop_blend_with_what_is_under_them() {
    use nana_ui_runtime::BlendMode;
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(&rect_path(0.0, 0.0, 90.0, 20.0), [1.0, 0.5, 0.0, 1.0]);
            cx.set_blend(BlendMode::Difference);
            cx.fill_path(&rect_path(0.0, 0.0, 30.0, 20.0), [1.0, 1.0, 1.0, 1.0]);
            cx.set_blend(BlendMode::Darken);
            cx.fill_path(&rect_path(30.0, 0.0, 30.0, 20.0), [0.2, 0.9, 0.9, 1.0]);
            // Nested in a layer, the backdrop is that layer.
            cx.push_layer(1.0, BlendMode::Normal);
            cx.fill_path(&rect_path(60.0, 0.0, 30.0, 20.0), [0.0, 0.0, 1.0, 1.0]);
            cx.set_blend(BlendMode::Lighten);
            cx.fill_path(&rect_path(60.0, 0.0, 30.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
            cx.pop_layer();
        }),
        90,
        20,
    );
    let at = |x| pixel(&pixels, 90, x, 10);
    // |orange - white| = (0, 0.5, 1) in the blend space.
    let difference = at(15);
    assert!(difference[0] < 20 && difference[2] > 230, "{difference:?}");
    // min(orange, (0.2, 0.9, 0.9)) keeps the lower channel of each.
    let darken = at(45);
    assert!(darken[0] < 120 && darken[2] < 20, "{darken:?}");
    // max(blue, red) inside the layer = magenta.
    let lighten = at(75);
    assert!(
        lighten[0] > 230 && lighten[2] > 230 && lighten[1] < 20,
        "{lighten:?}"
    );
}

#[test]
fn group_extents_union_what_each_group_draws_and_widen_for_filters() {
    let rect = |x, y, width, height| PhysicalRect {
        x,
        y,
        width,
        height,
    };
    let path = |scissor| DrawCommand::Path {
        range: PathRange {
            first_index: 0,
            index_count: 3,
            instance: 0,
            pattern: None,
        },
        scissor,
    };
    let whole = rect(0, 0, 200, 100);
    let blend = |mix_blend| GroupSlot::dest(1.0, [1.0; 3], 0.0, 0.0, mix_blend, FragmentClip::PASS);
    let blurred = GroupSlot::dest(1.0, [1.0; 3], 0.0, 4.0, 3, FragmentClip::PASS);
    let commands = [
        // Slot 0 holds slot 1 and draws beside it.
        DrawCommand::PushGroup { layer: 0, slot: 0 },
        path(whole),
        DrawCommand::PushGroup { layer: 1, slot: 1 },
        path(whole),
        DrawCommand::PopGroup,
        DrawCommand::PopGroup,
        // Slot 2 draws nothing; slot 3 blurs.
        DrawCommand::PushGroup { layer: 0, slot: 2 },
        DrawCommand::PopGroup,
        DrawCommand::PushGroup { layer: 0, slot: 3 },
        path(whole),
        DrawCommand::PopGroup,
    ];
    let painted = [rect(10, 10, 5, 5), rect(40, 20, 10, 10), rect(0, 0, 1, 1)];
    let extents = group_extents(
        &commands,
        &painted,
        &[blend(3), blend(9), blend(3), blurred],
    );
    assert_eq!(
        extents,
        [
            GroupExtent::Rect(rect(10, 10, 40, 20)),
            GroupExtent::Rect(rect(40, 20, 10, 10)),
            GroupExtent::Empty,
            GroupExtent::All,
        ]
    );
}

#[test]
fn an_empty_layer_composites_nothing_instead_of_what_last_used_its_depth() {
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.push_layer(1.0, nana_ui_runtime::BlendMode::Normal);
            cx.fill_path(&rect_path(0.0, 0.0, 20.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
            cx.pop_layer();
            cx.fill_path(&rect_path(0.0, 0.0, 20.0, 20.0), [1.0, 1.0, 1.0, 1.0]);
            // Same depth, nothing drawn into it.
            cx.push_layer(1.0, nana_ui_runtime::BlendMode::Normal);
            cx.set_opacity(0.0);
            cx.fill_path(&rect_path(40.0, 0.0, 20.0, 20.0), [0.0, 0.0, 1.0, 1.0]);
            cx.set_opacity(1.0);
            cx.pop_layer();
        }),
        60,
        20,
    );
    assert_eq!(pixel(&pixels, 60, 10, 10), [255, 255, 255, 255]);
    assert_eq!(pixel(&pixels, 60, 50, 10), [0, 0, 0, 255]);
}

#[test]
fn a_stroked_rectangle_drawn_as_a_quad_straddles_its_outline() {
    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            let mut square = nana_ui_runtime::PaintPath::new();
            square.rect(LayoutBox {
                x: 10.0,
                y: 10.0,
                width: 40.0,
                height: 40.0,
            });
            cx.fill_path(&square, [0.0, 0.0, 1.0, 1.0]);
            cx.stroke_path(
                &square,
                nana_ui_runtime::StrokeStyle::new(4.0),
                [1.0, 0.0, 0.0, 1.0],
            );
        }),
        60,
        60,
    );
    let at = |x, y| pixel(&pixels, 60, x, y);
    // The 4px stroke covers 8..12 across the left edge, over the fill.
    for x in [8, 9, 10, 11] {
        assert_eq!(at(x, 30), [255, 0, 0, 255], "stroke at x={x}");
    }
    assert_eq!(at(12, 30), [0, 0, 255, 255], "fill inside the stroke");
    assert_eq!(at(7, 30), [0, 0, 0, 255], "nothing outside the stroke");
    // A miter join keeps the corner square.
    assert_eq!(at(8, 8), [255, 0, 0, 255], "square outer corner");
}

/// A 16 px label under `parent`, for the scroll tests below.
fn scrolled_label(value: u64, parent: u64, x: f32, y: f32, content: &str) -> ExtractedNode {
    let mut node = overflowing_text_child(value, parent, x, y, 64.0, 24.0, [1.0; 4]);
    node.style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([1.0; 4]);
        s.font_size = 16.0;
    }));
    node.text = Some(TextContent {
        value: content.into(),
    });
    node
}

fn child_of(mut node: ExtractedNode, parent: u64) -> ExtractedNode {
    node.parent = Some(StableNodeId::new(parent).unwrap());
    node
}

/// A viewport scrolled horizontally by `offset`, holding a quad and a label at
/// fractional layout positions, as flex leaves them, and a nested `overflow:
/// hidden` card whose edges come from its clip and sit on whole device pixels
/// at every scale tested — where a snapped translation's ulps would decide
/// which side of the edge the scissor lands on. All of it `start` px into the
/// scrolled content, and the viewport scrolled `start + offset` to reach it.
fn horizontally_scrolled_scene(start: f32, offset: f32) -> [ExtractedNode; 5] {
    let mut viewport = overflow_parent(1, &[2, 3, 4], 0.0, 0.0, 160.0, 48.0, None);
    viewport.scroll_offset = nana_ui_runtime::ScrollOffset {
        x: start + offset,
        y: 0.0,
    };
    let mut card = overflow_parent(4, &[5], start + 80.0, 6.3, 40.0, 20.2, None);
    card.parent = Some(StableNodeId::new(1).unwrap());
    [
        viewport,
        child_of(
            colored_quad_node(2, start + 20.3, 4.6, 30.4, 12.2, [1.0, 0.0, 0.0, 1.0]),
            1,
        ),
        scrolled_label(3, 1, start + 24.6, 20.3, "Scroll"),
        card,
        child_of(
            colored_quad_node(5, start + 70.0, 0.0, 80.0, 40.0, [0.0, 1.0, 0.0, 1.0]),
            4,
        ),
    ]
}

#[test]
fn a_fractional_scroll_moves_quads_text_and_clips_by_the_same_whole_pixels() {
    let (device, queue) = test_device();
    // Whole-pixel steps at 1x; at 120% and 175% the snapped translation comes
    // back through the scale an ulp off the pixel, which must not show — nor
    // forty thousand pixels into the content, where the translation's own
    // rounding error is thousandths of a pixel.
    for (scale, start) in [1.0f32, 1.2, 1.75]
        .into_iter()
        .flat_map(|scale| [(scale, 0.0f32), (scale, 40_000.0)])
    {
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let logical = [160.0, 48.0];
        let physical = [
            (logical[0] * scale).round() as u32,
            (logical[1] * scale).round() as u32,
        ];
        let mut scene = UiScene::new();
        scene.apply_delta(horizontally_scrolled_scene(start, 0.0), []);
        let still = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            logical,
            physical,
            scale,
        );
        let warm = painter.text_glyph_counters();
        for step in 1..24 {
            let offset = step as f32 * 0.37;
            // Only the viewport changes: the scroll takes the Scene's fast
            // path, and its descendants are rebased rather than rebuilt.
            let [viewport, ..] = horizontally_scrolled_scene(start, offset);
            scene.apply_delta([viewport], []);
            let pixels = paint_scene_rgba(
                &device,
                &queue,
                &mut painter,
                &scene,
                logical,
                physical,
                scale,
            );
            // Everything under the scroll lands `shift` device pixels left
            // of where it stood: the same whole pixels for the quad, the
            // label and the card's clipped edges.
            let shift = ((start + offset) * scale).round() - (start * scale).round();
            let shift = shift as u32;
            for y in 0..physical[1] {
                for x in 0..physical[0] - shift {
                    assert_eq!(
                        pixel(&pixels, physical[0], x, y),
                        pixel(&still, physical[0], x + shift, y),
                        "at {scale}x scrolled {offset}, ({x},{y}) is not ({},{y}) moved \
                         {shift} px: something under the scroll moved by a different amount",
                        x + shift
                    );
                }
            }
        }
        let after = painter.text_glyph_counters();
        assert_eq!(
            after.text_instance_rebuilds, warm.text_instance_rebuilds,
            "a fractional scroll at {scale}x, {start} px in, must not re-resolve the label (#223)"
        );
        assert_eq!(after.glyph_rasterized, warm.glyph_rasterized);
    }
}

/// A focused, unwrapped TextArea whose one line runs far past its right edge,
/// a selection and its caret in the middle of what it shows, settled.
fn long_line_editor() -> (AppContext, DocumentId, StableNodeId) {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let mut view =
        nana_ui_runtime::TextArea::new("let horizontally_scrolled = editor.value(); // ".repeat(6));
    {
        let layout = Arc::make_mut(&mut view.style.layout);
        layout.white_space = nana_ui_core::WhiteSpaceSpec::Nowrap;
        layout.font_size = Some(16.0);
        layout.margin_left = Some(LengthSpec::Px(10.3));
        layout.margin_top = Some(LengthSpec::Px(4.6));
        layout.min_height = Some(LengthSpec::Px(0.0));
        layout.width = Some(LengthSpec::Px(240.0));
        layout.height = Some(LengthSpec::Px(64.0));
    }
    // At a fractional position, as flex leaves an editor.
    let root = context
        .create_component(document, nana_ui_runtime::Stack::column(0.0))
        .unwrap();
    let area = context.create_component(document, view).unwrap();
    context.append_child(root, area).unwrap();
    let node = area.stable_id();
    let ids = [root.stable_id(), node];
    let viewport = nana_ui_runtime::LayoutViewport::new(260.0, 80.0);
    let mut shaper = crate::NanaTextShaper::default();
    let mut settle = |context: &mut AppContext| {
        context.resolve_styles(&ids).unwrap();
        context.shape_text(&ids, &mut shaper).unwrap();
        context.layout_document(document, viewport).unwrap();
        if context
            .shape_text_for_layout(document, &mut shaper)
            .unwrap()
        {
            context.layout_document(document, viewport).unwrap();
        }
        context.rebuild_hit_test(document);
    };
    settle(&mut context);
    assert!(context.focus_node(document, node).unwrap());
    assert!(context.select_focused_text_range(document, 8, 21).unwrap());
    settle(&mut context);
    (context, document, node)
}

#[test]
fn a_fractional_horizontal_scroll_of_an_editor_keeps_every_glyph() {
    // The editor's own scroll reaches the painter as a translation, so a
    // trackpad's fractional deltas move the value, caret and selection by the
    // same whole device pixels (#223) instead of re-resolving the paragraph.
    let (device, queue) = test_device();
    for scale in [1.0f32, 1.1, 1.2, 1.75] {
        let (mut context, document, node) = long_line_editor();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let logical = [260.0, 80.0];
        let physical = [
            (logical[0] * scale).round() as u32,
            (logical[1] * scale).round() as u32,
        ];
        let mut scene = UiScene::new();
        let frame = |context: &AppContext, scene: &mut UiScene, painter: &mut SceneWgpuPainter| {
            scene.apply_delta(context.world().extract_document(document), []);
            paint_scene_rgba(&device, &queue, painter, scene, logical, physical, scale)
        };
        let still = frame(&context, &mut scene, &mut painter);
        let warm = painter.text_glyph_counters();
        let (content, _) = context.world().text_input_pointer_context(node).unwrap();
        let wheel = nana_ui_platform::InputPayload::Wheel(nana_ui_platform::WheelInput {
            pointer_id: nana_ui_platform::PointerId(1),
            x: content.x + content.width / 2.0,
            y: content.y + content.height / 2.0,
            delta_x: -0.37,
            delta_y: 0.0,
            unit: nana_ui_platform::WheelUnit::Pixels,
            modifiers: nana_ui_platform::InputModifiers::default(),
        });
        let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
        for step in 1..24 {
            input.route(&mut context, wheel.clone()).unwrap();
            let offset = context.world().scroll_offset(node).unwrap_or_default().x;
            assert!(
                (offset - step as f32 * 0.37).abs() < 1.0e-3,
                "every slow delta is kept: {offset} after {step} at {scale}x"
            );
            let pixels = frame(&context, &mut scene, &mut painter);
            // Inside the content box everything moved `shift` device pixels
            // left of where it stood: glyphs, caret and selection alike.
            let shift = (offset * scale).round() as u32;
            let left = (content.x * scale).ceil() as u32 + 1;
            let right = ((content.x + content.width) * scale).floor() as u32 - 1;
            let top = (content.y * scale).ceil() as u32 + 1;
            let bottom = ((content.y + content.height) * scale).floor() as u32 - 1;
            for y in top..bottom {
                for x in left..right - shift {
                    assert_eq!(
                        pixel(&pixels, physical[0], x, y),
                        pixel(&still, physical[0], x + shift, y),
                        "at {scale}x scrolled {offset}, ({x},{y}) is not ({},{y}) moved \
                         {shift} px: the value, caret and selection moved apart",
                        x + shift
                    );
                }
            }
        }
        let after = painter.text_glyph_counters();
        assert_eq!(
            after.text_instance_rebuilds, warm.text_instance_rebuilds,
            "a fractional horizontal scroll of an editor at {scale}x must not re-resolve its value"
        );
        assert_eq!(after.glyph_rasterized, warm.glyph_rasterized);
    }
}

#[test]
fn a_frozen_row_stays_put_under_a_fractional_scroll() {
    let (device, queue) = test_device();
    for scale in [1.0f32, 1.2, 1.75] {
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let logical = [160.0, 48.0];
        let physical = [
            (logical[0] * scale).round() as u32,
            (logical[1] * scale).round() as u32,
        ];
        // A frozen column cancels its scroller's offset with a translation of
        // its own, as a virtualized table's does. Snapping the scroll term on
        // its own would leave the two a fraction apart, and the column would
        // shimmer by a pixel and re-resolve its labels on every frame.
        let frozen = |offset: f32| {
            let mut viewport = overflow_parent(1, &[2], 0.0, 0.0, 160.0, 48.0, None);
            viewport.scroll_offset = nana_ui_runtime::ScrollOffset { x: offset, y: 0.0 };
            let mut column = overflow_parent(
                2,
                &[3, 4],
                10.3,
                2.6,
                64.4,
                40.2,
                Some(PaintTransform {
                    e: offset,
                    ..PaintTransform::default()
                }),
            );
            column.parent = Some(StableNodeId::new(1).unwrap());
            [
                viewport,
                column,
                child_of(
                    colored_quad_node(3, 12.7, 4.6, 30.4, 12.2, [1.0, 0.0, 0.0, 1.0]),
                    2,
                ),
                scrolled_label(4, 2, 14.6, 20.3, "Frozen"),
            ]
        };
        let mut scene = UiScene::new();
        scene.apply_delta(frozen(0.0), []);
        let still = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            logical,
            physical,
            scale,
        );
        let warm = painter.text_glyph_counters();
        for step in 1..24 {
            let offset = step as f32 * 0.37;
            let [viewport, column, ..] = frozen(offset);
            scene.apply_delta([viewport, column], []);
            let pixels = paint_scene_rgba(
                &device,
                &queue,
                &mut painter,
                &scene,
                logical,
                physical,
                scale,
            );
            assert!(
                pixels == still,
                "at {scale}x scrolled {offset}, the frozen column moved"
            );
        }
        assert_eq!(
            painter.text_glyph_counters().text_instance_rebuilds,
            warm.text_instance_rebuilds,
            "a frozen label under a fractional scroll keeps its glyphs at {scale}x"
        );
    }
}

#[test]
fn a_custom_node_moves_by_the_scrolls_whole_pixels() {
    // What a custom renderer is told it covers, forty thousand pixels down a
    // scroll at 110%: the same whole pixels a quad there moves by, however the
    // snapped translation's own rounding error falls.
    let scale = 1.1;
    let origin = super::clip::PaintOrigin::new([0.0, 0.0], scale);
    let bounds = LogicalRect::from_xywh(0.0, 40_000.0, 50.0, 50.0);
    let covered = |offset: f32| {
        let affine = super::clip::paint_affine([1.0, 0.0, 0.0, 1.0, 0.0, -offset], origin);
        let rect = super::clip::physical_bounds(
            super::custom_paint_bounds(bounds, affine, [0.0; 2], scale),
            scale,
            PhysicalRect {
                x: 0,
                y: 0,
                width: u32::MAX,
                height: u32::MAX,
            },
        );
        (rect.y as f32, rect.height, (affine[5] * scale).round())
    };
    let (top, height, from) = covered(39_800.0);
    for step in 1..300 {
        let (moved, moved_height, to) = covered(39_800.0 + step as f32 * 0.37);
        assert_eq!((moved, moved_height), (top + to - from, height));
    }
}

fn label_scene(text: &str) -> UiScene {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(
            document,
            RuntimeButton::new(text)
                .kind(ButtonKind::Selected)
                .layout(square_button_layout()),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, button.stable_id(), 8.0, 16.0, 80.0, 32.0);
    context.commit_mutations(layout).unwrap();
    commit_scene(&mut context)
}

struct FrameProbe {
    gpu: nana_gpu::GpuContext,
    texture: wgpu::Texture,
    target: nana_gpu::GpuRenderTarget,
    viewport: ScenePaintViewport,
}

impl FrameProbe {
    const SIZE: [u32; 2] = [96, 64];

    fn new() -> Self {
        let gpu = crate::test_gpu::context();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let (texture, view) = test_copy_target(
            __framework::device(&gpu),
            format,
            Self::SIZE[0],
            Self::SIZE[1],
        );
        let target = __framework::render_target(&gpu, view, format, Self::SIZE);
        Self {
            gpu,
            texture,
            target,
            viewport: ScenePaintViewport {
                logical_size: [Self::SIZE[0] as f32, Self::SIZE[1] as f32],
                physical_size: Self::SIZE,
                scale_factor: 1.0,
                scene_origin: [0.0, 0.0],
                target_origin: [0.0, 0.0],
                clear_color: [0.0, 0.0, 0.0, 1.0],
                clear: true,
            },
        }
    }

    fn painter(&self) -> SceneWgpuPainter {
        SceneWgpuPainter::new_with_presentation(
            &self.gpu,
            crate::ScenePresentationProfile::raw_linear(GpuTextureFormat::RGBA8_UNORM),
        )
    }

    fn pixels(&self) -> Vec<u8> {
        let device = __framework::device(&self.gpu);
        readback_rgba(
            device,
            __framework::queue(&self.gpu),
            device.create_command_encoder(&Default::default()),
            &self.texture,
            Self::SIZE[0],
            Self::SIZE[1],
        )
    }

    fn reference(&self, scene: &UiScene) -> Vec<u8> {
        let mut painter = self.painter();
        let mut frame = self.gpu.begin_frame("reference");
        painter
            .paint(crate::PaintRequest::new(
                scene,
                &mut frame,
                &self.target,
                self.viewport,
            ))
            .unwrap();
        frame.submit();
        self.pixels()
    }
}

/// A frame dropped after the painter recorded into it never reaches the GPU,
/// though the painter treated its writes as done: the retained dest and text
/// state would be reused on the next paint and show what that frame never
/// drew. Dropping the frame rolls the target back, so the next paint of the
/// same scene is complete.
#[test]
fn a_dropped_frame_rolls_its_targets_back_so_the_next_paint_is_complete() {
    let probe = FrameProbe::new();
    let before = label_scene("Alpha");
    let after = label_scene("Omega wide");
    let expected = probe.reference(&after);
    assert_ne!(probe.reference(&before), expected, "the scenes differ");

    for window in [Some(RenderTargetId(7)), None] {
        let mut painter = probe.painter();
        let paint = |painter: &mut SceneWgpuPainter, scene: &UiScene, label| {
            let mut frame = probe.gpu.begin_frame(label);
            painter
                .paint(
                    crate::PaintRequest::new(scene, &mut frame, &probe.target, probe.viewport)
                        .maybe_target_id(window),
                )
                .unwrap();
            frame
        };
        paint(&mut painter, &before, "before").submit();
        drop(paint(&mut painter, &after, "dropped"));
        paint(&mut painter, &after, "after").submit();
        assert!(
            probe.pixels() == expected,
            "{window:?}: the paint after a dropped frame must not reuse what it recorded"
        );
    }
}

#[test]
fn a_target_held_by_an_unsubmitted_frame_is_not_painted_again() {
    let probe = FrameProbe::new();
    let scene = label_scene("Held");
    let mut painter = probe.painter();
    let id = RenderTargetId(3);
    let mut first = probe.gpu.begin_frame("first");
    painter
        .paint(
            crate::PaintRequest::new(&scene, &mut first, &probe.target, probe.viewport)
                .target_id(id),
        )
        .unwrap();
    let mut second = probe.gpu.begin_frame("second");
    assert_eq!(
        painter.paint(
            crate::PaintRequest::new(&scene, &mut second, &probe.target, probe.viewport)
                .target_id(id)
        ),
        Err(ScenePaintError::TargetInFlight(Some(id)))
    );
    painter
        .paint(
            crate::PaintRequest::new(&scene, &mut second, &probe.target, probe.viewport)
                .target_id(RenderTargetId(4)),
        )
        .expect("another target is independent");
    painter
        .paint(
            crate::PaintRequest::new(&scene, &mut first, &probe.target, probe.viewport)
                .target_id(id),
        )
        .expect("the frame that holds it may paint it again");
    first.submit();
    painter
        .paint(
            crate::PaintRequest::new(&scene, &mut second, &probe.target, probe.viewport)
                .target_id(id),
        )
        .expect("a submitted frame releases the target");
    second.submit();
}

fn label_only_scene(label: &str) -> UiScene {
    let mut text = overflowing_text_child(2, 1, 0.0, 16.0, 96.0, 32.0, [1.0; 4]);
    text.text = Some(TextContent {
        value: label.into(),
    });
    text.style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([1.0; 4]);
        s.font_size = 24.0;
    }));
    let mut root = colored_quad_node(1, 0.0, 0.0, 96.0, 64.0, [0.0, 0.0, 1.0, 1.0]);
    root.children = Arc::new(vec![text.id]);
    let mut scene = UiScene::new();
    scene.apply_delta([root, text], []);
    scene
}

/// Every target a frame records reads the shared glyph atlas when that frame
/// is submitted, not when its pass was recorded. A later target that evicts
/// or repacks an earlier one's glyphs must therefore not write the freed
/// rectangles ahead of the earlier pass.
#[test]
fn a_later_target_in_one_frame_cannot_overwrite_glyphs_an_earlier_one_samples() {
    let probe = FrameProbe::new();
    let device = __framework::device(&probe.gpu);
    let (second_texture, second_view) = test_copy_target(
        device,
        wgpu::TextureFormat::Rgba8Unorm,
        FrameProbe::SIZE[0],
        FrameProbe::SIZE[1],
    );
    let second = __framework::render_target(
        &probe.gpu,
        second_view,
        wgpu::TextureFormat::Rgba8Unorm,
        FrameProbe::SIZE,
    );
    let small_atlas = |painter: &mut SceneWgpuPainter| {
        // One page barely wider than a line of text: the second target's
        // label cannot be placed without taking the first one's glyphs.
        painter.use_small_text_atlas(64, 64 * 64 + 8);
    };
    let first = label_only_scene("abcdef");
    let other = label_only_scene("KLMNOP");
    let mut reference = probe.painter();
    small_atlas(&mut reference);
    let expected = {
        let mut frame = probe.gpu.begin_frame("reference");
        reference
            .paint(
                crate::PaintRequest::new(&first, &mut frame, &probe.target, probe.viewport)
                    .target_id(RenderTargetId(1)),
            )
            .unwrap();
        frame.submit();
        probe.pixels()
    };

    let mut painter = probe.painter();
    small_atlas(&mut painter);
    let mut frame = probe.gpu.begin_frame("shared");
    painter
        .paint(
            crate::PaintRequest::new(&first, &mut frame, &probe.target, probe.viewport)
                .target_id(RenderTargetId(1)),
        )
        .unwrap();
    let before = painter.text_glyph_counters();
    painter
        .paint(
            crate::PaintRequest::new(&other, &mut frame, &second, probe.viewport)
                .target_id(RenderTargetId(2)),
        )
        .unwrap();
    frame.submit();
    let after = painter.text_glyph_counters();
    assert!(
        after.glyph_atlas_evict + after.atlas_relocations
            > before.glyph_atlas_evict + before.atlas_relocations,
        "the fixture makes the second target take the first one's rectangles"
    );
    assert!(
        probe.pixels() == expected,
        "the first target samples its own glyphs, not the ones placed after its pass"
    );
    let second_pixels = readback_rgba(
        device,
        __framework::queue(&probe.gpu),
        device.create_command_encoder(&Default::default()),
        &second_texture,
        FrameProbe::SIZE[0],
        FrameProbe::SIZE[1],
    );
    let mut alone = probe.painter();
    small_atlas(&mut alone);
    let mut frame = probe.gpu.begin_frame("alone");
    alone
        .paint(
            crate::PaintRequest::new(&other, &mut frame, &second, probe.viewport)
                .target_id(RenderTargetId(2)),
        )
        .unwrap();
    frame.submit();
    let other_expected = readback_rgba(
        device,
        __framework::queue(&probe.gpu),
        device.create_command_encoder(&Default::default()),
        &second_texture,
        FrameProbe::SIZE[0],
        FrameProbe::SIZE[1],
    );
    assert!(
        second_pixels == other_expected,
        "the second target samples the glyphs it placed"
    );
}

#[test]
fn frames_targets_and_host_textures_from_another_device_are_refused() {
    let probe = FrameProbe::new();
    let other = __framework::adopt(
        __framework::adapter(&probe.gpu).clone(),
        __framework::device(&probe.gpu).clone(),
        __framework::queue(&probe.gpu).clone(),
    );
    let scene = label_scene("Device");
    let mut painter = probe.painter();
    let expected = probe.gpu.generation();
    let found = other.generation();
    let mut foreign_frame = other.begin_frame("foreign frame");
    assert_eq!(
        painter.paint(crate::PaintRequest::new(
            &scene,
            &mut foreign_frame,
            &probe.target,
            probe.viewport,
        )),
        Err(ScenePaintError::DeviceMismatch { expected, found })
    );
    let foreign_target = __framework::render_target(
        &other,
        __framework::target_view(&probe.target).clone(),
        wgpu::TextureFormat::Rgba8Unorm,
        FrameProbe::SIZE,
    );
    let mut frame = probe.gpu.begin_frame("foreign target");
    assert_eq!(
        painter.paint(crate::PaintRequest::new(
            &scene,
            &mut frame,
            &foreign_target,
            probe.viewport,
        )),
        Err(ScenePaintError::DeviceMismatch { expected, found })
    );

    let registry = HostTextureRegistry::new();
    let stale = other
        .create_texture(&nana_gpu::GpuTextureDescriptor {
            label: Some("stale host texture"),
            width: 4,
            height: 4,
            format: GpuTextureFormat::RGBA8_UNORM,
            usage: nana_gpu::GpuTextureUsages::SAMPLED,
        })
        .unwrap();
    registry.register(
        "preview",
        crate::HostTexture::new(&stale),
        4,
        4,
        crate::HostTextureAlphaMode::Opaque,
    );
    let mut child = host_texture_child(1, 99, 0.0, 0.0, 32.0, 32.0, "preview");
    child.parent = None;
    let mut scene = UiScene::new();
    scene.apply_delta([child], []);
    let id = scene.frame_plan().unwrap().custom_nodes[0];
    assert_eq!(
        painter.paint(
            crate::PaintRequest::new(&scene, &mut frame, &probe.target, probe.viewport)
                .host_textures(&registry),
        ),
        Err(ScenePaintError::StaleHostTexture(id))
    );
}

/// Rebuilding a rolled-back window is not closing it: the fetch host the host
/// installed once keeps serving the window's remote images.
/// When the bindings a target holds for images are dropped: after an image
/// is published and after the painted document's egress changes, for the
/// quads' and the host textures' alike, and not otherwise.
#[test]
fn a_targets_image_bindings_go_with_a_published_image_or_another_egress() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut masked = UiScene::new();
    masked.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [1.0, 0.0, 0.0, 1.0],
            nana_ui_scene::QuadSurfacePaint {
                mask: Some(nana_ui_core::MaskImage::Url(alpha_split_mask_png_data_url())),
                ..Default::default()
            },
        )],
        [],
    );
    let (hosted, registry, _layer, _) =
        runtime_button_over_host_texture_scene(&device, &queue, format);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (_texture, view) = test_copy_target(&device, format, 64, 64);
    let (quads, textures) = (RenderTargetId(11), RenderTargetId(12));
    let mut held: [Vec<wgpu::BindGroup>; 2] = [Vec::new(), Vec::new()];
    let mut frame = |painter: &mut SceneWgpuPainter| {
        for (id, scene, registry) in [(quads, &masked, None), (textures, &hosted, Some(&registry))]
        {
            let mut encoder = device.create_command_encoder(&Default::default());
            painter
                .paint_target_encoder(id, scene, &mut encoder, &view, viewport, registry, None)
                .unwrap();
            queue.submit([encoder.finish()]);
        }
        let now = [
            painter.targets[&quads].quads.image_bindings(),
            GpuTexturePipeline::target_image_bindings(&painter.targets[&textures].host_textures),
        ];
        let say = |was: &Vec<wgpu::BindGroup>, is: &Vec<wgpu::BindGroup>| {
            if is.is_empty() {
                "none"
            } else if was == is {
                "kept"
            } else {
                "new"
            }
        };
        let line = format!(
            "quad image {}, host texture {}",
            say(&held[0], &now[0]),
            say(&held[1], &now[1])
        );
        held = now;
        line
    };
    let mut trace = vec![frame(&mut painter), frame(&mut painter)];
    painter.core.image_revision = painter.core.image_revision.wrapping_add(1);
    trace.extend([frame(&mut painter), frame(&mut painter)]);
    painter.set_resource_fetch_host(Some(super::image_url::loopback_fetch_host()));
    trace.extend([frame(&mut painter), frame(&mut painter)]);
    assert_eq!(
        trace,
        [
            "quad image new, host texture new",
            "quad image kept, host texture kept",
            "quad image new, host texture new",
            "quad image kept, host texture kept",
            "quad image new, host texture new",
            "quad image kept, host texture kept",
        ]
    );

    // The one way they go drops all three kinds, a mesh's patterns included.
    let bound = |painter: &SceneWgpuPainter, id| {
        let target = &painter.targets[&id];
        [
            target.quads.image_bindings().len(),
            target.meshes.image_bindings(),
            GpuTexturePipeline::target_image_bindings(&target.host_textures).len(),
        ]
    };
    for id in [quads, textures] {
        super::mesh::bind_pattern_for_test(
            &painter.core.meshes,
            &mut painter.targets.get_mut(&id).unwrap().meshes,
            &device,
            "pattern.png",
        );
    }
    assert_eq!(bound(&painter, quads), [1, 1, 0]);
    assert_eq!(bound(&painter, textures), [0, 1, 1]);
    for id in [quads, textures] {
        painter
            .targets
            .get_mut(&id)
            .unwrap()
            .invalidate_image_bindings();
        assert_eq!(bound(&painter, id), [0, 0, 0]);
    }
}

#[test]
fn a_rolled_back_target_keeps_the_fetch_host() {
    let probe = FrameProbe::new();
    let scene = label_scene("Fetch");
    let mut painter = probe.painter();
    let host = super::image_url::loopback_fetch_host();
    painter.set_resource_fetch_host(Some(host.clone()));
    let id = RenderTargetId(5);
    let paint = |painter: &mut SceneWgpuPainter, label| {
        let mut frame = probe.gpu.begin_frame(label);
        painter
            .paint(
                crate::PaintRequest::new(&scene, &mut frame, &probe.target, probe.viewport)
                    .target_id(id),
            )
            .unwrap();
        frame
    };
    paint(&mut painter, "painted").submit();
    drop(paint(&mut painter, "dropped"));
    paint(&mut painter, "rebuilt").submit();
    assert!(
        egress_of(painter.core.fetch_host.as_ref()) == egress_of(Some(&host)),
        "the rollback must not release the window's fetch host"
    );
}

/// Plain sRGB stops of a CSS gradient interpolate in sRGB, as a browser
/// blends them: black to white is 50% grey halfway, not the 73% a linear
/// blend shows.
#[test]
fn a_css_gradient_of_plain_srgb_stops_is_grey_halfway() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let stop = |position: f32, value: f32| nana_ui_core::GradientStop {
        position,
        color: [value, value, value, 1.0].into(),
    };
    let surface = nana_ui_scene::QuadSurfacePaint {
        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                angle_deg: 180.0,
                stops: vec![stop(0.0, 0.0), stop(1.0, 1.0)],
            }),
        )),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [paint_surface_quad_node(
            1,
            0.0,
            0.0,
            64.0,
            64.0,
            [0.0, 0.0, 0.0, 0.0],
            surface,
        )],
        [],
    );
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui srgb gradient midpoint"),
    });
    painter
        .paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, encoder, &texture, 64, 64);
    // Row 32's centre sits at t = 32.5 / 64: that much of the way in sRGB.
    // The target stores linear values.
    let middle = pixel(&pixels, 64, 32, 32);
    let srgb: f32 = 32.5 / 64.0;
    let expected = ((srgb + 0.055) / 1.055).powf(2.4) * 255.0;
    assert!(
        (f32::from(middle[1]) - expected).abs() <= 3.0,
        "halfway must be about {expected:.0}, got {middle:?}"
    );
    drop(texture);
}

/// Text authored in a colour space of its own paints the same colour as the
/// equal sRGB text: the two only differ in how the colour reaches the run.
#[test]
fn text_in_linear_sc_rgb_paints_like_the_equal_srgb_text() {
    use nana_ui_runtime::PaintText;
    let paint = |color: nana_ui_runtime::PaintColor| {
        paint_one_painter(
            PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
                cx.fill_path(&full_rect(160.0, 40.0), [1.0, 1.0, 1.0, 1.0]);
                cx.text(
                    LayoutBox {
                        x: 4.0,
                        y: 4.0,
                        width: 152.0,
                        height: 32.0,
                    },
                    PaintText::new("█████").size(24.0).paint(color),
                );
            }),
            160,
            40,
        )
    };
    let srgb = paint(nana_ui_runtime::PaintColor::Rgba([0.8, 0.2, 0.1, 0.4]));
    let (channels, alpha) = nana_ui_core::PaintColor::srgb([0.8, 0.2, 0.1, 0.4]).to_linear_sc_rgb();
    let linear = paint(nana_ui_runtime::PaintColor::Authoring(
        nana_ui_core::PaintColor::LinearScRgb { channels, alpha },
    ));
    let worst = srgb
        .iter()
        .zip(&linear)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(worst <= 2, "the two paths disagree by {worst}");
}

/// `mask-image: linear-gradient(90deg, …)` with white stops at these
/// `(position, alpha)` pairs.
fn left_to_right_mask(stops: &[(f32, f32)]) -> nana_ui_core::MaskImage {
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient, MaskImage};
    MaskImage::Gradient(CssGradient::Linear(LinearGradient {
        angle_deg: 90.0,
        stops: stops
            .iter()
            .map(|&(position, alpha)| GradientStop {
                position,
                color: [1.0, 1.0, 1.0, alpha].into(),
            })
            .collect(),
    }))
}

#[test]
fn a_masked_node_fades_its_painted_fill_exactly_as_its_own_background() {
    let mask = left_to_right_mask(&[(0.0, 0.0), (1.0, 1.0)]);
    let background = paint_styled_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| cx.draw_default()),
        [120.0, 20.0],
        120,
        20,
        |layout| {
            layout.paint_colors.background =
                Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0]));
            layout.paint.mask = Some(mask.clone());
        },
    );
    let fill = |mask: Option<nana_ui_core::MaskImage>| {
        paint_styled_painter(
            PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
                // A rectangle: unmasked, this is the quad shortcut.
                cx.fill_path(&full_rect(120.0, 20.0), [1.0, 1.0, 1.0, 1.0]);
            }),
            [120.0, 20.0],
            120,
            20,
            |layout| layout.paint.mask = mask,
        )
    };
    let painted = fill(Some(mask.clone()));
    let unmasked = fill(None);
    let at = |pixels: &[u8], x| pixel(pixels, 120, x, 10);
    // Inside the box: a mesh's edge pixel is anti-aliased where a quad's is
    // not, mask or no mask.
    for x in (1..119).step_by(7) {
        assert!(
            distance(at(&painted, x), at(&background, x)) <= 2,
            "x={x}: painted {:?}, background {:?}",
            at(&painted, x),
            at(&background, x)
        );
        assert_eq!(at(&unmasked, x)[0], 255, "unmasked stays solid at {x}");
    }
    assert!(at(&painted, 2)[0] < 16, "faded out: {:?}", at(&painted, 2));
    assert!(
        at(&painted, 117)[0] > 240,
        "faded in: {:?}",
        at(&painted, 117)
    );
    assert_eq!(at(&unmasked, 2)[0], 255);
    let row: Vec<u8> = (0..120).step_by(10).map(|x| at(&painted, x)[0]).collect();
    assert!(row.windows(2).all(|w| w[0] < w[1]), "rises: {row:?}");
}

#[test]
fn a_painted_shadow_takes_its_nodes_mask_and_keeps_the_end_value_past_the_box() {
    use nana_ui_runtime::PaintShadow;
    // The glow NanaLive draws: a capsule's shadow, faded in from the middle.
    let glow = |mask: Option<nana_ui_core::MaskImage>| {
        paint_styled_painter(
            PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
                let mut capsule = nana_ui_runtime::PaintPath::new();
                capsule.rounded_rect(
                    LayoutBox {
                        x: 20.0,
                        y: 12.0,
                        width: 98.0,
                        height: 16.0,
                    },
                    [8.0; 4],
                );
                cx.shadow(
                    &capsule,
                    PaintShadow::Custom {
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                        offset: [0.0, 0.0],
                        blur: 8.0,
                        spread: 0.0,
                        inset: false,
                    },
                );
            }),
            [120.0, 40.0],
            160,
            40,
            |layout| layout.paint.mask = mask,
        )
    };
    let masked = glow(Some(left_to_right_mask(&[
        (0.0, 0.0),
        (0.5, 0.0),
        (0.85, 1.0),
        (1.0, 1.0),
    ])));
    let plain = glow(None);
    let at = |pixels: &[u8], x, y| pixel(pixels, 160, x, y)[0];
    // A few px off the capsule. Where the mask is clear, the glow is gone;
    // it was there unmasked.
    for (x, y) in [(17, 20), (60, 9), (40, 31)] {
        assert!(at(&plain, x, y) > 24, "unmasked glow at ({x}, {y})");
        assert!(
            at(&masked, x, y) <= 1,
            "masked at ({x}, {y}): {}",
            at(&masked, x, y)
        );
    }
    // Where it is opaque, the glow is untouched — also past the node's right
    // edge (x = 120), where the mask holds its last stop. Unmasked, the
    // rounded rectangle's shadow is the analytic quad; masked, it is the
    // blurred mesh the path shader masks, which agree within a few percent.
    for (x, y) in [(108, 9), (119, 20), (121, 20), (120, 14)] {
        assert!(at(&plain, x, y) > 24, "unmasked glow at ({x}, {y})");
        assert!(
            at(&masked, x, y).abs_diff(at(&plain, x, y)) <= 2 + at(&plain, x, y) / 12,
            "({x}, {y}): masked {} vs plain {}",
            at(&masked, x, y),
            at(&plain, x, y)
        );
    }
}

#[test]
fn a_painted_image_on_a_masked_node_fades_as_a_painted_fill_does() {
    let url = green_image_url();
    let mask = left_to_right_mask(&[(0.0, 0.0), (1.0, 1.0)]);
    let image = paint_styled_painter(
        PaintFn(move |cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.image(
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 120.0,
                    height: 20.0,
                },
                url.clone(),
                nana_ui_runtime::ImageFit::Fill,
                0.0,
            );
        }),
        [120.0, 20.0],
        120,
        20,
        |layout| layout.paint.mask = Some(mask.clone()),
    );
    let fill = paint_styled_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(&full_rect(120.0, 20.0), [0.0, 1.0, 0.0, 1.0]);
        }),
        [120.0, 20.0],
        120,
        20,
        |layout| layout.paint.mask = Some(mask),
    );
    for x in (1..119).step_by(7) {
        let (image, fill) = (pixel(&image, 120, x, 10), pixel(&fill, 120, x, 10));
        assert!(
            distance(image, fill) <= 3,
            "x={x}: image {image:?}, fill {fill:?}"
        );
    }
    assert!(pixel(&image, 120, 2, 10)[1] < 16);
    assert!(pixel(&image, 120, 117, 10)[1] > 240);
}

#[test]
fn a_painted_fill_matches_the_background_under_angled_and_radial_masks() {
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient, MaskImage, RadialGradient};
    let stops = || {
        [(0.0, 1.0), (0.4, 0.7), (1.0, 0.0)]
            .iter()
            .map(|&(position, alpha)| GradientStop {
                position,
                color: [1.0, 1.0, 1.0, alpha].into(),
            })
            .collect::<Vec<_>>()
    };
    let masks = [
        MaskImage::Gradient(CssGradient::Linear(LinearGradient {
            angle_deg: 30.0,
            stops: stops(),
        })),
        MaskImage::Gradient(CssGradient::Radial(RadialGradient {
            circle: true,
            center: [LengthSpec::Percent(30.0), LengthSpec::Px(10.0)],
            stops: stops(),
        })),
        MaskImage::Gradient(CssGradient::Radial(RadialGradient {
            circle: false,
            center: [LengthSpec::Percent(60.0), LengthSpec::Percent(50.0)],
            stops: stops(),
        })),
    ];
    for mask in masks {
        let background = paint_styled_painter(
            PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| cx.draw_default()),
            [100.0, 40.0],
            100,
            40,
            |layout| {
                layout.paint_colors.background =
                    Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0]));
                layout.paint.mask = Some(mask.clone());
            },
        );
        let painted = paint_styled_painter(
            PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
                cx.fill_path(&full_rect(100.0, 40.0), [1.0, 1.0, 1.0, 1.0]);
            }),
            [100.0, 40.0],
            100,
            40,
            |layout| layout.paint.mask = Some(mask.clone()),
        );
        let mut spread = (255u8, 0u8);
        for y in (1..39).step_by(5) {
            for x in (1..99).step_by(6) {
                let (a, b) = (pixel(&painted, 100, x, y), pixel(&background, 100, x, y));
                assert!(
                    distance(a, b) <= 2,
                    "{mask:?} at ({x}, {y}): {a:?} vs {b:?}"
                );
                spread = (spread.0.min(b[0]), spread.1.max(b[0]));
            }
        }
        assert!(spread.1 - spread.0 > 100, "{mask:?} varies: {spread:?}");
    }
}

/// `mask-image: linear-gradient(90deg, transparent, black 50%)`: black
/// stops, opaque over the right half.
fn black_fade_in_mask() -> nana_ui_core::MaskImage {
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient, MaskImage};
    MaskImage::Gradient(CssGradient::Linear(LinearGradient {
        angle_deg: 90.0,
        stops: [(0.0, 0.0), (0.5, 1.0), (1.0, 1.0)]
            .iter()
            .map(|&(position, alpha)| GradientStop {
                position,
                color: [0.0, 0.0, 0.0, alpha].into(),
            })
            .collect(),
    }))
}

#[test]
fn a_gradient_mask_takes_the_stops_alpha_not_their_luminance() {
    // CSS `mask-mode: match-source` reads a gradient mask by its alpha: the
    // opaque black half shows the node fully, the transparent end hides it.
    let background = paint_styled_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| cx.draw_default()),
        [120.0, 20.0],
        120,
        20,
        |layout| {
            layout.paint_colors.background =
                Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0]));
            layout.paint.mask = Some(black_fade_in_mask());
        },
    );
    let painted = paint_styled_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            cx.fill_path(&full_rect(120.0, 20.0), [1.0, 1.0, 1.0, 1.0]);
        }),
        [120.0, 20.0],
        120,
        20,
        |layout| layout.paint.mask = Some(black_fade_in_mask()),
    );
    for (label, pixels) in [("background", &background), ("painted", &painted)] {
        let at = |x| pixel(pixels, 120, x, 10)[0];
        assert!(at(2) < 16, "{label} faded out at the left: {}", at(2));
        for x in [64, 80, 100, 117] {
            assert!(at(x) > 240, "{label} fully shown at x={x}: {}", at(x));
        }
        let row: Vec<u8> = (0..60).step_by(10).map(at).collect();
        assert!(
            row.windows(2).all(|w| w[0] < w[1]),
            "{label} rises: {row:?}"
        );
    }
}

#[test]
fn a_host_texture_gradient_mask_takes_the_stops_alpha_not_their_luminance() {
    let pixels = paint_masked_host_texture(black_fade_in_mask());
    let left = pixel(&pixels, 64, 1, 32);
    assert!(
        left[2] > 230 && left[0] < 24,
        "transparent end reveals clear blue {left:?}"
    );
    for x in [40, 56, 62] {
        let shown = pixel(&pixels, 64, x, 32);
        assert!(
            shown[0] > 240 && shown[2] < 16,
            "opaque black end shows the texture at x={x}: {shown:?}"
        );
    }
}

/// A painter's adjacent solid boxes go out as one batch primitive and paint
/// exactly what they painted one primitive each: same order, same blending.
mod painted_quad_runs {
    use super::*;
    use nana_ui_runtime::{BoxPaint, PaintContext, Painter, Stack};

    /// Overlapping boxes, the later ones translucent, so a reordered or
    /// double-blended box shows. `radius` per box: unequal neighbours never
    /// share a primitive.
    struct Boxes(fn(usize) -> f32);

    const COLORS: [[f32; 4]; 4] = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 0.5],
        [0.0, 1.0, 0.0, 0.5],
        [1.0, 1.0, 1.0, 0.25],
    ];

    impl Painter for Boxes {
        fn paint(&self, cx: &mut PaintContext<'_>) {
            for (index, color) in COLORS.into_iter().enumerate() {
                let at = 6.0 + index as f32 * 6.0;
                cx.rounded_rect(
                    LayoutBox {
                        x: at,
                        y: at,
                        width: 30.0,
                        height: 30.0,
                    },
                    (self.0)(index),
                    BoxPaint::fill(color),
                );
            }
        }

        fn paint_key(&self) -> u64 {
            0
        }
    }

    fn scene(boxes: Boxes) -> UiScene {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let root = context
            .create_component(
                document,
                Stack::column(0.0)
                    .width(LengthSpec::Px(64.0))
                    .height(LengthSpec::Px(64.0))
                    .painter(boxes),
            )
            .unwrap();
        let ids = [root.stable_id()];
        context.resolve_styles(&ids).unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(64.0, 64.0))
            .unwrap();
        let mut scene = UiScene::new();
        scene.apply_delta(context.world().extract_document(document), []);
        scene
    }

    fn kinds(scene: &UiScene) -> (usize, usize) {
        scene
            .primitives()
            .fold((0, 0), |(quads, batches), p| match &p.kind {
                ScenePrimitiveKind::Quad { .. } => (quads + 1, batches),
                ScenePrimitiveKind::QuadColorBatch { .. } => (quads, batches + 1),
                _ => (quads, batches),
            })
    }

    #[test]
    fn a_run_of_boxes_paints_as_one_batch_with_the_same_pixels() {
        let run = scene(Boxes(|_| 4.0));
        // A hair of difference in every other corner keeps each box apart.
        let apart = scene(Boxes(|index| 4.0 + (index % 2) as f32 * 1e-3));
        assert_eq!(kinds(&run), (0, 1), "the four boxes share one primitive");
        assert_eq!(kinds(&apart), (4, 0), "unequal corners never share");

        let (device, queue) = test_device();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let mut paint = |scene: &UiScene| {
            paint_scene_rgba(
                &device,
                &queue,
                &mut painter,
                scene,
                [64.0; 2],
                [64; 2],
                1.0,
            )
        };
        let (run, apart) = (paint(&run), paint(&apart));
        let worst = run
            .as_chunks::<4>()
            .0
            .iter()
            .zip(apart.as_chunks::<4>().0)
            .map(|(a, b)| distance(*a, *b))
            .max()
            .unwrap();
        assert!(worst <= 1, "batched and separate boxes differ by {worst}");
        // Where all four overlap, each translucent box blends over the last.
        let mut expected = [0.0f32; 3];
        for color in COLORS {
            for channel in 0..3 {
                expected[channel] =
                    expected[channel] * (1.0 - color[3]) + color[channel] * color[3];
            }
        }
        let center = pixel(&run, 64, 30, 30);
        for channel in 0..3 {
            let want = (expected[channel] * 255.0).round() as i32;
            assert!(
                (i32::from(center[channel]) - want).abs() <= 2,
                "channel {channel}: {center:?} against {expected:?}"
            );
        }
    }
}

/// A 64 px square filled blue, its background shaded by a material that
/// paints green. `tag` keeps each test's program, and so its pipeline, apart.
fn green_material_square(tag: &str) -> UiScene {
    let material = nana_ui_core::MaterialRef::new(nana_ui_core::MaterialProgram::new(format!(
        "// {tag}\nfn material(i:MaterialInput)->vec4<f32>{{return vec4<f32>(0.,1.,0.,1.);}}"
    )));
    let mut scene = UiScene::new();
    scene.apply_delta(
        [extracted_div(
            1,
            &[],
            0.0,
            0.0,
            64.0,
            64.0,
            nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                paint: nana_ui_core::PaintStyle {
                    background_material: Some(material),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            },
            Some([0.0, 0.0, 1.0, 1.0]),
        )],
        [],
    );
    scene
}

/// The square's centre as `painter` paints `scene`.
fn square_centre(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    painter: &mut SceneWgpuPainter,
    scene: &UiScene,
) -> [u8; 4] {
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (texture, view) = test_copy_target(device, format, 64, 64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui material compile"),
    });
    painter
        .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(device, queue, encoder, &texture, 64, 64);
    pixel(&pixels, 64, 32, 32)
}

fn is_blue(color: [u8; 4]) -> bool {
    color[0] < 40 && color[1] < 40 && color[2] > 200
}

#[cfg(feature = "runtime-wgsl")]
fn is_green(color: [u8; 4]) -> bool {
    color[0] < 40 && color[1] > 200 && color[2] < 40
}

/// A hosted painter does not hold its frame for the driver: the first frame
/// paints the square natively, the waker says when a material pipeline is
/// ready, and the frame after paints it shaded, a revision later. The square
/// compiles one pipeline per sample count, each once.
#[cfg(feature = "runtime-wgsl")]
#[test]
fn a_painter_with_a_material_waker_paints_natively_until_the_material_compiles() {
    let (device, queue) = test_device();
    let scene = green_material_square("waker");
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let (ready, woken) = std::sync::mpsc::channel();
    let ready = std::sync::Mutex::new(ready);
    painter.set_material_waker(Arc::new(move || {
        let _ = ready.lock().unwrap().send(());
    }));
    let revision = painter.image_revision();
    let first = square_centre(&device, &queue, &mut painter, &scene);
    assert!(
        is_blue(first),
        "painted natively while compiling: {first:?}"
    );
    let mut wakes = 0;
    loop {
        woken
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the waker says a pipeline is ready");
        wakes += 1;
        let next = square_centre(&device, &queue, &mut painter, &scene);
        if is_green(next) {
            break;
        }
        assert!(
            is_blue(next),
            "native until its pipeline is ready: {next:?}"
        );
        assert!(wakes < 2, "two pipelines, and still not shaded");
    }
    assert_ne!(
        painter.image_revision(),
        revision,
        "retained outputs see the frame changed"
    );
    for _ in 0..3 {
        let again = square_centre(&device, &queue, &mut painter, &scene);
        assert!(is_green(again), "and keeps shading it: {again:?}");
    }
    while woken
        .recv_timeout(std::time::Duration::from_millis(500))
        .is_ok()
    {
        wakes += 1;
    }
    assert!(
        wakes <= 2,
        "each pipeline compiles once, woke {wakes} times"
    );
}

/// With no waker nothing would paint again for a pipeline compiled in the
/// background: an offscreen painter compiles on the frame that needs it.
#[cfg(feature = "runtime-wgsl")]
#[test]
fn a_painter_without_a_material_waker_shades_its_first_frame() {
    let (device, queue) = test_device();
    let scene = green_material_square("no waker");
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let first = square_centre(&device, &queue, &mut painter, &scene);
    assert!(is_green(first), "the material shades it at once: {first:?}");
}

#[cfg(not(feature = "runtime-wgsl"))]
#[test]
fn a_painter_without_runtime_wgsl_falls_back_to_native_paint() {
    let (device, queue) = test_device();
    let scene = green_material_square("no runtime wgsl");
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let first = square_centre(&device, &queue, &mut painter, &scene);
    assert!(
        is_blue(first),
        "without runtime-wgsl, custom WGSL material falls back to native fill: {first:?}"
    );
}

/// A window's first frame compiles no pipeline of its own: the painter built
/// its dest's blits and group composites, and the subpixel text program,
/// beside its other pipeline families, and the frame draws with those.
#[test]
fn a_new_painter_holds_the_pipelines_its_first_frame_draws_with() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let built = painter
        .core
        .dest_pipelines
        .clone()
        .expect("the dest pipelines are built with the painter");
    assert!(painter.default_target().is_none(), "before any frame");
    let subpixel = device
        .features()
        .contains(wgpu::Features::DUAL_SOURCE_BLENDING);
    assert_eq!(
        painter.core.text.subpixel_prewarmed(),
        subpixel,
        "the subpixel program is compiled ahead wherever it can run"
    );
    let mut scene = UiScene::new();
    scene.apply_delta(
        [extracted_div(
            1,
            &[],
            0.0,
            0.0,
            64.0,
            64.0,
            nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            },
            Some([0.0, 0.0, 1.0, 1.0]),
        )],
        [],
    );
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("nana-ui subpixel prewarm"),
    });
    let (tex, view) = test_copy_target(&device, format, 64, 64);
    painter
        .paint_encoder_with_options(
            &scene,
            &mut enc,
            &view,
            ScenePaintViewport {
                logical_size: [64.0, 64.0],
                physical_size: [64, 64],
                scale_factor: 1.0,
                scene_origin: [0.0, 0.0],
                target_origin: [0.0, 0.0],
                clear_color: [0.0, 0.0, 0.0, 1.0],
                clear: true,
            },
            super::ScenePaintOptions {
                text_aa: Some(SubpixelOrder::Rgb),
                ..Default::default()
            },
            None,
            None,
        )
        .unwrap();
    let pixels = readback_rgba(&device, &queue, enc, &tex, 64, 64);
    let centre = pixel(&pixels, 64, 32, 32);
    assert!(is_blue(centre), "the frame paints: {centre:?}");
    assert!(
        painter
            .default_target()
            .and_then(|t| t.dest.as_ref())
            .expect("the first frame made its dest")
            .draws_with(&built),
        "with the painter's own dest pipelines"
    );
    assert!(
        !subpixel || painter.core.text.subpixel_prewarmed(),
        "and its own subpixel program"
    );
}

/// The quad family from its precompiled DXIL paints what it paints from WGSL.
/// Needs a DX12 adapter that takes passthrough shaders (WARP does); run with
/// `--ignored --test-threads=1` after regenerating the DXIL.
#[cfg(target_os = "windows")]
mod precompiled_quads {
    use super::*;

    /// A DX12 device; with `passthrough`, one that runs precompiled stages.
    fn dx12(passthrough: bool) -> nana_gpu::GpuContext {
        let mut descriptor = wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            flags: wgpu::InstanceFlags::empty(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        };
        if let Ok(dxc_path) = std::env::var("NANA_DXC_PATH") {
            descriptor.backend_options.dx12.shader_compiler =
                wgpu::Dx12Compiler::DynamicDxc { dxc_path };
        }
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("a DX12 adapter");
        let wanted = if passthrough {
            wgpu::Features::DUAL_SOURCE_BLENDING | wgpu::Features::PASSTHROUGH_SHADERS
        } else {
            wgpu::Features::DUAL_SOURCE_BLENDING
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("nana-ui precompiled quads"),
            required_features: adapter.features() & wanted,
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .expect("a DX12 device");
        __framework::adopt(adapter, device, queue)
    }

    fn shadow(blur: f32, inset: bool, color: [f32; 4]) -> nana_ui_core::BoxShadowSpec {
        nana_ui_core::BoxShadowSpec {
            offset_x: if inset { 0.0 } else { 4.0 },
            offset_y: if inset { 0.0 } else { 6.0 },
            blur_radius: blur,
            spread_radius: if inset { 0.0 } else { 1.0 },
            color: color.into(),
            inset,
        }
    }

    /// Rounded, bordered, dashed, translucent and shadowed quads.
    fn quads_scene() -> UiScene {
        let style = |background: [f32; 4]| nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(background)),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        let shadowed = |shadow: nana_ui_core::BoxShadowSpec| nana_ui_core::PaintStyle {
            box_shadows: vec![shadow],
            ..Default::default()
        };
        let page = [0.9, 0.9, 0.95, 1.0];
        let blue = [0.2, 0.5, 0.9, 1.0];
        let green = [0.1, 0.7, 0.3, 1.0];
        let white = [1.0, 1.0, 1.0, 1.0];
        let yellow = [0.95, 0.85, 0.3, 1.0];
        let mut scene = UiScene::new();
        scene.apply_delta(
            [
                extracted_div(
                    1,
                    &[2, 3, 4, 5],
                    0.0,
                    0.0,
                    200.0,
                    120.0,
                    style(page),
                    Some(page),
                ),
                extracted_div(
                    2,
                    &[],
                    10.0,
                    10.0,
                    60.0,
                    40.0,
                    {
                        let mut layout = nana_ui_core::LayoutStyle {
                            border_radius: Some(12.0),
                            border_width: Some(3.0),
                            ..style(blue)
                        };
                        layout.paint_colors.border =
                            Some(nana_ui_core::PaintColor::srgb([0.8, 0.1, 0.1, 1.0]));
                        layout
                    },
                    Some(blue),
                ),
                extracted_div(
                    3,
                    &[],
                    90.0,
                    10.0,
                    60.0,
                    40.0,
                    nana_ui_core::LayoutStyle {
                        border_radius: Some(20.0),
                        opacity: Some(0.6),
                        paint: shadowed(shadow(8.0, false, [0.0, 0.0, 0.0, 0.5])).into(),
                        ..style(green)
                    },
                    Some(green),
                ),
                extracted_div(
                    4,
                    &[],
                    10.0,
                    65.0,
                    80.0,
                    40.0,
                    {
                        let mut layout = nana_ui_core::LayoutStyle {
                            border_width: Some(4.0),
                            border_style: Some(nana_ui_core::BorderStyle::Dashed),
                            ..style(white)
                        };
                        layout.paint_colors.border =
                            Some(nana_ui_core::PaintColor::srgb([0.1, 0.1, 0.1, 1.0]));
                        layout
                    },
                    Some(white),
                ),
                extracted_div(
                    5,
                    &[],
                    110.0,
                    65.0,
                    70.0,
                    40.0,
                    nana_ui_core::LayoutStyle {
                        border_radius: Some(8.0),
                        paint: shadowed(shadow(6.0, true, [0.9, 0.2, 0.6, 0.8])).into(),
                        ..style(yellow)
                    },
                    Some(yellow),
                ),
            ],
            [],
        );
        scene
    }

    fn paint(gpu: &nana_gpu::GpuContext, scene: &UiScene) -> Vec<u8> {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut painter = SceneWgpuPainter::new_with_presentation(
            gpu,
            crate::ScenePresentationProfile::raw_linear(__framework::format_from_wgpu(format)),
        );
        let device = __framework::device(gpu);
        let queue = __framework::queue(gpu);
        let viewport = ScenePaintViewport {
            logical_size: [200.0, 120.0],
            physical_size: [200, 120],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let (texture, view) = test_copy_target(device, format, 200, 120);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui precompiled quads"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        readback_rgba(device, queue, encoder, &texture, 200, 120)
    }

    /// An opacity group, and a difference group that reads its backdrop:
    /// the group and group blend families.
    fn groups_scene() -> UiScene {
        let mut blend = translucent_parent(10, &[11, 12], 100.0, 20.0, 80.0, 80.0, 0.8);
        Arc::make_mut(&mut blend.source_style.layout).paint = nana_ui_core::PaintStyle {
            mix_blend: nana_ui_core::MixBlendMode::Difference,
            ..Default::default()
        }
        .into();
        let mut scene = UiScene::new();
        scene.apply_delta(
            [
                colored_quad_node(1, 0.0, 0.0, 200.0, 120.0, [0.2, 0.4, 0.8, 1.0]),
                translucent_parent(2, &[3, 4], 10.0, 20.0, 80.0, 80.0, 0.5),
                colored_quad_child(3, 2, 10.0, 20.0, 50.0, 50.0, [1.0, 0.0, 0.0, 1.0]),
                colored_quad_child(4, 2, 40.0, 50.0, 50.0, 50.0, [0.0, 1.0, 0.0, 1.0]),
                blend,
                colored_quad_child(11, 10, 100.0, 20.0, 50.0, 50.0, [1.0, 0.9, 0.1, 1.0]),
                colored_quad_child(12, 10, 130.0, 50.0, 50.0, 50.0, [0.1, 0.9, 0.9, 1.0]),
            ],
            [],
        );
        scene
    }

    /// A node painting filled and stroked paths: the mesh family.
    fn paths_scene() -> UiScene {
        use nana_ui_runtime::Stack;
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let node = context
            .create_component(
                document,
                Stack::column(0.0)
                    .with_layout(|layout| {
                        layout.width = Some(LengthSpec::Px(200.0));
                        layout.height = Some(LengthSpec::Px(120.0));
                    })
                    .painter(PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
                        let mut disc = nana_ui_runtime::PaintPath::new();
                        disc.ellipse(LayoutBox {
                            x: 20.0,
                            y: 20.0,
                            width: 80.0,
                            height: 80.0,
                        });
                        cx.fill_path(&disc, [0.9, 0.3, 0.2, 1.0]);
                        cx.translate(140.0, 60.0);
                        cx.rotate(0.4);
                        let mut square = nana_ui_runtime::PaintPath::new();
                        square.rect(LayoutBox {
                            x: -30.0,
                            y: -30.0,
                            width: 60.0,
                            height: 60.0,
                        });
                        cx.fill_path(
                            &square,
                            nana_ui_runtime::Gradient::linear([-30.0, 0.0], [30.0, 0.0])
                                .stop(0.0, [0.1, 0.4, 0.9, 1.0])
                                .stop(1.0, [0.9, 0.9, 0.2, 0.7]),
                        );
                    })),
            )
            .unwrap();
        context.resolve_styles(&[node.stable_id()]).unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(200.0, 120.0))
            .unwrap();
        let mut scene = UiScene::new();
        scene.apply_delta(context.world().extract_document(document), []);
        scene
    }

    #[test]
    #[ignore = "needs a DX12 adapter that takes passthrough shaders"]
    fn precompiled_families_paint_what_their_programs_paint() {
        let loaded =
            || super::super::precompiled::tests::LOADED.load(std::sync::atomic::Ordering::Relaxed);
        for (name, scene) in [
            ("quads", quads_scene()),
            ("paths", paths_scene()),
            ("label", label_scene("Precompiled text")),
            ("groups", groups_scene()),
        ] {
            let before = loaded();
            let from_dxil = paint(&dx12(true), &scene);
            // Quad, mesh and text pipelines, the subpixel text one included
            // where the adapter blends two sources.
            assert!(
                loaded() - before >= 10,
                "{name}: the precompiled stages were used ({} pipelines)",
                loaded() - before
            );
            let from_wgsl = paint(&dx12(false), &scene);
            assert!(from_wgsl.chunks(4).any(|pixel| pixel != [0, 0, 0, 255]));
            let differing = from_wgsl
                .chunks(4)
                .zip(from_dxil.chunks(4))
                .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 1))
                .count();
            assert_eq!(differing, 0, "{name}: of {} pixels", from_wgsl.len() / 4);
        }
    }
}

/// A page whose rows a growing box above them pushes down by a fraction of a
/// pixel each frame: each row's record is kept, primitives and all, and
/// drawn where it now stands (`docs/reference/relative-geometry.md`, phase
/// 4). What the painter draws from that scene is, to the pixel, what it
/// draws from a scene built cold from the same layout -- the labels' glyph
/// phase, the buttons' plates and labels, the chips' edges and borders -- at
/// the fractional scales where a translation does not land on whole pixels.
#[test]
fn rows_a_reflow_moves_by_a_fraction_paint_what_a_cold_scene_does() {
    use nana_ui_core::{FlexDirection, LayoutStyle};
    use nana_ui_runtime::LayoutViewport;
    let (device, queue) = test_device();
    let document = DocumentId::new(1).unwrap();
    let id = |raw: u64| StableNodeId::new(raw).unwrap();
    let ticker = id(3);
    let ticker_style = |height: f32| {
        let mut style = NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(200.0)),
                height: Some(LengthSpec::Px(height)),
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        };
        style.set_background(Some(SemanticColorRole::Subtle));
        style
    };
    for scale in [1.0f32, 1.1, 1.2, 1.75] {
        let mut runtime = crate::RuntimeDocument::new(document);
        let mut queue_ = MutationQueue::new();
        queue_.create(id(1), document, NodeKind::Document);
        queue_.create(id(2), document, NodeKind::Element { tag: "div".into() });
        queue_.insert(id(1), id(2), None);
        queue_.set_style(
            id(2),
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(240.0)),
                    direction: Some(FlexDirection::Column),
                    padding_left: Some(LengthSpec::Px(3.3)),
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            },
        );
        queue_.create(ticker, document, NodeKind::Element { tag: "div".into() });
        queue_.insert(id(2), ticker, None);
        queue_.set_style(ticker, ticker_style(4.0));
        let mut buttons = Vec::new();
        for row in 0..4u64 {
            let (row_id, label, chip) = (id(10 + row * 3), id(11 + row * 3), id(12 + row * 3));
            queue_.create(row_id, document, NodeKind::Element { tag: "div".into() });
            queue_.create(label, document, NodeKind::Text);
            queue_.create(chip, document, NodeKind::Element { tag: "div".into() });
            queue_.insert(id(2), row_id, None);
            queue_.insert(row_id, label, None);
            queue_.insert(row_id, chip, None);
            queue_.set_style(
                row_id,
                NodeStyle {
                    layout: Arc::new(LayoutStyle {
                        width: Some(LengthSpec::Px(236.0)),
                        height: Some(LengthSpec::Px(26.4)),
                        direction: Some(FlexDirection::Row),
                        ..LayoutStyle::default()
                    }),
                    ..NodeStyle::default()
                },
            );
            queue_.set_text(
                label,
                TextContent {
                    value: format!("Row {row} label").into(),
                },
            );
            queue_.set_style(
                label,
                NodeStyle::default().foreground(SemanticColorRole::Text),
            );
            let mut chip_style = NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(13.3)),
                    height: Some(LengthSpec::Px(9.7)),
                    margin_left: Some(LengthSpec::Px(2.6)),
                    border_width: Some(1.0),
                    border_radius: Some(3.0),
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            };
            chip_style.set_background(Some(SemanticColorRole::Accent));
            chip_style.set_border(Some(SemanticColorRole::Text));
            queue_.set_style(chip, chip_style);
            buttons.push(row_id);
        }
        runtime.context_mut().commit_mutations(queue_).unwrap();
        for row_id in buttons {
            let button = runtime
                .context_mut()
                .create_detached_component(document, RuntimeButton::new("Go"))
                .unwrap()
                .stable_id();
            let mut attach = MutationQueue::new();
            attach.insert(row_id, button, None);
            runtime.context_mut().commit_mutations(attach).unwrap();
        }
        let logical = [240.0, 160.0];
        let physical = [
            (logical[0] * scale).round() as u32,
            (logical[1] * scale).round() as u32,
        ];
        let viewport = LayoutViewport::new(logical[0], logical[1]);
        let mut shaper = crate::NanaTextShaper::default();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        runtime.flush(viewport, &mut shaper).unwrap();
        paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            runtime.scene(),
            logical,
            physical,
            scale,
        );
        let mut kept = 0;
        for step in 1..8 {
            let mut grow = MutationQueue::new();
            grow.set_style(ticker, ticker_style(4.0 + step as f32 * 0.37));
            runtime.context_mut().commit_mutations(grow).unwrap();
            let update = runtime.flush(viewport, &mut shaper).unwrap();
            kept += usize::from(update.scene.rebuilt_primitives < 4);
            let warm = paint_scene_rgba(
                &device,
                &queue,
                &mut painter,
                runtime.scene(),
                logical,
                physical,
                scale,
            );
            let mut cold = UiScene::new();
            cold.apply_delta(runtime.context().world().extract_document(document), []);
            let mut cold_painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
            let fresh = paint_scene_rgba(
                &device,
                &queue,
                &mut cold_painter,
                &cold,
                logical,
                physical,
                scale,
            );
            let differing = (0..physical[1])
                .flat_map(|y| (0..physical[0]).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    pixel(&warm, physical[0], x, y) != pixel(&fresh, physical[0], x, y)
                })
                .collect::<Vec<_>>();
            assert!(
                differing.is_empty(),
                "at {scale}x, {} px down, {} pixels differ from a cold scene, the first at {:?}",
                step as f32 * 0.37,
                differing.len(),
                differing.first()
            );
        }
        assert!(
            kept > 0,
            "the rows moved as kept records, not rebuilt ones, at {scale}x"
        );
    }
}

/// The stage pane shape: a window-sized rounded container and a rounded frame
/// that only clip, over a host texture. They have nothing to draw; shading them
/// cost two window-sized fragment passes on every frame.
#[test]
fn boxes_with_nothing_to_paint_add_no_draw_and_no_pixel() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let paint = |empty_boxes: bool| {
        let mut painter = SceneWgpuPainter::for_test(format);
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mut layout = MutationQueue::new();
        if empty_boxes {
            for (x, y, w, h) in [(0.0, 0.0, 64.0, 64.0), (4.0, 4.0, 56.0, 56.0)] {
                let empty = context
                    .create_component(
                        document,
                        nana_ui_runtime::Stack::column(0.0)
                            .with_layout(|l| l.border_radius = Some(12.0)),
                    )
                    .unwrap();
                write_box(&mut layout, empty.stable_id(), x, y, w, h);
            }
        }
        let preview = context
            .create_component(document, GpuTextureView::new("stage"))
            .unwrap();
        write_box(&mut layout, preview.stable_id(), 8.0, 8.0, 48.0, 48.0);
        context.commit_mutations(layout).unwrap();
        let scene = commit_scene(&mut context);
        let view = solid_texture_view(&device, &queue, format, 48, 48, wgpu::Color::GREEN);
        let registry = register_host_texture("stage", &view, 48, 48);
        let (target, target_view) = test_copy_target(&device, format, 64, 64);
        let viewport = ScenePaintViewport {
            logical_size: [64.0, 64.0],
            physical_size: [64, 64],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                &scene,
                &mut encoder,
                &target_view,
                viewport,
                Some(&registry),
                None,
            )
            .unwrap();
        let pixels = readback_rgba(&device, &queue, encoder, &target, 64, 64);
        let work = painter.last_gpu_work().expect("painted frame records work");
        drop(view);
        (pixels, work.draw_calls)
    };
    let (bare, bare_draws) = paint(false);
    let (boxed, boxed_draws) = paint(true);
    assert_eq!(boxed_draws, bare_draws, "empty boxes must not draw");
    assert_eq!(boxed, bare, "empty boxes must not change a pixel");
}

#[test]
fn material_textures_share_across_parameter_updates_and_drop_when_removed() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let program = nana_ui_core::MaterialProgram::new(
        "// material_texture_lifecycle\nfn material(i:MaterialInput)->vec4<f32>{return textureSample(material_texture_0,material_sampler,i.uv)*material_parameters[0];}",
    );
    let pixels: std::sync::Arc<[u8]> = vec![255u8; 64 * 64 * 4].into();
    let weak_pixels = std::sync::Arc::downgrade(&pixels);
    let tex = nana_ui_core::MaterialTexture {
        size: [64, 64],
        rgba: pixels,
    };
    let mat_v1 = nana_ui_core::MaterialRef::new(program)
        .with_textures(std::sync::Arc::from([tex]))
        .with_parameters(std::sync::Arc::from([[1.0, 0.5, 0.25, 1.0]]));

    let make_scene = |material: Option<nana_ui_core::MaterialRef>| {
        let mut scene = UiScene::new();
        scene.apply_delta(
            [extracted_div(
                1,
                &[],
                0.0,
                0.0,
                64.0,
                64.0,
                nana_ui_core::LayoutStyle {
                    paint_colors: nana_ui_core::PaintColorSlots {
                        background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
                        ..Default::default()
                    }
                    .into(),
                    paint: nana_ui_core::PaintStyle {
                        background_material: material,
                        ..Default::default()
                    }
                    .into(),
                    ..Default::default()
                },
                Some([1.0, 1.0, 1.0, 1.0]),
            )],
            [],
        );
        scene
    };

    let scene_v1 = make_scene(Some(mat_v1.clone()));
    let _ = square_centre(&device, &queue, &mut painter, &scene_v1);
    let first_upload = painter.last_gpu_work().unwrap().gpu_upload_bytes;
    assert!(
        first_upload >= 64 * 64 * 4,
        "initial material paint uploads its 64x64 RGBA texture ({first_upload} B)"
    );

    let mat_v2 = mat_v1.with_parameters(std::sync::Arc::from([[0.25, 1.0, 0.5, 1.0]]));
    drop(scene_v1);
    let scene_v2 = make_scene(Some(mat_v2));
    let _ = square_centre(&device, &queue, &mut painter, &scene_v2);
    let update_upload = painter.last_gpu_work().unwrap().gpu_upload_bytes;
    assert!(
        update_upload < 1024,
        "updating material parameters must reuse the uploaded texture instead of re-uploading 16 KiB (got {update_upload} B)"
    );
    assert!(
        weak_pixels.strong_count() > 0,
        "live material keeps its texture alive"
    );

    drop(scene_v2);
    let plain_scene = make_scene(None);
    let _ = square_centre(&device, &queue, &mut painter, &plain_scene);
    assert_eq!(
        weak_pixels.strong_count(),
        0,
        "removing the last material quad must release both the binding and MaterialDevice::images cache"
    );
}

#[test]
fn backdrop_scratch_and_dest_groups_right_size_and_reclaim_when_idle() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let viewport = ScenePaintViewport {
        logical_size: [512.0, 512.0],
        physical_size: [512, 512],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (_texture, view) = test_copy_target(&device, format, 512, 512);

    let mut blend_group = translucent_parent(10, &[11, 12], 0.0, 0.0, 64.0, 64.0, 0.7);
    Arc::make_mut(&mut blend_group.source_style.layout).paint = nana_ui_core::PaintStyle {
        mix_blend: nana_ui_core::MixBlendMode::Difference,
        ..Default::default()
    }
    .into();

    let mut active = UiScene::new();
    active.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 512.0, 512.0, [0.2, 0.4, 0.8, 1.0]),
            frost_quad_node_with_fill(
                2,
                16.0,
                16.0,
                32.0,
                32.0,
                [1.0, 1.0, 1.0, 0.1],
                nana_ui_core::BackdropFilter {
                    blur_radius: 4.0,
                    saturate: 1.0,
                },
            ),
            blend_group,
            colored_quad_child(11, 10, 0.0, 0.0, 40.0, 40.0, [1.0, 0.0, 0.0, 1.0]),
            colored_quad_child(12, 10, 20.0, 20.0, 40.0, 40.0, [0.0, 1.0, 0.0, 1.0]),
        ],
        [],
    );

    let paint_once = |painter: &mut SceneWgpuPainter, scene: &UiScene| {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui-reclaim-test"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
    };

    paint_once(&mut painter, &active);
    let scratch = painter
        .default_target()
        .unwrap()
        .backdrop
        .as_ref()
        .and_then(|backdrop| backdrop.scratch_size())
        .expect("backdrop scratch allocated");
    assert!(
        scratch[0] <= 128 && scratch[1] <= 128,
        "32x32 frosted card on 512x512 target must right-size ping/pong to <= 128x128, got {scratch:?}"
    );
    let dest = painter
        .default_target()
        .unwrap()
        .dest
        .as_ref()
        .expect("dest target");
    assert!(dest.group_layer_count() >= 1);
    assert!(dest.has_reading_blend());

    let mut plain = UiScene::new();
    plain.apply_delta(
        [colored_quad_node(
            1,
            0.0,
            0.0,
            512.0,
            512.0,
            [0.2, 0.4, 0.8, 1.0],
        )],
        [],
    );
    for _ in 0..120 {
        paint_once(&mut painter, &plain);
    }
    assert_eq!(
        painter
            .default_target()
            .unwrap()
            .backdrop
            .as_ref()
            .and_then(|backdrop| backdrop.scratch_size()),
        None,
        "idle backdrop scratch textures must drop to None after 120 frames"
    );
    let dest = painter
        .default_target()
        .unwrap()
        .dest
        .as_ref()
        .expect("dest target");
    assert_eq!(
        dest.group_layer_count(),
        0,
        "idle compositor group layers must drop after 120 frames"
    );
    assert!(
        !dest.has_reading_blend(),
        "idle reading_blend target must drop after 120 frames"
    );
}

#[test]
fn host_texture_direct_to_target_matches_dest_blit_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (scene, registry, _texture, _overlay_fill) =
        runtime_button_over_host_texture_scene(&device, &queue, format);

    let mut group = translucent_parent(900, &[901], 8.0, 8.0, 24.0, 24.0, 0.5);
    Arc::make_mut(&mut group.source_style.layout).border_radius = Some(4.0);
    let mut grouped_scene = scene.clone();
    grouped_scene.apply_delta(
        [
            group,
            colored_quad_child(901, 900, 2.0, 2.0, 20.0, 20.0, [0.9, 0.4, 0.1, 1.0]),
        ],
        [],
    );

    let mut direct_painter = SceneWgpuPainter::for_test(format);
    let (direct_tex, direct_view) = test_copy_target(&device, format, 64, 64);
    let direct_viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.1, 0.15, 1.0],
        clear: true,
    };
    let mut direct_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("direct-to-target"),
    });
    direct_painter
        .paint_encoder(
            &grouped_scene,
            &mut direct_enc,
            &direct_view,
            direct_viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    let direct_counts = direct_painter.core.last_dest_pass_counts.unwrap();
    assert_eq!(direct_counts.blit, 0);
    assert_eq!(direct_counts.color, 2);
    assert_eq!(direct_counts.group, 1);
    let direct_pixels = readback_rgba(&device, &queue, direct_enc, &direct_tex, 64, 64);

    let mut blit_painter = SceneWgpuPainter::for_test(format);
    let (blit_tex, blit_view) = test_copy_target(&device, format, 65, 64);
    let blit_viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [65, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.1, 0.15, 1.0],
        clear: true,
    };
    let mut blit_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("forced-dest-blit"),
    });
    blit_painter
        .paint_encoder(
            &grouped_scene,
            &mut blit_enc,
            &blit_view,
            blit_viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    let blit_counts = blit_painter.core.last_dest_pass_counts.unwrap();
    assert_eq!(blit_counts.blit, 1);
    let blit_pixels = readback_rgba(&device, &queue, blit_enc, &blit_tex, 65, 64);

    for y in 0..64u32 {
        for x in 0..64u32 {
            let a = pixel(&direct_pixels, 64, x, y);
            let b = pixel(&blit_pixels, 65, x, y);
            assert_eq!(
                a, b,
                "pixel mismatch at ({x}, {y}): direct={a:?} blit={b:?}"
            );
        }
    }
}

#[test]
fn host_texture_falls_back_to_dest_blit_when_required() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (scene, registry, _texture, _overlay_fill) =
        runtime_button_over_host_texture_scene(&device, &queue, format);
    let (_tex, view) = test_copy_target(&device, format, 64, 64);
    let base_viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };

    let paint_counts_with = |painter: &mut SceneWgpuPainter,
                             scene: &UiScene,
                             viewport,
                             options: super::ScenePaintOptions| {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fallback-check"),
        });
        painter
            .paint_encoder_with_options(
                scene,
                &mut encoder,
                &view,
                viewport,
                options,
                Some(&registry),
                None,
            )
            .unwrap();
        queue.submit([encoder.finish()]);
        painter.core.last_dest_pass_counts.unwrap()
    };
    let paint_counts = |painter: &mut SceneWgpuPainter, scene: &UiScene, viewport| {
        paint_counts_with(
            painter,
            scene,
            viewport,
            super::ScenePaintOptions::default(),
        )
    };

    // 1. AlphaEncoding::Gamma requires dest blit for gamma-alpha conversion.
    let mut gamma_painter = SceneWgpuPainter::for_test(format);
    assert_eq!(
        paint_counts_with(
            &mut gamma_painter,
            &scene,
            base_viewport,
            super::ScenePaintOptions {
                alpha: AlphaEncoding::Gamma,
                ..Default::default()
            },
        )
        .blit,
        1
    );

    // 2. BackdropFilter requires dest.color intermediate.
    let mut backdrop_painter = SceneWgpuPainter::for_test(format);
    let mut backdrop_scene = scene.clone();
    backdrop_scene.apply_delta(
        [frost_quad_node_with_fill(
            950,
            4.0,
            4.0,
            24.0,
            24.0,
            [1.0, 1.0, 1.0, 0.2],
            nana_ui_core::BackdropFilter {
                blur_radius: 4.0,
                saturate: 1.0,
            },
        )],
        [],
    );
    assert_eq!(
        paint_counts(&mut backdrop_painter, &backdrop_scene, base_viewport).blit,
        1
    );

    // 3. Reading blend group (Overlay) requires dest.color backdrop copy.
    let mut blend_painter = SceneWgpuPainter::for_test(format);
    let mut blend_group = translucent_parent(960, &[961], 0.0, 0.0, 32.0, 32.0, 0.8);
    Arc::make_mut(&mut blend_group.source_style.layout).paint = nana_ui_core::PaintStyle {
        mix_blend: nana_ui_core::MixBlendMode::Overlay,
        ..Default::default()
    }
    .into();
    let mut blend_scene = scene.clone();
    blend_scene.apply_delta(
        [
            blend_group,
            colored_quad_child(961, 960, 4.0, 4.0, 16.0, 16.0, [0.8, 0.2, 0.4, 1.0]),
        ],
        [],
    );
    assert_eq!(
        paint_counts(&mut blend_painter, &blend_scene, base_viewport).blit,
        1
    );

    // 4. viewport.clear == false preserves existing target content over dest blit.
    let mut linear_painter = SceneWgpuPainter::for_test(format);
    assert_eq!(
        paint_counts(
            &mut linear_painter,
            &scene,
            ScenePaintViewport {
                clear: false,
                ..base_viewport
            },
        )
        .blit,
        1
    );

    // 5. Non-zero target_origin offsets the dest quad onto the target via dest.blit.
    assert_eq!(
        paint_counts(
            &mut linear_painter,
            &scene,
            ScenePaintViewport {
                target_origin: [2.0, 0.0],
                ..base_viewport
            },
        )
        .blit,
        1
    );
}

#[test]
fn host_texture_with_opaque_clear_routes_direct_and_matches_gamma_retained_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (scene, registry, _texture, _overlay_fill) =
        runtime_button_over_host_texture_scene(&device, &queue, format);

    let mut group = translucent_parent(900, &[901], 8.0, 8.0, 24.0, 24.0, 0.5);
    Arc::make_mut(&mut group.source_style.layout).border_radius = Some(4.0);
    let mut overlay_scene = scene.clone();
    overlay_scene.apply_delta(
        [
            group,
            colored_quad_child(901, 900, 2.0, 2.0, 20.0, 20.0, [0.9, 0.4, 0.1, 1.0]),
        ],
        [],
    );

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.1, 0.15, 1.0],
        clear: true,
    };

    let mut direct_painter = SceneWgpuPainter::for_test(format);
    let (direct_tex, direct_view) = test_copy_target(&device, format, 64, 64);
    let mut direct_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("linear-opaque-clear-direct"),
    });
    direct_painter
        .paint_encoder_with_options(
            &overlay_scene,
            &mut direct_enc,
            &direct_view,
            viewport,
            super::ScenePaintOptions {
                alpha: AlphaEncoding::Linear,
                ..Default::default()
            },
            Some(&registry),
            None,
        )
        .unwrap();
    let direct_counts = direct_painter.core.last_dest_pass_counts.unwrap();
    assert_eq!(direct_counts.blit, 0);
    let direct_pixels = readback_rgba(&device, &queue, direct_enc, &direct_tex, 64, 64);

    let mut gamma_painter = SceneWgpuPainter::for_test(format);
    let (gamma_tex, gamma_view) = test_copy_target(&device, format, 64, 64);
    let mut gamma_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("gamma-opaque-clear-retained"),
    });
    gamma_painter
        .paint_encoder_with_options(
            &overlay_scene,
            &mut gamma_enc,
            &gamma_view,
            viewport,
            super::ScenePaintOptions {
                alpha: AlphaEncoding::Gamma,
                ..Default::default()
            },
            Some(&registry),
            None,
        )
        .unwrap();
    let gamma_counts = gamma_painter.core.last_dest_pass_counts.unwrap();
    assert_eq!(gamma_counts.blit, 1);
    let gamma_pixels = readback_rgba(&device, &queue, gamma_enc, &gamma_tex, 64, 64);

    for y in 0..64u32 {
        for x in 0..64u32 {
            let a = pixel(&direct_pixels, 64, x, y);
            let b = pixel(&gamma_pixels, 64, x, y);
            for c in 0..4 {
                assert!(
                    a[c].abs_diff(b[c]) <= 1,
                    "pixel channel {c} mismatch at ({x}, {y}): linear={a:?} gamma={b:?}"
                );
            }
        }
    }
}

#[test]
fn streaming_ui_switches_to_direct_and_re_retains_when_idle() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;

    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let bg = context
        .create_component(
            document,
            RuntimeButton::new("").layout(square_button_layout()),
        )
        .unwrap();
    let card = context
        .create_component(
            document,
            RuntimeButton::new("Go")
                .kind(ButtonKind::Selected)
                .layout(square_button_layout()),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    write_box(&mut layout, bg.stable_id(), 0.0, 0.0, 64.0, 64.0);
    write_box(&mut layout, card.stable_id(), 8.0, 12.0, 48.0, 32.0);
    context.commit_mutations(layout).unwrap();
    let scene = commit_scene(&mut context);

    let mut painter = SceneWgpuPainter::for_test(format);
    let (texture, view) = test_copy_target(&device, format, 64, 64);
    let make_viewport = |scroll_x: f32| ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [scroll_x, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.08, 0.12, 1.0],
        clear: true,
    };

    let paint_at = |target_painter: &mut SceneWgpuPainter,
                    tex: &wgpu::Texture,
                    target_view: &wgpu::TextureView,
                    vp: ScenePaintViewport,
                    w: u32| {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("streaming-ui-routing"),
        });
        target_painter
            .paint_encoder(&scene, &mut enc, target_view, vp, None, None)
            .unwrap();
        let counts = target_painter.core.last_dest_pass_counts.unwrap();
        let work = target_painter.last_gpu_work().unwrap();
        let pixels = readback_rgba(&device, &queue, enc, tex, w, 64);
        (counts, work, pixels)
    };

    // Frames 1 & 2 (scroll 0 -> 2): Retained while building streak.
    let (c1, _, _) = paint_at(&mut painter, &texture, &view, make_viewport(0.0), 64);
    assert_eq!((c1.color, c1.blit), (1, 1));
    assert!(
        painter
            .default_target()
            .unwrap()
            .dest
            .as_ref()
            .unwrap()
            .has_color()
    );

    let (c2, _, _) = paint_at(&mut painter, &texture, &view, make_viewport(2.0), 64);
    assert_eq!((c2.color, c2.blit), (1, 1));

    // Frame 3 (scroll 4): streak reaches DIRECT_STREAK_THRESHOLD -> renders directly into target.
    let (c3, _, direct_pixels) = paint_at(&mut painter, &texture, &view, make_viewport(4.0), 64);
    assert_eq!(c3.color, 1);
    assert_eq!(c3.blit, 0);

    // Pixel parity against forced Retained (`target.width = 65` forces dest.blit).
    let mut ref_painter = SceneWgpuPainter::for_test(format);
    let (ref_tex, ref_view) = test_copy_target(&device, format, 65, 64);
    let (c_ref, _, ref_pixels) = paint_at(
        &mut ref_painter,
        &ref_tex,
        &ref_view,
        make_viewport(4.0),
        65,
    );
    assert_eq!(c_ref.blit, 1);
    for y in 0..64u32 {
        for x in 0..64u32 {
            assert_eq!(
                pixel(&direct_pixels, 64, x, y),
                pixel(&ref_pixels, 65, x, y),
                "direct render mismatch at ({x}, {y})"
            );
        }
    }

    // Frame 4 (stationary at scroll 4): promotes back to Retained for future static reuse.
    let (c4, _, f4_pixels) = paint_at(&mut painter, &texture, &view, make_viewport(4.0), 64);
    assert_eq!((c4.color, c4.blit), (1, 1));
    assert_eq!(f4_pixels, direct_pixels);

    // Frame 5 (still stationary at scroll 4): hits the painted-dest cache (0 scene draws, blit only).
    let (c5, w5, f5_pixels) = paint_at(&mut painter, &texture, &view, make_viewport(4.0), 64);
    assert_eq!((c5.color, c5.blit), (0, 1));
    assert_eq!(w5.gpu_upload_bytes, 0);
    assert_eq!(f5_pixels, direct_pixels);
}

#[test]
fn gpu_motion_live_renders_direct_without_dest_color_or_blit() {
    use std::time::Duration;

    use nana_ui_core::{
        Easing,
        motion::{AnimatableProperty, MotionTo, MotionValue},
    };
    use nana_ui_runtime::{AnimationId, AnimationSpec, UiWorld};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;

    let panel = StableNodeId::new(1).unwrap();
    let mut world = UiWorld::new();
    let mut queue_mut = MutationQueue::new();
    queue_mut.create(panel, DocumentId::new(1).unwrap(), NodeKind::Document);
    queue_mut.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            panel,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.2),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue_mut).unwrap();
    world.advance_animations(Duration::ZERO);
    let mut extracted = world.extract_nodes(&[panel]);
    extracted[0].layout = LayoutBox {
        x: 8.0,
        y: 8.0,
        width: 48.0,
        height: 48.0,
    };
    extracted[0].widget_paint =
        colored_quad_node(1, 8.0, 8.0, 48.0, 48.0, [0.8, 0.3, 0.2, 1.0]).widget_paint;
    let mut scene = UiScene::new();
    scene.apply_delta(extracted, []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(200),
        Some(world.motion_descriptors()),
    );

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.1, 0.1, 0.1, 1.0],
        clear: true,
    };

    let mut direct_painter = SceneWgpuPainter::for_test(format);
    let (direct_tex, direct_view) = test_copy_target(&device, format, 64, 64);
    let mut direct_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("gpu-motion-direct"),
    });
    direct_painter
        .paint_encoder(&scene, &mut direct_enc, &direct_view, viewport, None, None)
        .unwrap();
    let direct_counts = direct_painter.core.last_dest_pass_counts.unwrap();
    assert_eq!(direct_counts.color, 1);
    assert_eq!(direct_counts.blit, 0);
    assert!(
        direct_painter
            .default_target()
            .unwrap()
            .dest
            .as_ref()
            .is_none_or(|dest| !dest.has_color())
    );
    let direct_pixels = readback_rgba(&device, &queue, direct_enc, &direct_tex, 64, 64);

    let mut blit_painter = SceneWgpuPainter::for_test(format);
    let (blit_tex, blit_view) = test_copy_target(&device, format, 65, 64);
    let mut blit_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("gpu-motion-blit"),
    });
    blit_painter
        .paint_encoder(&scene, &mut blit_enc, &blit_view, viewport, None, None)
        .unwrap();
    let blit_counts = blit_painter.core.last_dest_pass_counts.unwrap();
    assert_eq!(blit_counts.blit, 1);
    let blit_pixels = readback_rgba(&device, &queue, blit_enc, &blit_tex, 65, 64);

    for y in 0..64u32 {
        for x in 0..64u32 {
            assert_eq!(
                pixel(&direct_pixels, 64, x, y),
                pixel(&blit_pixels, 65, x, y),
                "GPU motion direct mismatch at ({x}, {y})"
            );
        }
    }
}

#[test]
fn host_texture_simple_replace_matches_clear_and_blend_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;

    for alpha_mode in [
        crate::HostTextureAlphaMode::Opaque,
        crate::HostTextureAlphaMode::Premultiplied,
    ] {
        for clear_color in [[0.0, 0.0, 0.0, 0.0], [0.15, 0.25, 0.35, 1.0]] {
            let mut layer = host_texture_child(1, 99, 0.0, 0.0, 64.0, 64.0, "layer");
            layer.parent = None;
            let mut overlay = colored_quad_node(2, 16.0, 16.0, 24.0, 24.0, [0.8, 0.2, 0.3, 0.5]);
            overlay.parent = None;
            let mut scene = UiScene::new();
            scene.apply_delta([layer, overlay], []);

            let src_view = solid_texture_view(
                &device,
                &queue,
                format,
                64,
                64,
                wgpu::Color {
                    r: 0.2,
                    g: 0.4,
                    b: 0.6,
                    a: 0.5,
                },
            );
            let registry = HostTextureRegistry::new();
            registry.register(
                "layer",
                crate::HostTexture::new(&crate::test_gpu::wrap_view(&src_view)),
                64,
                64,
                alpha_mode,
            );

            let viewport = ScenePaintViewport {
                logical_size: [64.0, 64.0],
                physical_size: [64, 64],
                scale_factor: 1.0,
                scene_origin: [0.0, 0.0],
                target_origin: [0.0, 0.0],
                clear_color,
                clear: true,
            };

            let mut direct_painter = SceneWgpuPainter::for_test(format);
            let (direct_tex, direct_view) = test_copy_target(&device, format, 64, 64);
            let mut direct_enc = device.create_command_encoder(&Default::default());
            direct_painter
                .paint_encoder(
                    &scene,
                    &mut direct_enc,
                    &direct_view,
                    viewport,
                    Some(&registry),
                    None,
                )
                .unwrap();
            let direct_counts = direct_painter.core.last_dest_pass_counts.unwrap();
            assert_eq!(direct_counts.color, 1);
            assert_eq!(direct_counts.blit, 0);
            let direct_pixels = readback_rgba(&device, &queue, direct_enc, &direct_tex, 64, 64);

            let mut ref_painter = SceneWgpuPainter::for_test(format);
            let (ref_tex, ref_view) = test_copy_target(&device, format, 65, 64);
            let mut ref_enc = device.create_command_encoder(&Default::default());
            ref_painter
                .paint_encoder(
                    &scene,
                    &mut ref_enc,
                    &ref_view,
                    viewport,
                    Some(&registry),
                    None,
                )
                .unwrap();
            assert_eq!(ref_painter.core.last_dest_pass_counts.unwrap().blit, 1);
            let ref_pixels = readback_rgba(&device, &queue, ref_enc, &ref_tex, 65, 64);

            for y in 0..64u32 {
                for x in 0..64u32 {
                    let got = pixel(&direct_pixels, 64, x, y);
                    let want = pixel(&ref_pixels, 65, x, y);
                    for c in 0..4 {
                        assert!(
                            got[c].abs_diff(want[c]) <= 1,
                            "simple replace mismatch ({alpha_mode:?}, clear={clear_color:?}) at ({x},{y})[{c}]: got {got:?}, want {want:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn host_texture_rebind_reuses_uniform_buffer() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut layer = host_texture_child(1, 99, 0.0, 0.0, 32.0, 32.0, "layer");
    layer.parent = None;
    let mut scene = UiScene::new();
    scene.apply_delta([layer], []);

    let tex1 = solid_texture_view(&device, &queue, format, 32, 32, wgpu::Color::RED);
    let tex2 = solid_texture_view(&device, &queue, format, 32, 32, wgpu::Color::GREEN);
    let tex3 = solid_texture_view(&device, &queue, format, 32, 32, wgpu::Color::BLUE);

    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(&tex1));
    let registry = HostTextureRegistry::new();
    registry.register(
        "layer",
        host_tex.clone(),
        32,
        32,
        crate::HostTextureAlphaMode::Opaque,
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let viewport = ScenePaintViewport {
        logical_size: [32.0, 32.0],
        physical_size: [32, 32],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0; 4],
        clear: true,
    };

    let mut render_and_check = |expected: [u8; 4]| {
        let (target_tex, target_view) = test_copy_target(&device, format, 32, 32);
        let mut enc = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                &scene,
                &mut enc,
                &target_view,
                viewport,
                Some(&registry),
                None,
            )
            .unwrap();
        let reallocs = painter.last_gpu_work().unwrap().gpu_buffer_reallocations;
        let pixels = readback_rgba(&device, &queue, enc, &target_tex, 32, 32);
        assert_eq!(pixel(&pixels, 32, 8, 8), expected);
        reallocs
    };

    assert_eq!(render_and_check([255, 0, 0, 255]), 1);
    host_tex.replace_texture(&crate::test_gpu::wrap_view(&tex2));
    assert_eq!(render_and_check([0, 255, 0, 255]), 0);
    host_tex.replace_texture(&crate::test_gpu::wrap_view(&tex3));
    assert_eq!(render_and_check([0, 0, 255, 255]), 0);
}

#[test]
fn partial_damage_incremental_paint_matches_full_frame_with_ui_overlays() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;

    // Scene: full-viewport HostTexture + two UI quads (one overlapping the
    // moving damage region, one sitting outside it).
    let layer = host_texture_child(1, 10, 0.0, 0.0, 64.0, 64.0, "stage");
    let quad_inside = extracted_div(
        2,
        &[],
        20.0,
        16.0,
        10.0,
        10.0,
        nana_ui_core::LayoutStyle::default(),
        Some([0.0, 0.8, 0.2, 0.5]),
    );
    let quad_outside = extracted_div(
        3,
        &[],
        48.0,
        48.0,
        10.0,
        10.0,
        nana_ui_core::LayoutStyle::default(),
        Some([0.9, 0.6, 0.1, 1.0]),
    );
    let mut layer = layer;
    layer.parent = None;
    let mut scene = UiScene::new();
    scene.apply_delta([layer, quad_inside, quad_outside], []);

    let make_host_frame = |rect: PhysicalRect, fill: [u8; 4]| -> wgpu::Texture {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("partial_damage_host_src"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut pixels = vec![0u8; 64 * 64 * 4];
        for y in rect.y..(rect.y + rect.height) {
            for x in rect.x..(rect.x + rect.width) {
                let idx = ((y * 64 + x) * 4) as usize;
                pixels[idx..idx + 4].copy_from_slice(&fill);
            }
        }
        queue.write_texture(
            tex.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(64 * 4),
                rows_per_image: Some(64),
            },
            wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
        );
        tex
    };

    let rect_a = PhysicalRect {
        x: 6,
        y: 6,
        width: 12,
        height: 12,
    };
    let rect_b = PhysicalRect {
        x: 18,
        y: 12,
        width: 12,
        height: 12,
    };
    let rect_c = PhysicalRect {
        x: 24,
        y: 22,
        width: 10,
        height: 10,
    };

    let tex_a = make_host_frame(rect_a, [220, 40, 60, 255]);
    let tex_b = make_host_frame(rect_b, [40, 140, 230, 255]);
    let tex_c = make_host_frame(rect_c, [240, 240, 60, 255]);

    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(
        &tex_a.create_view(&Default::default()),
    ));
    let registry = HostTextureRegistry::new();
    registry.register_with_damage(
        "stage",
        host_tex.clone(),
        64,
        64,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0; 4],
        clear: true,
    };

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 64, 64);

    // Frame 1: full frame
    let mut enc = device.create_command_encoder(&Default::default());
    let (out1, painted1) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            super::ScenePaintOptions::default(),
            Some(&registry),
            None,
            None,
        )
        .unwrap();
    assert!(!out1.used_partial_damage);
    assert!(painted1.damage.is_none());
    queue.submit([enc.finish()]);

    // Frame 2: partial damage A ∪ B, worked out from what frame 1 left on
    // the target.
    host_tex.replace_texture(&crate::test_gpu::wrap_view(
        &tex_b.create_view(&Default::default()),
    ));
    registry.register_with_damage(
        "stage",
        host_tex.clone(),
        64,
        64,
        crate::HostTextureAlphaMode::Premultiplied,
        Some(crate::gpu_view::union_physical(rect_a, rect_b)),
    );
    let mut enc = device.create_command_encoder(&Default::default());
    let (out2, painted2) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            super::ScenePaintOptions::default(),
            Some(&registry),
            None,
            painted1.cursor.as_ref(),
        )
        .unwrap();
    assert!(out2.used_partial_damage);
    painted2
        .damage
        .expect("frame 2 writes only the slot damage");
    queue.submit([enc.finish()]);

    // Frame 3: partial damage B ∪ C
    host_tex.replace_texture(&crate::test_gpu::wrap_view(
        &tex_c.create_view(&Default::default()),
    ));
    registry.register_with_damage(
        "stage",
        host_tex,
        64,
        64,
        crate::HostTextureAlphaMode::Premultiplied,
        Some(crate::gpu_view::union_physical(rect_b, rect_c)),
    );
    let mut enc = device.create_command_encoder(&Default::default());
    let (out3, painted3) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            super::ScenePaintOptions::default(),
            Some(&registry),
            None,
            painted2.cursor.as_ref(),
        )
        .unwrap();
    assert!(out3.used_partial_damage);
    painted3
        .damage
        .expect("frame 3 writes only the slot damage");
    let partial_pixels = readback_rgba(&device, &queue, enc, &target_tex, 64, 64);

    // Reference: fresh full-frame render of Frame 3
    let mut ref_painter = SceneWgpuPainter::for_test(format);
    let (ref_tex, ref_view) = test_copy_target(&device, format, 64, 64);
    let mut ref_enc = device.create_command_encoder(&Default::default());
    ref_painter
        .paint_encoder(
            &scene,
            &mut ref_enc,
            &ref_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    let ref_pixels = readback_rgba(&device, &queue, ref_enc, &ref_tex, 64, 64);

    assert_eq!(partial_pixels, ref_pixels);
}

#[test]
fn ring_buffer_host_texture_reuses_prepared_batch_with_zero_upload_copies() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut layer = host_texture_child(1, 99, 0.0, 0.0, 32.0, 32.0, "ring");
    layer.parent = None;
    let overlay = extracted_div(
        2,
        &[],
        20.0,
        20.0,
        8.0,
        8.0,
        nana_ui_core::LayoutStyle::default(),
        Some([0.2, 0.4, 0.8, 1.0]),
    );
    let mut scene = UiScene::new();
    scene.apply_delta([layer, overlay], []);

    let tex1 = crate::test_gpu::wrap_view(&solid_texture_view(
        &device,
        &queue,
        format,
        32,
        32,
        wgpu::Color::RED,
    ));
    let tex2 = crate::test_gpu::wrap_view(&solid_texture_view(
        &device,
        &queue,
        format,
        32,
        32,
        wgpu::Color::GREEN,
    ));
    let tex3 = crate::test_gpu::wrap_view(&solid_texture_view(
        &device,
        &queue,
        format,
        32,
        32,
        wgpu::Color::BLUE,
    ));

    let host_tex = crate::HostTexture::new(&tex1);
    let registry = HostTextureRegistry::new();
    registry.register(
        "ring",
        host_tex.clone(),
        32,
        32,
        crate::HostTextureAlphaMode::Opaque,
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let viewport = ScenePaintViewport {
        logical_size: [32.0, 32.0],
        physical_size: [32, 32],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0; 4],
        clear: true,
    };

    let mut paint_and_check = |expected: [u8; 4]| {
        let (target_tex, target_view) = test_copy_target(&device, format, 32, 32);
        let mut enc = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(
                &scene,
                &mut enc,
                &target_view,
                viewport,
                Some(&registry),
                None,
            )
            .unwrap();
        let work = painter.last_gpu_work().unwrap();
        let pixels = readback_rgba(&device, &queue, enc, &target_tex, 32, 32);
        assert_eq!(pixel(&pixels, 32, 4, 4), expected);
        work
    };

    let first = paint_and_check([255, 0, 0, 255]);
    assert!(first.gpu_upload_bytes > 0);

    for (tex, expected) in [
        (&tex2, [0, 255, 0, 255]),
        (&tex3, [0, 0, 255, 255]),
        (&tex1, [255, 0, 0, 255]),
    ] {
        host_tex.replace_texture(tex);
        let work = paint_and_check(expected);
        assert_eq!(work.gpu_buffer_reallocations, 0);
        assert_eq!(work.batch_rebuilds, 0);
        assert_eq!(work.gpu_upload_bytes, 0);
    }
}

#[test]
fn retained_gamma_partial_damage_with_rounded_clip_and_groups_matches_full_frame() {
    use nana_ui_core::{BackdropFilter, LayoutStyle, OverflowSpec, PaintStyle};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;

    // Clipped rounded stage frame (matching NanaLive's stage_frame_style)
    // containing a full-viewport HostTexture, plus a disjoint opacity group,
    // a corner-overlapping opacity group, and a bottom backdrop-filter panel.
    let frame_clip_style = LayoutStyle {
        border_radius: Some(8.0),
        overflow_x: OverflowSpec::Hidden,
        overflow_y: OverflowSpec::Hidden,
        ..Default::default()
    };
    let clip_parent = extracted_div(1, &[10], 0.0, 0.0, 64.0, 64.0, frame_clip_style, None);
    let layer = host_texture_child(10, 1, 0.0, 0.0, 64.0, 64.0, "stage");

    let disjoint_parent = translucent_parent(2, &[20], 44.0, 44.0, 12.0, 12.0, 0.7);
    let disjoint_child = colored_quad_child(20, 2, 0.0, 0.0, 12.0, 12.0, [0.9, 0.4, 0.1, 1.0]);

    let corner_parent = translucent_parent(3, &[30], 2.0, 2.0, 10.0, 10.0, 0.8);
    let corner_child = colored_quad_child(30, 3, 0.0, 0.0, 10.0, 10.0, [0.2, 0.7, 0.3, 1.0]);

    let backdrop_style = LayoutStyle {
        border_radius: Some(4.0),
        paint_colors: nana_ui_core::PaintColorSlots {
            background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 0.2])),
            ..Default::default()
        }
        .into(),
        paint: PaintStyle {
            backdrop_filter: Some(BackdropFilter {
                blur_radius: 2.0,
                saturate: 1.0,
            }),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    let backdrop_node = extracted_div(
        4,
        &[],
        12.0,
        48.0,
        20.0,
        12.0,
        backdrop_style,
        Some([1.0, 1.0, 1.0, 0.2]),
    );

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            clip_parent,
            layer,
            disjoint_parent,
            disjoint_child,
            corner_parent,
            corner_child,
            backdrop_node,
        ],
        [],
    );

    let make_host_frame = |rects: &[(PhysicalRect, [u8; 4])]| -> wgpu::Texture {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("retained_partial_host_src"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut pixels = vec![0u8; 64 * 64 * 4];
        for &(rect, fill) in rects {
            for y in rect.y..(rect.y + rect.height).min(64) {
                for x in rect.x..(rect.x + rect.width).min(64) {
                    let idx = ((y * 64 + x) * 4) as usize;
                    pixels[idx..idx + 4].copy_from_slice(&fill);
                }
            }
        }
        queue.write_texture(
            tex.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(64 * 4),
                rows_per_image: Some(64),
            },
            wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
        );
        tex
    };

    let interior_a = PhysicalRect {
        x: 20,
        y: 18,
        width: 12,
        height: 12,
    };
    let interior_b = PhysicalRect {
        x: 24,
        y: 22,
        width: 12,
        height: 12,
    };
    let corner_c = PhysicalRect {
        x: 0,
        y: 0,
        width: 14,
        height: 14,
    };

    let tex1 = make_host_frame(&[(interior_a, [220, 40, 60, 255])]);
    let tex2 = make_host_frame(&[(interior_b, [40, 140, 230, 255])]);
    let tex3 = make_host_frame(&[
        (interior_b, [40, 140, 230, 255]),
        (corner_c, [240, 200, 40, 255]),
    ]);

    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(
        &tex1.create_view(&Default::default()),
    ));
    let registry = HostTextureRegistry::new();
    registry.register_with_damage(
        "stage",
        host_tex.clone(),
        64,
        64,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0; 4],
        clear: true,
    };
    let gamma_opts = |damage| super::ScenePaintOptions {
        alpha: crate::AlphaEncoding::Gamma,
        damage,
        ..Default::default()
    };

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 64, 64);

    // Frame 1: full Retained Gamma frame.
    let mut enc = device.create_command_encoder(&Default::default());
    let (out1, painted1) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            gamma_opts(None),
            Some(&registry),
            None,
            None,
        )
        .unwrap();
    assert!(!out1.used_partial_damage);
    assert!(painted1.damage.is_none());
    queue.submit([enc.finish()]);

    // Frame 2: interior damage (should use SimpleReplace inside fragment_clip_interior and skip disjoint_group + corner_group + backdrop).
    host_tex.replace_texture(&crate::test_gpu::wrap_view(
        &tex2.create_view(&Default::default()),
    ));
    registry.register_with_damage(
        "stage",
        host_tex.clone(),
        64,
        64,
        crate::HostTextureAlphaMode::Premultiplied,
        Some(crate::gpu_view::union_physical(interior_a, interior_b)),
    );
    let mut enc = device.create_command_encoder(&Default::default());
    let (out2, painted2) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            gamma_opts(None),
            Some(&registry),
            None,
            painted1.cursor.as_ref(),
        )
        .unwrap();
    assert!(out2.used_partial_damage);
    painted2
        .damage
        .expect("interior damage confines the target");
    assert_eq!(
        painter.last_gpu_work().unwrap().gpu_upload_bytes,
        0,
        "partial frame reused batch with zero uploads"
    );
    queue.submit([enc.finish()]);

    // Frame 3: corner-touching damage (uses scissored draw_clear_rect + clipped rounded HostTexture + corner_group composite).
    host_tex.replace_texture(&crate::test_gpu::wrap_view(
        &tex3.create_view(&Default::default()),
    ));
    registry.register_with_damage(
        "stage",
        host_tex,
        64,
        64,
        crate::HostTextureAlphaMode::Premultiplied,
        Some(corner_c),
    );
    let mut enc = device.create_command_encoder(&Default::default());
    let (out3, painted3) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            gamma_opts(None),
            Some(&registry),
            None,
            painted2.cursor.as_ref(),
        )
        .unwrap();
    assert!(out3.used_partial_damage);
    painted3.damage.expect("corner damage confines the target");
    let partial_pixels = readback_rgba(&device, &queue, enc, &target_tex, 64, 64);

    // Reference full-frame Gamma render of Frame 3.
    let mut ref_painter = SceneWgpuPainter::for_test(format);
    let (ref_tex, ref_view) = test_copy_target(&device, format, 64, 64);
    let mut ref_enc = device.create_command_encoder(&Default::default());
    ref_painter
        .paint_encoder_with_options(
            &scene,
            &mut ref_enc,
            &ref_view,
            viewport,
            gamma_opts(None),
            Some(&registry),
            None,
        )
        .unwrap();
    let ref_pixels = readback_rgba(&device, &queue, ref_enc, &ref_tex, 64, 64);
    assert_eq!(partial_pixels, ref_pixels);
}

#[test]
fn url_texture_cache_recovers_after_device_generation_change_without_refetch() {
    use nana_ui_core::{BackgroundImage, BackgroundImageFit, ImageSampling};
    use nana_ui_platform::{FetchError, FetchHost, FetchPolicy, FetchRequest, FetchResponse};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    const URL: &str = "https://url-cache-recovery.invalid/tile.png";

    #[derive(Debug)]
    struct CountingPngHost {
        policy: FetchPolicy,
        png: Vec<u8>,
        fetches: AtomicUsize,
    }

    impl FetchHost for CountingPngHost {
        fn fetch(&self, request: FetchRequest) -> Result<FetchResponse, FetchError> {
            assert_eq!(request.url, URL);
            self.fetches.fetch_add(1, Ordering::SeqCst);
            Ok(FetchResponse {
                url: request.url,
                status: 200,
                status_text: "OK".into(),
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: self.png.clone(),
                redirected: false,
            })
        }

        fn policy(&self) -> &FetchPolicy {
            &self.policy
        }
    }

    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 220, 40, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let fetch_host = Arc::new(CountingPngHost {
        policy: FetchPolicy::default()
            .with_allowed_origin("https://url-cache-recovery.invalid")
            .unwrap(),
        png: png.into_inner(),
        fetches: AtomicUsize::new(0),
    });

    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let root = cx
        .create_component(
            doc,
            nana_ui_runtime::Stack::fill_column(0.0).with_layout(|layout| {
                layout.width = Some(LengthSpec::Px(32.0));
                layout.height = Some(LengthSpec::Px(32.0));
                layout.paint.background_layers = vec![
                    BackgroundImage::url_with_fit(URL, BackgroundImageFit::Stretch)
                        .with_sampling(ImageSampling::Resample),
                ];
            }),
        )
        .unwrap();
    let viewport = nana_ui_runtime::LayoutViewport::new(32.0, 32.0);
    cx.resolve_styles(&[root.stable_id()]).unwrap();
    cx.layout_document(doc, viewport).unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(cx.world().extract_document(doc), []);

    let format = wgpu::TextureFormat::Rgba8Unorm;
    let gpu_format = nana_gpu::GpuTextureFormat::RGBA8_UNORM;
    let paint_viewport = ScenePaintViewport {
        logical_size: [32.0, 32.0],
        physical_size: [32, 32],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };

    let paint_until_settled = |gpu: &GpuContext, painter: &mut SceneWgpuPainter| -> Vec<u8> {
        let device = __framework::device(gpu);
        let queue = __framework::queue(gpu);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (tex, view) = test_copy_target(device, format, 32, 32);
            let mut enc = device.create_command_encoder(&Default::default());
            painter
                .paint_encoder(&scene, &mut enc, &view, paint_viewport, None, None)
                .unwrap();
            let pixels = readback_rgba(device, queue, enc, &tex, 32, 32);
            if painter.resource_counters().url_textures == 1 {
                return pixels;
            }
            assert!(
                Instant::now() < deadline,
                "URL texture never settled into cache"
            );
            painter.refresh_image_resources();
            std::thread::sleep(Duration::from_millis(2));
        }
    };

    let gpu1 = crate::test_gpu::context();
    let mut painter1 = SceneWgpuPainter::new_with_presentation(
        &gpu1,
        crate::ScenePresentationProfile::raw_linear(gpu_format),
    );
    painter1.set_resource_fetch_host(Some(fetch_host.clone()));
    let before = paint_until_settled(&gpu1, &mut painter1);
    assert_eq!(fetch_host.fetches.load(Ordering::SeqCst), 1);
    let retained_cache = painter1.take_url_cache();
    drop(painter1);

    let gpu2 = __framework::adopt(
        __framework::adapter(&gpu1).clone(),
        __framework::device(&gpu1).clone(),
        __framework::queue(&gpu1).clone(),
    );
    assert_ne!(gpu1.generation(), gpu2.generation());
    let mut painter2 = SceneWgpuPainter::new_with_presentation(
        &gpu2,
        crate::ScenePresentationProfile::raw_linear(gpu_format),
    );
    painter2.set_resource_fetch_host(Some(fetch_host.clone()));
    painter2.restore_url_cache(retained_cache);
    let after = paint_until_settled(&gpu2, &mut painter2);

    assert_eq!(painter2.resource_counters().url_textures, 1);
    assert_eq!(
        fetch_host.fetches.load(Ordering::SeqCst),
        1,
        "device-generation recovery must reuse preserved source bytes without re-fetching"
    );
    assert_eq!(before, after);
}

#[test]
fn gpu_motion_text_icon_path_and_host_texture_evaluate_on_gpu() {
    use std::time::Duration;

    use nana_ui_core::{
        Easing, PaintTransform,
        motion::{AnimatableProperty, MotionTo, MotionValue},
    };
    use nana_ui_runtime::{
        AnimationId, AnimationSpec, PaintOp, PaintPath, PaintRecording, ResolvedPaint, UiWorld,
        scene_contract::{WidgetGlyph, WidgetIcon, WidgetPaintOp, WidgetPaintOutput},
    };

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;

    let text_node = StableNodeId::new(1).unwrap();
    let icon_node = StableNodeId::new(2).unwrap();
    let path_node = StableNodeId::new(3).unwrap();
    let host_node = StableNodeId::new(4).unwrap();
    let doc = DocumentId::new(1).unwrap();

    let mut world = UiWorld::new();
    let mut queue_mut = MutationQueue::new();
    for (idx, node) in [text_node, icon_node, path_node, host_node]
        .into_iter()
        .enumerate()
    {
        queue_mut.create(node, doc, NodeKind::Document);
        queue_mut.start_animation(
            AnimationSpec::new(
                AnimationId::new((idx * 2 + 1) as u64).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Transform)
            .with_range(
                MotionValue::Transform(PaintTransform::IDENTITY),
                MotionTo::Value(MotionValue::Transform(PaintTransform {
                    e: 40.0,
                    ..PaintTransform::IDENTITY
                })),
            ),
        );
        queue_mut.start_animation(
            AnimationSpec::new(
                AnimationId::new((idx * 2 + 2) as u64).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
        );
    }
    world.commit(queue_mut).unwrap();
    world.advance_animations(Duration::ZERO);

    let mut extracted = world.extract_nodes(&[text_node, icon_node, path_node, host_node]);
    extracted[0].text = Some(nana_ui_runtime::TextContent { value: "HI".into() });
    extracted[0].style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([1.0, 1.0, 1.0, 1.0]);
        s.font_size = 18.0;
    }));
    extracted[0].layout = LayoutBox {
        x: 4.0,
        y: 2.0,
        width: 32.0,
        height: 22.0,
    };

    let mut icon_paint = WidgetPaintOutput::with_node_text();
    icon_paint.role = nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT;
    icon_paint.push(
        1,
        WidgetPaintOp::Icon(WidgetIcon {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 16.0,
                height: 16.0,
            },
            glyph: WidgetGlyph::Icon(crate::Icons::Search),
            color: Some([1.0, 1.0, 1.0, 1.0].into()),
            align_to_adjacent_text: true,
        }),
    );
    extracted[1].layout = LayoutBox {
        x: 4.0,
        y: 26.0,
        width: 16.0,
        height: 16.0,
    };
    extracted[1].widget_paint = Some(Arc::new(icon_paint));

    let mut tri = PaintPath::new();
    tri.move_to(0.0, 0.0)
        .line_to(14.0, 0.0)
        .line_to(0.0, 14.0)
        .close();
    extracted[2].layout = LayoutBox {
        x: 4.0,
        y: 46.0,
        width: 16.0,
        height: 16.0,
    };
    extracted[2].custom_paint = Some(Arc::new(PaintRecording {
        behind_children: vec![PaintOp::FillPath {
            path: Arc::new(tri),
            paint: ResolvedPaint::Solid([0.2, 0.9, 0.3, 1.0]),
        }],
        over_children: Vec::new(),
    }));

    extracted[3].layout = LayoutBox {
        x: 4.0,
        y: 66.0,
        width: 14.0,
        height: 14.0,
    };
    extracted[3].custom_render = Some(IrSceneGpuNode::host_texture("motion-slot"));

    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-host-tex"),
        size: wgpu::Extent3d {
            width: 14,
            height: 14,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let host_pixels = [240u8, 40, 200, 255].repeat(14 * 14);
    queue.write_texture(
        tex.as_image_copy(),
        &host_pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(14 * 4),
            rows_per_image: Some(14),
        },
        wgpu::Extent3d {
            width: 14,
            height: 14,
            depth_or_array_layers: 1,
        },
    );
    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(
        &tex.create_view(&Default::default()),
    ));
    let registry = HostTextureRegistry::new();
    registry.register(
        "motion-slot",
        host_tex,
        14,
        14,
        crate::HostTextureAlphaMode::Premultiplied,
    );

    let mut scene = UiScene::new();
    scene.apply_delta(extracted, []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(200),
        Some(world.motion_descriptors()),
    );

    let mut checked = 0usize;
    for primitive in scene.primitives() {
        let draw = scene.draw_primitive(primitive.id).unwrap();
        if draw.kind.evaluates_compositor_motion_on_gpu() {
            let encode = scene.compositor_paint_encode(
                draw.node,
                &draw.kind,
                draw.transform,
                draw.paint_opacity,
            );
            assert_ne!(
                encode.motion_ids.0, 0,
                "expected GPU transform id for {:?}",
                draw.node
            );
            if draw.node == text_node || draw.node == host_node {
                // Single leaf primitives without widget/custom compound paint
                // evaluate their own opacity motion directly on the GPU shader.
                assert_ne!(
                    encode.motion_ids.1, 0,
                    "expected direct GPU opacity id for {:?}",
                    draw.node
                );
                assert!(
                    scene.opacity_groups(draw.node).is_empty(),
                    "non-compound leaf {:?} must not isolate opacity",
                    draw.node
                );
                assert!((encode.opacity - 1.0).abs() < 1e-5);
            } else {
                // Compound widget_paint/custom_paint nodes isolate opacity on
                // OpacityGroup::opacity_motion_id so sub-primitives never double-fade.
                assert_eq!(
                    encode.motion_ids.1, 0,
                    "compound node {:?} must defer opacity to its group",
                    draw.node
                );
                let groups = scene.opacity_groups(draw.node);
                assert_eq!(groups.len(), 1);
                assert_ne!(groups[0].opacity_motion_id, 0);
                assert!((groups[0].opacity - 1.0).abs() < 1e-5);
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 4);

    let viewport = ScenePaintViewport {
        logical_size: [96.0, 88.0],
        physical_size: [96, 88],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 96, 88);
    let mut enc = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            Some(&registry),
            None,
        )
        .unwrap();
    let out = readback_rgba(&device, &queue, enc, &target_tex, 96, 88);

    let region_max_rgb = |x0: u32, y0: u32, x1: u32, y1: u32| -> u8 {
        let mut best = 0u8;
        for y in y0..y1 {
            for x in x0..x1 {
                let px = pixel(&out, 96, x, y);
                best = best.max(px[0]).max(px[1]).max(px[2]);
            }
        }
        best
    };

    assert_eq!(
        region_max_rgb(4, 2, 20, 80),
        0,
        "rest regions must remain unpainted once GPU transform moves to +20px"
    );
    let text_max = region_max_rgb(24, 2, 56, 24);
    assert!(
        text_max > 20 && text_max < 180,
        "Text at +20px must render with mid-run ~0.5 GPU opacity, got {text_max}"
    );
    let icon_max = region_max_rgb(24, 26, 40, 42);
    assert!(
        icon_max > 20 && icon_max < 180,
        "Icon at +20px must render with mid-run ~0.5 group opacity, got {icon_max}"
    );
    let path_max = region_max_rgb(24, 46, 40, 62);
    assert!(
        path_max > 20 && path_max < 180,
        "Path at +20px must render with mid-run ~0.5 group opacity, got {path_max}"
    );
    let host_max = region_max_rgb(24, 66, 38, 80);
    assert!(
        host_max > 20 && host_max < 180,
        "HostTexture at +20px must render with mid-run ~0.5 GPU opacity, got {host_max}"
    );
}

#[test]
fn gpu_motion_stroke_translates_and_fades_with_live_descriptors() {
    use std::time::Duration;

    use nana_ui_core::{
        Easing, PaintTransform,
        motion::{AnimatableProperty, MotionTo, MotionValue},
    };
    use nana_ui_runtime::{
        AnimationId, AnimationSpec, PaintOp, PaintPath, PaintRecording, ResolvedPaint, StrokeStyle,
        UiWorld,
    };

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;

    let node = StableNodeId::new(1).unwrap();
    let doc = DocumentId::new(1).unwrap();
    let mut world = UiWorld::new();
    let mut queue_mut = MutationQueue::new();
    queue_mut.create(node, doc, NodeKind::Document);
    queue_mut.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Transform)
        .with_range(
            MotionValue::Transform(PaintTransform::IDENTITY),
            MotionTo::Value(MotionValue::Transform(PaintTransform {
                e: 40.0,
                ..PaintTransform::IDENTITY
            })),
        ),
    );
    queue_mut.start_animation(
        AnimationSpec::new(
            AnimationId::new(2).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue_mut).unwrap();
    world.advance_animations(Duration::ZERO);

    let mut extracted = world.extract_nodes(&[node]);
    extracted[0].layout = LayoutBox {
        x: 4.0,
        y: 4.0,
        width: 24.0,
        height: 24.0,
    };
    let mut line = PaintPath::new();
    line.move_to(0.0, 12.0).line_to(20.0, 12.0);
    extracted[0].custom_paint = Some(Arc::new(PaintRecording {
        behind_children: vec![PaintOp::StrokePath {
            path: Arc::new(line),
            paint: ResolvedPaint::Solid([1.0, 1.0, 1.0, 1.0]),
            stroke: StrokeStyle::new(4.0),
        }],
        over_children: Vec::new(),
    }));
    let mut scene = UiScene::new();
    scene.apply_delta(extracted, []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(200),
        Some(world.motion_descriptors()),
    );

    let mut checked_transform = false;
    for primitive in scene.primitives() {
        let draw = scene.draw_primitive(primitive.id).unwrap();
        if matches!(draw.kind, nana_ui_scene::ScenePrimitiveKind::Path { .. }) {
            let encode = scene.compositor_paint_encode(
                draw.node,
                &draw.kind,
                draw.transform,
                draw.paint_opacity,
            );
            assert_ne!(
                encode.motion_ids.0, 0,
                "the stroke must carry the live transform motion id"
            );
            checked_transform = true;
        }
    }
    assert!(checked_transform, "expected one stroke path primitive");

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 32.0],
        physical_size: [64, 32],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 64, 32);
    let mut enc = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder(&scene, &mut enc, &target_view, viewport, None, None)
        .unwrap();
    let out = readback_rgba(&device, &queue, enc, &target_tex, 64, 32);

    // Halfway through both animations the 20px line has moved +20px (to
    // x = 24..44 around y = 16) and faded to ~50% over the black clear.
    let at = |x: u32, y: u32| pixel(&out, 64, x, y);
    let moved = at(34, 16);
    assert!(
        moved[0] > 60 && moved[0] < 200 && moved[3] == 255,
        "translated, half-faded stroke pixel: {moved:?}"
    );
    assert_eq!(
        at(12, 16)[0],
        0,
        "the stroke must have left its untranslated origin"
    );
    assert_eq!(at(58, 16)[0], 0, "nothing past the translated stroke");
}

#[test]
fn gpu_motion_isolation_group_evaluates_filter_and_opacity_on_gpu() {
    use std::time::Duration;

    use nana_ui_core::{
        Easing,
        motion::{AnimatableProperty, FilterValue, MotionTo, MotionValue},
    };
    use nana_ui_runtime::{AnimationId, AnimationSpec, UiWorld};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;

    let node = StableNodeId::new(1).unwrap();
    let mut world = UiWorld::new();
    let mut queue_mut = MutationQueue::new();
    queue_mut.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
    let mut blur_filter = FilterValue::IDENTITY;
    blur_filter.0[6] = 8.0;
    queue_mut.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Filter)
        .with_range(
            MotionValue::Filter(FilterValue::IDENTITY),
            MotionTo::Value(MotionValue::Filter(blur_filter)),
        ),
    );
    queue_mut.start_animation(
        AnimationSpec::new(
            AnimationId::new(2).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.2),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue_mut).unwrap();
    world.advance_animations(Duration::ZERO);
    let mut extracted = world.extract_nodes(&[node]);
    extracted[0].layout = LayoutBox {
        x: 16.0,
        y: 16.0,
        width: 32.0,
        height: 32.0,
    };
    let quad = colored_quad_node(1, 16.0, 16.0, 32.0, 32.0, [1.0, 1.0, 1.0, 1.0]);
    extracted[0].source_style = quad.source_style;
    extracted[0].style = quad.style;
    let mut scene = UiScene::new();
    scene.apply_delta(extracted, []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(200),
        Some(world.motion_descriptors()),
    );
    let groups = scene.opacity_groups(node);
    assert_eq!(groups.len(), 1);
    assert_ne!(groups[0].filter_motion_id, 0);
    assert_ne!(groups[0].opacity_motion_id, 0);

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut painter = SceneWgpuPainter::for_test(format);
    let (tex, view) = test_copy_target(&device, format, 64, 64);
    let mut enc = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder(&scene, &mut enc, &view, viewport, None, None)
        .unwrap();
    let pixels = readback_rgba(&device, &queue, enc, &tex, 64, 64);
    let halo = pixel(&pixels, 64, 14, 32);
    let center = pixel(&pixels, 64, 32, 32);
    assert!(
        halo[0] > 5,
        "GPU filter blur at t=200ms (radius ~4px) must soften outside rest quad, got {:?}",
        halo
    );
    assert!(
        center[0] > 80 && center[0] < 200,
        "GPU group opacity at t=200ms (~0.6) must attenuate center pixel, got {:?}",
        center
    );
}

#[test]
fn porter_duff_modes_and_masks_render_and_clear_accurately() {
    use nana_ui_runtime::{BlendMode, MaskKind, PaintContext};

    // DestinationOut punches a hole inside the node's isolated group without erasing outer backdrop.
    let cutout = paint_one_painter_onto(
        PaintFn(|cx: &mut PaintContext<'_>| {
            cx.fill_path(&rect_path(0.0, 0.0, 40.0, 40.0), [0.0, 1.0, 0.0, 1.0]);
            cx.set_blend(BlendMode::DestinationOut);
            cx.fill_path(&rect_path(10.0, 10.0, 20.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
        }),
        40,
        40,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 0.0],
        |_| {},
    );
    assert_eq!(pixel(&cutout, 40, 4, 4), [0, 255, 0, 255]);
    assert_eq!(pixel(&cutout, 40, 20, 20), [0, 0, 0, 0]);

    // Copy with an empty source layer clears the inner destination group to transparent.
    let cleared = paint_one_painter_onto(
        PaintFn(|cx: &mut PaintContext<'_>| {
            cx.fill_path(&rect_path(0.0, 0.0, 40.0, 40.0), [0.0, 1.0, 0.0, 1.0]);
            cx.push_layer(1.0, BlendMode::Copy);
            cx.set_opacity(0.0);
            cx.fill_path(&rect_path(0.0, 0.0, 40.0, 40.0), [1.0, 0.0, 0.0, 1.0]);
            cx.pop_layer();
        }),
        40,
        40,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 0.0],
        |_| {},
    );
    assert_eq!(pixel(&cleared, 40, 20, 20), [0, 0, 0, 0]);

    // Lighter sums linear premultiplied channels and clamps above 1.0; SourceIn keeps source RGB inside destination alpha.
    let blended = paint_one_painter_onto(
        PaintFn(|cx: &mut PaintContext<'_>| {
            cx.push_layer(1.0, BlendMode::Normal);
            cx.fill_path(&rect_path(0.0, 0.0, 10.0, 20.0), [0.4, 0.0, 0.0, 1.0]);
            cx.set_blend(BlendMode::Lighter);
            cx.fill_path(&rect_path(0.0, 0.0, 10.0, 20.0), [0.4, 0.5, 0.0, 1.0]);
            cx.pop_layer();

            // Two bright inputs clamp to 1.0 (255).
            cx.push_layer(1.0, BlendMode::Normal);
            cx.fill_path(&rect_path(10.0, 0.0, 10.0, 20.0), [0.8, 0.0, 0.0, 1.0]);
            cx.set_blend(BlendMode::Lighter);
            cx.fill_path(&rect_path(10.0, 0.0, 10.0, 20.0), [0.8, 0.0, 0.0, 1.0]);
            cx.pop_layer();

            cx.push_layer(1.0, BlendMode::Normal);
            cx.fill_path(&rect_path(25.0, 5.0, 10.0, 10.0), [0.0, 1.0, 0.0, 1.0]);
            cx.set_blend(BlendMode::SourceIn);
            cx.fill_path(&rect_path(20.0, 0.0, 20.0, 20.0), [0.0, 0.0, 1.0, 1.0]);
            cx.pop_layer();
        }),
        40,
        20,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 0.0],
        |_| {},
    );
    // In linear Rgba8Unorm, sRGB 0.4 -> ~0.133 linear (sum ~0.266 -> 68/255) and 0.5 -> ~0.214 (55/255).
    let sum_px = pixel(&blended, 40, 5, 10);
    assert!(
        sum_px[0].abs_diff(68) <= 3 && sum_px[1].abs_diff(55) <= 3 && sum_px[3] == 255,
        "Lighter linear sum: {sum_px:?}"
    );
    assert_eq!(
        pixel(&blended, 40, 15, 10),
        [255, 0, 0, 255],
        "Lighter clamps above 1.0"
    );
    assert_eq!(pixel(&blended, 40, 30, 10), [0, 0, 255, 255]);
    assert_eq!(pixel(&blended, 40, 21, 10), [0, 0, 0, 0]);

    // Alpha and Luminance arbitrary custom-paint masks.
    let masked = paint_one_painter_onto(
        PaintFn(|cx: &mut PaintContext<'_>| {
            cx.push_layer(1.0, BlendMode::Normal);
            cx.fill_path(&rect_path(0.0, 0.0, 20.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
            cx.push_mask(MaskKind::Alpha);
            cx.fill_path(&rect_path(0.0, 0.0, 10.0, 20.0), [1.0, 1.0, 1.0, 0.5]);
            cx.pop_mask();
            cx.pop_layer();

            cx.push_layer(1.0, BlendMode::Normal);
            cx.fill_path(&rect_path(20.0, 0.0, 20.0, 20.0), [0.0, 1.0, 0.0, 1.0]);
            cx.push_mask(MaskKind::Luminance);
            cx.fill_path(&rect_path(20.0, 0.0, 10.0, 20.0), [1.0, 1.0, 1.0, 1.0]);
            cx.fill_path(&rect_path(30.0, 0.0, 10.0, 20.0), [0.0, 0.0, 0.0, 1.0]);
            cx.pop_mask();
            cx.pop_layer();
        }),
        40,
        20,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 0.0],
        |_| {},
    );
    let alpha_half = pixel(&masked, 40, 5, 10);
    assert!(
        alpha_half[0].abs_diff(128) <= 4 && alpha_half[3].abs_diff(128) <= 4,
        "{alpha_half:?}"
    );
    assert_eq!(pixel(&masked, 40, 15, 10), [0, 0, 0, 0]);
    assert_eq!(pixel(&masked, 40, 25, 10), [0, 255, 0, 255]);
    assert_eq!(pixel(&masked, 40, 35, 10), [0, 0, 0, 0]);
}

#[test]
fn two_circle_radial_oklab_gradients_and_atlas_image_features_render() {
    use base64::Engine as _;
    use nana_ui_runtime::{
        Gradient, GradientColorSpace, PaintContext, PaintImage, PaintPattern, PaintText,
        PatternRepeat, Stack, TextureRegion,
    };

    // #220 Gradients: two-circle radial + Oklab vs PremulSrgb interpolation.
    let grad_pixels = paint_one_painter_onto(
        PaintFn(|cx: &mut PaintContext<'_>| {
            let two_circle = Gradient::radial_two_circle([10.0, 10.0], 2.0, [20.0, 20.0], 18.0)
                .stop(0.0, [1.0, 1.0, 1.0, 1.0])
                .stop(1.0, [0.0, 0.0, 1.0, 1.0]);
            cx.fill_path(&rect_path(0.0, 0.0, 40.0, 40.0), two_circle);

            let premul = Gradient::linear([40.0, 0.0], [80.0, 0.0])
                .stop(0.0, [1.0, 0.0, 0.0, 1.0])
                .stop(1.0, [0.0, 0.0, 1.0, 1.0])
                .color_space(GradientColorSpace::PremulSrgb);
            cx.fill_path(&rect_path(40.0, 0.0, 40.0, 20.0), premul);

            let oklab = Gradient::linear([40.0, 20.0], [80.0, 20.0])
                .stop(0.0, [1.0, 0.0, 0.0, 1.0])
                .stop(1.0, [0.0, 0.0, 1.0, 1.0])
                .color_space(GradientColorSpace::Oklab);
            cx.fill_path(&rect_path(40.0, 20.0, 40.0, 20.0), oklab);
        }),
        80,
        40,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 1.0],
        |_| {},
    );
    let inner_focal = pixel(&grad_pixels, 80, 10, 10);
    let outer_edge = pixel(&grad_pixels, 80, 35, 20);
    assert!(
        inner_focal[0] > 200 && inner_focal[1] > 200,
        "{inner_focal:?}"
    );
    assert!(outer_edge[2] > 200 && outer_edge[0] < 40, "{outer_edge:?}");
    let premul_mid = pixel(&grad_pixels, 80, 60, 10);
    let oklab_mid = pixel(&grad_pixels, 80, 60, 30);
    assert_ne!(
        oklab_mid, premul_mid,
        "Oklab midpoint must differ from PremulSrgb"
    );
    assert!(
        oklab_mid[2] > 50,
        "Oklab midpoint retains blue energy: {oklab_mid:?}"
    );

    // 4x4 RGBA atlas PNG: TL red, TR green, BL blue, BR white.
    let img = image::RgbaImage::from_fn(4, 4, |x, y| match (x < 2, y < 2) {
        (true, true) => image::Rgba([255, 0, 0, 255]),
        (false, true) => image::Rgba([0, 255, 0, 255]),
        (true, false) => image::Rgba([0, 0, 255, 255]),
        (false, false) => image::Rgba([255, 255, 255, 255]),
    });
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let atlas_url: Arc<str> = Arc::from(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    ));

    let painter_url = Arc::clone(&atlas_url);
    let mut context = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let node = context
        .create_component(
            doc,
            Stack::column(0.0)
                .with_layout(|l| {
                    l.width = Some(LengthSpec::Px(64.0));
                    l.height = Some(LengthSpec::Px(64.0));
                })
                .painter(PaintFn(move |cx: &mut PaintContext<'_>| {
                    cx.set_image_smoothing(false);
                    // Top-left 20x20: crop TR green quadrant only.
                    cx.draw_image(
                        LayoutBox {
                            x: 0.0,
                            y: 0.0,
                            width: 20.0,
                            height: 20.0,
                        },
                        PaintImage::new(Arc::clone(&painter_url))
                            .with_src_rect(LayoutBox {
                                x: 2.0,
                                y: 0.0,
                                width: 2.0,
                                height: 2.0,
                            })
                            .with_smoothing(false),
                    );
                    // Atlas TextureRegionBatch into (20..60, 0..20).
                    let bl = TextureRegion::new(
                        Arc::clone(&painter_url),
                        LayoutBox {
                            x: 0.0,
                            y: 2.0,
                            width: 2.0,
                            height: 2.0,
                        },
                    );
                    let br = TextureRegion::new(
                        Arc::clone(&painter_url),
                        LayoutBox {
                            x: 2.0,
                            y: 2.0,
                            width: 2.0,
                            height: 2.0,
                        },
                    );
                    cx.draw_texture_regions(&[
                        (
                            &bl,
                            LayoutBox {
                                x: 20.0,
                                y: 0.0,
                                width: 20.0,
                                height: 20.0,
                            },
                        ),
                        (
                            &br,
                            LayoutBox {
                                x: 40.0,
                                y: 0.0,
                                width: 20.0,
                                height: 20.0,
                            },
                        ),
                    ]);
                    // PaintPattern fill + PaintPattern text on lower strip.
                    let pat = PaintPattern::new(Arc::clone(&painter_url))
                        .with_src_rect(LayoutBox {
                            x: 0.0,
                            y: 0.0,
                            width: 2.0,
                            height: 2.0,
                        })
                        .with_repeat(PatternRepeat::Repeat)
                        .with_smoothing(false);
                    cx.fill_path(&rect_path(0.0, 20.0, 32.0, 20.0), pat.clone());
                    cx.text(
                        LayoutBox {
                            x: 0.0,
                            y: 42.0,
                            width: 60.0,
                            height: 20.0,
                        },
                        PaintText::new("HI").size(16.0).paint(pat),
                    );
                })),
        )
        .unwrap();
    let ids = [node.stable_id()];
    context.resolve_styles(&ids).unwrap();
    context
        .layout_document(doc, nana_ui_runtime::LayoutViewport::new(64.0, 64.0))
        .unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(context.world().extract_document(doc), []);
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut gpu_painter = SceneWgpuPainter::for_test(format);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let mut atlas_pixels;
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let (tex, view) = test_copy_target(&device, format, 64, 64);
        let mut enc = device.create_command_encoder(&Default::default());
        gpu_painter
            .paint_encoder(&scene, &mut enc, &view, viewport, None, None)
            .unwrap();
        atlas_pixels = readback_rgba(&device, &queue, enc, &tex, 64, 64);
        if !gpu_painter.has_pending_images() {
            break;
        }
        assert!(Instant::now() < deadline, "atlas image work timed out");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        pixel(&atlas_pixels, 64, 10, 10),
        [0, 255, 0, 255],
        "src_rect green crop"
    );
    assert_eq!(
        pixel(&atlas_pixels, 64, 30, 10),
        [0, 0, 255, 255],
        "TextureRegion BL blue"
    );
    assert_eq!(
        pixel(&atlas_pixels, 64, 50, 10),
        [255, 255, 255, 255],
        "TextureRegion BR white"
    );
    assert_eq!(
        pixel(&atlas_pixels, 64, 16, 30),
        [255, 0, 0, 255],
        "PaintPattern TL red"
    );
}

#[test]
fn analytic_solid_shadow_and_thin_gpu_stroke_render_accurately() {
    use nana_ui_runtime::{BoxPaint, PaintContext, PaintPath, PaintShadow, StrokeStyle};

    let pixels = paint_one_painter_onto(
        PaintFn(|cx: &mut PaintContext<'_>| {
            let mut rrect = PaintPath::new();
            rrect.rounded_rect(
                LayoutBox {
                    x: 8.0,
                    y: 8.0,
                    width: 24.0,
                    height: 24.0,
                },
                [6.0; 4],
            );
            let shadow = PaintShadow::Custom {
                color: nana_ui_runtime::PaintColor::from([1.0, 0.0, 0.0, 0.5]),
                offset: [0.0, 0.0],
                blur: 8.0,
                spread: 0.0,
                inset: false,
            };
            // Canvas shadow fills solid interior via PAINT_SHADOW_SOLID.
            cx.shadow(&rrect, shadow);
            // CSS rounded_rect shadow on the right stays hollowed inside.
            cx.rounded_rect(
                LayoutBox {
                    x: 48.0,
                    y: 8.0,
                    width: 24.0,
                    height: 24.0,
                },
                6.0,
                BoxPaint {
                    fill: None,
                    border: None,
                    shadow: Some(shadow),
                },
            );
            // Thin 1.0px curved stroke aligned to pixel row 48 center (`y = 48.5`).
            let mut curve = PaintPath::new();
            curve
                .move_to(8.0, 48.5)
                .cubic_to(24.0, 48.5, 56.0, 48.5, 72.0, 48.5);
            cx.stroke_path(&curve, StrokeStyle::new(1.0), [0.0, 1.0, 0.0, 1.0]);
        }),
        80,
        64,
        wgpu::TextureFormat::Rgba8Unorm,
        [0.0, 0.0, 0.0, 1.0],
        |_| {},
    );
    let solid_interior = pixel(&pixels, 80, 20, 20);
    let hollow_interior = pixel(&pixels, 80, 60, 20);
    assert!(
        solid_interior[0] > 100 && solid_interior[0] < 160,
        "Canvas shadow fills rounded-rect interior: {solid_interior:?}"
    );
    assert_eq!(
        hollow_interior,
        [0, 0, 0, 255],
        "CSS rounded_rect shadow hollows interior"
    );
    let thin_px = pixel(&pixels, 80, 40, 48);
    assert!(
        thin_px[1] > 150,
        "Thin 1.0px GPU curve stroke visible: {thin_px:?}"
    );
}

#[test]
fn top_level_porter_duff_clearing_and_cutout_preserve_outer_backdrop() {
    use nana_ui_runtime::{BlendMode, PaintContext, Painter};

    struct CutoutNode;
    impl Painter for CutoutNode {
        fn paint(&self, cx: &mut PaintContext<'_>) {
            cx.fill_path(&rect_path(0.0, 0.0, 40.0, 40.0), [0.0, 1.0, 0.0, 1.0]);
            // Top-level DestinationOut without explicit push_layer must only erase this node.
            cx.set_blend(BlendMode::DestinationOut);
            cx.fill_path(&rect_path(10.0, 10.0, 20.0, 20.0), [1.0, 0.0, 0.0, 1.0]);
        }
        fn paint_key(&self) -> u64 {
            1
        }
    }

    struct EmptyCopyNode;
    impl Painter for EmptyCopyNode {
        fn paint(&self, cx: &mut PaintContext<'_>) {
            // Top-level Copy with empty source must only clear this node's isolated layer.
            cx.push_layer(1.0, BlendMode::Copy);
            cx.set_opacity(0.0);
            cx.fill_path(&rect_path(0.0, 0.0, 16.0, 16.0), [1.0, 0.0, 0.0, 1.0]);
            cx.pop_layer();
        }
        fn paint_key(&self) -> u64 {
            2
        }
    }

    let theme = nana_ui_core::CompiledTheme::default();
    let mut cutout_node = colored_quad_node(2, 8.0, 8.0, 40.0, 40.0, [0.0; 4]);
    cutout_node.custom_paint = Some(Arc::new(nana_ui_runtime::record_paint(
        &CutoutNode,
        &theme,
        [40.0, 40.0],
        Default::default(),
    )));
    let mut copy_node = colored_quad_node(3, 56.0, 8.0, 16.0, 16.0, [0.0; 4]);
    copy_node.custom_paint = Some(Arc::new(nana_ui_runtime::record_paint(
        &EmptyCopyNode,
        &theme,
        [16.0, 16.0],
        Default::default(),
    )));

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 80.0, 56.0, [0.0, 0.0, 1.0, 1.0]),
            cutout_node,
            copy_node,
        ],
        [],
    );
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [80.0, 56.0],
        [80, 56],
        1.0,
    );
    // Green frame stays intact, cutout exposes solid blue parent backdrop (not transparent),
    // and EmptyCopyNode leaves the blue backdrop intact inside and outside its bounds.
    assert_eq!(pixel(&pixels, 80, 12, 12), [0, 255, 0, 255]);
    assert_eq!(pixel(&pixels, 80, 28, 28), [0, 0, 255, 255]);
    assert_eq!(pixel(&pixels, 80, 64, 16), [0, 0, 255, 255]);
    assert_eq!(pixel(&pixels, 80, 4, 4), [0, 0, 255, 255]);
}

#[test]
#[ignore = "bounded timing probe (#222); run serialized with --ignored --nocapture --test-threads=1"]
fn measure_1000_node_analytic_shadow_and_thin_stroke_vs_quads() {
    use nana_ui_runtime::{BoxPaint, PaintContext, PaintPath, PaintShadow, StrokeStyle};
    use std::time::{Duration, Instant};

    struct ShadowStrokePainter {
        rrect: PaintPath,
        curve: PaintPath,
    }
    impl nana_ui_runtime::Painter for ShadowStrokePainter {
        fn paint(&self, cx: &mut PaintContext<'_>) {
            cx.shadow(
                &self.rrect,
                PaintShadow::Custom {
                    color: nana_ui_runtime::PaintColor::from([0.0, 0.0, 0.0, 0.4]),
                    offset: [0.0, 3.0],
                    blur: 6.0,
                    spread: 0.0,
                    inset: false,
                },
            );
            cx.rounded_rect(
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 24.0,
                    height: 16.0,
                },
                4.0,
                BoxPaint::fill([0.2, 0.4, 0.8, 1.0]),
            );
            cx.stroke_path(&self.curve, StrokeStyle::new(1.0), [1.0, 1.0, 1.0, 1.0]);
        }
        fn paint_key(&self) -> u64 {
            222
        }
    }

    let mut rrect = PaintPath::new();
    rrect.rounded_rect(
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 24.0,
            height: 16.0,
        },
        [4.0; 4],
    );
    let mut curve = PaintPath::new();
    curve
        .move_to(2.0, 8.0)
        .cubic_to(8.0, 2.0, 16.0, 14.0, 22.0, 8.0);
    let theme = nana_ui_core::CompiledTheme::default();
    let rec = Arc::new(nana_ui_runtime::record_paint(
        &ShadowStrokePainter { rrect, curve },
        &theme,
        [24.0, 16.0],
        Default::default(),
    ));

    let custom_nodes: Vec<ExtractedNode> = (1..=1_000u64)
        .map(|id| {
            let col = ((id - 1) % 40) as f32 * 28.0;
            let row = ((id - 1) / 40) as f32 * 20.0;
            let mut n = colored_quad_node(id, col, row, 24.0, 16.0, [0.0; 4]);
            n.custom_paint = Some(Arc::clone(&rec));
            n
        })
        .collect();
    let quad_nodes: Vec<ExtractedNode> = (1..=1_000u64)
        .map(|id| {
            let col = ((id - 1) % 40) as f32 * 28.0;
            let row = ((id - 1) / 40) as f32 * 20.0;
            let mut n = colored_quad_node(id, col, row, 24.0, 16.0, [0.2, 0.4, 0.8, 1.0]);
            n.source_style.layout = Arc::new(nana_ui_core::LayoutStyle {
                border_radius: Some(4.0),
                paint: nana_ui_core::PaintStyle {
                    box_shadows: vec![nana_ui_core::BoxShadowSpec {
                        offset_x: 0.0,
                        offset_y: 3.0,
                        blur_radius: 6.0,
                        spread_radius: 0.0,
                        color: [0.0, 0.0, 0.0, 0.4].into(),
                        inset: false,
                    }],
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            });
            n
        })
        .collect();

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let viewport = ScenePaintViewport {
        logical_size: [1120.0, 520.0],
        physical_size: [1120, 520],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let (_tex, view) = test_copy_target(&device, format, 1120, 520);

    let time_nodes = |nodes: Vec<ExtractedNode>| -> f64 {
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        let mut painter = SceneWgpuPainter::for_test(format);
        let cap = Instant::now();
        let mut ms = Vec::with_capacity(8);
        for i in 0..12 {
            if cap.elapsed() > Duration::from_secs(5) {
                break;
            }
            let t0 = Instant::now();
            let mut enc = device.create_command_encoder(&Default::default());
            painter
                .paint_encoder(&scene, &mut enc, &view, viewport, None, None)
                .unwrap();
            let sub = queue.submit([enc.finish()]);
            let _ = device.poll(wgpu::PollType::Wait {
                submission_index: Some(sub),
                timeout: Some(Duration::from_secs(5)),
            });
            if i >= 4 {
                ms.push(t0.elapsed().as_secs_f64() * 1_000.0);
            }
        }
        ms.sort_by(f64::total_cmp);
        ms[ms.len() / 2]
    };

    let custom_ms = time_nodes(custom_nodes);
    let quad_ms = time_nodes(quad_nodes);
    println!(
        "#222 1000-node custom_analytic_shadow+1px_stroke={custom_ms:.3}ms vs builtin_quads={quad_ms:.3}ms"
    );
}

#[test]
fn ui_partial_damage_retained_matches_full_frame_and_propagates_backdrop() {
    use nana_ui_core::{BackdropFilter, LayoutStyle, PaintColor, PaintColorSlots, PaintStyle};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let viewport = ScenePaintViewport {
        logical_size: [160.0, 120.0],
        physical_size: [160, 120],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.06, 0.08, 1.0],
        clear: true,
    };

    let movable_quad = |id, x, y, w, h, color| {
        let mut node = colored_quad_node(id, x, y, w, h, color);
        node.local_layout = node.layout;
        node
    };
    let bg = movable_quad(1, 0.0, 0.0, 160.0, 120.0, [0.12, 0.14, 0.18, 1.0]);
    let left_card = |color| movable_quad(2, 10.0, 16.0, 36.0, 36.0, color);
    let right_card = |x, y, color| movable_quad(3, x, y, 28.0, 28.0, color);
    let backdrop_style = LayoutStyle {
        paint_colors: PaintColorSlots {
            background: Some(PaintColor::srgb([1.0, 1.0, 1.0, 0.25])),
            ..Default::default()
        }
        .into(),
        paint: PaintStyle {
            backdrop_filter: Some(BackdropFilter {
                blur_radius: 4.0,
                saturate: 1.0,
            }),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    let mut backdrop = extracted_div(
        4,
        &[],
        40.0,
        16.0,
        36.0,
        36.0,
        backdrop_style,
        Some([1.0, 1.0, 1.0, 0.25]),
    );
    backdrop.local_layout = backdrop.layout;
    // Post-backdrop translucent overlay whose rect intersects backdrop's blur
    // sample halo above left_card, guarding that partial-damage backdrop
    // propagation repaints sample_rect before sampling (no stale post-backdrop
    // pixel leakage from the previous frame).
    let mut group_parent = translucent_parent(5, &[50], 26.0, 6.0, 20.0, 14.0, 0.7);
    group_parent.local_layout = group_parent.layout;
    let mut group_child = colored_quad_child(50, 5, 26.0, 6.0, 20.0, 14.0, [0.8, 0.6, 0.2, 1.0]);
    group_child.local_layout = group_child.layout;

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            bg,
            left_card([0.85, 0.2, 0.2, 1.0]),
            right_card(116.0, 16.0, [0.2, 0.75, 0.3, 1.0]),
            backdrop,
            group_parent,
            group_child,
        ],
        [],
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let render_ref = |scene: &UiScene| -> Vec<u8> {
        let mut ref_painter = SceneWgpuPainter::for_test(format);
        let (tex, view) = test_copy_target(&device, format, 160, 120);
        let mut enc = device.create_command_encoder(&Default::default());
        ref_painter
            .paint_encoder(scene, &mut enc, &view, viewport, None, None)
            .unwrap();
        readback_rgba(&device, &queue, enc, &tex, 160, 120)
    };

    // Frame 1: initial full Retained frame (populates dest.color).
    let (target_tex, target_view) = test_copy_target(&device, format, 160, 120);
    let mut enc = device.create_command_encoder(&Default::default());
    let out1 = painter
        .paint_encoder(&scene, &mut enc, &target_view, viewport, None, None)
        .unwrap();
    assert!(!out1.used_partial_damage);
    assert!(!out1.used_direct_routing);
    assert!(!out1.used_cached_dest);
    let counts1 = painter.core.last_dest_pass_counts.unwrap();
    assert_eq!(counts1.blit, 1);
    assert!(counts1.backdrop > 0);
    let px1 = readback_rgba(&device, &queue, enc, &target_tex, 160, 120);
    assert_eq!(px1, render_ref(&scene));

    // Frames 2..=5: 4 consecutive small mutations on left_card (overlaps backdrop sample radius).
    // Must stay Retained (no Direct thrash), propagate backdrop damage, and match full-frame bit-for-bit.
    for step in 0..4u32 {
        let color = [0.2 + step as f32 * 0.2, 0.3, 0.9 - step as f32 * 0.15, 1.0];
        scene.apply_delta([left_card(color)], []);
        let (frame_tex, frame_view) = test_copy_target(&device, format, 160, 120);
        let mut enc = device.create_command_encoder(&Default::default());
        let outcome = painter
            .paint_encoder(&scene, &mut enc, &frame_view, viewport, None, None)
            .unwrap();
        assert!(
            outcome.used_partial_damage,
            "step {step} should use Retained partial damage"
        );
        assert!(!outcome.used_direct_routing);
        let counts = painter.core.last_dest_pass_counts.unwrap();
        assert_eq!(counts.blit, 1, "step {step} must stay Retained");
        assert!(
            counts.backdrop >= 1,
            "step {step} must propagate damage into overlapping backdrop"
        );
        let pixels = readback_rgba(&device, &queue, enc, &frame_tex, 160, 120);
        let expected = render_ref(&scene);
        if pixels != expected {
            let mut diffs = 0usize;
            let mut first = None;
            for y in 0..120usize {
                for x in 0..160usize {
                    let i = (y * 160 + x) * 4;
                    if pixels[i..i + 4] != expected[i..i + 4] {
                        diffs += 1;
                        if first.is_none() {
                            first = Some((x, y, &pixels[i..i + 4], &expected[i..i + 4]));
                        }
                    }
                }
            }
            panic!("step {step} pixel mismatch: {diffs} diffs, first={first:?}");
        }
    }

    // Frame 6: mutate right_card (disjoint from backdrop and opacity group) -> backdrop skipped!
    scene.apply_delta([right_card(116.0, 16.0, [0.95, 0.85, 0.15, 1.0])], []);
    let (frame_tex, frame_view) = test_copy_target(&device, format, 160, 120);
    let mut enc = device.create_command_encoder(&Default::default());
    let out6 = painter
        .paint_encoder(&scene, &mut enc, &frame_view, viewport, None, None)
        .unwrap();
    assert!(out6.used_partial_damage);
    let counts6 = painter.core.last_dest_pass_counts.unwrap();
    assert_eq!(counts6.blit, 1);
    assert_eq!(
        counts6.backdrop, 0,
        "disjoint right_card mutation must skip backdrop pass"
    );
    let px6 = readback_rgba(&device, &queue, enc, &frame_tex, 160, 120);
    assert_eq!(px6, render_ref(&scene));

    // Frame 7: move right_card (verifies union of old + new rects clears old pixels and paints new).
    scene.apply_delta([right_card(116.0, 72.0, [0.15, 0.65, 0.95, 1.0])], []);
    let (frame_tex, frame_view) = test_copy_target(&device, format, 160, 120);
    let mut enc = device.create_command_encoder(&Default::default());
    let out7 = painter
        .paint_encoder(&scene, &mut enc, &frame_view, viewport, None, None)
        .unwrap();
    assert!(out7.used_partial_damage);
    assert_eq!(painter.core.last_dest_pass_counts.unwrap().backdrop, 0);
    let px7 = readback_rgba(&device, &queue, enc, &frame_tex, 160, 120);
    let ref7 = render_ref(&scene);
    if px7 != ref7 {
        let mut diffs = 0usize;
        let mut first = None;
        for y in 0..120usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px7[i..i + 4] != ref7[i..i + 4] {
                    diffs += 1;
                    if first.is_none() {
                        first = Some((x, y, &px7[i..i + 4], &ref7[i..i + 4]));
                    }
                }
            }
        }
        panic!("frame 7 pixel mismatch: {diffs} diffs, first={first:?}");
    }
}

#[test]
fn ui_partial_damage_direct_with_preserved_target_matches_full_frame() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.08, 0.09, 0.12, 1.0],
        clear: true,
    };

    let movable_quad = |id, x, y, w, h, color| {
        let mut node = colored_quad_node(id, x, y, w, h, color);
        node.local_layout = node.layout;
        node
    };
    let bg = movable_quad(1, 0.0, 0.0, 128.0, 96.0, [0.14, 0.16, 0.20, 1.0]);
    let card_a = |x, y, color| movable_quad(2, x, y, 24.0, 24.0, color);
    let card_b = |color| movable_quad(3, 90.0, 56.0, 24.0, 24.0, color);
    let mut host_parent = extracted_div(4, &[40], 8.0, 52.0, 32.0, 32.0, Default::default(), None);
    host_parent.local_layout = host_parent.layout;
    let mut host_layer = host_texture_child(40, 4, 8.0, 52.0, 32.0, 32.0, "live");
    host_layer.local_layout = host_layer.layout;

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            bg,
            card_a(12.0, 10.0, [0.85, 0.25, 0.25, 1.0]),
            card_b([0.25, 0.75, 0.4, 1.0]),
            host_parent,
            host_layer,
        ],
        [],
    );

    let make_tex = |patch: Option<(PhysicalRect, [u8; 4])>| -> wgpu::Texture {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("direct_ui_partial_host_src"),
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut px = vec![0u8; 32 * 32 * 4];
        for chunk in px.as_chunks_mut::<4>().0 {
            chunk.copy_from_slice(&[60, 80, 180, 255]);
        }
        if let Some((rect, fill)) = patch {
            for y in rect.y..(rect.y + rect.height).min(32) {
                for x in rect.x..(rect.x + rect.width).min(32) {
                    let i = ((y * 32 + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&fill);
                }
            }
        }
        queue.write_texture(
            tex.as_image_copy(),
            &px,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(32 * 4),
                rows_per_image: Some(32),
            },
            wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
        );
        tex
    };

    let tex1 = make_tex(None);
    let host_patch = PhysicalRect {
        x: 6,
        y: 6,
        width: 12,
        height: 12,
    };
    let tex2 = make_tex(Some((host_patch, [220, 200, 40, 255])));
    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(
        &tex1.create_view(&Default::default()),
    ));
    let registry = HostTextureRegistry::new();
    registry.register_with_damage(
        "live",
        host_tex.clone(),
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 128, 96);
    let opts = |damage| super::ScenePaintOptions {
        damage,
        ..Default::default()
    };
    let render_ref = |scene: &UiScene| -> Vec<u8> {
        let mut ref_painter = SceneWgpuPainter::for_test(format);
        let (tex, view) = test_copy_target(&device, format, 128, 96);
        let mut enc = device.create_command_encoder(&Default::default());
        ref_painter
            .paint_encoder_with_options(
                scene,
                &mut enc,
                &view,
                viewport,
                opts(None),
                Some(&registry),
                None,
            )
            .unwrap();
        readback_rgba(&device, &queue, enc, &tex, 128, 96)
    };

    // Frame 1: Direct full render into preserved target_tex.
    let mut enc = device.create_command_encoder(&Default::default());
    let (out1, painted1) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
            None,
        )
        .unwrap();
    assert_eq!(painter.core.last_dest_pass_counts.unwrap().blit, 0);
    assert!(out1.used_direct_routing);
    assert!(!out1.used_partial_damage);
    assert!(painted1.damage.is_none());
    let px1 = readback_rgba(&device, &queue, enc, &target_tex, 128, 96);
    assert_eq!(px1, render_ref(&scene));

    // Frame 2: UI card mutation only -> the held cursor confines the paint
    // to the UI rect -> Direct partial!
    scene.apply_delta([card_a(48.0, 12.0, [0.95, 0.55, 0.15, 1.0])], []);
    let mut enc = device.create_command_encoder(&Default::default());
    let (out2, painted2) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
            painted1.cursor.as_ref(),
        )
        .unwrap();
    assert_eq!(painter.core.last_dest_pass_counts.unwrap().blit, 0);
    assert!(out2.used_direct_routing);
    assert!(out2.used_partial_damage);
    painted2
        .damage
        .expect("UI mutation should yield partial frame damage");
    let px2 = readback_rgba(&device, &queue, enc, &target_tex, 128, 96);
    assert_eq!(px2, render_ref(&scene));

    // Frame 3: simultaneous UI card_b mutation + HostTexture sub-rect damage -> Direct partial union!
    scene.apply_delta([card_b([0.3, 0.4, 0.95, 1.0])], []);
    host_tex.replace_texture(&crate::test_gpu::wrap_view(
        &tex2.create_view(&Default::default()),
    ));
    registry.register_with_damage(
        "live",
        host_tex,
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        Some(host_patch),
    );
    let mut enc = device.create_command_encoder(&Default::default());
    let (out3, painted3) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
            painted2.cursor.as_ref(),
        )
        .unwrap();
    assert_eq!(painter.core.last_dest_pass_counts.unwrap().blit, 0);
    assert!(out3.used_direct_routing);
    assert!(out3.used_partial_damage);
    painted3
        .damage
        .expect("combined UI + HostTexture delta should yield partial damage");
    let px3 = readback_rgba(&device, &queue, enc, &target_tex, 128, 96);
    assert_eq!(px3, render_ref(&scene));
}

#[test]
fn first_opaque_solid_quad_folds_into_clear_with_pixel_parity_and_fewer_draws() {
    let (device, queue) = test_device();
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let bg_color = [0.24, 0.56, 0.84, 1.0];

    for format in [
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Bgra8UnormSrgb,
    ] {
        // Case A: single full-cover opaque solid quad folds completely into LoadOp::Clear.
        let mut folded_scene = UiScene::new();
        folded_scene.apply_delta([colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, bg_color)], []);

        // Reference scene: 1x1 dummy quad first so the 64x64 quad is command index 1 and CANNOT fold,
        // yet overwrites every single pixel through `quad_solid.wgsl`.
        let mut unfolded_scene = UiScene::new();
        unfolded_scene.apply_delta(
            [
                colored_quad_node(1, 0.0, 0.0, 1.0, 1.0, [0.9, 0.1, 0.1, 1.0]),
                colored_quad_node(2, 0.0, 0.0, 64.0, 64.0, bg_color),
            ],
            [],
        );

        let mut painter = SceneWgpuPainter::for_test(format);
        let (tex_f, view_f) = test_copy_target(&device, format, 64, 64);
        let mut enc_f = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(&folded_scene, &mut enc_f, &view_f, viewport, None, None)
            .unwrap();
        let work_f = painter.last_gpu_work().unwrap();
        let counts_f = painter.core.last_dest_pass_counts.unwrap();
        assert_eq!(counts_f.color, 1);
        assert_eq!(counts_f.blit, 1);
        assert_eq!(
            work_f.draw_calls, 1,
            "{format:?}: single folded full-cover quad should issue 0 quad draws (only 1 blit)"
        );
        let px_folded = readback_rgba(&device, &queue, enc_f, &tex_f, 64, 64);

        let mut ref_painter = SceneWgpuPainter::for_test(format);
        let (tex_u, view_u) = test_copy_target(&device, format, 64, 64);
        let mut enc_u = device.create_command_encoder(&Default::default());
        ref_painter
            .paint_encoder(&unfolded_scene, &mut enc_u, &view_u, viewport, None, None)
            .unwrap();
        assert!(
            ref_painter.last_gpu_work().unwrap().draw_calls > work_f.draw_calls,
            "{format:?}: unfolded scene should issue more draw calls"
        );
        let px_unfolded = readback_rgba(&device, &queue, enc_u, &tex_u, 64, 64);
        assert_eq!(
            px_folded, px_unfolded,
            "{format:?}: folded LoadOp::Clear must match quad_solid.wgsl bit-for-bit"
        );

        // Case B + C: full-cover background quad + small child quad, then partial-damage mutation
        // using folded `fs_solid_clear` (`draw_clear_rect`) on the dirty sub-rect.
        let movable_quad = |id, x, y, w, h, color| {
            let mut node = colored_quad_node(id, x, y, w, h, color);
            node.local_layout = node.layout;
            node
        };
        let mut pair_scene = UiScene::new();
        pair_scene.apply_delta(
            [
                movable_quad(1, 0.0, 0.0, 64.0, 64.0, bg_color),
                movable_quad(2, 16.0, 16.0, 16.0, 16.0, [0.9, 0.3, 0.2, 1.0]),
            ],
            [],
        );
        let mut p_pair = SceneWgpuPainter::for_test(format);
        let (t1, v1) = test_copy_target(&device, format, 64, 64);
        let mut e1 = device.create_command_encoder(&Default::default());
        p_pair
            .paint_encoder(&pair_scene, &mut e1, &v1, viewport, None, None)
            .unwrap();
        let _ = readback_rgba(&device, &queue, e1, &t1, 64, 64);

        // Move child quad so old rect exposes folded clear color via partial `draw_clear_rect`.
        pair_scene.apply_delta(
            [movable_quad(
                2,
                36.0,
                16.0,
                16.0,
                16.0,
                [0.2, 0.85, 0.35, 1.0],
            )],
            [],
        );
        let (t2, v2) = test_copy_target(&device, format, 64, 64);
        let mut e2 = device.create_command_encoder(&Default::default());
        let out2 = p_pair
            .paint_encoder(&pair_scene, &mut e2, &v2, viewport, None, None)
            .unwrap();
        assert!(out2.used_partial_damage);
        let px_partial = readback_rgba(&device, &queue, e2, &t2, 64, 64);

        let mut fresh = SceneWgpuPainter::for_test(format);
        let (t_ref, v_ref) = test_copy_target(&device, format, 64, 64);
        let mut e_ref = device.create_command_encoder(&Default::default());
        fresh
            .paint_encoder(&pair_scene, &mut e_ref, &v_ref, viewport, None, None)
            .unwrap();
        let px_ref = readback_rgba(&device, &queue, e_ref, &t_ref, 64, 64);
        assert_eq!(
            px_partial, px_ref,
            "{format:?}: partial-damage folded clear_rect must match fresh full-frame"
        );
    }
}

#[test]
fn first_quad_clear_folding_negative_cases_still_draw_quad() {
    use nana_ui_core::{
        BackgroundImage, BoxShadowSpec, CssGradient, GradientStop, LayoutStyle, LinearGradient,
        PaintColor, PaintStyle, PaintTransform,
    };

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.1, 0.1, 0.1, 1.0],
        clear: true,
    };

    let assert_not_folded = |label: &str, node: ExtractedNode| {
        let mut scene = UiScene::new();
        scene.apply_delta([node], []);
        let mut painter = SceneWgpuPainter::for_test(format);
        let (tex, view) = test_copy_target(&device, format, 64, 64);
        let mut enc = device.create_command_encoder(&Default::default());
        painter
            .paint_encoder(&scene, &mut enc, &view, viewport, None, None)
            .unwrap();
        let work = painter.last_gpu_work().unwrap();
        let _ = readback_rgba(&device, &queue, enc, &tex, 64, 64);
        assert!(
            work.draw_calls >= 2,
            "{label}: negative case must NOT fold into LoadOp::Clear (got {} draw calls)",
            work.draw_calls
        );
    };

    // 1. Semi-transparent fill
    assert_not_folded(
        "translucent",
        colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.4, 0.6, 0.8, 0.5]),
    );

    // 2. Partial viewport coverage (integer and fractional sub-pixel edges)
    assert_not_folded(
        "partial_cover",
        colored_quad_node(1, 0.0, 0.0, 48.0, 64.0, [0.4, 0.6, 0.8, 1.0]),
    );
    assert_not_folded(
        "fractional_right_edge",
        colored_quad_node(1, 0.0, 0.0, 63.6, 64.0, [0.4, 0.6, 0.8, 1.0]),
    );
    assert_not_folded(
        "fractional_left_edge",
        colored_quad_node(1, 0.4, 0.0, 63.6, 64.0, [0.4, 0.6, 0.8, 1.0]),
    );

    // 3. Rounded corner
    let mut rounded = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.4, 0.6, 0.8, 1.0]);
    rounded.source_style.layout = Arc::new(LayoutStyle {
        border_radius: Some(8.0),
        ..Default::default()
    });
    assert_not_folded("rounded", rounded);

    // 4. Border
    let mut bordered = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.4, 0.6, 0.8, 1.0]);
    bordered.source_style.layout = Arc::new(LayoutStyle {
        border_width: Some(2.0),
        paint_colors: nana_ui_core::PaintColorSlots {
            background: Some(PaintColor::srgb([0.4, 0.6, 0.8, 1.0])),
            border: Some(PaintColor::srgb([1.0, 0.2, 0.2, 1.0])),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    });
    Arc::make_mut(&mut bordered.style).border_color = Some([1.0, 0.2, 0.2, 1.0]);
    assert_not_folded("bordered", bordered);

    // 5. Box shadow
    let mut shadowed = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.4, 0.6, 0.8, 1.0]);
    shadowed.source_style.layout = Arc::new(LayoutStyle {
        paint: PaintStyle {
            box_shadows: vec![BoxShadowSpec {
                offset_x: 0.0,
                offset_y: 2.0,
                blur_radius: 4.0,
                spread_radius: 0.0,
                color: [0.0, 0.0, 0.0, 0.5].into(),
                inset: false,
            }],
            ..Default::default()
        }
        .into(),
        ..Default::default()
    });
    assert_not_folded("shadowed", shadowed);

    // 6. Rotated transform
    let mut rotated = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.4, 0.6, 0.8, 1.0]);
    let mut layout = LayoutStyle::default();
    let angle = 15.0_f32.to_radians();
    layout.transforms.transform = Some(PaintTransform {
        a: angle.cos(),
        b: angle.sin(),
        c: -angle.sin(),
        d: angle.cos(),
        e: 0.0,
        f: 0.0,
    });
    rotated.source_style.layout = Arc::new(layout);
    assert_not_folded("rotated", rotated);

    // 7. Gradient background image
    let mut gradient = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.4, 0.6, 0.8, 1.0]);
    gradient.source_style.layout = Arc::new(LayoutStyle {
        paint: PaintStyle {
            background_layers: vec![BackgroundImage::Gradient(CssGradient::Linear(
                LinearGradient {
                    angle_deg: 90.0,
                    stops: vec![
                        GradientStop {
                            color: PaintColor::srgb([1.0, 0.0, 0.0, 1.0]),
                            position: 0.0,
                        },
                        GradientStop {
                            color: PaintColor::srgb([0.0, 0.0, 1.0, 1.0]),
                            position: 1.0,
                        },
                    ],
                },
            ))],
            ..Default::default()
        }
        .into(),
        ..Default::default()
    });
    assert_not_folded("gradient", gradient);
}

/// A dark backdrop for the tests that hold a partial repaint to a full one
/// bit for bit. A full frame folds it into the pass's clear and a partial
/// one draws it into the damage, and a channel half way between two 8-bit
/// values (`0.1` is 25.5) can round one way in a clear and the other in a
/// draw: Mesa's lavapipe does. These sit on 8-bit values.
const PARITY_BACKDROP: [f32; 4] = [26.0 / 255.0, 31.0 / 255.0, 41.0 / 255.0, 1.0];

#[test]
fn shared_host_texture_slot_updates_both_nodes_in_partial_damage() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 128.0],
        physical_size: [128, 128],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.05, 0.08, 1.0],
        clear: true,
    };

    // Two disjoint HostTexture nodes bound to the SAME slot `"shared"` (e.g. main view + PiP).
    let bg = colored_quad_node(1, 0.0, 0.0, 128.0, 128.0, PARITY_BACKDROP);
    let mut p1 = extracted_div(2, &[20], 4.0, 4.0, 32.0, 32.0, Default::default(), None);
    p1.local_layout = p1.layout;
    let mut n1 = host_texture_child(20, 2, 4.0, 4.0, 32.0, 32.0, "shared");
    n1.local_layout = n1.layout;
    let mut p2 = extracted_div(3, &[30], 72.0, 72.0, 32.0, 32.0, Default::default(), None);
    p2.local_layout = p2.layout;
    let mut n2 = host_texture_child(30, 3, 72.0, 72.0, 32.0, 32.0, "shared");
    n2.local_layout = n2.layout;

    let mut scene = UiScene::new();
    scene.apply_delta([bg, p1, n1, p2, n2], []);

    let make_tex = |patch: Option<(PhysicalRect, [u8; 4])>| -> wgpu::Texture {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shared_slot_src"),
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut px = vec![0u8; 32 * 32 * 4];
        for chunk in px.as_chunks_mut::<4>().0 {
            chunk.copy_from_slice(&[40, 90, 200, 255]);
        }
        if let Some((rect, fill)) = patch {
            for y in rect.y..(rect.y + rect.height).min(32) {
                for x in rect.x..(rect.x + rect.width).min(32) {
                    let i = ((y * 32 + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&fill);
                }
            }
        }
        queue.write_texture(
            tex.as_image_copy(),
            &px,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(32 * 4),
                rows_per_image: Some(32),
            },
            wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
        );
        tex
    };

    let patch = PhysicalRect {
        x: 8,
        y: 8,
        width: 12,
        height: 12,
    };
    let tex1 = make_tex(None);
    let tex2 = make_tex(Some((patch, [230, 60, 40, 255])));
    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(
        &tex1.create_view(&Default::default()),
    ));
    let registry = HostTextureRegistry::new();
    registry.register_with_damage(
        "shared",
        host_tex.clone(),
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 128, 128);
    let opts = |damage| super::ScenePaintOptions {
        damage,
        ..Default::default()
    };

    // Frame 1: full render.
    let mut enc = device.create_command_encoder(&Default::default());
    let (_, painted1) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
            None,
        )
        .unwrap();
    let _ = readback_rgba(&device, &queue, enc, &target_tex, 128, 128);

    // Frame 2: update shared slot with small patch -> damage must span BOTH nodes!
    host_tex.replace_texture(&crate::test_gpu::wrap_view(
        &tex2.create_view(&Default::default()),
    ));
    registry.register_with_damage(
        "shared",
        host_tex,
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        Some(patch),
    );
    let mut enc = device.create_command_encoder(&Default::default());
    let (out2, painted2) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
            painted1.cursor.as_ref(),
        )
        .unwrap();
    let dmg = painted2
        .damage
        .expect("shared slot update should write the union damage covering both nodes");
    // Must include node 1's mapped patch (12..24, 12..24) AND node 2's mapped patch (80..92, 80..92).
    assert!(dmg.x <= 12 && dmg.x + dmg.width >= 92, "dmg={dmg:?}");
    assert!(dmg.y <= 12 && dmg.y + dmg.height >= 92, "dmg={dmg:?}");
    assert!(out2.used_partial_damage);
    let partial_px = readback_rgba(&device, &queue, enc, &target_tex, 128, 128);

    let mut ref_painter = SceneWgpuPainter::for_test(format);
    let (ref_tex, ref_view) = test_copy_target(&device, format, 128, 128);
    let mut ref_enc = device.create_command_encoder(&Default::default());
    ref_painter
        .paint_encoder_with_options(
            &scene,
            &mut ref_enc,
            &ref_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
        )
        .unwrap();
    let ref_px = readback_rgba(&device, &queue, ref_enc, &ref_tex, 128, 128);
    assert_eq!(
        partial_px, ref_px,
        "both shared-slot HostTexture nodes must update bit-for-bit"
    );
}

#[test]
fn preserved_target_fails_closed_when_frame_n_backdrop_expands_past_options_damage() {
    use nana_ui_core::{BackdropFilter, LayoutStyle, PaintColor, PaintColorSlots, PaintStyle};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [160.0, 120.0],
        physical_size: [160, 120],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.06, 0.08, 1.0],
        clear: true,
    };
    let movable_quad = |id, x, y, w, h, color| {
        let mut node = colored_quad_node(id, x, y, w, h, color);
        node.local_layout = node.layout;
        node
    };
    let make_backdrop = |id, x, y, w, h| {
        let style = LayoutStyle {
            paint_colors: PaintColorSlots {
                background: Some(PaintColor::srgb([1.0, 1.0, 1.0, 0.25])),
                ..Default::default()
            }
            .into(),
            paint: PaintStyle {
                backdrop_filter: Some(BackdropFilter {
                    blur_radius: 4.0,
                    saturate: 1.0,
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        let mut node = extracted_div(id, &[], x, y, w, h, style, Some([1.0, 1.0, 1.0, 0.25]));
        node.local_layout = node.layout;
        node
    };
    let opts = |damage| super::ScenePaintOptions {
        damage,
        ..Default::default()
    };

    // Part A: Retained preserved target. Frame 1 has an existing far backdrop and
    // leaves the dest holding it as a base; Frame 2 mutates `card_a` AND widens/adds
    // a new backdrop overlapping `card_a` beyond `options.damage`.
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            movable_quad(1, 0.0, 0.0, 160.0, 120.0, [0.12, 0.14, 0.18, 1.0]),
            movable_quad(2, 10.0, 16.0, 24.0, 24.0, [0.85, 0.2, 0.2, 1.0]),
            make_backdrop(3, 120.0, 80.0, 24.0, 24.0),
        ],
        [],
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 160, 120);
    let mut enc = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder_with_options(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            opts(None),
            None,
            None,
        )
        .unwrap();
    assert_eq!(painter.core.last_dest_pass_counts.unwrap().blit, 1);
    let _ = readback_rgba(&device, &queue, enc, &target_tex, 160, 120);

    // Frame 2: mutate card_a AND add a new backdrop overlapping card_a (extending right to x=76).
    // Even if a caller passes only card_a's pre-backdrop rect as `options.damage`,
    // `plan_frame_execution` must fail closed (`PaintOutcome::used_partial_damage == false`)
    // and blit the full frame so swapchain backbuffers never drift.
    scene.apply_delta(
        [
            movable_quad(2, 10.0, 16.0, 24.0, 24.0, [0.2, 0.85, 0.35, 1.0]),
            make_backdrop(4, 28.0, 16.0, 48.0, 28.0),
        ],
        [],
    );
    // Simulate a caller passing the unexpanded card_a rect (or a rect worked out before the
    // backdrop was added):
    let stale_req = PhysicalRect {
        x: 9,
        y: 15,
        width: 26,
        height: 26,
    };
    let mut enc = device.create_command_encoder(&Default::default());
    let out2 = painter
        .paint_encoder_with_options(
            &scene,
            &mut enc,
            &target_view,
            viewport,
            opts(Some(stale_req)),
            None,
            None,
        )
        .unwrap();
    assert!(
        !out2.used_partial_damage,
        "Retained preserved target must fail closed when Frame N backdrop expands past options.damage"
    );
    let actual_px = readback_rgba(&device, &queue, enc, &target_tex, 160, 120);

    let mut ref_painter = SceneWgpuPainter::for_test(format);
    let (ref_tex, ref_view) = test_copy_target(&device, format, 160, 120);
    let mut ref_enc = device.create_command_encoder(&Default::default());
    ref_painter
        .paint_encoder_with_options(
            &scene,
            &mut ref_enc,
            &ref_view,
            viewport,
            opts(None),
            None,
            None,
        )
        .unwrap();
    let ref_px = readback_rgba(&device, &queue, ref_enc, &ref_tex, 160, 120);
    assert_eq!(actual_px, ref_px);

    // Part B: Direct preserved target -> Frame 2 adds a backdrop overlapping `options.damage`.
    let mut direct_scene = UiScene::new();
    let mut host_parent =
        extracted_div(4, &[40], 110.0, 70.0, 32.0, 32.0, Default::default(), None);
    host_parent.local_layout = host_parent.layout;
    let mut host_layer = host_texture_child(40, 4, 110.0, 70.0, 32.0, 32.0, "live");
    host_layer.local_layout = host_layer.layout;
    direct_scene.apply_delta(
        [
            movable_quad(1, 0.0, 0.0, 160.0, 120.0, [0.12, 0.14, 0.18, 1.0]),
            movable_quad(2, 10.0, 16.0, 24.0, 24.0, [0.85, 0.2, 0.2, 1.0]),
            host_parent,
            host_layer,
        ],
        [],
    );
    let src_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("direct_backdrop_fail_closed_src"),
        size: wgpu::Extent3d {
            width: 32,
            height: 32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(
        &src_tex.create_view(&Default::default()),
    ));
    let registry = HostTextureRegistry::new();
    registry.register_with_damage(
        "live",
        host_tex,
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );

    let mut d_painter = SceneWgpuPainter::for_test(format);
    let (d_tex, d_view) = test_copy_target(&device, format, 160, 120);
    let mut enc = device.create_command_encoder(&Default::default());
    d_painter
        .paint_encoder_with_options(
            &direct_scene,
            &mut enc,
            &d_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
        )
        .unwrap();
    assert_eq!(d_painter.core.last_dest_pass_counts.unwrap().blit, 0);
    let _ = readback_rgba(&device, &queue, enc, &d_tex, 160, 120);

    // Frame 2: mutate card_a AND add a backdrop overlapping it.
    direct_scene.apply_delta(
        [
            movable_quad(2, 10.0, 16.0, 24.0, 24.0, [0.2, 0.85, 0.35, 1.0]),
            make_backdrop(5, 28.0, 16.0, 48.0, 28.0),
        ],
        [],
    );
    let mut enc = device.create_command_encoder(&Default::default());
    let d_out2 = d_painter
        .paint_encoder_with_options(
            &direct_scene,
            &mut enc,
            &d_view,
            viewport,
            opts(Some(stale_req)),
            Some(&registry),
            None,
        )
        .unwrap();
    assert!(
        !d_out2.used_partial_damage,
        "Direct->Retained transition on new backdrop must fail closed"
    );
    let d_actual = readback_rgba(&device, &queue, enc, &d_tex, 160, 120);

    let mut d_ref_painter = SceneWgpuPainter::for_test(format);
    let (d_ref_tex, d_ref_view) = test_copy_target(&device, format, 160, 120);
    let mut d_ref_enc = device.create_command_encoder(&Default::default());
    d_ref_painter
        .paint_encoder_with_options(
            &direct_scene,
            &mut d_ref_enc,
            &d_ref_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
        )
        .unwrap();
    let d_ref = readback_rgba(&device, &queue, d_ref_enc, &d_ref_tex, 160, 120);
    assert_eq!(d_actual, d_ref);
}

#[test]
fn paint_request_returns_paint_outcome_for_cached_direct_and_partial_frames() {
    let probe = FrameProbe::new();
    let mut painter = probe.painter();
    let movable_quad = |id, x, y, w, h, color| {
        let mut node = colored_quad_node(id, x, y, w, h, color);
        node.local_layout = node.layout;
        node
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            movable_quad(1, 0.0, 0.0, 96.0, 64.0, [0.1, 0.12, 0.16, 1.0]),
            movable_quad(2, 8.0, 8.0, 16.0, 16.0, [0.9, 0.2, 0.2, 1.0]),
        ],
        [],
    );

    // 1. First Retained frame: neither cached, nor partial, nor direct.
    let mut f1 = probe.gpu.begin_frame("outcome-1");
    let o1 = painter
        .paint(
            crate::PaintRequest::new(&scene, &mut f1, &probe.target, probe.viewport)
                .target_id(RenderTargetId(42)),
        )
        .unwrap();
    f1.submit();
    assert_eq!(
        o1,
        crate::PaintOutcome {
            used_partial_damage: false,
            used_cached_dest: false,
            used_direct_routing: false,
        }
    );

    // 2. Stationary repaint: hits cached retained dest fast-path.
    let mut f2 = probe.gpu.begin_frame("outcome-2");
    let o2 = painter
        .paint(
            crate::PaintRequest::new(&scene, &mut f2, &probe.target, probe.viewport)
                .target_id(RenderTargetId(42)),
        )
        .unwrap();
    f2.submit();
    assert_eq!(
        o2,
        crate::PaintOutcome {
            used_partial_damage: false,
            used_cached_dest: true,
            used_direct_routing: false,
        }
    );

    // 3. Small UI mutation: hits Retained partial damage.
    scene.apply_delta(
        [movable_quad(
            2,
            8.0,
            8.0,
            16.0,
            16.0,
            [0.2, 0.85, 0.35, 1.0],
        )],
        [],
    );
    let mut f3 = probe.gpu.begin_frame("outcome-3");
    let o3 = painter
        .paint(
            crate::PaintRequest::new(&scene, &mut f3, &probe.target, probe.viewport)
                .target_id(RenderTargetId(42)),
        )
        .unwrap();
    f3.submit();
    assert_eq!(
        o3,
        crate::PaintOutcome {
            used_partial_damage: true,
            used_cached_dest: false,
            used_direct_routing: false,
        }
    );
}

#[test]
fn try_blit_cached_dest_honors_partial_damage_and_falls_back_on_oversized_rect() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [160.0, 120.0],
        physical_size: [160, 120],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.06, 0.08, 1.0],
        clear: true,
    };
    let opts = |damage| super::ScenePaintOptions {
        damage,
        ..Default::default()
    };

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 160.0, 120.0, [0.1, 0.12, 0.16, 1.0]),
            colored_quad_node(2, 12.0, 12.0, 20.0, 20.0, [0.9, 0.2, 0.2, 1.0]),
        ],
        [],
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 160, 120);

    // Frame 1: populate cached retained dest and capture full reference pixels.
    let mut enc1 = device.create_command_encoder(&Default::default());
    let out1 = painter
        .paint_encoder_with_options(
            &scene,
            &mut enc1,
            &target_view,
            viewport,
            opts(None),
            None,
            None,
        )
        .unwrap();
    assert!(!out1.used_cached_dest);
    let ref_px = readback_rgba(&device, &queue, enc1, &target_tex, 160, 120);

    // Frame 2: unchanged scene with partial damage rect uses cached dest + partial blit.
    let mut enc2 = device.create_command_encoder(&Default::default());
    let out2 = painter
        .paint_encoder_with_options(
            &scene,
            &mut enc2,
            &target_view,
            viewport,
            opts(Some(crate::geometry::PhysicalRect {
                x: 8,
                y: 8,
                width: 28,
                height: 28,
            })),
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        out2,
        crate::PaintOutcome {
            used_partial_damage: true,
            used_cached_dest: true,
            used_direct_routing: false,
        }
    );
    let px2 = readback_rgba(&device, &queue, enc2, &target_tex, 160, 120);
    assert_eq!(px2, ref_px);

    // Frame 3: unchanged scene with full-frame damage falls back to full blit (`used_partial_damage: false`).
    let mut enc3 = device.create_command_encoder(&Default::default());
    let out3 = painter
        .paint_encoder_with_options(
            &scene,
            &mut enc3,
            &target_view,
            viewport,
            opts(Some(crate::geometry::PhysicalRect {
                x: 0,
                y: 0,
                width: 160,
                height: 120,
            })),
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        out3,
        crate::PaintOutcome {
            used_partial_damage: false,
            used_cached_dest: true,
            used_direct_routing: false,
        }
    );
    let px3 = readback_rgba(&device, &queue, enc3, &target_tex, 160, 120);
    assert_eq!(px3, ref_px);
}

// Shapes with the bundled face, so the two paints compare the same glyphs.
#[cfg(feature = "bundled-fonts")]
#[test]
fn unclipped_text_edit_with_shadow_and_decor_uses_partial_damage_with_pixel_parity() {
    use nana_text::TextEngine as _;
    use nana_ui_core::{LayoutStyle, PaintColor, TextDecorationLine, TextShadowSpec, TextStyleExt};

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [320.0, 120.0],
        physical_size: [320, 120],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.08, 0.09, 0.12, 1.0],
        clear: true,
    };
    let opts = |damage| super::ScenePaintOptions {
        damage,
        ..Default::default()
    };

    let mut policy = nana_text::font::FallbackPolicy::empty();
    policy.set_generic(nana_text::font::GenericFamily::SansSerif, ["Noto Sans SC"]);
    let mut fonts = nana_text::font::FontSystem::with_policy(policy);
    fonts
        .register_bytes(
            Arc::new(nana_ui_core::fonts::UI_FONT_REGULAR),
            &nana_text::font::FaceDescriptor::default(),
        )
        .expect("bundled font registers");
    let mut engine = nana_text::NativeTextEngine::new(fonts);

    let make_text_node =
        |engine: &mut nana_text::NativeTextEngine, content: &str, with_layout: bool| {
            let mut style = LayoutStyle::default();
            style.paint.text_shadows.push(TextShadowSpec {
                offset_x: 3.0,
                offset_y: 4.0,
                blur_radius: 3.0,
                color: PaintColor::srgb([0.0, 0.0, 0.0, 0.85]),
            });
            style.text_ext = nana_ui_core::shared::Shared::new(TextStyleExt {
                text_decoration: Some(TextDecorationLine {
                    underline: true,
                    line_through: false,
                    overline: false,
                }),
                ..TextStyleExt::default()
            });
            let mut node = extracted_div(2, &[], 20.0, 24.0, 240.0, 32.0, style, None);
            node.kind = Arc::new(NodeKind::Text);
            node.local_layout = node.layout;
            let computed = Arc::make_mut(&mut node.style);
            computed.color = Some([0.95, 0.92, 0.85, 1.0]);
            computed.font_size = 16.0;
            node.text = Some(TextContent::new(content));
            if with_layout {
                let mut counters = nana_text::TextWorkCounters::default();
                let layout = engine.layout(
                    nana_text::TextKind::Label,
                    &nana_text::TextSource::new(content),
                    &nana_text::TextStyle {
                        font_size_px: 16.0,
                        ..nana_text::TextStyle::default()
                    },
                    &nana_text::TextConstraints {
                        max_width_px: Some(240.0),
                        ..nana_text::TextConstraints::default()
                    },
                    &mut counters,
                );
                node.text_layout = Some(nana_ui_runtime::RetainedTextLayout {
                    id: layout.id,
                    layout,
                });
            }
            node
        };

    let bg = colored_quad_node(1, 0.0, 0.0, 320.0, 120.0, [0.08, 0.09, 0.12, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [bg, make_text_node(&mut engine, "Stage 3 initial", true)],
        [],
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 320, 120);
    let render_ref = |scene: &UiScene| -> Vec<u8> {
        let mut ref_painter = SceneWgpuPainter::for_test(format);
        let (tex, view) = test_copy_target(&device, format, 320, 120);
        let mut enc = device.create_command_encoder(&Default::default());
        ref_painter
            .paint_encoder_with_options(scene, &mut enc, &view, viewport, opts(None), None, None)
            .unwrap();
        readback_rgba(&device, &queue, enc, &tex, 320, 120)
    };

    // Frame 1: full render.
    let mut enc1 = device.create_command_encoder(&Default::default());
    let (_, painted1) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc1,
            &target_view,
            viewport,
            opts(None),
            None,
            None,
            None,
        )
        .unwrap();
    let px1 = readback_rgba(&device, &queue, enc1, &target_tex, 320, 120);
    assert_eq!(px1, render_ref(&scene));

    // Frame 2: unclipped text edit with RetainedTextLayout -> tight partial damage & exact parity.
    scene.apply_delta([make_text_node(&mut engine, "Edited!", true)], []);
    let mut enc2 = device.create_command_encoder(&Default::default());
    let (out2, painted2) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc2,
            &target_view,
            viewport,
            opts(None),
            None,
            None,
            painted1.cursor.as_ref(),
        )
        .unwrap();
    let dmg2 = painted2
        .damage
        .expect("unclipped text edit with RetainedTextLayout must produce partial damage");
    assert!(
        dmg2.width < 200 && dmg2.height < 80,
        "expected tight incremental text damage, got {dmg2:?}"
    );
    assert_eq!(
        out2,
        crate::PaintOutcome {
            used_partial_damage: true,
            used_cached_dest: false,
            used_direct_routing: false,
        }
    );
    let px2 = readback_rgba(&device, &queue, enc2, &target_tex, 320, 120);
    assert_eq!(
        px2,
        render_ref(&scene),
        "partial-damage text edit must match full-frame render bit-for-bit"
    );

    // Frame 3: unclipped text edit WITHOUT RetainedTextLayout -> fails closed: the held
    // cursor confines nothing and the whole target is written.
    scene.apply_delta([make_text_node(&mut engine, "Fallback full", false)], []);
    let mut enc3 = device.create_command_encoder(&Default::default());
    let (out3, painted3) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc3,
            &target_view,
            viewport,
            opts(None),
            None,
            None,
            painted2.cursor.as_ref(),
        )
        .unwrap();
    assert_eq!(painted3.damage, None);
    assert!(!out3.used_partial_damage);
    let px3 = readback_rgba(&device, &queue, enc3, &target_tex, 320, 120);
    assert_eq!(px3, render_ref(&scene));
}

#[test]
fn spinner_phase_update_uses_partial_damage_with_pixel_parity() {
    use nana_ui_runtime::scene_contract::{
        WidgetGlyph, WidgetIcon, WidgetPaintOp, WidgetPaintOutput,
    };

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [160.0, 120.0],
        physical_size: [160, 120],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: PARITY_BACKDROP,
        clear: true,
    };
    let opts = |damage| super::ScenePaintOptions {
        damage,
        ..Default::default()
    };

    let make_spinner = |phase: u8| {
        let mut node = extracted_div(2, &[], 48.0, 36.0, 24.0, 24.0, Default::default(), None);
        node.local_layout = node.layout;
        let mut paint = WidgetPaintOutput::with_node_text();
        paint.push(
            3,
            WidgetPaintOp::Icon(WidgetIcon {
                bounds: LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 24.0,
                    height: 24.0,
                },
                glyph: WidgetGlyph::Spinner { phase },
                color: Some([0.9, 0.92, 0.96, 1.0].into()),
                align_to_adjacent_text: false,
            }),
        );
        node.widget_paint = Some(Arc::new(paint));
        node
    };

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 160.0, 120.0, PARITY_BACKDROP),
            make_spinner(0),
        ],
        [],
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 160, 120);
    let mut enc1 = device.create_command_encoder(&Default::default());
    let (_, painted1) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc1,
            &target_view,
            viewport,
            opts(None),
            None,
            None,
            None,
        )
        .unwrap();
    let _ = readback_rgba(&device, &queue, enc1, &target_tex, 160, 120);

    scene.apply_delta([make_spinner(4)], []);
    let mut enc2 = device.create_command_encoder(&Default::default());
    let (out2, painted2) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc2,
            &target_view,
            viewport,
            opts(None),
            None,
            None,
            painted1.cursor.as_ref(),
        )
        .unwrap();
    let dmg = painted2
        .damage
        .expect("spinner phase update must yield partial damage");
    assert!(dmg.width <= 32 && dmg.height <= 32, "dmg={dmg:?}");
    assert!(out2.used_partial_damage);
    let partial_px = readback_rgba(&device, &queue, enc2, &target_tex, 160, 120);

    let mut ref_painter = SceneWgpuPainter::for_test(format);
    let (ref_tex, ref_view) = test_copy_target(&device, format, 160, 120);
    let mut ref_enc = device.create_command_encoder(&Default::default());
    ref_painter
        .paint_encoder_with_options(
            &scene,
            &mut ref_enc,
            &ref_view,
            viewport,
            opts(None),
            None,
            None,
        )
        .unwrap();
    let ref_px = readback_rgba(&device, &queue, ref_enc, &ref_tex, 160, 120);
    assert_eq!(partial_px, ref_px);
}

#[test]
fn a_host_texture_published_between_frames_is_damage_to_the_next() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.06, 0.08, 1.0],
        clear: true,
    };
    let opts = |damage| super::ScenePaintOptions {
        damage,
        ..Default::default()
    };

    let bg = colored_quad_node(1, 0.0, 0.0, 128.0, 96.0, [0.1, 0.12, 0.16, 1.0]);
    let mut host_parent = extracted_div(2, &[20], 16.0, 16.0, 32.0, 32.0, Default::default(), None);
    host_parent.local_layout = host_parent.layout;
    let mut host_layer = host_texture_child(20, 2, 16.0, 16.0, 32.0, 32.0, "concurrent");
    host_layer.local_layout = host_layer.layout;

    let mut scene = UiScene::new();
    scene.apply_delta([bg, host_parent, host_layer], []);

    // A frame of `color`, with `patch` filled where one is given.
    let make_tex = |color: [u8; 4], patch: Option<(PhysicalRect, [u8; 4])>| -> wgpu::Texture {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("concurrent_host_tex"),
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut px: Vec<u8> = color.iter().copied().cycle().take(32 * 32 * 4).collect();
        if let Some((rect, fill)) = patch {
            for y in rect.y..rect.y + rect.height {
                for x in rect.x..rect.x + rect.width {
                    let i = ((y * 32 + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&fill);
                }
            }
        }
        queue.write_texture(
            tex.as_image_copy(),
            &px,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(32 * 4),
                rows_per_image: Some(32),
            },
            wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
        );
        tex
    };

    // The second frame differs from the first inside `patch` alone, which is what its
    // producer says when it publishes it.
    let patch = PhysicalRect {
        x: 4,
        y: 4,
        width: 16,
        height: 16,
    };
    let tex1 = make_tex([20, 60, 180, 255], None);
    let tex2 = make_tex([20, 60, 180, 255], Some((patch, [220, 80, 40, 255])));
    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(
        &tex1.create_view(&Default::default()),
    ));
    let registry = HostTextureRegistry::new();
    registry.register_with_damage(
        "concurrent",
        host_tex.clone(),
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );

    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 128, 96);

    // Frame 1 is painted straight onto the target, whole (a host texture's pixels are
    // not the painter's to keep), and leaves the cursor of what the target now shows.
    let mut enc1 = device.create_command_encoder(&Default::default());
    let (_, painted1) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc1,
            &target_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
            None,
        )
        .unwrap();
    let _ = readback_rgba(&device, &queue, enc1, &target_tex, 128, 96);

    // A producer publishes a new HostTexture frame AFTER frame 1 was painted and BEFORE
    // frame 2. The scene itself does not change.
    host_tex.replace_texture(&crate::test_gpu::wrap_view(
        &tex2.create_view(&Default::default()),
    ));
    registry.register_with_damage(
        "concurrent",
        host_tex,
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        Some(patch),
    );

    // Frame 2 onto the same preserved target, told only what frame 1 left there: the
    // cursor's slot revisions predate the publish, so the slot's damage is repainted
    // although the scene stands where the cursor does.
    let mut enc2 = device.create_command_encoder(&Default::default());
    let (out2, painted2) = painter
        .paint_encoder_onto(
            &scene,
            &mut enc2,
            &target_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
            painted1.cursor.as_ref(),
        )
        .unwrap();
    assert!(out2.used_direct_routing && out2.used_partial_damage);
    // The node shows the 32x32 slot 1:1 at (16, 16): the patch lands at (20, 20).
    let mapped_patch = PhysicalRect {
        x: 20,
        y: 20,
        width: 16,
        height: 16,
    };
    let written = painted2
        .damage
        .expect("the published patch confines frame 2");
    assert!(
        crate::gpu_view::contains_physical(written, mapped_patch),
        "written={written:?} must cover the slot damage {mapped_patch:?}"
    );
    let actual_px = readback_rgba(&device, &queue, enc2, &target_tex, 128, 96);

    let mut ref_painter = SceneWgpuPainter::for_test(format);
    let (ref_tex, ref_view) = test_copy_target(&device, format, 128, 96);
    let mut ref_enc = device.create_command_encoder(&Default::default());
    ref_painter
        .paint_encoder_with_options(
            &scene,
            &mut ref_enc,
            &ref_view,
            viewport,
            opts(None),
            Some(&registry),
            None,
        )
        .unwrap();
    let ref_px = readback_rgba(&device, &queue, ref_enc, &ref_tex, 128, 96);
    assert_eq!(actual_px, ref_px);
}

#[test]
fn sparse_plain_quads_slash_gpu_upload_bytes_and_intern_extended_quads() {
    let _gpu_guard = crate::test_gpu::lock();
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;

    let mut plain_nodes = Vec::with_capacity(1000);
    for i in 0..1000u64 {
        let mut style = nana_ui_core::LayoutStyle {
            border_radius: Some(6.0),
            border_width: Some(1.0),
            paint: nana_ui_core::PaintStyle {
                box_shadows: vec![nana_ui_core::BoxShadowSpec {
                    offset_x: 0.0,
                    offset_y: 2.0,
                    blur_radius: 4.0,
                    spread_radius: 0.0,
                    color: [0.0, 0.0, 0.0, 0.4].into(),
                    inset: false,
                }],
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        style.paint_colors.background = Some(nana_ui_core::PaintColor::srgb([0.2, 0.4, 0.8, 1.0]));
        style.paint_colors.border = Some(nana_ui_core::PaintColor::srgb([0.1, 0.2, 0.3, 1.0]));
        plain_nodes.push(extracted_div(
            i + 1,
            &[],
            (i % 20) as f32 * 3.0,
            (i / 20) as f32 * 3.0,
            10.0,
            10.0,
            style,
            Some([0.2, 0.4, 0.8, 1.0]),
        ));
    }
    let mut plain_scene = UiScene::new();
    plain_scene.apply_delta(plain_nodes, []);

    let mut plain_painter = SceneWgpuPainter::for_test(format);
    let plain_work = encode_scene_gpu_work(&device, &queue, &mut plain_painter, &plain_scene);
    // 1000 plain quads allocate only 1 QuadPaintData slot (544 B) instead of 1000 * 544 B = 544 KB.
    assert!(
        plain_work.gpu_upload_bytes <= 256 * 1024,
        "1000 plain quads must not upload per-quad QuadPaintData: uploaded {} B",
        plain_work.gpu_upload_bytes
    );

    // 1000 identical gradient quads intern to 1 shared QuadPaintData slot.
    let grad = nana_ui_core::BackgroundImage::Gradient(nana_ui_core::CssGradient::Linear(
        nana_ui_core::LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                nana_ui_core::GradientStop {
                    position: 0.0,
                    color: [1.0, 0.0, 0.0, 1.0].into(),
                },
                nana_ui_core::GradientStop {
                    position: 1.0,
                    color: [0.0, 1.0, 0.0, 1.0].into(),
                },
            ],
        },
    ));
    let mut grad_nodes = Vec::with_capacity(1000);
    for i in 0..1000u64 {
        let style = nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                background_layers: vec![grad.clone()],
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        grad_nodes.push(extracted_div(
            i + 1,
            &[],
            (i % 20) as f32 * 3.0,
            (i / 20) as f32 * 3.0,
            10.0,
            10.0,
            style,
            None,
        ));
    }
    let mut grad_scene = UiScene::new();
    grad_scene.apply_delta(grad_nodes, []);

    let mut grad_painter = SceneWgpuPainter::for_test(format);
    let grad_work = encode_scene_gpu_work(&device, &queue, &mut grad_painter, &grad_scene);
    assert!(
        grad_work.gpu_upload_bytes <= 256 * 1024,
        "1000 identical gradient quads must intern to one QuadPaintData slot: uploaded {} B",
        grad_work.gpu_upload_bytes
    );
}

/// A backdrop's composite pass reads the quad's paint row from the quad
/// target's paint buffer, through a bind group it keeps. A frame that
/// outgrows that buffer replaces it, and the pass has to follow: the buffer
/// it was bound to still holds the last frame's rows.
#[test]
fn a_backdrop_reads_the_paint_buffer_that_replaced_the_one_it_was_bound_to() {
    use nana_ui_core::{
        BackdropFilter, CssGradient, GradientStop, LayoutStyle, LinearGradient, MaskImage,
        PaintStyle,
    };

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    // A mask opaque on one side of the seam and clear on the other.
    let mask = |angle_deg: f32| {
        Some(MaskImage::Gradient(CssGradient::Linear(LinearGradient {
            angle_deg,
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
                GradientStop {
                    position: 0.45,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
                GradientStop {
                    position: 0.55,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
                GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
            ],
        })))
    };
    // `masked_quads` more quads each need a paint row of their own.
    let scene = |backdrop_angle: f32, masked_quads: u64| {
        let mut nodes = vec![
            colored_quad_node(1, 0.0, 0.0, 32.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
            colored_quad_node(2, 32.0, 0.0, 32.0, 64.0, [0.0, 0.0, 1.0, 1.0]),
            extracted_div(
                3,
                &[],
                8.0,
                8.0,
                48.0,
                48.0,
                LayoutStyle {
                    paint: PaintStyle {
                        backdrop_filter: Some(BackdropFilter {
                            blur_radius: 6.0,
                            saturate: 1.0,
                        }),
                        mask: mask(backdrop_angle),
                        ..Default::default()
                    }
                    .into(),
                    ..Default::default()
                },
                None,
            ),
        ];
        for index in 0..masked_quads {
            nodes.push(extracted_div(
                10 + index,
                &[],
                index as f32 * 2.0,
                62.0,
                2.0,
                2.0,
                LayoutStyle {
                    paint: PaintStyle {
                        mask: mask(10.0 + index as f32),
                        ..Default::default()
                    }
                    .into(),
                    ..Default::default()
                },
                Some([0.0, 1.0, 0.0, 1.0]),
            ));
        }
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        scene
    };
    let paint = |painter: &mut SceneWgpuPainter, scene: &UiScene| {
        paint_scene_rgba(&device, &queue, painter, scene, [64.0, 64.0], [64, 64], 1.0)
    };

    let mut painter = SceneWgpuPainter::for_test(format);
    let first = paint(&mut painter, &scene(90.0, 0));
    // The mask turned around, and thirty more rows than the buffer held.
    let grown = scene(270.0, 30);
    let retained = paint(&mut painter, &grown);
    let fresh = paint(&mut SceneWgpuPainter::for_test(format), &grown);
    assert_ne!(
        pixel(&first, 64, 28, 32),
        pixel(&fresh, 64, 28, 32),
        "turning the mask moves the blur to the other side of the seam"
    );
    assert_eq!(
        retained, fresh,
        "the backdrop must composite with the rows of the buffer the frame wrote"
    );
}

#[test]
fn masked_backdrop_uses_sparse_paint_index_after_plain_quads() {
    use nana_ui_core::{
        BackdropFilter, CssGradient, GradientStop, LayoutStyle, LinearGradient, MaskImage,
        PaintStyle,
    };

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);

    // Precede the backdrop quad with several plain quads so `quad_index` != `paint_index`.
    let mut nodes = vec![
        colored_quad_node(1, 0.0, 0.0, 32.0, 64.0, [1.0, 0.0, 0.0, 1.0]),
        colored_quad_node(2, 32.0, 0.0, 32.0, 64.0, [0.0, 0.0, 1.0, 1.0]),
        colored_quad_node(3, 2.0, 2.0, 4.0, 4.0, [0.0, 1.0, 0.0, 1.0]),
        colored_quad_node(4, 58.0, 2.0, 4.0, 4.0, [0.0, 1.0, 0.0, 1.0]),
    ];
    let backdrop_style = LayoutStyle {
        paint: PaintStyle {
            backdrop_filter: Some(BackdropFilter {
                blur_radius: 6.0,
                saturate: 1.0,
            }),
            mask: Some(MaskImage::Gradient(CssGradient::Linear(LinearGradient {
                angle_deg: 90.0,
                stops: vec![
                    GradientStop {
                        position: 0.0,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    GradientStop {
                        position: 0.45,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    GradientStop {
                        position: 0.55,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                    GradientStop {
                        position: 1.0,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                ],
            }))),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    nodes.push(extracted_div(
        5,
        &[],
        8.0,
        8.0,
        48.0,
        48.0,
        backdrop_style,
        None,
    ));
    let mut scene = UiScene::new();
    scene.apply_delta(nodes, []);
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [64.0, 64.0],
        [64, 64],
        1.0,
    );
    // Near the seam on the opaque-mask left side (x=28, y=32), blur mixes red+blue -> purple.
    let masked_blurred = pixel(&pixels, 64, 28, 32);
    assert!(
        masked_blurred[2] > 20 && masked_blurred[0] > 100,
        "masked backdrop left of seam must blur red and blue, got {masked_blurred:?}"
    );
    // On the transparent-mask right side (x=38, y=32), mask alpha = 0 -> pure unblurred blue.
    let unmasked_bg = pixel(&pixels, 64, 38, 32);
    assert!(
        unmasked_bg[0] < 10 && unmasked_bg[2] > 240,
        "masked backdrop right of seam must remain unblurred blue, got {unmasked_bg:?}"
    );
}

#[test]
fn extended_quad_variants_render_accurately_with_sparse_paint_buffer() {
    use nana_ui_core::{
        BackgroundImage, BorderSides, BorderStyle, BoxShadowSpec, CssGradient, GradientStop,
        LayoutStyle, LinearGradient, PaintStyle,
    };

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);

    let bg = colored_quad_node(1, 0.0, 0.0, 128.0, 96.0, [0.08, 0.08, 0.1, 1.0]);
    // 1) Outline + inset shadow + dashed border + per-side colors.
    let mut card_style = LayoutStyle {
        border_sides: BorderSides {
            top_width: Some(4.0),
            right_width: Some(4.0),
            bottom_width: Some(4.0),
            left_width: Some(4.0),
            ..Default::default()
        }
        .into(),
        border_style: Some(BorderStyle::Dashed),
        paint: PaintStyle {
            outline: nana_ui_core::OutlineSpec {
                width: 3.0,
                style: nana_ui_core::OutlineStyle::Solid,
            },
            box_shadows: vec![BoxShadowSpec {
                offset_x: 0.0,
                offset_y: 0.0,
                blur_radius: 4.0,
                spread_radius: 0.0,
                color: [0.0, 1.0, 0.0, 0.9].into(),
                inset: true,
            }],
            ..Default::default()
        }
        .into(),
        ..Default::default()
    }
    .background([0.2, 0.2, 0.2, 1.0])
    .border_top_color([1.0, 0.0, 0.0, 1.0])
    .border_right_color([0.0, 0.0, 1.0, 1.0])
    .border_bottom_color([1.0, 1.0, 0.0, 1.0])
    .border_left_color([1.0, 0.0, 1.0, 1.0]);
    card_style.paint_colors.outline = Some([0.0, 1.0, 1.0, 1.0].into());
    let card = extracted_div(
        2,
        &[],
        12.0,
        12.0,
        40.0,
        40.0,
        card_style,
        Some([0.2, 0.2, 0.2, 1.0]),
    );

    // 2) Gradient + polygon clip.
    let poly_grad = extracted_div(
        3,
        &[],
        68.0,
        12.0,
        48.0,
        48.0,
        LayoutStyle {
            paint: PaintStyle {
                background_layers: vec![BackgroundImage::Gradient(CssGradient::Linear(
                    LinearGradient {
                        angle_deg: 0.0,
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
                ))],
                clip_path: Some(nana_ui_core::ClipPath::Polygon(vec![
                    nana_ui_core::ClipPoint {
                        x: LengthSpec::Percent(0.0),
                        y: LengthSpec::Percent(0.0),
                    },
                    nana_ui_core::ClipPoint {
                        x: LengthSpec::Percent(100.0),
                        y: LengthSpec::Percent(0.0),
                    },
                    nana_ui_core::ClipPoint {
                        x: LengthSpec::Percent(50.0),
                        y: LengthSpec::Percent(100.0),
                    },
                ])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        None,
    );

    let mut scene = UiScene::new();
    scene.apply_delta([bg, card, poly_grad], []);
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [128.0, 96.0],
        [128, 96],
        1.0,
    );
    // Cyan outline outside card left edge (x=10, y=32).
    let outline_px = pixel(&pixels, 128, 10, 32);
    assert!(
        outline_px[1] > 200 && outline_px[2] > 200 && outline_px[0] < 40,
        "outline must paint cyan outside box, got {outline_px:?}"
    );
    // Polygon triangle excludes bottom-left corner of (68..116, 12..60) at (70, 56).
    let outside_poly = pixel(&pixels, 128, 70, 56);
    assert!(
        outside_poly[0] < 40 && outside_poly[2] < 40,
        "outside polygon clip must remain background, got {outside_poly:?}"
    );
    // Inside top of triangle (92, 20) shows gradient.
    let inside_poly = pixel(&pixels, 128, 92, 20);
    assert!(
        inside_poly[2] > 100 || inside_poly[0] > 100,
        "inside polygon clip must paint gradient, got {inside_poly:?}"
    );
}

#[test]
fn shared_painter_sdr_hdr_alternation_keeps_retained_dest_and_partial_damage() {
    let gpu = crate::test_gpu::context();
    let sdr = ScenePresentationProfile::sdr(GpuTextureFormat::BGRA8_UNORM_SRGB);
    let hdr = sdr.with_force_float_working();
    if !matches!(hdr.working_format(), GpuTextureFormat::RGBA16_FLOAT) {
        return;
    }

    let mut painter = SceneWgpuPainter::new_with_presentation(&gpu, sdr);
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.05, 0.05, 0.05, 1.0],
        clear: true,
    };

    let mut sdr_scene = UiScene::new();
    let card = |color| {
        let mut n = colored_quad_node(2, 16.0, 16.0, 32.0, 32.0, color);
        Arc::make_mut(&mut n.source_style.layout).border_radius = Some(4.0);
        n
    };
    sdr_scene.apply_delta(
        [
            colored_quad_node(1, 0.0, 0.0, 128.0, 96.0, [0.1, 0.1, 0.12, 1.0]),
            card([0.9, 0.2, 0.2, 1.0]),
        ],
        [],
    );
    let mut hdr_scene = UiScene::new();
    hdr_scene.apply_delta(
        [colored_quad_node(
            1,
            0.0,
            0.0,
            128.0,
            96.0,
            [0.2, 0.4, 0.8, 1.0],
        )],
        [],
    );

    let target_sdr_tex = gpu
        .create_texture(&nana_gpu::GpuTextureDescriptor {
            label: Some("target-sdr"),
            width: 128,
            height: 96,
            format: GpuTextureFormat::BGRA8_UNORM_SRGB,
            usage: nana_gpu::GpuTextureUsages::RENDER_TARGET | nana_gpu::GpuTextureUsages::COPY_SRC,
        })
        .unwrap();
    let target_sdr = target_sdr_tex.render_target().unwrap();
    let target_hdr_tex = gpu
        .create_texture(&nana_gpu::GpuTextureDescriptor {
            label: Some("target-hdr"),
            width: 128,
            height: 96,
            format: GpuTextureFormat::BGRA8_UNORM_SRGB,
            usage: nana_gpu::GpuTextureUsages::RENDER_TARGET | nana_gpu::GpuTextureUsages::COPY_SRC,
        })
        .unwrap();
    let target_hdr = target_hdr_tex.render_target().unwrap();

    // Paint SDR target once (retained path populates `dest.color`).
    let sdr_shown = {
        let mut frame = gpu.begin_frame("sdr-prime");
        let (_, painted) = painter
            .paint_onto(
                crate::PaintRequest::new(&sdr_scene, &mut frame, &target_sdr, viewport)
                    .target_id(RenderTargetId(10)),
                None,
            )
            .unwrap();
        frame.submit();
        painted.cursor
    };
    let dest_tex_before = painter
        .targets
        .get(&RenderTargetId(10))
        .and_then(|t| t.dest.as_ref())
        .and_then(|d| d.color_texture())
        .expect("retained dest.color allocated on first SDR paint")
        .clone();

    // Paint HDR/float window on the same painter, then switch back to SDR.
    painter.select_presentation(hdr);
    {
        let mut frame = gpu.begin_frame("hdr-interleave");
        painter
            .paint(
                crate::PaintRequest::new(&hdr_scene, &mut frame, &target_hdr, viewport)
                    .target_id(RenderTargetId(20)),
            )
            .unwrap();
        frame.submit();
    }
    painter.select_presentation(sdr);
    assert_eq!(painter.dest_pipeline_sets.len(), 1);

    // Mutate only the small card on SDR target 10; retained `dest.color` must survive
    // SDR<->HDR alternation and serve a partial-damage frame.
    sdr_scene.apply_delta([card([0.2, 0.9, 0.3, 1.0])], []);
    let mut frame = gpu.begin_frame("sdr-resume");
    let (outcome, painted) = painter
        .paint_onto(
            crate::PaintRequest::new(&sdr_scene, &mut frame, &target_sdr, viewport)
                .target_id(RenderTargetId(10)),
            sdr_shown.as_ref(),
        )
        .unwrap();
    frame.submit();
    painted
        .damage
        .expect("incremental damage after card color edit");
    let dest_tex_after = painter
        .targets
        .get(&RenderTargetId(10))
        .and_then(|t| t.dest.as_ref())
        .and_then(|d| d.color_texture())
        .expect("retained dest.color must survive SDR/HDR alternation")
        .clone();
    assert_eq!(dest_tex_before, dest_tex_after);
    assert!(
        outcome.used_partial_damage,
        "alternating SDR/HDR windows must preserve partial damage on retained dest (outcome={outcome:?})"
    );
}

#[test]
fn held_target_is_written_whole_after_unknown_slot_slot_resize_or_fetch_host_change() {
    let gpu = crate::test_gpu::context();
    let (device, queue) = (
        __framework::device(&gpu).clone(),
        __framework::queue(&gpu).clone(),
    );
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut painter = SceneWgpuPainter::for_test(format);
    let registry = crate::HostTextureRegistry::new();
    let make_host = |label| {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = crate::test_gpu::wrap_view(&tex.create_view(&Default::default()));
        (crate::HostTexture::new(&view), view)
    };
    let (host_tex, pip_view) = make_host("dmg-host-tex");
    registry.register_with_damage(
        "pip",
        host_tex.clone(),
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );
    // Registered before the first frame, though nothing draws it yet.
    let (early_tex, _early_view) = make_host("dmg-host-tex-early");
    registry.register_with_damage(
        "early",
        early_tex,
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );
    // The producer of "pip" publishes a frame that differs from the one
    // before it in `patch` alone. Every "written whole" case below carries
    // one, so that nothing but the case itself stands between the frame and
    // a partial repaint: a frame with no change at all is written whole too.
    let patch = PhysicalRect {
        x: 4,
        y: 4,
        width: 8,
        height: 8,
    };
    let publish_pip = |width, height| {
        host_tex.replace_texture(&pip_view);
        registry.register_with_damage(
            "pip",
            host_tex.clone(),
            width,
            height,
            crate::HostTextureAlphaMode::Premultiplied,
            Some(patch),
        );
    };
    let host_node = |id, x, y, size, slot: &'static str| {
        let mut node = colored_quad_node(id, x, y, size, size, [0.0; 4]);
        node.local_layout = node.layout;
        node.custom_render = Some(IrSceneGpuNode::host_texture(slot));
        node
    };

    let mut custom = colored_quad_node(1, 0.0, 0.0, 32.0, 32.0, [0.0; 4]);
    custom.custom_render = Some(IrSceneGpuNode::host_texture("pip"));
    // A second, small view of "pip", retargeted to other slots below.
    let mut scene = UiScene::new();
    scene.apply_delta([custom, host_node(2, 40.0, 40.0, 8.0, "pip")], []);
    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0; 4],
        clear: true,
    };
    let (_dst_tex, dst_view) = test_copy_target(&device, format, 64, 64);
    // One frame onto the preserved `dst_view`, told what the frame before
    // left there.
    let paint_held =
        |painter: &mut SceneWgpuPainter, scene: &UiScene, held: Option<&SurfaceCursor>| {
            let mut enc = device.create_command_encoder(&Default::default());
            let (outcome, painted) = painter
                .paint_encoder_onto(
                    scene,
                    &mut enc,
                    &dst_view,
                    viewport,
                    ScenePaintOptions::default(),
                    Some(&registry),
                    None,
                    held,
                )
                .unwrap();
            let _ = queue.submit([enc.finish()]);
            (outcome, painted)
        };
    let wrote_whole_target = |outcome: &crate::PaintOutcome, painted: &TargetPainted| {
        painted.damage.is_none() && !outcome.used_partial_damage
    };

    let (_, painted) = paint_held(&mut painter, &scene, None);
    let mut shown = painted.cursor;

    publish_pip(32, 32);
    let (outcome, painted) = paint_held(&mut painter, &scene, shown.as_ref());
    assert!(
        painted.damage.is_some() && outcome.used_partial_damage,
        "a slot the cursor knows yields incremental damage (outcome={outcome:?}, damage={:?})",
        painted.damage
    );
    shown = painted.cursor;

    // 1. A slot the cursor's frame did not know must write the whole target.
    // First the control: "early" was registered before the cursor's frame,
    // so a node that starts drawing it is the scene's damage and no more.
    scene.apply_delta([host_node(2, 40.0, 40.0, 8.0, "early")], []);
    let (outcome, painted) = paint_held(&mut painter, &scene, shown.as_ref());
    assert!(
        painted.damage.is_some() && outcome.used_partial_damage,
        "a slot registered before the cursor's frame is known to it (outcome={outcome:?}, damage={:?})",
        painted.damage
    );
    shown = painted.cursor;
    // "late" is registered after the cursor's frame and drawn by the next.
    let (late_tex, _late_view) = make_host("dmg-host-tex-late");
    registry.register_with_damage(
        "late",
        late_tex,
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );
    scene.apply_delta([host_node(2, 40.0, 40.0, 8.0, "late")], []);
    let (outcome, painted) = paint_held(&mut painter, &scene, shown.as_ref());
    assert!(
        wrote_whole_target(&outcome, &painted),
        "a slot registered after the cursor's frame is unknown to it (outcome={outcome:?}, damage={:?})",
        painted.damage
    );
    shown = painted.cursor;

    // 2. HostTexture size change must write the whole target, whatever the
    // producer says changed.
    publish_pip(16, 16);
    let (outcome, painted) = paint_held(&mut painter, &scene, shown.as_ref());
    assert!(
        wrote_whole_target(&outcome, &painted),
        "a resized slot is not its damage away (outcome={outcome:?}, damage={:?})",
        painted.damage
    );
    shown = painted.cursor;
    // Restore matching 32x32 binding.
    publish_pip(32, 32);
    let (_, painted) = paint_held(&mut painter, &scene, shown.as_ref());
    shown = painted.cursor;

    // 3. `fetch_host` egress change must write the whole target.
    let fetch_a = Some(super::image_url::loopback_fetch_host());
    let fetch_b = Some(super::image_url::loopback_fetch_host());
    painter.set_resource_fetch_host(fetch_a.clone());
    publish_pip(32, 32);
    let (outcome, painted) = paint_held(&mut painter, &scene, shown.as_ref());
    assert!(
        wrote_whole_target(&outcome, &painted),
        "a changed fetch_host ends the target as a base (outcome={outcome:?}, damage={:?})",
        painted.damage
    );

    // 4. Alternating two targets with distinct `fetch_host`s on a shared painter
    // preserves partial damage when `set_resource_fetch_host` is synced before
    // the target is painted, and writes it whole when a target's own host changes.
    let t1 = RenderTargetId(101);
    let t2 = RenderTargetId(102);
    let (_t1_tex, t1_view) = test_copy_target(&device, format, 64, 64);
    let (_t2_tex, t2_view) = test_copy_target(&device, format, 64, 64);
    let paint_target =
        |painter: &mut SceneWgpuPainter, id: RenderTargetId, held: Option<&SurfaceCursor>| {
            let view = if id == t1 { &t1_view } else { &t2_view };
            let mut enc = device.create_command_encoder(&Default::default());
            let (outcome, painted) = painter
                .paint_target_encoder_onto(
                    id,
                    &scene,
                    &mut enc,
                    view,
                    viewport,
                    ScenePaintOptions::default(),
                    Some(&registry),
                    None,
                    held,
                )
                .unwrap();
            let _ = queue.submit([enc.finish()]);
            (outcome, painted)
        };
    painter.set_resource_fetch_host(fetch_a.clone());
    let (_, painted) = paint_target(&mut painter, t1, None);
    let mut t1_shown = painted.cursor;
    painter.set_resource_fetch_host(fetch_b.clone());
    let _ = paint_target(&mut painter, t2, None);

    painter.set_resource_fetch_host(fetch_a.clone());
    publish_pip(32, 32);
    let (outcome, painted) = paint_target(&mut painter, t1, t1_shown.as_ref());
    assert!(
        painted.damage.is_some() && outcome.used_partial_damage,
        "syncing target 1 fetch_host before painting it must keep incremental damage after painting target 2 (outcome={outcome:?}, damage={:?})",
        painted.damage
    );
    t1_shown = painted.cursor;

    painter.set_resource_fetch_host(fetch_b);
    publish_pip(32, 32);
    let (outcome, painted) = paint_target(&mut painter, t1, t1_shown.as_ref());
    assert!(
        wrote_whole_target(&outcome, &painted),
        "changing target 1 fetch_host before painting it must write the whole target (outcome={outcome:?}, damage={:?})",
        painted.damage
    );
}

#[test]
fn backdrop_filter_with_split_outset_shadow_keeps_main_surface_gradient_mask() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);

    let left_red = colored_quad_node(1, 0.0, 0.0, 64.0, 96.0, [1.0, 0.0, 0.0, 1.0]);
    let right_blue = colored_quad_node(2, 64.0, 0.0, 64.0, 96.0, [0.0, 0.0, 1.0, 1.0]);

    let mut card = paint_surface_quad_node(
        3,
        32.0,
        16.0,
        64.0,
        64.0,
        [0.0, 0.0, 0.0, 0.0],
        nana_ui_scene::QuadSurfacePaint {
            mask: Some(nana_ui_core::MaskImage::Gradient(
                nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                    angle_deg: 180.0,
                    stops: vec![
                        nana_ui_core::GradientStop {
                            position: 0.0,
                            color: [1.0, 1.0, 1.0, 1.0].into(),
                        },
                        nana_ui_core::GradientStop {
                            position: 1.0,
                            color: [0.0, 0.0, 0.0, 0.0].into(),
                        },
                    ],
                }),
            )),
            ..Default::default()
        },
    );
    let ls = Arc::make_mut(&mut card.source_style.layout);
    ls.paint.backdrop_filter = Some(nana_ui_core::BackdropFilter {
        blur_radius: 10.0,
        saturate: 1.0,
    });
    ls.paint.box_shadows.push(nana_ui_core::BoxShadowSpec {
        offset_x: 0.0,
        offset_y: 4.0,
        blur_radius: 8.0,
        spread_radius: 0.0,
        color: nana_ui_core::PaintColor::srgb([0.0, 0.0, 0.0, 0.5]),
        inset: false,
    });

    let mut scene = UiScene::new();
    scene.apply_delta([left_red, right_blue, card], []);
    let pixels = paint_scene_rgba(
        &device,
        &queue,
        &mut painter,
        &scene,
        [128.0, 96.0],
        [128, 96],
        1.0,
    );

    // Near the red/blue seam at x=60: top (y=20, opaque mask) blurs blue into red,
    // whereas bottom (y=76, transparent mask) lets the crisp unblurred red background show.
    let top_seam = pixel(&pixels, 128, 60, 20);
    let bottom_seam = pixel(&pixels, 128, 60, 76);
    assert!(
        top_seam[2] > 20,
        "top of masked backdrop-filter card must blur blue across seam, got {top_seam:?}"
    );
    assert!(
        bottom_seam[2] < 10 && bottom_seam[0] > 100,
        "bottom transparent edge of gradient mask must skip backdrop blur composite, got {bottom_seam:?}"
    );
}

#[test]
fn retained_no_clear_clears_offscreen_dest_to_transparent_without_accumulating() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let (target_tex, target_view) = test_copy_target(&device, format, 32, 32);

    // Layer 0: translucent red background `[1, 0, 0, 0.5]` drawn with `clear = true`
    // (populates retained `dest.color` and `target_tex` with 50% red).
    let mut bg = UiScene::new();
    bg.apply_delta(
        [colored_quad_node(
            1,
            0.0,
            0.0,
            32.0,
            32.0,
            [1.0, 0.0, 0.0, 0.5],
        )],
        [],
    );
    let mut enc0 = device.create_command_encoder(&Default::default());
    let vp_clear = ScenePaintViewport {
        logical_size: [32.0, 32.0],
        physical_size: [32, 32],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0; 4],
        clear: true,
    };
    painter
        .paint_encoder_with_options(
            &bg,
            &mut enc0,
            &target_view,
            vp_clear,
            ScenePaintOptions::default(),
            None,
            None,
        )
        .unwrap();
    queue.submit(Some(enc0.finish()));

    // Layer 1: translucent blue overlay `[0, 0, 1, 0.5]` drawn with `clear = false` (Retained).
    // If `dest.color` were loaded instead of cleared to transparent, Layer 0's 50% red in
    // `dest.color` would double-accumulate onto `target_tex` (raising alpha at (24, 24) from
    // ~128 to ~191 and at (8, 8) from ~191 to ~223).
    let mut overlay = UiScene::new();
    overlay.apply_delta(
        [colored_quad_node(
            2,
            0.0,
            0.0,
            16.0,
            16.0,
            [0.0, 0.0, 1.0, 0.5],
        )],
        [],
    );
    let vp_no_clear = ScenePaintViewport {
        clear: false,
        ..vp_clear
    };

    let mut enc1 = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder_with_options(
            &overlay,
            &mut enc1,
            &target_view,
            vp_no_clear,
            ScenePaintOptions::default(),
            None,
            None,
        )
        .unwrap();
    let px_after_one = readback_rgba(&device, &queue, enc1, &target_tex, 32, 32);
    // Outside overlay (24, 24): must remain single 50% red (~128 alpha), not 75% (~191).
    let outside = pixel(&px_after_one, 32, 24, 24);
    assert!(
        (125..=131).contains(&outside[3]) && (125..=131).contains(&outside[0]),
        "outside overlay must keep single 50% red without dest.color accumulation, got {outside:?}"
    );
    // Inside overlay (8, 8): 50% blue over 50% red -> alpha ~191 (`0.75`), not ~223 (`0.875`).
    let inside = pixel(&px_after_one, 32, 8, 8);
    assert!(
        (188..=195).contains(&inside[3]),
        "50% blue over 50% red must yield ~0.75 alpha (191), got {inside:?}"
    );

    // Also paint Layer 1 (`clear = false`) onto a fresh green target using the same painter:
    // stale pixels from prior `dest.color` draws must never bleed into `target2`.
    let (target2_tex, target2_view) = test_copy_target(&device, format, 32, 32);
    let mut green_scene = UiScene::new();
    green_scene.apply_delta(
        [colored_quad_node(
            3,
            0.0,
            0.0,
            32.0,
            32.0,
            [0.0, 1.0, 0.0, 1.0],
        )],
        [],
    );
    let mut green_painter = SceneWgpuPainter::for_test(format);
    let mut enc_g = device.create_command_encoder(&Default::default());
    green_painter
        .paint_encoder_with_options(
            &green_scene,
            &mut enc_g,
            &target2_view,
            vp_clear,
            ScenePaintOptions::default(),
            None,
            None,
        )
        .unwrap();
    queue.submit(Some(enc_g.finish()));

    let mut enc2 = device.create_command_encoder(&Default::default());
    painter
        .paint_encoder_with_options(
            &overlay,
            &mut enc2,
            &target2_view,
            vp_no_clear,
            ScenePaintOptions::default(),
            None,
            None,
        )
        .unwrap();
    let px_target2 = readback_rgba(&device, &queue, enc2, &target2_tex, 32, 32);
    assert_eq!(
        pixel(&px_target2, 32, 24, 24),
        [0, 255, 0, 255],
        "no-clear retained draw must not leak prior dest.color red into green target"
    );
    let over_green = pixel(&px_target2, 32, 8, 8);
    assert!(
        over_green[0] == 0
            && (125..=131).contains(&over_green[1])
            && (125..=131).contains(&over_green[2]),
        "50% blue over green must have zero red bleed, got {over_green:?}"
    );
}

/// A flip-model swapchain in miniature: three targets that each keep what was
/// last painted onto them come round in turn, so each is three frames behind
/// when it does. Handed the cursor it was left with, the painter has to bring
/// each up from its own frame, whatever it painted onto the others since.
fn flip_ring_buffers_are_each_brought_up_from_their_own_frame(with_host_texture: bool) {
    const BUFFERS: usize = 3;
    const CARD: f32 = 24.0;
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.08, 0.09, 0.12, 1.0],
        clear: true,
    };
    let movable_quad = |id, x, y, w, h, color| {
        let mut node = colored_quad_node(id, x, y, w, h, color);
        node.local_layout = node.layout;
        node
    };
    let card = |x, y| movable_quad(2, x, y, CARD, CARD, [0.85, 0.25, 0.25, 1.0]);
    // Where the card is in each frame, and the texel patch a producer adds
    // to the host texture in the same frame.
    let positions: [(f32, f32); 8] = [
        (48.0, 12.0),
        (70.0, 10.0),
        (56.0, 16.0),
        (76.0, 14.0),
        (50.0, 8.0),
        (72.0, 16.0),
        (60.0, 12.0),
        (66.0, 9.0),
    ];
    let patch = |frame: usize| PhysicalRect {
        x: 2 + 3 * frame as u32,
        y: 4 + 2 * frame as u32,
        width: 5,
        height: 5,
    };

    let mut scene = UiScene::new();
    let mut nodes = vec![
        movable_quad(1, 0.0, 0.0, 128.0, 96.0, [0.14, 0.16, 0.20, 1.0]),
        card(positions[0].0, positions[0].1),
    ];
    if with_host_texture {
        let mut host_parent =
            extracted_div(4, &[40], 8.0, 52.0, 32.0, 32.0, Default::default(), None);
        host_parent.local_layout = host_parent.layout;
        let mut host_layer = host_texture_child(40, 4, 8.0, 52.0, 32.0, 32.0, "live");
        host_layer.local_layout = host_layer.layout;
        nodes.push(host_parent);
        nodes.push(host_layer);
    }
    scene.apply_delta(nodes, []);

    // The producer's frame `n` shows every patch up to `n`.
    let host_frame = |upto: usize| -> wgpu::Texture {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flip_ring_host_src"),
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut px = vec![0u8; 32 * 32 * 4];
        for chunk in px.as_chunks_mut::<4>().0 {
            chunk.copy_from_slice(&[60, 80, 180, 255]);
        }
        for frame in 1..=upto {
            let rect = patch(frame);
            for y in rect.y..rect.y + rect.height {
                for x in rect.x..rect.x + rect.width {
                    let i = ((y * 32 + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&[220, 200, (30 * frame) as u8, 255]);
                }
            }
        }
        queue.write_texture(
            tex.as_image_copy(),
            &px,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(32 * 4),
                rows_per_image: Some(32),
            },
            wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
        );
        tex
    };
    let registry = HostTextureRegistry::new();
    let first = host_frame(0);
    let host_tex = crate::HostTexture::new(&crate::test_gpu::wrap_view(
        &first.create_view(&Default::default()),
    ));
    registry.register_with_damage(
        "live",
        host_tex.clone(),
        32,
        32,
        crate::HostTextureAlphaMode::Premultiplied,
        None,
    );
    let mut host_frames = vec![first];

    let render_ref = |scene: &UiScene| -> Vec<u8> {
        let mut ref_painter = SceneWgpuPainter::for_test(format);
        let (tex, view) = test_copy_target(&device, format, 128, 96);
        let mut enc = device.create_command_encoder(&Default::default());
        ref_painter
            .paint_encoder(scene, &mut enc, &view, viewport, Some(&registry), None)
            .unwrap();
        readback_rgba(&device, &queue, enc, &tex, 128, 96)
    };

    let mut painter = SceneWgpuPainter::for_test(format);
    let buffers: Vec<_> = (0..BUFFERS)
        .map(|_| test_copy_target(&device, format, 128, 96))
        .collect();
    let mut cursors: [Option<super::SurfaceCursor>; BUFFERS] = Default::default();

    for (frame, &(x, y)) in positions.iter().enumerate() {
        if frame > 0 {
            scene.apply_delta([card(x, y)], []);
            if with_host_texture {
                let next = host_frame(frame);
                host_tex.replace_texture(&crate::test_gpu::wrap_view(
                    &next.create_view(&Default::default()),
                ));
                registry.register_with_damage(
                    "live",
                    host_tex.clone(),
                    32,
                    32,
                    crate::HostTextureAlphaMode::Premultiplied,
                    Some(patch(frame)),
                );
                host_frames.push(next);
            }
        }
        let buffer = frame % BUFFERS;
        let (target_tex, target_view) = &buffers[buffer];
        let mut enc = device.create_command_encoder(&Default::default());
        let (outcome, painted) = painter
            .paint_encoder_onto(
                &scene,
                &mut enc,
                target_view,
                viewport,
                Default::default(),
                Some(&registry),
                None,
                cursors[buffer].as_ref(),
            )
            .unwrap();
        let pixels = readback_rgba(&device, &queue, enc, target_tex, 128, 96);
        assert_eq!(
            pixels,
            render_ref(&scene),
            "frame {frame} on buffer {buffer}"
        );
        assert_eq!(outcome.used_direct_routing, with_host_texture);

        if frame < BUFFERS {
            // Nothing is known of a buffer before its first frame.
            assert_eq!(painted.damage, None, "frame {frame}");
        } else {
            let written = painted
                .damage
                .unwrap_or_else(|| panic!("frame {frame} wrote buffer {buffer} whole"));
            assert!(outcome.used_partial_damage);
            // The buffer last showed frame `frame - BUFFERS`: it takes the
            // card everywhere it has been since, and where it was then.
            let mut expected = super::damage::EMPTY_RECT;
            for &(x, y) in &positions[frame - BUFFERS..=frame] {
                let at = PhysicalRect {
                    x: x as u32,
                    y: y as u32,
                    width: CARD as u32,
                    height: CARD as u32,
                };
                assert!(
                    crate::gpu_view::contains_physical(written, at),
                    "frame {frame}: {written:?} leaves out the card at {at:?}"
                );
                expected = crate::gpu_view::union_physical(expected, at);
            }
            if with_host_texture {
                // And every patch the producer added since, where the host
                // texture is drawn.
                for since in frame - BUFFERS + 1..=frame {
                    let source = patch(since);
                    let at = PhysicalRect {
                        x: 8 + source.x,
                        y: 52 + source.y,
                        ..source
                    };
                    assert!(
                        crate::gpu_view::contains_physical(written, at),
                        "frame {frame}: {written:?} leaves out the patch at {at:?}"
                    );
                    expected = crate::gpu_view::union_physical(expected, at);
                }
            }
            // No wider than that, give or take the pads the scene and the
            // painter put round a change for its anti-aliased edge.
            let padded = PhysicalRect {
                x: expected.x - 4,
                y: expected.y - 4,
                width: expected.width + 8,
                height: expected.height + 8,
            };
            assert!(
                crate::gpu_view::contains_physical(padded, written),
                "frame {frame}: {written:?} is wider than {padded:?}"
            );
        }
        cursors[buffer] = painted.cursor;
        assert!(cursors[buffer].is_some(), "frame {frame}");
    }
}

#[test]
fn flip_ring_buffers_are_each_brought_up_from_their_own_frame_through_the_dest() {
    flip_ring_buffers_are_each_brought_up_from_their_own_frame(false);
}

#[test]
fn flip_ring_buffers_are_each_brought_up_from_their_own_frame_painted_directly() {
    flip_ring_buffers_are_each_brought_up_from_their_own_frame(true);
}

/// A cursor is only good for the pixels it was handed out for. Shown to
/// another target of the same painter, to another painter, or back to its
/// own target after the painter forgot that target and built it again, it
/// is not a base: the frame is written whole.
#[test]
fn a_cursor_from_other_pixels_is_no_base() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.08, 0.09, 0.12, 1.0],
        clear: true,
    };
    let movable_quad = |id, x, y, w, h, color| {
        let mut node = colored_quad_node(id, x, y, w, h, color);
        node.local_layout = node.layout;
        node
    };
    let card = |x| movable_quad(2, x, 12.0, 24.0, 24.0, [0.85, 0.25, 0.25, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            movable_quad(1, 0.0, 0.0, 128.0, 96.0, [0.14, 0.16, 0.20, 1.0]),
            card(20.0),
        ],
        [],
    );
    let (target_tex, target_view) = test_copy_target(&device, format, 128, 96);
    let mut painter = SceneWgpuPainter::for_test(format);
    let mut other_painter = SceneWgpuPainter::for_test(format);
    let id_a = RenderTargetId(71);
    let id_b = RenderTargetId(72);
    let paint = |painter: &mut SceneWgpuPainter,
                 id: RenderTargetId,
                 scene: &UiScene,
                 held: Option<&super::SurfaceCursor>| {
        let mut enc = device.create_command_encoder(&Default::default());
        let (_, painted) = painter
            .paint_target_encoder_onto(
                id,
                scene,
                &mut enc,
                &target_view,
                viewport,
                Default::default(),
                None,
                None,
                held,
            )
            .unwrap();
        queue.submit([enc.finish()]);
        painted
    };

    let first = paint(&mut painter, id_a, &scene, None);
    let cursor = first.cursor.expect("a still frame leaves a cursor");
    assert_eq!(first.damage, None);

    scene.apply_delta([card(40.0)], []);
    // Its own target, as a control: the frame is confined to what changed.
    let own = paint(&mut painter, id_a, &scene, Some(&cursor));
    assert!(own.damage.is_some());
    let stale = own.cursor.expect("cursor");

    // Each of the others is painted once on its own, so that its dest is a
    // frame ahead of the cursor: nothing but the cursor's origin then says
    // the pixels it describes are not the ones being painted.
    scene.apply_delta([card(60.0)], []);
    paint(&mut painter, id_b, &scene, None);
    paint(&mut other_painter, id_a, &scene, None);
    scene.apply_delta([card(80.0)], []);
    assert_eq!(paint(&mut painter, id_b, &scene, Some(&stale)).damage, None);
    assert_eq!(
        paint(&mut other_painter, id_a, &scene, Some(&stale)).damage,
        None
    );

    // The target is forgotten and built again under the same id.
    let before = paint(&mut painter, id_a, &scene, Some(&stale))
        .cursor
        .expect("cursor");
    painter.remove_target(id_a);
    paint(&mut painter, id_a, &scene, None);
    scene.apply_delta([card(90.0)], []);
    assert_eq!(
        paint(&mut painter, id_a, &scene, Some(&before)).damage,
        None
    );
    let _ = target_tex;
}

/// The presentation driver is what a native host paints its window through:
/// the cursor a host hands it for a preserved backbuffer reaches the painter,
/// and what the painter left on the buffer comes back for the host to
/// present with and to keep.
#[test]
fn the_presentation_driver_carries_a_backbuffers_cursor_to_the_painter_and_back() {
    use crate::output::driver::frame_driver::{
        DirectPresentation, PreparedPresentation, PresentationFrameDriver,
    };
    let gpu = crate::test_gpu::context();
    let profile =
        super::ScenePresentationProfile::sdr(nana_gpu::GpuTextureFormat::BGRA8_UNORM_SRGB);
    let viewport = ScenePaintViewport {
        logical_size: [128.0, 96.0],
        physical_size: [128, 96],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.08, 0.09, 0.12, 1.0],
        clear: true,
    };
    let movable_quad = |id, x, y, w, h, color| {
        let mut node = colored_quad_node(id, x, y, w, h, color);
        node.local_layout = node.layout;
        node
    };
    let card = |x| movable_quad(2, x, 12.0, 24.0, 24.0, [0.85, 0.25, 0.25, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            movable_quad(1, 0.0, 0.0, 128.0, 96.0, [0.14, 0.16, 0.20, 1.0]),
            card(20.0),
        ],
        [],
    );
    let backbuffer = gpu
        .create_texture(&nana_gpu::GpuTextureDescriptor {
            label: Some("preserved backbuffer stand-in"),
            width: 128,
            height: 96,
            format: profile.target_format,
            usage: nana_gpu::GpuTextureUsages::RENDER_TARGET | nana_gpu::GpuTextureUsages::COPY_SRC,
        })
        .unwrap();
    let target = backbuffer.render_target().unwrap();
    let mut painters = std::collections::HashMap::new();
    let mut present = |scene: &UiScene, held: Option<super::SurfaceCursor>| {
        let direct = DirectPresentation {
            id: RenderTargetId(77),
            profile,
            viewport,
            alpha: super::AlphaEncoding::Linear,
            text_aa: None,
            parameters: Default::default(),
            held,
        };
        let mut frame = gpu.begin_frame("driver cursor round trip");
        let recorded = PresentationFrameDriver::encode(
            PreparedPresentation::new(Some(direct), None, None),
            scene,
            None,
            &mut frame,
            &gpu,
            &mut painters,
            None,
            Some(&target),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        frame.submit();
        assert!(recorded.direct_ui && !recorded.shared);
        recorded.painted
    };

    let first = present(&scene, None);
    assert_eq!(first.damage, None);
    let cursor = first.cursor.expect("the driver hands the cursor back");

    scene.apply_delta([card(60.0)], []);
    let second = present(&scene, Some(cursor));
    let written = second.damage.expect("only the card's move is written");
    assert!(
        written.x <= 20 && written.x + written.width >= 84,
        "{written:?}"
    );
    assert!(written.width < 128 && written.height < 96, "{written:?}");

    // A host that does not know what the buffer holds gets it written whole.
    scene.apply_delta([card(80.0)], []);
    assert_eq!(present(&scene, None).damage, None);
}

/// A background and a card that moves over it, with a host texture drawn
/// below them when the frame is to be painted straight onto its target.
struct CardStage {
    device: wgpu::Device,
    queue: wgpu::Queue,
    scene: UiScene,
    registry: Option<HostTextureRegistry>,
    _host_source: Option<wgpu::Texture>,
}

impl CardStage {
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
    const SIZE: [u32; 2] = [128, 96];
    const CARD: u32 = 24;
    const CARD_Y: u32 = 12;

    fn viewport() -> ScenePaintViewport {
        ScenePaintViewport {
            logical_size: [Self::SIZE[0] as f32, Self::SIZE[1] as f32],
            physical_size: Self::SIZE,
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.08, 0.09, 0.12, 1.0],
            clear: true,
        }
    }

    fn movable_quad(id: u64, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) -> ExtractedNode {
        let mut node = colored_quad_node(id, x, y, w, h, color);
        node.local_layout = node.layout;
        node
    }

    fn card(x: u32) -> ExtractedNode {
        Self::movable_quad(
            2,
            x as f32,
            Self::CARD_Y as f32,
            Self::CARD as f32,
            Self::CARD as f32,
            [0.85, 0.25, 0.25, 1.0],
        )
    }

    /// Where the card is when it stands at `x`.
    fn card_rect(x: u32) -> PhysicalRect {
        PhysicalRect {
            x,
            y: Self::CARD_Y,
            width: Self::CARD,
            height: Self::CARD,
        }
    }

    /// The card at `card_x`. `direct` adds the host texture, whose pixels
    /// the painter cannot keep a copy of.
    fn new(direct: bool, card_x: u32) -> Self {
        let (device, queue) = test_device();
        let mut nodes = vec![
            Self::movable_quad(1, 0.0, 0.0, 128.0, 96.0, [0.14, 0.16, 0.20, 1.0]),
            Self::card(card_x),
        ];
        let mut registry = None;
        let mut host_source = None;
        if direct {
            let mut host_parent =
                extracted_div(4, &[40], 8.0, 52.0, 32.0, 32.0, Default::default(), None);
            host_parent.local_layout = host_parent.layout;
            let mut host_layer = host_texture_child(40, 4, 8.0, 52.0, 32.0, 32.0, "live");
            host_layer.local_layout = host_layer.layout;
            nodes.push(host_parent);
            nodes.push(host_layer);

            let extent = wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            };
            let source = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("card stage host source"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: Self::FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let texels: Vec<u8> = [60u8, 80, 180, 255].repeat(32 * 32);
            queue.write_texture(
                source.as_image_copy(),
                &texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(32 * 4),
                    rows_per_image: Some(32),
                },
                extent,
            );
            let slots = HostTextureRegistry::new();
            slots.register_with_damage(
                "live",
                crate::HostTexture::new(&crate::test_gpu::wrap_view(
                    &source.create_view(&Default::default()),
                )),
                32,
                32,
                crate::HostTextureAlphaMode::Premultiplied,
                None,
            );
            registry = Some(slots);
            host_source = Some(source);
        }
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        Self {
            device,
            queue,
            scene,
            registry,
            _host_source: host_source,
        }
    }

    fn move_card(&mut self, x: u32) {
        self.scene.apply_delta([Self::card(x)], []);
    }

    /// A target that keeps what is painted onto it, all zero until then.
    fn target(&self) -> (wgpu::Texture, wgpu::TextureView) {
        test_copy_target(&self.device, Self::FORMAT, Self::SIZE[0], Self::SIZE[1])
    }

    /// Paints the stage as it stands onto `target`, and reads `target` back.
    fn paint(
        &self,
        painter: &mut SceneWgpuPainter,
        target: &(wgpu::Texture, wgpu::TextureView),
        viewport: ScenePaintViewport,
        options: super::ScenePaintOptions,
        held: Option<&super::SurfaceCursor>,
    ) -> (PaintOutcome, super::TargetPainted, Vec<u8>) {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let (outcome, painted) = painter
            .paint_encoder_onto(
                &self.scene,
                &mut encoder,
                &target.1,
                viewport,
                options,
                self.registry.as_ref(),
                None,
                held,
            )
            .unwrap();
        let pixels = readback_rgba(
            &self.device,
            &self.queue,
            encoder,
            &target.0,
            Self::SIZE[0],
            Self::SIZE[1],
        );
        (outcome, painted, pixels)
    }

    /// The stage as it stands, painted from nothing.
    fn reference(&self) -> Vec<u8> {
        let mut painter = SceneWgpuPainter::for_test(Self::FORMAT);
        self.paint(
            &mut painter,
            &self.target(),
            Self::viewport(),
            Default::default(),
            None,
        )
        .2
    }
}

/// A caller that names a rect covering what changed gets exactly that rect
/// written and nothing else, whichever way the frame is painted. The frame
/// goes onto a target that holds nothing, so what the paint left alone
/// stays zero.
fn a_callers_own_rect_is_all_the_frame_writes(direct: bool) {
    let mut stage = CardStage::new(direct, 20);
    let mut painter = SceneWgpuPainter::for_test(CardStage::FORMAT);
    let kept = stage.target();
    let (first, painted, _) = stage.paint(
        &mut painter,
        &kept,
        CardStage::viewport(),
        Default::default(),
        None,
    );
    assert_eq!(first.used_direct_routing, direct);
    assert_eq!(painted.damage, None);

    stage.move_card(60);
    // Both places of the card, with room for the anti-aliasing pad.
    let named = PhysicalRect {
        x: 12,
        y: 4,
        width: 80,
        height: 40,
    };
    let untouched = stage.target();
    let (outcome, painted, pixels) = stage.paint(
        &mut painter,
        &untouched,
        CardStage::viewport(),
        super::ScenePaintOptions {
            damage: Some(named),
            ..Default::default()
        },
        None,
    );
    assert_eq!(outcome.used_direct_routing, direct);
    assert!(outcome.used_partial_damage);
    assert_eq!(painted.damage, Some(named));

    let reference = stage.reference();
    let width = CardStage::SIZE[0];
    let mut inside = 0;
    for y in 0..CardStage::SIZE[1] {
        for x in 0..width {
            let at = ((y * width + x) * 4) as usize;
            let within = x >= named.x
                && x < named.x + named.width
                && y >= named.y
                && y < named.y + named.height;
            if within {
                assert_eq!(pixels[at..at + 4], reference[at..at + 4], "({x}, {y})");
                inside += 1;
            } else {
                assert_eq!(pixels[at..at + 4], [0; 4], "({x}, {y}) was written");
            }
        }
    }
    assert_eq!(inside, named.width * named.height);
}

#[test]
fn a_callers_own_rect_is_all_the_frame_writes_through_the_dest() {
    a_callers_own_rect_is_all_the_frame_writes(false);
}

#[test]
fn a_callers_own_rect_is_all_the_frame_writes_painted_directly() {
    a_callers_own_rect_is_all_the_frame_writes(true);
}

/// A still frame is blitted from the dest as it is. A buffer that comes
/// round a frame behind takes only what it lacks of that, and the cursor it
/// is left with is as good a base as one from a painted frame.
#[test]
fn a_still_frame_brings_a_buffer_up_from_the_dest_alone() {
    let mut stage = CardStage::new(false, 20);
    let mut painter = SceneWgpuPainter::for_test(CardStage::FORMAT);
    let buffers = [stage.target(), stage.target()];
    let viewport = CardStage::viewport();
    let options = super::ScenePaintOptions::default();

    let (_, on_first, _) = stage.paint(&mut painter, &buffers[0], viewport, options, None);
    stage.move_card(60);
    let (_, on_second, _) = stage.paint(&mut painter, &buffers[1], viewport, options, None);
    assert_eq!(on_second.damage, None);

    // Nothing has changed since the frame on the second buffer, and the
    // first is a frame behind it.
    let (outcome, caught_up, pixels) = stage.paint(
        &mut painter,
        &buffers[0],
        viewport,
        options,
        on_first.cursor.as_ref(),
    );
    assert!(outcome.used_cached_dest && outcome.used_partial_damage);
    assert_eq!(painter.core.last_dest_pass_counts.unwrap().blit, 1);
    let written = caught_up.damage.expect("only the card's move is blitted");
    for x in [20, 60] {
        assert!(
            crate::gpu_view::contains_physical(written, CardStage::card_rect(x)),
            "{written:?} leaves out the card at {x}"
        );
    }
    assert!(written.height < 40, "{written:?}");
    assert_eq!(pixels, stage.reference());

    // The buffer now shows this frame. Asked for again with nothing changed,
    // it has nothing to take; that is not told from having no base, and the
    // dest is blitted whole.
    let (outcome, again, pixels) = stage.paint(
        &mut painter,
        &buffers[0],
        viewport,
        options,
        caught_up.cursor.as_ref(),
    );
    assert!(outcome.used_cached_dest && !outcome.used_partial_damage);
    assert_eq!(again.damage, None);
    assert_eq!(pixels, stage.reference());

    // The cursor a blit left is a base for the frames after it.
    stage.move_card(90);
    let (outcome, moved, pixels) = stage.paint(
        &mut painter,
        &buffers[0],
        viewport,
        options,
        again.cursor.as_ref(),
    );
    assert!(!outcome.used_cached_dest && outcome.used_partial_damage);
    let written = moved.damage.expect("only the card's move is written");
    assert!(crate::gpu_view::contains_physical(
        written,
        CardStage::card_rect(60)
    ));
    assert!(crate::gpu_view::contains_physical(
        written,
        CardStage::card_rect(90)
    ));
    assert!(
        written.x > 44,
        "{written:?} reaches back to a place the buffer left"
    );
    assert_eq!(pixels, stage.reference());
}

/// What the caller says the target lacks wins over what the target's cursor
/// says: the caller may know of pixels the painter does not.
#[test]
fn a_callers_own_rect_wins_over_the_targets_cursor() {
    for direct in [false, true] {
        let mut stage = CardStage::new(direct, 20);
        let mut painter = SceneWgpuPainter::for_test(CardStage::FORMAT);
        let kept = stage.target();
        let viewport = CardStage::viewport();
        let (_, first, _) = stage.paint(&mut painter, &kept, viewport, Default::default(), None);

        stage.move_card(60);
        let named = PhysicalRect {
            x: 4,
            y: 2,
            width: 100,
            height: 60,
        };
        let (outcome, painted, pixels) = stage.paint(
            &mut painter,
            &kept,
            viewport,
            super::ScenePaintOptions {
                damage: Some(named),
                ..Default::default()
            },
            first.cursor.as_ref(),
        );
        assert!(outcome.used_partial_damage, "direct={direct}");
        assert_eq!(painted.damage, Some(named), "direct={direct}");
        assert_eq!(pixels, stage.reference(), "direct={direct}");

        // A rect that leaves out where the card was, which the cursor would
        // not: it is the caller's rect that is acted on. Painted directly it
        // is all that is written. Through the dest it does not cover what
        // the dest repaints, so it is not trusted and the target is written
        // whole; a rect made from the cursor's would have been.
        stage.move_card(90);
        let new_place_only = PhysicalRect {
            x: 86,
            y: 8,
            width: 34,
            height: 34,
        };
        let (_, painted, pixels) = stage.paint(
            &mut painter,
            &kept,
            viewport,
            super::ScenePaintOptions {
                damage: Some(new_place_only),
                ..Default::default()
            },
            painted.cursor.as_ref(),
        );
        if direct {
            assert_eq!(painted.damage, Some(new_place_only));
        } else {
            assert_eq!(painted.damage, None);
            assert_eq!(pixels, stage.reference());
        }
    }
}

/// A frame that does not clear its viewport paints over what is there, so
/// no part of it can be left out, cursor or not. Such a frame does not own
/// its target and goes through the dest, host texture or none.
#[test]
fn a_frame_that_does_not_clear_is_written_whole_over_a_cursor() {
    for direct in [false, true] {
        let mut stage = CardStage::new(direct, 20);
        let mut painter = SceneWgpuPainter::for_test(CardStage::FORMAT);
        let kept = stage.target();
        let over = ScenePaintViewport {
            clear: false,
            ..CardStage::viewport()
        };
        let (outcome, first, _) = stage.paint(&mut painter, &kept, over, Default::default(), None);
        assert!(!outcome.used_direct_routing, "direct={direct}");
        assert_eq!(first.damage, None);
        assert!(first.cursor.is_some(), "direct={direct}");

        stage.move_card(60);
        let (outcome, painted, pixels) = stage.paint(
            &mut painter,
            &kept,
            over,
            Default::default(),
            first.cursor.as_ref(),
        );
        assert!(!outcome.used_partial_damage, "direct={direct}");
        assert_eq!(painted.damage, None, "direct={direct}");
        // The background covers the viewport, so the frame is the same one
        // a clearing paint makes.
        assert_eq!(pixels, stage.reference(), "direct={direct}");
    }
}

/// Presentation parameters are in a target's pixels: a frame under other
/// parameters is written whole, and no damage tells the two apart.
#[test]
fn a_change_of_presentation_parameters_is_written_whole_and_starts_a_new_line() {
    for direct in [false, true] {
        let mut stage = CardStage::new(direct, 20);
        let mut painter = SceneWgpuPainter::for_test(CardStage::FORMAT);
        let kept = stage.target();
        let viewport = CardStage::viewport();
        let under = |headroom| super::ScenePaintOptions {
            presentation: super::ScenePresentationParameters::new(headroom, 203.0),
            ..Default::default()
        };

        let (_, first, _) = stage.paint(&mut painter, &kept, viewport, under(2.0), None);
        let first = first.cursor.expect("a cursor");

        stage.move_card(60);
        let (outcome, second, _) =
            stage.paint(&mut painter, &kept, viewport, under(4.0), Some(&first));
        // The dest's pixels are stored before the parameters apply, so a
        // retained frame still repaints only the card's move there; it is
        // the target that takes the whole frame.
        assert_eq!(outcome.used_partial_damage, !direct);
        assert_eq!(second.damage, None, "direct={direct}");
        let second = second.cursor.expect("a cursor");
        assert!(!first.leads_to(&second), "direct={direct}");

        stage.move_card(90);
        let (outcome, third, pixels) =
            stage.paint(&mut painter, &kept, viewport, under(4.0), Some(&second));
        assert!(outcome.used_partial_damage, "direct={direct}");
        assert!(third.damage.is_some(), "direct={direct}");
        let third = third.cursor.expect("a cursor");
        assert!(second.leads_to(&third));
        // An SDR target's pixels do not depend on the parameters, so the
        // reference painted under the default ones is the same frame.
        assert_eq!(pixels, stage.reference(), "direct={direct}");

        // A still frame under other parameters: the dest is blitted as it
        // is where there is one, and the cursor handed back is of the
        // parameters the target was written under, not the dest's.
        let (outcome, still, _) =
            stage.paint(&mut painter, &kept, viewport, under(8.0), Some(&third));
        assert_eq!(outcome.used_cached_dest, !direct);
        assert_eq!(still.damage, None, "direct={direct}");
        let still = still.cursor.expect("a cursor");
        assert!(!third.leads_to(&still), "direct={direct}");

        // So a frame under the parameters before is written whole over it.
        stage.move_card(40);
        let (_, back, pixels) =
            stage.paint(&mut painter, &kept, viewport, under(4.0), Some(&still));
        assert_eq!(back.damage, None, "direct={direct}");
        assert_eq!(pixels, stage.reference(), "direct={direct}");
    }
}

#[test]
fn analytical_sdf_circle_preserves_subpixel_center_thick_stroke_clip_and_rotation() {
    use nana_ui_runtime::{LayoutBox, PaintPath, StrokeStyle};

    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            // Subpixel-positioned fractional circles side by side: shifting left edge from
            // 35.25 to 35.75 must reduce x=35 coverage rather than snapping to integer grid.
            let mut left_frac = PaintPath::new();
            left_frac.ellipse(LayoutBox {
                x: 4.3,
                y: 4.6,
                width: 20.0,
                height: 20.0,
            });
            cx.fill_path(&left_frac, [1.0, 0.0, 0.0, 1.0]);

            let mut shift_a = PaintPath::new();
            shift_a.ellipse(LayoutBox {
                x: 35.25,
                y: 4.0,
                width: 20.0,
                height: 20.0,
            });
            cx.fill_path(&shift_a, [1.0, 0.0, 0.0, 1.0]);

            let mut shift_b = PaintPath::new();
            shift_b.ellipse(LayoutBox {
                x: 35.75,
                y: 34.0,
                width: 20.0,
                height: 20.0,
            });
            cx.fill_path(&shift_b, [1.0, 0.0, 0.0, 1.0]);

            // Thick circle stroke whose width >= 2 * r must fill the center solidly.
            let mut ring = PaintPath::new();
            ring.ellipse(LayoutBox {
                x: 74.0,
                y: 4.0,
                width: 12.0,
                height: 12.0,
            });
            cx.stroke_path(&ring, StrokeStyle::new(20.0), [1.0, 0.0, 0.0, 1.0]);

            // Rounded clip derived from equal-radii PaintPath::ellipse.
            let mut clip = PaintPath::new();
            clip.ellipse(LayoutBox {
                x: 4.0,
                y: 34.0,
                width: 24.0,
                height: 24.0,
            });
            cx.push_clip(&clip);
            let mut rect = PaintPath::new();
            rect.rect(LayoutBox {
                x: 4.0,
                y: 34.0,
                width: 24.0,
                height: 24.0,
            });
            cx.fill_path(&rect, [0.0, 1.0, 0.0, 1.0]);
            cx.pop_clip();

            // Rotated circle under affine transform.
            cx.save();
            cx.translate(76.0, 48.0);
            cx.rotate(0.6);
            let mut disc = PaintPath::new();
            disc.ellipse(LayoutBox {
                x: -10.0,
                y: -10.0,
                width: 20.0,
                height: 20.0,
            });
            cx.fill_path(&disc, [0.0, 0.0, 1.0, 1.0]);
            cx.restore();
        }),
        100,
        70,
    );
    let at = |x, y| pixel(&pixels, 100, x, y);
    assert!(
        is_red_slot(at(14, 14)),
        "fractional circle center: {:?}",
        at(14, 14)
    );
    assert!(
        at(5, 5)[0] < 40,
        "corner outside fractional circle: {:?}",
        at(5, 5)
    );
    assert!(
        at(35, 14)[0] > at(35, 44)[0],
        "subpixel edge coverage must respond to 0.5px shift: {} vs {}",
        at(35, 14)[0],
        at(35, 44)[0]
    );
    assert!(
        is_red_slot(at(80, 10)),
        "thick stroke center must be filled: {:?}",
        at(80, 10)
    );
    assert!(
        is_green_slot(at(16, 46)),
        "circle clip center: {:?}",
        at(16, 46)
    );
    assert_eq!(
        at(5, 35)[1],
        0,
        "circle clip corner stays empty: {:?}",
        at(5, 35)
    );
    assert!(
        is_blue_slot(at(76, 48)),
        "rotated circle center: {:?}",
        at(76, 48)
    );
    assert_eq!(
        at(66, 38)[2],
        0,
        "rotated circle bbox corner stays empty: {:?}",
        at(66, 38)
    );
}

#[test]
fn thin_stroke_gpu_capsule_threshold_renders_smooth_curves_and_preserves_sharp_miter_joins() {
    use nana_ui_runtime::{LineCap, LineJoin, PaintPath, StrokeStyle};

    let pixels = paint_one_painter(
        PaintFn(|cx: &mut nana_ui_runtime::PaintContext<'_>| {
            // 1.65px round brow curve lowered to GPU capsules.
            let mut brow = PaintPath::new();
            brow.move_to(8.0, 24.0).quad_to(28.0, 10.0, 48.0, 24.0);
            cx.stroke_path(
                &brow,
                StrokeStyle::new(1.65)
                    .cap(LineCap::Round)
                    .join(LineJoin::Round),
                [1.0, 0.0, 0.0, 1.0],
            );

            // 2.0px line lowered to GPU capsule.
            let mut line = PaintPath::new();
            line.move_to(8.0, 40.0).line_to(48.0, 40.0);
            cx.stroke_path(
                &line,
                StrokeStyle::new(2.0)
                    .cap(LineCap::Round)
                    .join(LineJoin::Round),
                [1.0, 0.0, 0.0, 1.0],
            );

            // 2.5px smooth curve right at the threshold.
            let mut thick_brow = PaintPath::new();
            thick_brow
                .move_to(8.0, 56.0)
                .quad_to(28.0, 48.0, 48.0, 56.0);
            cx.stroke_path(
                &thick_brow,
                StrokeStyle::new(2.5)
                    .cap(LineCap::Round)
                    .join(LineJoin::Round),
                [1.0, 0.0, 0.0, 1.0],
            );

            // 2.0px sharp 90-deg miter join keeps mesh tessellation for miter corner accuracy.
            let mut corner = PaintPath::new();
            corner
                .move_to(60.0, 16.0)
                .line_to(82.0, 16.0)
                .line_to(82.0, 38.0);
            cx.stroke_path(
                &corner,
                StrokeStyle::new(2.0)
                    .cap(LineCap::Butt)
                    .join(LineJoin::Miter),
                [0.0, 1.0, 0.0, 1.0],
            );
        }),
        96,
        72,
    );
    let at = |x, y| pixel(&pixels, 96, x, y);
    assert!(
        at(28, 17)[0] > 140,
        "1.65px brow curve midpoint must ink: {:?}",
        at(28, 17)
    );
    assert_eq!(
        at(28, 10)[0],
        0,
        "above 1.65px brow curve stays clear: {:?}",
        at(28, 10)
    );
    assert!(
        is_red_slot(at(28, 40)),
        "2.0px GPU capsule line must ink: {:?}",
        at(28, 40)
    );
    assert_eq!(
        at(28, 35)[0],
        0,
        "off 2.0px line stays clear: {:?}",
        at(28, 35)
    );
    assert!(
        is_red_slot(at(28, 52)),
        "2.5px curve midpoint must ink: {:?}",
        at(28, 52)
    );
    assert!(
        at(82, 16)[1] > 140,
        "2.0px sharp miter corner must ink: {:?}",
        at(82, 16)
    );
}

#[test]
fn incremental_bucketed_cache_reuses_static_spans_and_matches_cold_pixels() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut inc_painter = SceneWgpuPainter::for_test(format);

    let mut nodes = Vec::new();
    let mut child_ids = Vec::new();
    for i in 0..150u64 {
        let id = 2 + i;
        let col = (i % 15) as f32;
        let row = (i / 15) as f32;
        let mut q = colored_quad_node(
            id,
            4.0 + col * 14.0,
            4.0 + row * 12.0,
            10.0,
            10.0,
            [0.2, 0.4 + (i % 5) as f32 * 0.1, 0.7, 1.0],
        );
        q.parent = Some(StableNodeId::new(1).unwrap());
        child_ids.push(q.id);
        nodes.push(q);
    }
    for i in 0..6u64 {
        let id = 152 + i;
        let mut icon = colored_quad_node(id, 4.0 + i as f32 * 24.0, 140.0, 16.0, 16.0, [0.0; 4]);
        icon.parent = Some(StableNodeId::new(1).unwrap());
        let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
            role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
        };
        paint.push(
            3,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
                nana_ui_runtime::scene_contract::WidgetIcon {
                    bounds: LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 16.0,
                        height: 16.0,
                    },
                    glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(crate::Icons::Search),
                    color: Some([0.9, 0.9, 0.2, 1.0].into()),
                    align_to_adjacent_text: true,
                },
            ),
        );
        icon.widget_paint = Some(Arc::new(paint));
        child_ids.push(icon.id);
        nodes.push(icon);
    }
    for i in 0..4u64 {
        let id = 158 + i;
        let mut txt =
            overflowing_text_child(id, 1, 4.0 + i as f32 * 60.0, 168.0, 56.0, 20.0, [1.0; 4]);
        txt.text = Some(TextContent {
            value: format!("S{i}").into(),
        });
        txt.style = Arc::new(ComputedStyle::with(|s| {
            s.color = Some([1.0; 4]);
            s.font_size = 13.0;
        }));
        child_ids.push(txt.id);
        nodes.push(txt);
    }

    let dyn_quad_id = 162u64;
    let mut dyn_quad = colored_quad_node(dyn_quad_id, 8.0, 200.0, 40.0, 20.0, [0.9, 0.2, 0.2, 1.0]);
    dyn_quad.parent = Some(StableNodeId::new(1).unwrap());
    child_ids.push(dyn_quad.id);
    nodes.push(dyn_quad);

    let dyn_text_id = 163u64;
    let mut dyn_text = overflowing_text_child(dyn_text_id, 1, 80.0, 200.0, 120.0, 24.0, [1.0; 4]);
    dyn_text.text = Some(TextContent {
        value: "live: 1".into(),
    });
    dyn_text.style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([1.0; 4]);
        s.font_size = 14.0;
    }));
    child_ids.push(dyn_text.id);
    nodes.push(dyn_text);

    let mut root = colored_quad_node(1, 0.0, 0.0, 256.0, 256.0, [0.05, 0.06, 0.08, 1.0]);
    root.children = Arc::new(child_ids.clone());
    let mut all_nodes = Vec::with_capacity(nodes.len() + 1);
    all_nodes.push(root.clone());
    all_nodes.extend(nodes);

    let mut scene = UiScene::new();
    scene.apply_delta(all_nodes, []);

    let cold_ref = |s: &UiScene| {
        let mut p = SceneWgpuPainter::for_test(format);
        paint_scene_rgba(&device, &queue, &mut p, s, [256.0, 256.0], [256, 256], 1.0)
    };

    let f1 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [256.0, 256.0],
        [256, 256],
        1.0,
    );
    let cold_work = inc_painter.last_gpu_work().expect("cold frame gpu work");
    assert_eq!(f1, cold_ref(&scene));
    assert!(
        inc_painter
            .default_target()
            .unwrap()
            .cache
            .span_cache
            .is_some()
    );

    let looked_at = |painter: &SceneWgpuPainter| {
        painter
            .default_target()
            .and_then(|target| target.cache.span_cache.as_ref())
            .expect("a retained batch")
            .operations_looked_at()
    };
    assert!(looked_at(&inc_painter) > 100);

    // Mutate only the single dynamic quad widget across iterations: static spans and text are reused.
    let mut dyn_quad_v2 =
        colored_quad_node(dyn_quad_id, 8.0, 200.0, 64.0, 20.0, [0.2, 0.9, 0.3, 1.0]);
    dyn_quad_v2.parent = Some(root.id);
    scene.apply_delta([dyn_quad_v2], []);

    let f2 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [256.0, 256.0],
        [256, 256],
        1.0,
    );
    let quad_inc_work = inc_painter.last_gpu_work().expect("inc quad frame work");
    assert_eq!(f2, cold_ref(&scene));
    // The scene says which one it was: the others are not read.
    assert_eq!(looked_at(&inc_painter), 1);
    assert!(
        quad_inc_work.gpu_upload_bytes < cold_work.gpu_upload_bytes / 4,
        "1-quad mutation must avoid re-uploading full window: cold={} inc={}",
        cold_work.gpu_upload_bytes,
        quad_inc_work.gpu_upload_bytes
    );

    // Mutate only the dynamic text widget: static quad/icon spans remain untouched.
    let mut dyn_text_v2 =
        overflowing_text_child(dyn_text_id, 1, 80.0, 200.0, 120.0, 24.0, [1.0; 4]);
    dyn_text_v2.text = Some(TextContent {
        value: "live: 2".into(),
    });
    dyn_text_v2.style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([0.4, 0.95, 1.0, 1.0]);
        s.font_size = 14.0;
    }));
    scene.apply_delta([dyn_text_v2], []);

    let f3 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [256.0, 256.0],
        [256, 256],
        1.0,
    );
    let text_inc_work = inc_painter.last_gpu_work().expect("inc text frame work");
    assert_eq!(f3, cold_ref(&scene));
    assert_eq!(looked_at(&inc_painter), 1);
    assert!(
        text_inc_work.gpu_upload_bytes < cold_work.gpu_upload_bytes / 2,
        "1-text mutation must avoid re-uploading static geometry/atlas: cold={} inc={}",
        cold_work.gpu_upload_bytes,
        text_inc_work.gpu_upload_bytes
    );

    // Delete dynamic quad 162 and insert replacement 164: free-list reuse preserves pixel parity.
    let new_quad = colored_quad_node(164, 16.0, 224.0, 48.0, 18.0, [0.95, 0.6, 0.1, 1.0]);
    let mut new_quad = new_quad;
    new_quad.parent = Some(root.id);
    child_ids.retain(|id| id.get() != dyn_quad_id);
    child_ids.push(new_quad.id);
    root.children = Arc::new(child_ids);
    scene.apply_delta([root, new_quad], [StableNodeId::new(dyn_quad_id).unwrap()]);

    let f4 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [256.0, 256.0],
        [256, 256],
        1.0,
    );
    assert_eq!(f4, cold_ref(&scene));
}

#[test]
fn scene_gpu_renderer_stable_prep_none_content_reuses_prepared_batch_and_runs_draw_batch_in_pass() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Debug, Default)]
    struct BatchCountRenderer {
        prepare_calls: AtomicUsize,
        draw_calls: AtomicUsize,
        batch_draw_calls: AtomicUsize,
    }

    impl crate::SceneGpuRenderer for BatchCountRenderer {
        fn preparation_version(&self, _node: &CustomPassNode) -> Option<u64> {
            Some(7)
        }

        fn content_version(&self, _node: &CustomPassNode) -> Option<u64> {
            None
        }

        fn batch_capacity(&self) -> usize {
            4
        }

        fn prepare(&self, _node: &crate::SceneGpuNode, _context: SceneGpuPrepareContext<'_>) {
            self.prepare_calls.fetch_add(1, Ordering::Relaxed);
        }

        fn render(&self, _node: &crate::SceneGpuNode, _context: crate::SceneGpuRenderContext<'_>) {}

        fn draw_in_pass(
            &self,
            _node: &crate::SceneGpuNode,
            _pass: &mut crate::ScenePass<'_, '_>,
            _context: crate::SceneGpuPassContext<'_>,
        ) -> bool {
            self.draw_calls.fetch_add(1, Ordering::Relaxed);
            true
        }

        fn draw_batch_in_pass(
            &self,
            nodes: &[crate::SceneGpuBatchNode<'_>],
            _pass: &mut crate::ScenePass<'_, '_>,
            _context: crate::SceneGpuBatchPassContext<'_>,
        ) -> usize {
            self.batch_draw_calls.fetch_add(1, Ordering::Relaxed);
            nodes.len()
        }
    }

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let renderer = Arc::new(BatchCountRenderer::default());
    let mut registry = crate::SceneGpuRendererRegistry::new();
    registry.insert("batch-counter", renderer.clone());

    let c1 = custom_render_child(2, 1, 8.0, 8.0, 32.0, 32.0, "batch-counter");
    let c2 = custom_render_child(3, 1, 48.0, 8.0, 32.0, 32.0, "batch-counter");
    let mut root = colored_quad_node(1, 0.0, 0.0, 96.0, 64.0, [0.0, 0.0, 0.0, 1.0]);
    root.children = Arc::new(vec![c1.id, c2.id]);

    let mut scene = UiScene::new();
    scene.apply_delta([root, c1, c2], []);

    let mut painter = SceneWgpuPainter::for_test(format);
    let target = test_target(&device, format, 96, 64);
    let viewport = ScenePaintViewport {
        logical_size: [96.0, 64.0],
        physical_size: [96, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };

    for frame in 1..=3usize {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("scene gpu stable prep none content"),
        });
        painter
            .paint_encoder(
                &scene,
                &mut encoder,
                &target,
                viewport,
                None,
                Some(&registry),
            )
            .unwrap();
        queue.submit([encoder.finish()]);
        let work = painter.last_gpu_work().expect("gpu work");
        if frame == 1 {
            assert!(work.batch_rebuilds > 0);
        } else {
            assert_eq!(
                work.batch_rebuilds, 0,
                "frame {frame} must reuse prepared_batch when preparation_version is stable and content_version is None"
            );
        }
        assert_eq!(renderer.prepare_calls.load(Ordering::Relaxed), 2);
        assert_eq!(renderer.draw_calls.load(Ordering::Relaxed), 0);
        assert_eq!(renderer.batch_draw_calls.load(Ordering::Relaxed), frame);
    }
}

#[test]
fn incremental_bucketed_cache_rebuilds_text_when_non_text_overlaps_folded_tail() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut inc_painter = SceneWgpuPainter::for_test(format);

    let mut text_a = overflowing_text_child(2, 1, 8.0, 8.0, 80.0, 24.0, [1.0; 4]);
    text_a.text = Some(TextContent {
        value: "AAA".into(),
    });
    text_a.style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([1.0; 4]);
        s.font_size = 16.0;
    }));

    let mut quad_q = colored_quad_node(3, 140.0, 8.0, 40.0, 24.0, [0.1, 0.2, 0.9, 1.0]);
    quad_q.parent = Some(StableNodeId::new(1).unwrap());

    let mut text_b = overflowing_text_child(4, 1, 8.0, 48.0, 80.0, 24.0, [1.0; 4]);
    text_b.text = Some(TextContent {
        value: "BBB".into(),
    });
    text_b.style = Arc::new(ComputedStyle::with(|s| {
        s.color = Some([1.0; 4]);
        s.font_size = 16.0;
    }));

    let mut root = colored_quad_node(1, 0.0, 0.0, 200.0, 96.0, [0.05, 0.05, 0.08, 1.0]);
    root.children = Arc::new(vec![text_a.id, quad_q.id, text_b.id]);

    let mut scene = UiScene::new();
    scene.apply_delta([root, text_a, quad_q, text_b], []);

    let cold_ref = |s: &UiScene| {
        let mut p = SceneWgpuPainter::for_test(format);
        paint_scene_rgba(&device, &queue, &mut p, s, [200.0, 96.0], [200, 96], 1.0)
    };

    let f1 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [200.0, 96.0],
        [200, 96],
        1.0,
    );
    assert_eq!(f1, cold_ref(&scene));

    // Move disjoint Quad Q to overlap Text B without editing Text A or Text B:
    // Text B was folded into Text A in frame 1 and must now unfold in front of Q.
    let mut quad_q_v2 = colored_quad_node(3, 0.0, 44.0, 96.0, 32.0, [0.1, 0.2, 0.9, 1.0]);
    quad_q_v2.parent = Some(StableNodeId::new(1).unwrap());
    scene.apply_delta([quad_q_v2], []);

    let f2 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [200.0, 96.0],
        [200, 96],
        1.0,
    );
    assert_eq!(f2, cold_ref(&scene));
}

#[test]
fn incremental_bucketed_cache_keeps_static_url_textures_alive_across_incremental_trim() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut inc_painter = SceneWgpuPainter::for_test(format);
    let url = green_image_url();

    let surface = nana_ui_scene::QuadSurfacePaint {
        content_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
            url.clone(),
            nana_ui_core::BackgroundImageFit::Stretch,
        )),
        ..Default::default()
    };
    let mut img_node = paint_surface_quad_node(2, 8.0, 8.0, 32.0, 32.0, [0.0; 4], surface);
    img_node.parent = Some(StableNodeId::new(1).unwrap());

    let mut dyn_quad = colored_quad_node(3, 64.0, 8.0, 32.0, 32.0, [0.9, 0.1, 0.1, 1.0]);
    dyn_quad.parent = Some(StableNodeId::new(1).unwrap());

    let mut child_ids = vec![img_node.id, dyn_quad.id];
    let mut root = colored_quad_node(1, 0.0, 0.0, 128.0, 64.0, [0.05, 0.05, 0.08, 1.0]);
    root.children = Arc::new(child_ids.clone());

    let mut scene = UiScene::new();
    scene.apply_delta([root.clone(), img_node, dyn_quad], []);

    let cold_ref = |s: &UiScene| {
        let mut p = SceneWgpuPainter::for_test(format);
        paint_scene_rgba(&device, &queue, &mut p, s, [128.0, 64.0], [128, 64], 1.0)
    };

    let f1 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [128.0, 64.0],
        [128, 64],
        1.0,
    );
    assert_eq!(f1, cold_ref(&scene));
    assert!(inc_painter.core.url_cache.contains_retained(&url));

    // Mutate only the sibling dynamic quad while `try_incremental` triggers `trim` + `finish_frame`.
    let mut dyn_quad_v2 = colored_quad_node(3, 64.0, 8.0, 48.0, 32.0, [0.1, 0.2, 0.9, 1.0]);
    dyn_quad_v2.parent = Some(root.id);
    scene.apply_delta([dyn_quad_v2], []);

    let f2 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [128.0, 64.0],
        [128, 64],
        1.0,
    );
    assert_eq!(f2, cold_ref(&scene));
    assert!(is_green_slot(pixel(&f2, 128, 24, 24)));
    assert!(inc_painter.core.url_cache.contains_retained(&url));

    // Delete the image quad: incremental pass commits updated demand & prunes NaturalSizes cleanly.
    let mut dyn_quad_v3 = colored_quad_node(3, 64.0, 8.0, 48.0, 32.0, [0.8, 0.7, 0.1, 1.0]);
    dyn_quad_v3.parent = Some(root.id);
    child_ids.retain(|id| id.get() != 2);
    root.children = Arc::new(child_ids);
    scene.apply_delta([root, dyn_quad_v3], [StableNodeId::new(2).unwrap()]);

    let f3 = paint_scene_rgba(
        &device,
        &queue,
        &mut inc_painter,
        &scene,
        [128.0, 64.0],
        [128, 64],
        1.0,
    );
    assert_eq!(f3, cold_ref(&scene));
}

#[test]
fn incremental_bucketed_cache_invalidates_root_when_clear_color_changes() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);

    let mut scene = UiScene::new();
    scene.apply_delta(
        [colored_quad_node(
            1,
            32.0,
            0.0,
            32.0,
            64.0,
            [0.2, 0.8, 0.2, 1.0],
        )],
        [],
    );

    let paint_with_clear = |p: &mut SceneWgpuPainter, clear_color: [f32; 4]| {
        let viewport = ScenePaintViewport {
            logical_size: [64.0, 64.0],
            physical_size: [64, 64],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color,
            clear: true,
        };
        let (texture, view) = test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        p.paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        readback_rgba(&device, &queue, encoder, &texture, 64, 64)
    };

    let red_bg = paint_with_clear(&mut painter, [1.0, 0.0, 0.0, 1.0]);
    assert!(is_red_slot(pixel(&red_bg, 64, 8, 8)));

    let blue_bg = paint_with_clear(&mut painter, [0.0, 0.0, 1.0, 1.0]);
    assert!(is_blue_slot(pixel(&blue_bg, 64, 8, 8)));
}

#[cfg(feature = "runtime-wgsl")]
#[test]
fn material_policy_refused_program_paints_natively_and_compiles_once_admitted() {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct TogglePolicy {
        refused: AtomicBool,
        charged: Mutex<HashMap<u64, u64>>,
    }

    impl super::MaterialPolicy for TogglePolicy {
        fn admit(&self, _: Option<nana_gpu::DeviceGeneration>, _: u64) -> bool {
            !self.refused.load(Ordering::Relaxed)
        }
        fn charge(&self, _: Option<nana_gpu::DeviceGeneration>, program: u64, pixels: u64) {
            *self.charged.lock().unwrap().entry(program).or_default() += pixels;
        }
    }

    struct PolicyGuard;
    impl Drop for PolicyGuard {
        fn drop(&mut self) {
            super::set_material_policy(None);
        }
    }

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let _guard = PolicyGuard;

    let red = nana_ui_core::MaterialProgram::new(
        "fn material(i: MaterialInput) -> vec4<f32> { return vec4<f32>(1., 0., 0., 1.); }",
    );
    let red_key = red.key();
    let material = nana_ui_core::MaterialRef::new(red);
    let mut node = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.2, 0.2, 0.2, 1.0]);
    node.local_layout = node.layout;
    node.source_style = NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                background_material: Some(material),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    }
    .into();
    let mut scene = UiScene::new();
    scene.apply_delta([node], []);

    let policy = Arc::new(TogglePolicy {
        refused: AtomicBool::new(true),
        charged: Mutex::new(HashMap::new()),
    });
    super::set_material_policy(Some(policy.clone()));

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let paint_once = |p: &mut SceneWgpuPainter| {
        let (texture, view) = test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        p.paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        readback_rgba(
            &device,
            &queue,
            device.create_command_encoder(&Default::default()),
            &texture,
            64,
            64,
        )
    };

    let refused_pixels = paint_once(&mut painter);
    let p_refused = pixel(&refused_pixels, 64, 32, 32);
    assert!(
        p_refused[0] < 70 && p_refused[1] < 70 && p_refused[2] < 70,
        "refused program must fall back to native gray, got {p_refused:?}"
    );
    assert!(policy.charged.lock().unwrap().is_empty());

    policy.refused.store(false, Ordering::Relaxed);
    let admitted_pixels = paint_once(&mut painter);
    let p_admitted = pixel(&admitted_pixels, 64, 32, 32);
    assert!(
        p_admitted[0] > 240 && p_admitted[1] < 10 && p_admitted[2] < 10,
        "admitted program must compile and paint red, got {p_admitted:?}"
    );
    assert_eq!(
        policy.charged.lock().unwrap().get(&red_key).copied(),
        Some(64 * 64)
    );
}

#[cfg(feature = "runtime-wgsl")]
#[test]
fn material_policy_clearing_policy_compiles_previously_refused_program() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct RefuseAllPolicy(AtomicBool);

    impl super::MaterialPolicy for RefuseAllPolicy {
        fn admit(&self, _: Option<nana_gpu::DeviceGeneration>, _: u64) -> bool {
            !self.0.load(Ordering::Relaxed)
        }
        fn charge(&self, _: Option<nana_gpu::DeviceGeneration>, _: u64, _: u64) {}
    }

    struct PolicyGuard;
    impl Drop for PolicyGuard {
        fn drop(&mut self) {
            super::set_material_policy(None);
        }
    }

    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut painter = SceneWgpuPainter::for_test(format);
    let _guard = PolicyGuard;

    let red = nana_ui_core::MaterialProgram::new(
        "fn material(i: MaterialInput) -> vec4<f32> { return vec4<f32>(1., 0., 0., 1.); }",
    );
    let material = nana_ui_core::MaterialRef::new(red);
    let mut node = colored_quad_node(1, 0.0, 0.0, 64.0, 64.0, [0.2, 0.2, 0.2, 1.0]);
    node.local_layout = node.layout;
    node.source_style = NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                background_material: Some(material),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    }
    .into();
    let mut scene = UiScene::new();
    scene.apply_delta([node], []);

    super::set_material_policy(Some(Arc::new(RefuseAllPolicy(AtomicBool::new(true)))));

    let viewport = ScenePaintViewport {
        logical_size: [64.0, 64.0],
        physical_size: [64, 64],
        scale_factor: 1.0,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: [0.0, 0.0, 0.0, 1.0],
        clear: true,
    };
    let paint_once = |p: &mut SceneWgpuPainter| {
        let (texture, view) = test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        p.paint_encoder(&scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        readback_rgba(
            &device,
            &queue,
            device.create_command_encoder(&Default::default()),
            &texture,
            64,
            64,
        )
    };

    let refused_pixels = paint_once(&mut painter);
    let p_refused = pixel(&refused_pixels, 64, 32, 32);
    assert!(
        p_refused[0] < 70 && p_refused[1] < 70 && p_refused[2] < 70,
        "refused program must fall back to native gray, got {p_refused:?}"
    );

    // Clearing the policy (`None`) removes refusal without toggling an active policy object:
    // the cached native frame must still invalidate so the material compiles and shades red.
    super::set_material_policy(None);
    let admitted_pixels = paint_once(&mut painter);
    let p_admitted = pixel(&admitted_pixels, 64, 32, 32);
    assert!(
        p_admitted[0] > 240 && p_admitted[1] < 10 && p_admitted[2] < 10,
        "clearing policy must invalidate cache and paint red, got {p_admitted:?}"
    );
}
