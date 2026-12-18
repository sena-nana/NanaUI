//! Mesh (`triangle_solid`) and retained path (`path.wgsl`) WGPU render pipelines and targets.

#[cfg(test)]
use super::arena::cpu_transformed;
use super::arena::{GpuPathInstance, GpuPathVertex};
use super::gradient::{GradientSpace, NO_GRADIENT};
use super::stroke::{
    CLIP_CAPACITY, CLIP_POLYGON_CAPACITY, CLIP_POLYGONS, CLIPS, GpuStrokeMotion,
    GpuStrokeTransform, IDENTITY_STROKE_TRANSFORM, INSTANCE_CAPACITY, INSTANCES, MOTION_CAPACITY,
    MOTIONS, TRANSFORM_CAPACITY, TRANSFORMS, emit_stroke_instances, intern_clip, push_segment,
};
use crate::scene_paint::retained_buffer::{BufferSpan, SpanArena};

const STAGE_CLIP_BIT: u32 = 1 << 31;
const STAGE_TRANSFORM_BIT: u32 = 1 << 31;
const STAGE_MOTION_BIT: u32 = 1 << 31;

type TransformInternKey = [u32; 8];
type MotionInternKey = [u32; 2];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::scene_paint) struct MeshBucketSpan {
    pub(in crate::scene_paint) instances: BufferSpan,
    pub(in crate::scene_paint) clips: BufferSpan,
    pub(in crate::scene_paint) clip_polygons: BufferSpan,
    pub(in crate::scene_paint) transforms: BufferSpan,
    pub(in crate::scene_paint) motions: BufferSpan,
    pub(in crate::scene_paint) path_instances: BufferSpan,
    pub(in crate::scene_paint) path_gradients: BufferSpan,
    pub(in crate::scene_paint) path_gradient_spaces: BufferSpan,
    pub(in crate::scene_paint) path_gradient_stops: BufferSpan,
}

#[derive(Default)]
pub(super) struct MeshStage {
    pub(super) active: bool,
    pub(super) instances: Vec<MeshInstance>,
    pub(super) clips: Vec<PackedClip>,
    pub(super) clip_intern: HashMap<ClipInternKey, u32>,
    pub(super) transforms: Vec<GpuStrokeTransform>,
    pub(super) transform_intern: HashMap<TransformInternKey, u32>,
    pub(super) motions: Vec<GpuStrokeMotion>,
    pub(super) motion_intern: HashMap<MotionInternKey, u32>,
    pub(super) patterns: Vec<String>,
}
use super::*;

pub(in crate::scene_paint) struct MeshPipeline {
    pub(super) pipeline: wgpu::RenderPipeline,
    pub(super) path_pipeline: wgpu::RenderPipeline,
    /// Layer masks (Issue #217).
    pub(super) erase_pipeline: wgpu::RenderPipeline,
    pub(super) tint_pipeline: wgpu::RenderPipeline,
    pub(super) keep_pipeline: wgpu::RenderPipeline,
    pub(super) bind_layout: wgpu::BindGroupLayout,
    pub(super) pattern_layout: wgpu::BindGroupLayout,
    pub(super) pattern_fallback_view: wgpu::TextureView,
    pub(super) pattern_fallback_group: wgpu::BindGroup,
    pub(super) pattern_sampler_linear: wgpu::Sampler,
    pub(super) pattern_sampler_nearest: wgpu::Sampler,
}

impl MeshPipeline {
    #[cfg(test)]
    pub(in crate::scene_paint) fn cached_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }
    #[cfg(test)]
    #[allow(dead_code)]
    pub(in crate::scene_paint) fn new_with_policy(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
        precompiled: bool,
    ) -> Self {
        Self::try_new_with_policy(device, format, policy, precompiled).expect("mesh test pipeline")
    }

    pub(in crate::scene_paint) fn try_new_with_policy(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
        precompiled: bool,
    ) -> Result<Self, scene_paint::validate::ScenePaintError> {
        let shader = scene_paint::wgsl::program_joined!(
            "nana-ui.scene.triangle.solid.shader",
            [
                scene_paint::wgsl::TRIANGLE,
                scene_paint::wgsl::MOTION,
                scene_paint::wgsl::TRIANGLE_SOLID,
                scene_paint::wgsl::PATH,
                scene_paint::wgsl::COLOR,
            ]
        );
        #[cfg(target_os = "windows")]
        let shader = shader.precompiled(
            &scene_paint::precompiled::MESH,
            precompiled,
            mesh_layout_key,
        );
        #[cfg(not(target_os = "windows"))]
        let _ = precompiled;
        let bind_layout = if let Some(policy) = policy {
            let table = ResourceTable::new(vec![
                LogicalBinding::new(0, LogicalBindingType::UniformBuffer, MESH_VERTEX)
                    .min_size(std::mem::size_of::<Uniforms>() as u64),
                LogicalBinding::new(
                    1,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    MESH_FRAGMENT,
                ),
                LogicalBinding::new(
                    2,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    MESH_FRAGMENT,
                ),
                LogicalBinding::new(
                    3,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    MESH_FRAGMENT,
                ),
                LogicalBinding::new(
                    4,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    MESH_FRAGMENT,
                ),
                LogicalBinding::new(
                    5,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    MESH_FRAGMENT,
                )
                .min_size(std::mem::size_of::<GradientSpace>() as u64),
                LogicalBinding::new(
                    6,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    MESH_VERTEX,
                )
                .min_size(std::mem::size_of::<[f32; 4]>() as u64),
                LogicalBinding::new(
                    7,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    MESH_VERTEX,
                )
                .min_size(std::mem::size_of::<GpuStrokeTransform>() as u64),
                LogicalBinding::new(
                    8,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    MESH_VERTEX,
                )
                .min_size(std::mem::size_of::<GpuStrokeMotion>() as u64),
            ])
            .expect("mesh logical table is valid")
            .for_generation(policy.generation());
            let logical = __framework::logical_layout(device, policy.generation(), &table)
                .expect("mesh logical layout matches the device");
            __framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.triangle.uniforms"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(
                                std::mem::size_of::<Uniforms>() as u64,
                            ),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(
                                std::mem::size_of::<GradientSpace>() as u64,
                            ),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 6,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(
                                std::mem::size_of::<[f32; 4]>() as u64,
                            ),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 7,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<
                                GpuStrokeTransform,
                            >()
                                as u64),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 8,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<
                                GpuStrokeMotion,
                            >()
                                as u64),
                        },
                        count: None,
                    },
                ],
            })
        };
        let motion_layout = scene_paint::motion::motion_bind_layout_for_policy(device, policy);
        let pattern_layout = if let Some(policy) = policy {
            let table = ResourceTable::new(vec![
                LogicalBinding::new(0, LogicalBindingType::SampledTexture, MESH_FRAGMENT),
                LogicalBinding::new(1, LogicalBindingType::Sampler, MESH_FRAGMENT),
            ])
            .expect("pattern logical table is valid")
            .for_generation(policy.generation());
            let logical = __framework::logical_layout(device, policy.generation(), &table)
                .expect("pattern logical layout matches the device");
            __framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.path.pattern.layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            })
        };
        let pattern_fallback_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("nana-ui.scene.path.pattern.fallback"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let pattern_sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.path.pattern.sampler.linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let pattern_sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.path.pattern.sampler.nearest"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let pattern_fallback_group = create_pattern_bind_group(
            device,
            &pattern_layout,
            &pattern_fallback_view,
            &pattern_sampler_linear,
        );
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.scene.triangle.solid.pipeline"),
            bind_group_layouts: &[
                Some(&bind_layout),
                Some(&motion_layout),
                Some(&pattern_layout),
            ],
            immediate_size: 0,
        });
        let pipeline = try_cached_mesh_pipeline(policy, device, &shader, &layout, format, 1)?;
        let path_pipeline = try_cached_path_pipeline(
            policy,
            device,
            &shader,
            &layout,
            format,
            "path_fs_main",
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            3,
            2,
        )?;
        // dst · (1 − coverage)
        let erase = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        // src · dst alpha: the mesh's paint where the layer already is.
        let tint = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::DstAlpha,
            dst_factor: wgpu::BlendFactor::Zero,
            operation: wgpu::BlendOperation::Add,
        };
        let erase_pipeline = try_cached_path_pipeline(
            policy,
            device,
            &shader,
            &layout,
            format,
            "path_fs_main",
            wgpu::BlendState {
                color: erase,
                alpha: erase,
            },
            5,
            3,
        )?;
        let tint_pipeline = try_cached_path_pipeline(
            policy,
            device,
            &shader,
            &layout,
            format,
            "path_fs_main",
            wgpu::BlendState {
                color: tint,
                alpha: tint,
            },
            6,
            4,
        )?;
        // Erases what the node's mask takes away.
        let keep_pipeline = try_cached_path_pipeline(
            policy,
            device,
            &shader,
            &layout,
            format,
            "path_keep_fs_main",
            wgpu::BlendState {
                color: erase,
                alpha: erase,
            },
            7,
            5,
        )?;
        Ok(Self {
            pipeline,
            path_pipeline,
            erase_pipeline,
            tint_pipeline,
            keep_pipeline,
            bind_layout,
            pattern_layout,
            pattern_fallback_view,
            pattern_fallback_group,
            pattern_sampler_linear,
            pattern_sampler_nearest,
        })
    }

    pub(in crate::scene_paint) fn new_target(&self, device: &wgpu::Device) -> MeshPipelineTarget {
        let uniforms = ShadowUniform::new(device, "nana.target.mesh.uniforms");
        let clips = RetainedBuffer::new(device, CLIPS, CLIP_CAPACITY, Realloc::Recorded);
        let clip_polygons = RetainedBuffer::new(
            device,
            CLIP_POLYGONS,
            CLIP_POLYGON_CAPACITY,
            Realloc::Recorded,
        );
        let transforms =
            RetainedBuffer::new(device, TRANSFORMS, TRANSFORM_CAPACITY, Realloc::Recorded);
        let motions = RetainedBuffer::new(device, MOTIONS, MOTION_CAPACITY, Realloc::Recorded);
        let paths = PathBuffers::new(device);
        MeshPipelineTarget {
            bind_group: mesh_bind_group(
                device,
                &self.bind_layout,
                uniforms.buffer(),
                clips.buffer(),
                clip_polygons.buffer(),
                transforms.buffer(),
                motions.buffer(),
                paths.gradients.buffer(),
                paths.gradient_spaces.buffer(),
                paths.gradient_stops.buffer(),
                &paths.colors,
            ),
            paths,
            uniforms,
            clips,
            clip_polygons,
            transforms,
            motions,
            instances: RetainedBuffer::new(device, INSTANCES, INSTANCE_CAPACITY, Realloc::Recorded),
            clip_intern: HashMap::new(),
            transform_intern: HashMap::new(),
            motion_intern: HashMap::new(),
            pattern_bind_groups: HashMap::new(),
            pending_patterns: std::collections::HashSet::new(),
            inst_arena: SpanArena::default(),
            clip_arena: SpanArena::default(),
            clip_polygon_arena: SpanArena::default(),
            transform_arena: SpanArena::default(),
            motion_arena: SpanArena::default(),
            static_clip_end: 0,
            static_transform_end: 0,
            static_motion_end: 0,
            patterns_dirty: true,
            stage: MeshStage::default(),
            scratch_clip_headers: Vec::new(),
            scratch_clip_polygons: Vec::new(),
            scratch_transforms: Vec::new(),
            scratch_motions: Vec::new(),
            corner_exponent: 2.0,
            motion_ids: [0, 0],
            motion_origin: [0.0, 0.0],
        }
    }

    fn bind_path_buffers(
        &self,
        target: &MeshPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        motion: &wgpu::BindGroup,
        pattern: Option<&str>,
    ) {
        pass.set_bind_group(0, &target.bind_group, &[]);
        pass.set_bind_group(1, motion, &[]);
        let pat_group = pattern
            .and_then(|key| target.pattern_bind_groups.get(key))
            .unwrap_or(&self.pattern_fallback_group);
        pass.set_bind_group(2, pat_group, &[]);
        pass.set_vertex_buffer(0, target.paths.vertices.slice(..));
        pass.set_vertex_buffer(1, target.paths.instances.buffer().slice(..));
        pass.set_index_buffer(target.paths.indices.slice(..), wgpu::IndexFormat::Uint32);
    }

    /// Apply a painter layer's mask to the open group.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn draw_mask(
        &self,
        target: &MeshPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        range: &PathRange,
        scissor: PhysicalRect,
        mode: nana_ui_scene::LayerMaskMode,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if range.index_count == 0 {
            return;
        }
        pass.set_pipeline(match mode {
            nana_ui_scene::LayerMaskMode::Erase => &self.erase_pipeline,
            nana_ui_scene::LayerMaskMode::Tint => &self.tint_pipeline,
            nana_ui_scene::LayerMaskMode::Keep => &self.keep_pipeline,
        });
        self.bind_path_buffers(target, pass, motion, range.pattern.as_deref());
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.draw_indexed(
            range.first_index..range.first_index + range.index_count,
            0,
            range.instance..range.instance + 1,
        );
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn draw_path(
        &self,
        target: &MeshPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        range: &PathRange,
        scissor: PhysicalRect,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if range.index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.path_pipeline);
        self.bind_path_buffers(target, pass, motion, range.pattern.as_deref());
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.draw_indexed(
            range.first_index..range.first_index + range.index_count,
            0,
            range.instance..range.instance + 1,
        );
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn upload(
        &self,
        target: &mut MeshPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        url_cache: &scene_paint::url_texture_cache::UrlTextureCache,
        physical_size: [u32; 2],
        scale_factor: f32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let viewport_scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let uniforms = Uniforms {
            transform: orthographic_scaled(physical_size[0], physical_size[1], viewport_scale),
            viewport_scale,
            corner_exponent: target.corner_exponent,
            _pad: [0.0; 2],
        };
        // A write has a fixed cost far above these bytes; the size rarely changes.
        let uniform_bytes: &[u8; std::mem::size_of::<Uniforms>()] = bytemuck::bytes_of(&uniforms)
            .try_into()
            .expect("Uniforms byte size");
        target
            .uniforms
            .write_if_changed(queue, gpu_work, uniform_bytes);
        let mut rebind = target.paths.upload(device, queue, gpu_work);
        for key in &target.pending_patterns {
            if target.pattern_bind_groups.contains_key(key) {
                continue;
            }
            let view = url_cache
                .get(key)
                .and_then(|c| c.as_ref())
                .map(|c| &c.view)
                .unwrap_or(&self.pattern_fallback_view);
            let sampler = if scene_paint::url_texture_cache::is_nearest_key(key) {
                &self.pattern_sampler_nearest
            } else {
                &self.pattern_sampler_linear
            };
            target.pattern_bind_groups.insert(
                key.clone(),
                create_pattern_bind_group(device, &self.pattern_layout, view, sampler),
            );
        }
        target
            .pattern_bind_groups
            .retain(|key, _| url_cache.contains_retained(key));

        // The stroke instances keep the shrink window the two share.
        let shrink_now = target.instances.tick_shrink(
            target.clips.oversized()
                || target.clip_polygons.oversized()
                || target.transforms.oversized()
                || target.motions.oversized(),
        );

        if target.instances.is_empty() && target.paths.instances.is_empty() {
            if shrink_now {
                // A target drawing nothing goes back to its floors, the clip
                // table whatever rows are still pending in it.
                target
                    .instances
                    .resize(device, gpu_work, 0, Resize::SnapToFit);
                rebind |= target.clips.resize(device, gpu_work, 0, Resize::SnapToFit);
                rebind |= target
                    .clip_polygons
                    .resize(device, gpu_work, 0, Resize::SnapToFit);
                let (transforms, motions) = (target.transforms.len(), target.motions.len());
                rebind |= target
                    .transforms
                    .resize(device, gpu_work, transforms, Resize::SnapToFit);
                rebind |= target
                    .motions
                    .resize(device, gpu_work, motions, Resize::SnapToFit);
            }
            if rebind {
                target.bind_group = mesh_bind_group(
                    device,
                    &self.bind_layout,
                    target.uniforms.buffer(),
                    target.clips.buffer(),
                    target.clip_polygons.buffer(),
                    target.transforms.buffer(),
                    target.motions.buffer(),
                    target.paths.gradients.buffer(),
                    target.paths.gradient_spaces.buffer(),
                    target.paths.gradient_stops.buffer(),
                    &target.paths.colors,
                );
            }
            // Nothing was sent, and the next frame's rows are compared with
            // none of these.
            target.instances.invalidate();
            target.clips.invalidate();
            target.clip_polygons.invalidate();
            target.transforms.invalidate();
            target.motions.invalidate();
            return;
        }
        // The instances by their own equality, as they always were: a zero
        // that changed sign is no change, a NaN always one.
        if !shrink_now
            && target.instances.pending() == target.instances.uploaded()
            && target.clips.is_current()
            && target.clip_polygons.is_current()
            && target.transforms.is_current()
            && target.motions.is_current()
        {
            if rebind {
                target.bind_group = mesh_bind_group(
                    device,
                    &self.bind_layout,
                    target.uniforms.buffer(),
                    target.clips.buffer(),
                    target.clip_polygons.buffer(),
                    target.transforms.buffer(),
                    target.motions.buffer(),
                    target.paths.gradients.buffer(),
                    target.paths.gradient_spaces.buffer(),
                    target.paths.gradient_stops.buffer(),
                    &target.paths.colors,
                );
            }
            return;
        }
        let resize = Resize::shrink_oversized_if(shrink_now);
        let (instances, clips, clip_polygons, transforms, motions) = (
            target.instances.len(),
            target.clips.len(),
            target.clip_polygons.len(),
            target.transforms.len(),
            target.motions.len(),
        );
        target.instances.resize(device, gpu_work, instances, resize);
        rebind |= target.clips.resize(device, gpu_work, clips, resize);
        rebind |= target
            .clip_polygons
            .resize(device, gpu_work, clip_polygons, resize);
        rebind |= target
            .transforms
            .resize(device, gpu_work, transforms, resize);
        rebind |= target.motions.resize(device, gpu_work, motions, resize);
        if rebind {
            target.bind_group = mesh_bind_group(
                device,
                &self.bind_layout,
                target.uniforms.buffer(),
                target.clips.buffer(),
                target.clip_polygons.buffer(),
                target.transforms.buffer(),
                target.motions.buffer(),
                target.paths.gradients.buffer(),
                target.paths.gradient_spaces.buffer(),
                target.paths.gradient_stops.buffer(),
                &target.paths.colors,
            );
        }
        target.instances.upload(queue, gpu_work);
        if target.clips.pending() != target.clips.uploaded() {
            target.clips.upload(queue, gpu_work);
        }
        if target.clip_polygons.pending() != target.clip_polygons.uploaded() {
            target.clip_polygons.upload(queue, gpu_work);
        }
        if target.transforms.pending() != target.transforms.uploaded() {
            target.transforms.upload(queue, gpu_work);
        }
        if target.motions.pending() != target.motions.uploaded() {
            target.motions.upload(queue, gpu_work);
        }
        if let Some(work) = gpu_work {
            work.record_batch_rebuild();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn upload_incremental(
        &self,
        target: &mut MeshPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        url_cache: &scene_paint::url_texture_cache::UrlTextureCache,
        physical_size: [u32; 2],
        scale_factor: f32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let viewport_scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let uniforms = Uniforms {
            transform: orthographic_scaled(physical_size[0], physical_size[1], viewport_scale),
            viewport_scale,
            corner_exponent: target.corner_exponent,
            _pad: [0.0; 2],
        };
        let uniform_bytes: &[u8; std::mem::size_of::<Uniforms>()] = bytemuck::bytes_of(&uniforms)
            .try_into()
            .expect("Uniforms byte size");
        target
            .uniforms
            .write_if_changed(queue, gpu_work, uniform_bytes);
        let (mut rebind, paths_dirty) = target.paths.upload_incremental(device, queue, gpu_work);
        if target.patterns_dirty {
            for key in &target.pending_patterns {
                if target.pattern_bind_groups.contains_key(key) {
                    continue;
                }
                let view = url_cache
                    .get(key)
                    .and_then(|c| c.as_ref())
                    .map(|c| &c.view)
                    .unwrap_or(&self.pattern_fallback_view);
                let sampler = if scene_paint::url_texture_cache::is_nearest_key(key) {
                    &self.pattern_sampler_nearest
                } else {
                    &self.pattern_sampler_linear
                };
                target.pattern_bind_groups.insert(
                    key.clone(),
                    create_pattern_bind_group(device, &self.pattern_layout, view, sampler),
                );
            }
            target.patterns_dirty = false;
        }
        let (instances, clips, clip_polygons, transforms, motions) = (
            target.instances.len(),
            target.clips.len(),
            target.clip_polygons.len(),
            target.transforms.len(),
            target.motions.len(),
        );
        target
            .instances
            .resize(device, gpu_work, instances, Resize::GrowOnly);
        rebind |= target
            .clips
            .resize(device, gpu_work, clips, Resize::GrowOnly);
        rebind |= target
            .clip_polygons
            .resize(device, gpu_work, clip_polygons, Resize::GrowOnly);
        rebind |= target
            .transforms
            .resize(device, gpu_work, transforms, Resize::GrowOnly);
        rebind |= target
            .motions
            .resize(device, gpu_work, motions, Resize::GrowOnly);
        if rebind {
            target.bind_group = mesh_bind_group(
                device,
                &self.bind_layout,
                target.uniforms.buffer(),
                target.clips.buffer(),
                target.clip_polygons.buffer(),
                target.transforms.buffer(),
                target.motions.buffer(),
                target.paths.gradients.buffer(),
                target.paths.gradient_spaces.buffer(),
                target.paths.gradient_stops.buffer(),
                &target.paths.colors,
            );
        }
        let inst_dirty = target.instances.pending() != target.instances.uploaded();
        let clips_dirty = !target.clips.is_current();
        let clip_polygons_dirty = !target.clip_polygons.is_current();
        let transforms_dirty = !target.transforms.is_current();
        let motions_dirty = !target.motions.is_current();
        if inst_dirty {
            target.instances.upload(queue, gpu_work);
        }
        if clips_dirty {
            target.clips.upload(queue, gpu_work);
        }
        if clip_polygons_dirty {
            target.clip_polygons.upload(queue, gpu_work);
        }
        if transforms_dirty {
            target.transforms.upload(queue, gpu_work);
        }
        if motions_dirty {
            target.motions.upload(queue, gpu_work);
        }
        if (inst_dirty
            || clips_dirty
            || clip_polygons_dirty
            || transforms_dirty
            || motions_dirty
            || paths_dirty
            || rebind)
            && let Some(work) = gpu_work
        {
            work.record_batch_rebuild();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn draw(
        &self,
        target: &MeshPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        range: &MeshRange,
        scissor: PhysicalRect,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if range.instance_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &target.bind_group, &[]);
        pass.set_bind_group(1, motion, &[]);
        pass.set_bind_group(2, &self.pattern_fallback_group, &[]);
        pass.set_vertex_buffer(0, target.instances.buffer().slice(..));
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.draw(
            0..6,
            range.first_instance..range.first_instance + range.instance_count,
        );
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }
}

/// Bind the fallback pattern under `key`, as a frame painting that pattern
/// before it loaded would.
#[cfg(test)]
pub(in crate::scene_paint) fn bind_pattern_for_test(
    pipeline: &MeshPipeline,
    target: &mut MeshPipelineTarget,
    device: &wgpu::Device,
    key: &str,
) {
    target.pattern_bind_groups.insert(
        key.to_owned(),
        create_pattern_bind_group(
            device,
            &pipeline.pattern_layout,
            &pipeline.pattern_fallback_view,
            &pipeline.pattern_sampler_linear,
        ),
    );
}

fn create_pattern_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.path.pattern.bind_group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn mesh_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    clips: &wgpu::Buffer,
    clip_polygons: &wgpu::Buffer,
    transforms: &wgpu::Buffer,
    motions: &wgpu::Buffer,
    gradients: &wgpu::Buffer,
    gradient_spaces: &wgpu::Buffer,
    gradient_stops: &wgpu::Buffer,
    path_colors: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.triangle.uniforms.bind_group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: clips.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: gradients.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: gradient_stops.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: clip_polygons.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: gradient_spaces.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: path_colors.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: transforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: motions.as_entire_binding(),
            },
        ],
    })
}

fn try_cached_mesh_pipeline(
    policy: Option<&nana_gpu::GpuDeviceState>,
    device: &wgpu::Device,
    shader: &scene_paint::wgsl::Program,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    material: u64,
) -> Result<wgpu::RenderPipeline, scene_paint::validate::ScenePaintError> {
    shader.try_cached_pipeline(
        policy,
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x6d65_7368_736f_6c69,
            layout: mesh_layout_key(),
            material,
            primitive: 0,
            blend: 1,
            depth: 0,
            vertex_layout: std::mem::size_of::<MeshInstance>() as u64,
        },
        device,
        "solid_vs_main",
        "solid_fs_main",
        &[],
        |vertex, vs_ep, fragment, fs_ep, _| {
            build_mesh_pipeline_desc(device, layout, format, vertex, vs_ep, fragment, fs_ep)
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn try_cached_path_pipeline(
    policy: Option<&nana_gpu::GpuDeviceState>,
    device: &wgpu::Device,
    shader: &scene_paint::wgsl::Program,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    fragment_entry: &str,
    blend: wgpu::BlendState,
    material: u64,
    blend_key: u64,
) -> Result<wgpu::RenderPipeline, scene_paint::validate::ScenePaintError> {
    shader.try_cached_pipeline(
        policy,
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x6d65_7368_7061_7468,
            layout: mesh_layout_key(),
            material,
            primitive: 0,
            blend: blend_key,
            depth: 0,
            vertex_layout: (std::mem::size_of::<GpuPathVertex>() as u64) << 32
                | std::mem::size_of::<GpuPathInstance>() as u64,
        },
        device,
        "path_vs_main",
        fragment_entry,
        &[],
        |vertex, vertex_entry, fragment, resolved_fragment_entry, constants| {
            build_path_pipeline_desc(
                device,
                layout,
                format,
                blend,
                vertex,
                vertex_entry,
                fragment,
                resolved_fragment_entry,
                constants,
            )
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn build_path_pipeline_desc(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    vertex: &wgpu::ShaderModule,
    vertex_entry: &str,
    fragment: &wgpu::ShaderModule,
    resolved_fragment_entry: &str,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nana-ui.scene.path.pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some(vertex_entry),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuPathVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array!(
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x2,
                        3 => Float32,
                        4 => Uint32,
                    ),
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuPathInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array!(
                        5 => Float32x4,
                        6 => Float32x4,
                        7 => Float32,
                        8 => Uint32,
                        9 => Uint32,
                        10 => Uint32,
                        11 => Float32x2,
                        12 => Uint32x2,
                    ),
                }),
            ],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: fragment,
            entry_point: Some(resolved_fragment_entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
        }),
        // Tessellated triangles come in either winding.
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_mesh_pipeline_desc(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    vertex: &wgpu::ShaderModule,
    vs_ep: &str,
    fragment: &wgpu::ShaderModule,
    fs_ep: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nana-ui.scene.triangle.solid.pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some(vs_ep),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<MeshInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array!(
                    0 => Float32x4,
                    1 => Float32x2,
                    2 => Float32x2,
                    3 => Float32x2,
                    4 => Uint32,
                    5 => Float32,
                    6 => Uint32,
                    7 => Uint32,
                ),
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: fragment,
            entry_point: Some(fs_ep),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                // Premultiplied alpha, not BlendState::MAX (MAX would also
                // combine against dest quads in this pass).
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

pub(in crate::scene_paint) struct MeshPipelineTarget {
    pub(super) paths: PathBuffers,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) uniforms: ShadowUniform<{ std::mem::size_of::<Uniforms>() }>,
    /// The stroke instances. Keeps the shrink window the two share.
    pub(super) instances: RetainedBuffer<MeshInstance>,
    pub(super) clips: RetainedBuffer<GpuClipHeader>,
    pub(super) clip_polygons: RetainedBuffer<[[f32; 4]; 4]>,
    /// Shared per-range stroke transforms and motion ids.
    pub(super) transforms: RetainedBuffer<GpuStrokeTransform>,
    pub(super) motions: RetainedBuffer<GpuStrokeMotion>,
    pub(super) clip_intern: HashMap<ClipInternKey, u32>,
    pub(super) transform_intern: HashMap<TransformInternKey, u32>,
    pub(super) motion_intern: HashMap<MotionInternKey, u32>,
    pub(super) pattern_bind_groups: HashMap<String, wgpu::BindGroup>,
    pub(super) pending_patterns: std::collections::HashSet<String>,
    pub(super) inst_arena: SpanArena,
    pub(super) clip_arena: SpanArena,
    pub(super) clip_polygon_arena: SpanArena,
    pub(super) transform_arena: SpanArena,
    pub(super) motion_arena: SpanArena,
    pub(super) static_clip_end: u32,
    pub(super) static_transform_end: u32,
    pub(super) static_motion_end: u32,
    pub(super) patterns_dirty: bool,
    pub(super) stage: MeshStage,
    scratch_clip_headers: Vec<GpuClipHeader>,
    scratch_clip_polygons: Vec<[[f32; 4]; 4]>,
    scratch_transforms: Vec<GpuStrokeTransform>,
    scratch_motions: Vec<GpuStrokeMotion>,
    /// The scene's corner curve exponent, set each frame before upload.
    pub(super) corner_exponent: f32,
    pub(super) motion_ids: [u32; 2],
    pub(super) motion_origin: [f32; 2],
}

impl MeshPipelineTarget {
    /// The scene's corner curve exponent, for the clips of the meshes and
    /// paths pushed this frame.
    pub(in crate::scene_paint) fn set_corner_exponent(&mut self, exponent: f32) {
        self.corner_exponent = exponent;
    }

    pub(in crate::scene_paint) fn set_motion(
        &mut self,
        motion_ids: (u32, u32),
        motion_origin: [f32; 2],
    ) {
        self.motion_ids = [motion_ids.0, motion_ids.1];
        self.motion_origin = motion_origin;
    }

    pub(in crate::scene_paint) fn begin_frame(&mut self) {
        self.instances.begin_frame();
        self.clips.begin_frame();
        self.clip_polygons.begin_frame();
        self.transforms.begin_frame();
        self.motions.begin_frame();
        self.clip_intern.clear();
        self.transform_intern.clear();
        self.motion_intern.clear();
        self.pending_patterns.clear();
        self.inst_arena.reset();
        self.clip_arena.reset();
        self.clip_polygon_arena.reset();
        self.transform_arena.reset();
        self.motion_arena.reset();
        self.static_clip_end = 0;
        self.static_transform_end = 0;
        self.static_motion_end = 0;
        self.patterns_dirty = true;
        self.stage.active = false;
        self.stage.instances.clear();
        self.stage.clips.clear();
        self.stage.clip_intern.clear();
        self.stage.transforms.clear();
        self.stage.transform_intern.clear();
        self.stage.motions.clear();
        self.stage.motion_intern.clear();
        self.stage.patterns.clear();
        self.motion_ids = [0, 0];
        self.motion_origin = [0.0, 0.0];
        self.paths.begin_frame();
    }

    pub(in crate::scene_paint) fn begin_incremental_frame(&mut self) {
        self.motion_ids = [0, 0];
        self.motion_origin = [0.0, 0.0];
        self.paths.begin_incremental_frame();
    }

    pub(in crate::scene_paint) fn finish_cold_build(&mut self) {
        self.inst_arena.reset();
        self.clip_arena.reset();
        self.clip_polygon_arena.reset();
        self.transform_arena.reset();
        self.motion_arena.reset();
        self.static_clip_end = self.clips.len() as u32;
        // Table row 0 is the implicit identity / no-motion sentinel; stored
        // rows are numbered from 1.
        self.static_transform_end = self.transforms.len() as u32 + 1;
        self.static_motion_end = self.motions.len() as u32 + 1;
        self.patterns_dirty = true;
        self.paths.finish_cold_build();
    }

    pub(in crate::scene_paint) fn begin_stage(&mut self) {
        self.stage.active = true;
        self.stage.instances.clear();
        self.stage.clips.clear();
        self.stage.clip_intern.clear();
        self.stage.transforms.clear();
        self.stage.transform_intern.clear();
        self.stage.motions.clear();
        self.stage.motion_intern.clear();
        self.stage.patterns.clear();
        self.paths.begin_stage();
    }

    pub(in crate::scene_paint) fn commit_stage(&mut self, prev: MeshBucketSpan) -> MeshBucketSpan {
        self.stage.active = false;
        self.scratch_clip_polygons.clear();
        for clip in &self.stage.clips {
            if clip.has_polygon() {
                self.scratch_clip_polygons.push(clip.polygon);
            }
        }
        let clip_polygon_span = self.clip_polygon_arena.commit(
            self.clip_polygons.pending_mut(),
            [[0.0; 4]; 4],
            prev.clip_polygons,
            &self.scratch_clip_polygons,
        );
        self.scratch_clip_headers.clear();
        let mut polygon_start = clip_polygon_span.start;
        for clip in &self.stage.clips {
            let mut header = clip.header;
            if clip.has_polygon() {
                header.clip_meta[1] = polygon_start;
                polygon_start += 1;
            } else {
                header.clip_meta[1] = u32::MAX;
            }
            self.scratch_clip_headers.push(header);
        }
        let clip_span = self.clip_arena.commit(
            self.clips.pending_mut(),
            GpuClipHeader::zeroed(),
            prev.clips,
            &self.scratch_clip_headers,
        );
        let transform_span = self.transform_arena.commit(
            self.transforms.pending_mut(),
            GpuStrokeTransform::zeroed(),
            prev.transforms,
            &self.stage.transforms,
        );
        let motion_span = self.motion_arena.commit(
            self.motions.pending_mut(),
            GpuStrokeMotion::zeroed(),
            prev.motions,
            &self.stage.motions,
        );
        for inst in &mut self.stage.instances {
            if inst.clip_index != u32::MAX && (inst.clip_index & STAGE_CLIP_BIT) != 0 {
                inst.clip_index = clip_span.start + (inst.clip_index & !STAGE_CLIP_BIT);
            }
            if (inst.transform_index & STAGE_TRANSFORM_BIT) != 0 {
                inst.transform_index =
                    transform_span.start + 1 + (inst.transform_index & !STAGE_TRANSFORM_BIT);
            }
            if (inst.motion_index & STAGE_MOTION_BIT) != 0 {
                inst.motion_index = motion_span.start + 1 + (inst.motion_index & !STAGE_MOTION_BIT);
            }
        }
        let inst_span = self.inst_arena.commit(
            self.instances.pending_mut(),
            MeshInstance::zeroed(),
            prev.instances,
            &self.stage.instances,
        );
        let (path_instances, path_gradients, path_gradient_spaces, path_gradient_stops) =
            self.paths.commit_stage(
                prev.path_instances,
                prev.path_gradients,
                prev.path_gradient_spaces,
                prev.path_gradient_stops,
                clip_span,
            );
        if !self.stage.patterns.is_empty() {
            for key in self.stage.patterns.drain(..) {
                self.pending_patterns.insert(key);
            }
            self.patterns_dirty = true;
        }
        self.stage.instances.clear();
        self.stage.clips.clear();
        self.stage.clip_intern.clear();
        self.stage.transforms.clear();
        self.stage.transform_intern.clear();
        self.stage.motions.clear();
        self.stage.motion_intern.clear();
        MeshBucketSpan {
            instances: inst_span,
            clips: clip_span,
            clip_polygons: clip_polygon_span,
            transforms: transform_span,
            motions: motion_span,
            path_instances,
            path_gradients,
            path_gradient_spaces,
            path_gradient_stops,
        }
    }

    pub(in crate::scene_paint) fn release_bucket(&mut self, span: MeshBucketSpan) {
        self.inst_arena.release(span.instances);
        self.clip_arena.release(span.clips);
        self.clip_polygon_arena.release(span.clip_polygons);
        self.transform_arena.release(span.transforms);
        self.motion_arena.release(span.motions);
        self.paths.release_bucket(
            span.path_instances,
            span.path_gradients,
            span.path_gradient_spaces,
            span.path_gradient_stops,
        );
    }

    pub(in crate::scene_paint) fn needs_compact(&self) -> bool {
        self.inst_arena.needs_compact(self.instances.len())
            || self.clip_arena.needs_compact(self.clips.len())
            || self
                .clip_polygon_arena
                .needs_compact(self.clip_polygons.len())
            || self.transform_arena.needs_compact(self.transforms.len())
            || self.motion_arena.needs_compact(self.motions.len())
            || self.paths.needs_compact()
    }

    pub(in crate::scene_paint) fn pending_len(&self) -> u32 {
        self.current_instance_len() as u32
    }

    pub(in crate::scene_paint) fn path_instance_len(&self) -> u32 {
        if self.paths.stage.active {
            self.paths.stage.instances.len() as u32
        } else {
            self.paths.instances.len() as u32
        }
    }

    pub(in crate::scene_paint) fn mark_bucket_boundary(&mut self) {
        self.paths.mark_bucket_boundary();
    }

    fn current_instance_len(&self) -> usize {
        if self.stage.active {
            self.stage.instances.len()
        } else {
            self.instances.len()
        }
    }

    fn active_instances_mut(&mut self) -> &mut Vec<MeshInstance> {
        if self.stage.active {
            &mut self.stage.instances
        } else {
            self.instances.pending_mut()
        }
    }

    fn intern_clip_slot(&mut self, clip: FragmentClip) -> u32 {
        if self.stage.active {
            let packed = PackedClip::from_fragment(clip);
            let bits = bytemuck::cast::<PackedClip, super::ClipInternKey>(packed);
            if let Some(&idx) = self.clip_intern.get(&bits)
                && idx < self.static_clip_end
            {
                return idx;
            }
            if let Some(&local) = self.stage.clip_intern.get(&bits) {
                return STAGE_CLIP_BIT | local;
            }
            let local = self.stage.clips.len() as u32;
            self.stage.clips.push(packed);
            self.stage.clip_intern.insert(bits, local);
            STAGE_CLIP_BIT | local
        } else {
            intern_clip(
                self.clips.pending_mut(),
                self.clip_polygons.pending_mut(),
                &mut self.clip_intern,
                clip,
            )
        }
    }

    fn finish_stroke_range(
        &mut self,
        start: u32,
        affine: [f32; 6],
        fragment_clip: FragmentClip,
    ) -> Option<MeshRange> {
        let instance_count = self.current_instance_len() as u32 - start;
        if instance_count == 0 {
            return None;
        }
        let clip_index = self.intern_clip_slot(fragment_clip);
        let transform_index = self.intern_stroke_transform(affine, self.motion_origin);
        let motion_index = self.intern_stroke_motion(self.motion_ids);
        let instances = if self.stage.active {
            &mut self.stage.instances
        } else {
            self.instances.pending_mut()
        };
        for instance in instances.get_mut(start as usize..).into_iter().flatten() {
            instance.clip_index = clip_index;
            instance.transform_index = transform_index;
            instance.motion_index = motion_index;
        }
        Some(MeshRange {
            first_instance: start,
            instance_count,
        })
    }

    /// The shared transform row for a range. Row 0 is the implicit identity
    /// affine with no motion origin, so stored rows are numbered from 1.
    fn intern_stroke_transform(&mut self, affine: [f32; 6], motion_origin: [f32; 2]) -> u32 {
        // Without a transform motion id `motion_evaluate(0)` never applies,
        // so the origin is unused (an opacity-only id still leaves the
        // affine alone); canonicalising it lets identity strokes take the
        // implicit row 0.
        let motion_origin = if self.motion_ids[0] == 0 {
            [0.0, 0.0]
        } else {
            motion_origin
        };
        let transform = GpuStrokeTransform {
            abcd: [affine[0], affine[1], affine[2], affine[3]],
            ef_origin: [affine[4], affine[5], motion_origin[0], motion_origin[1]],
        };
        if transform == IDENTITY_STROKE_TRANSFORM {
            return 0;
        }
        let bits = bytemuck::cast::<GpuStrokeTransform, TransformInternKey>(transform);
        if self.stage.active {
            if let Some(&idx) = self.transform_intern.get(&bits)
                && idx < self.static_transform_end
            {
                return idx;
            }
            if let Some(&local) = self.stage.transform_intern.get(&bits) {
                return STAGE_TRANSFORM_BIT | local;
            }
            let local = self.stage.transforms.len() as u32;
            self.stage.transforms.push(transform);
            self.stage.transform_intern.insert(bits, local);
            STAGE_TRANSFORM_BIT | local
        } else if let Some(&idx) = self.transform_intern.get(&bits) {
            idx
        } else {
            let idx = self.transforms.pending().len() as u32 + 1;
            self.transforms.push(transform);
            self.transform_intern.insert(bits, idx);
            idx
        }
    }

    /// The shared motion row for a range; row 0 is no motion.
    fn intern_stroke_motion(&mut self, motion_ids: [u32; 2]) -> u32 {
        if motion_ids == [0, 0] {
            return 0;
        }
        let motion = GpuStrokeMotion { ids: motion_ids };
        let bits = bytemuck::cast::<GpuStrokeMotion, MotionInternKey>(motion);
        if self.stage.active {
            if let Some(&idx) = self.motion_intern.get(&bits)
                && idx < self.static_motion_end
            {
                return idx;
            }
            if let Some(&local) = self.stage.motion_intern.get(&bits) {
                return STAGE_MOTION_BIT | local;
            }
            let local = self.stage.motions.len() as u32;
            self.stage.motions.push(motion);
            self.stage.motion_intern.insert(bits, local);
            STAGE_MOTION_BIT | local
        } else if let Some(&idx) = self.motion_intern.get(&bits) {
            idx
        } else {
            let idx = self.motions.pending().len() as u32 + 1;
            self.motions.push(motion);
            self.motion_intern.insert(bits, idx);
            idx
        }
    }

    pub(in crate::scene_paint) fn invalidate_image_bindings(&mut self) {
        self.pattern_bind_groups.clear();
    }

    /// How many pattern images the target holds a bind group for.
    #[cfg(test)]
    pub(in crate::scene_paint) fn image_bindings(&self) -> usize {
        self.pattern_bind_groups.len()
    }

    /// Queue a custom-paint path mesh (Issue #217). `origin` places the
    /// node-local vertices in layout space, then `affine` maps them to the
    /// scene. Both go to the GPU with the draw, not into the vertices: the
    /// mesh is written once, when a frame first draws it, and kept while the
    /// scene holds it. The vertex shader carries the fringe extrusion through
    /// the same linear map, normalised to stay one physical pixel under scale.
    ///
    /// `node_mask` is the painted node's `mask-image`, evaluated at each
    /// fragment's node-local position.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn push_path(
        &mut self,
        mesh: &Arc<nana_ui_scene::PathMesh>,
        origin: [f32; 2],
        affine: [f32; 6],
        opacity: f32,
        fragment_clip: FragmentClip,
        node_mask: Option<&Arc<nana_ui_scene::NodeMask>>,
        pattern_ctx: Option<(
            &wgpu::Device,
            &wgpu::Queue,
            &mut scene_paint::url_texture_cache::UrlTextureCache,
            Option<&crate::gpu_work::GpuWorkSink>,
        )>,
    ) -> Option<PathRange> {
        if mesh.indices.is_empty() || (opacity <= 0.0 && self.motion_ids[1] == 0) {
            return None;
        }
        let mut pattern_key: Option<String> = None;
        let gradient = if let Some(resolved_pattern) = mesh.pattern.as_ref() {
            let (device, queue, url_cache, work) = pattern_ctx?;
            let (tex_w, tex_h) = url_cache.load_image(
                device,
                queue,
                &resolved_pattern.source,
                resolved_pattern.sampling,
                scene_paint::url_texture_cache::Demand::Waiting,
                work,
            )?;
            let key = scene_paint::url_texture_cache::cache_key(
                &resolved_pattern.source,
                resolved_pattern.sampling,
            )
            .into_owned();
            if self.stage.active {
                self.stage.patterns.push(key.clone());
            } else {
                self.pending_patterns.insert(key.clone());
            }
            pattern_key = Some(key);
            self.paths
                .push_gradient(PackedGradient::from_pattern(resolved_pattern, tex_w, tex_h))
        } else {
            match mesh.gradient.as_ref() {
                None => NO_GRADIENT,
                Some(resolved) => self.paths.intern_resolved_gradient(resolved),
            }
        };
        let clip_index = self.intern_clip_slot(fragment_clip);
        let [a, b, c, d, e, f] = affine;
        // The mask is evaluated where each fragment lands, AA fringe
        // included. Its own entry each time: its map depends on where the
        // mesh is.
        let mask = node_mask
            .zip(scene_paint::clip::invert_affine(affine))
            .and_then(|(mask, to_layout)| PackedGradient::from_node_mask(mask, to_layout, origin))
            .map_or(NO_GRADIENT, |gradient| self.paths.push_gradient(gradient));
        #[cfg(test)]
        if let Some(kept) = self.paths.cpu_transformed.as_mut() {
            // How every frame drew paths before they were retained: each
            // vertex moved to the scene on the CPU, drawn untransformed.
            let moved = Arc::new(cpu_transformed(mesh, origin, affine));
            kept.push(Arc::clone(&moved));
            let instance = self.paths.instance(GpuPathInstance {
                abcd: [1.0, 0.0, 0.0, 1.0],
                ef_origin: [0.0; 4],
                opacity,
                clip_index,
                gradient,
                mask,
                motion_origin: [0.0, 0.0],
                motion_ids: [0, 0],
            });
            let (first_index, index_count) = self.paths.resident(&moved);
            return Some(PathRange {
                first_index,
                index_count,
                instance,
                pattern: pattern_key.clone(),
            });
        }
        let instance = self.paths.instance(GpuPathInstance {
            abcd: [a, b, c, d],
            ef_origin: [e, f, origin[0], origin[1]],
            opacity,
            clip_index,
            gradient,
            mask,
            motion_origin: self.motion_origin,
            motion_ids: self.motion_ids,
        });
        let (first_index, index_count) = self.paths.resident(mesh);
        Some(PathRange {
            first_index,
            index_count,
            instance,
            pattern: pattern_key,
        })
    }

    /// Meshes retained on the GPU and the bytes their arena allocates.
    pub(in crate::scene_paint) fn path_counters(&self) -> (u64, u64) {
        self.paths.counters()
    }

    /// Draw paths as every frame did before meshes were retained: their
    /// vertices transformed on the CPU. The reference for pixel tests.
    #[cfg(test)]
    pub(in crate::scene_paint) fn transform_paths_on_cpu(&mut self, on: bool) {
        self.paths.cpu_transformed = on.then(Vec::new);
    }

    /// Arena ranges held, including those kept a frame for a re-record.
    #[cfg(test)]
    pub(in crate::scene_paint) fn path_slots(&self) -> usize {
        self.paths.slots.len()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Explicit fields of the host or GPU projection contract"
    )]
    pub(in crate::scene_paint) fn push_stroke_with_path_length(
        &mut self,
        points: &[[f32; 2]],
        style: StrokeStyle<'_>,
        affine: [f32; 6],
        color: [f32; 4],
        opacity: f32,
        fragment_clip: FragmentClip,
        path_length: f32,
    ) -> Option<MeshRange> {
        if points.len() < 2 || style.width <= 0.0 {
            return None;
        }
        let start = self.current_instance_len() as u32;
        let packed_color = pack_linear(with_opacity(color, opacity));
        let packed_colors: Vec<[f32; 4]> = if style.colors.len() == points.len() {
            style
                .colors
                .iter()
                .map(|item| pack_linear(with_opacity(*item, opacity)))
                .collect()
        } else {
            Vec::new()
        };
        emit_stroke_instances(
            self.active_instances_mut(),
            points,
            StrokeStyle {
                colors: &packed_colors,
                ..style
            },
            packed_color,
            path_length,
        );
        self.finish_stroke_range(start, affine, fragment_clip)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn push_spinner(
        &mut self,
        bounds: LogicalRect,
        affine: [f32; 6],
        phase: u8,
        color: nana_ui_core::PaintColor,
        opacity: f32,
        fragment_clip: FragmentClip,
    ) -> Option<MeshRange> {
        let scale = bounds.width.min(bounds.height) / 24.0;
        if scale <= 0.0 {
            return None;
        }
        let [r, g, b, a] = pack_paint_color(color);
        let color = [r, g, b, a * opacity];
        let center = [
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        ];
        let start = self.current_instance_len() as u32;
        let radius = 2.2 * scale * 0.5;
        for index in 0..8_u8 {
            let angle = f32::from(index) * std::f32::consts::FRAC_PI_4;
            let from = [
                center[0] + angle.cos() * 6.0 * scale,
                center[1] + angle.sin() * 6.0 * scale,
            ];
            let to = [
                center[0] + angle.cos() * 10.0 * scale,
                center[1] + angle.sin() * 10.0 * scale,
            ];
            let distance = (index + 8 - phase % 8) % 8;
            let alpha = 1.0 - f32::from(distance) * 0.105;
            let mut packed = color;
            packed[3] *= alpha;
            push_segment(
                self.active_instances_mut(),
                from,
                to,
                radius,
                radius,
                StrokeCap::Round,
                StrokeCap::Round,
                packed,
            );
        }
        self.finish_stroke_range(start, affine, fragment_clip)
    }
}
