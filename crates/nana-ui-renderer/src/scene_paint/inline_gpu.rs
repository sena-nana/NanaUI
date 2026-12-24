//! `TypeId`-dispatched inline GPU renderers inside [`super::SceneWgpuPainter`]'s
//! current render pass.

use std::any::{Any, TypeId};

use nana_ui_scene::PrimitiveId;
use nana_ui_scene_ir::InlineGpuPayload;

use super::clip::{FragmentClip, LogicalRect};
use super::validate::ScenePaintError;
use crate::PhysicalRect;
use crate::gpu_work::GpuWorkSink;

pub(super) struct InlineGpuPrepareArgs<'a> {
    pub(super) device: &'a wgpu::Device,
    pub(super) queue: &'a wgpu::Queue,
    pub(super) format: wgpu::TextureFormat,
    pub(super) motion_layout: &'a wgpu::BindGroupLayout,
    pub(super) gpu_policy: Option<&'a nana_gpu::GpuDeviceState>,
    pub(super) id: PrimitiveId,
    pub(super) payload: &'a dyn InlineGpuPayload,
    pub(super) bounds: LogicalRect,
    pub(super) origin: [f32; 2],
    pub(super) affine: [f32; 6],
    pub(super) opacity: f32,
    pub(super) frag_clip: FragmentClip,
    pub(super) corner_exponent: f32,
    pub(super) dest_physical: [u32; 2],
    pub(super) scale: f32,
    pub(super) scissor: PhysicalRect,
    pub(super) gpu_work: &'a GpuWorkSink,
}

pub(super) struct InlineGpuPrepared {
    pub(super) draws: u32,
    pub(super) slot: u32,
    pub(super) painted: PhysicalRect,
}

pub(super) trait InlineGpuHandler: Send + Sync {
    fn payload_type_id(&self) -> TypeId;
    fn new_target_state(&self) -> Box<dyn Any + Send + Sync>;
    fn begin_frame(&self, state: &mut dyn Any);
    fn prepare(
        &mut self,
        args: InlineGpuPrepareArgs<'_>,
        state: &mut dyn Any,
    ) -> Result<Option<InlineGpuPrepared>, ScenePaintError>;
    fn finish_frame(&self, state: &mut dyn Any);
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        state: &dyn Any,
        pass: &mut wgpu::RenderPass<'_>,
        slot: u32,
        draw: u32,
        scissor: PhysicalRect,
        motion: &wgpu::BindGroup,
        work: Option<&GpuWorkSink>,
    );
}

#[derive(Default)]
pub(super) struct InlineGpuTargetState {
    entries: Vec<(TypeId, Box<dyn Any + Send + Sync>)>,
}

impl InlineGpuTargetState {
    fn entry_mut<'a>(&'a mut self, handler: &dyn InlineGpuHandler) -> &'a mut dyn Any {
        let type_id = handler.payload_type_id();
        if let Some(pos) = self.entries.iter().position(|(id, _)| *id == type_id) {
            return &mut *self.entries[pos].1;
        }
        self.entries.push((type_id, handler.new_target_state()));
        let last = self.entries.len() - 1;
        &mut *self.entries[last].1
    }

    fn get(&self, type_id: TypeId) -> Option<&dyn Any> {
        self.entries
            .iter()
            .find(|(id, _)| *id == type_id)
            .map(|(_, state)| &**state as &dyn Any)
    }
}

#[derive(Default)]
pub(super) struct InlineGpuRegistry {
    handlers: Vec<Box<dyn InlineGpuHandler>>,
}

impl InlineGpuRegistry {
    pub(super) fn default_built() -> Self {
        #[allow(unused_mut)]
        let mut registry = Self::default();
        #[cfg(feature = "charts")]
        registry.register(Box::new(super::chart::ChartInlineGpuHandler::default()));
        registry
    }

    pub(super) fn register(&mut self, handler: Box<dyn InlineGpuHandler>) {
        let type_id = handler.payload_type_id();
        if let Some(existing) = self
            .handlers
            .iter_mut()
            .find(|h| h.payload_type_id() == type_id)
        {
            *existing = handler;
        } else {
            self.handlers.push(handler);
        }
    }

    pub(super) fn begin_frame(&self, target: &mut InlineGpuTargetState) {
        for (type_id, state) in &mut target.entries {
            if let Some(handler) = self
                .handlers
                .iter()
                .find(|h| h.payload_type_id() == *type_id)
            {
                handler.begin_frame(&mut **state);
            }
        }
    }

    pub(super) fn prepare(
        &mut self,
        type_id: TypeId,
        target: &mut InlineGpuTargetState,
        args: InlineGpuPrepareArgs<'_>,
    ) -> Result<Option<InlineGpuPrepared>, ScenePaintError> {
        let Some(handler) = self
            .handlers
            .iter_mut()
            .find(|h| h.payload_type_id() == type_id)
        else {
            return Err(ScenePaintError::UnsupportedCustomRenderer(args.id));
        };
        let state = target.entry_mut(&**handler);
        handler.prepare(args, state)
    }

    pub(super) fn finish_frame(&self, target: &mut InlineGpuTargetState) {
        for (type_id, state) in &mut target.entries {
            if let Some(handler) = self
                .handlers
                .iter()
                .find(|h| h.payload_type_id() == *type_id)
            {
                handler.finish_frame(&mut **state);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        type_id: TypeId,
        target: &InlineGpuTargetState,
        pass: &mut wgpu::RenderPass<'_>,
        slot: u32,
        draw: u32,
        scissor: PhysicalRect,
        motion: &wgpu::BindGroup,
        work: Option<&GpuWorkSink>,
    ) {
        let Some(handler) = self
            .handlers
            .iter()
            .find(|h| h.payload_type_id() == type_id)
        else {
            return;
        };
        let Some(state) = target.get(type_id) else {
            return;
        };
        handler.draw(state, pass, slot, draw, scissor, motion, work);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use nana_ui_scene_ir::StableNodeId;

    use super::*;
    use crate::scene_paint::motion::{MotionGpuResources, motion_bind_layout};
    use crate::scene_paint::tests::{test_copy_target, test_device};

    #[derive(Debug, PartialEq)]
    struct PayloadA(u32);

    #[derive(Debug, PartialEq)]
    struct PayloadB(&'static str);

    #[derive(Default)]
    struct Counters {
        begins: AtomicU32,
        prepares: AtomicU32,
        finishes: AtomicU32,
        draws: AtomicU32,
        last_value: AtomicU32,
    }

    struct RecordingInlineHandler {
        counters: Arc<Counters>,
    }

    impl InlineGpuHandler for RecordingInlineHandler {
        fn payload_type_id(&self) -> TypeId {
            TypeId::of::<PayloadA>()
        }

        fn new_target_state(&self) -> Box<dyn Any + Send + Sync> {
            Box::new(0u32)
        }

        fn begin_frame(&self, _state: &mut dyn Any) {
            self.counters.begins.fetch_add(1, Ordering::Relaxed);
        }

        fn prepare(
            &mut self,
            args: InlineGpuPrepareArgs<'_>,
            state: &mut dyn Any,
        ) -> Result<Option<InlineGpuPrepared>, ScenePaintError> {
            let payload = args
                .payload
                .as_any()
                .downcast_ref::<PayloadA>()
                .expect("payload downcast by TypeId");
            let state_val = state.downcast_mut::<u32>().expect("target state type");
            *state_val = payload.0;
            self.counters.prepares.fetch_add(1, Ordering::Relaxed);
            self.counters.last_value.store(payload.0, Ordering::Relaxed);
            Ok(Some(InlineGpuPrepared {
                draws: 1,
                slot: payload.0,
                painted: args.scissor,
            }))
        }

        fn finish_frame(&self, _state: &mut dyn Any) {
            self.counters.finishes.fetch_add(1, Ordering::Relaxed);
        }

        fn draw(
            &self,
            state: &dyn Any,
            _pass: &mut wgpu::RenderPass<'_>,
            slot: u32,
            _draw: u32,
            _scissor: PhysicalRect,
            _motion: &wgpu::BindGroup,
            _work: Option<&GpuWorkSink>,
        ) {
            let state_val = state.downcast_ref::<u32>().expect("target state type");
            assert_eq!(*state_val, slot);
            self.counters.draws.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn inline_gpu_registry_dispatches_and_rejects_by_type_id() {
        let (device, queue) = test_device();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let motion_layout = motion_bind_layout(&device);
        let motion = MotionGpuResources::new(&device, &motion_layout);
        let (_tex, view) = test_copy_target(&device, format, 8, 8);
        let gpu_work = GpuWorkSink::new();
        let scissor = PhysicalRect {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        };
        let prim_id = PrimitiveId {
            node: StableNodeId::new(42).unwrap(),
            slot: 0,
        };

        let counters = Arc::new(Counters::default());
        let mut registry = InlineGpuRegistry::default();
        registry.register(Box::new(RecordingInlineHandler {
            counters: Arc::clone(&counters),
        }));
        let mut target = InlineGpuTargetState::default();

        // Unregistered TypeId fails cleanly with UnsupportedCustomRenderer.
        let unreg_payload = PayloadB("unknown");
        let err = registry
            .prepare(
                TypeId::of::<PayloadB>(),
                &mut target,
                InlineGpuPrepareArgs {
                    device: &device,
                    queue: &queue,
                    format,
                    motion_layout: &motion_layout,
                    gpu_policy: None,
                    id: prim_id,
                    payload: &unreg_payload,
                    bounds: LogicalRect::from_xywh(0.0, 0.0, 8.0, 8.0),
                    origin: [0.0, 0.0],
                    affine: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    opacity: 1.0,
                    frag_clip: FragmentClip::PASS,
                    corner_exponent: 2.0,
                    dest_physical: [8, 8],
                    scale: 1.0,
                    scissor,
                    gpu_work: &gpu_work,
                },
            )
            .err()
            .expect("unregistered payload type must error");
        assert!(matches!(
            err,
            ScenePaintError::UnsupportedCustomRenderer(id) if id == prim_id
        ));

        // Registered TypeId goes through begin_frame -> prepare -> draw -> finish_frame.
        let reg_payload = PayloadA(7);
        let prepared = registry
            .prepare(
                TypeId::of::<PayloadA>(),
                &mut target,
                InlineGpuPrepareArgs {
                    device: &device,
                    queue: &queue,
                    format,
                    motion_layout: &motion_layout,
                    gpu_policy: None,
                    id: prim_id,
                    payload: &reg_payload,
                    bounds: LogicalRect::from_xywh(0.0, 0.0, 8.0, 8.0),
                    origin: [0.0, 0.0],
                    affine: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    opacity: 1.0,
                    frag_clip: FragmentClip::PASS,
                    corner_exponent: 2.0,
                    dest_physical: [8, 8],
                    scale: 1.0,
                    scissor,
                    gpu_work: &gpu_work,
                },
            )
            .expect("registered payload prepare succeeds")
            .expect("prepared draw emitted");
        assert_eq!(prepared.draws, 1);
        assert_eq!(prepared.slot, 7);

        registry.begin_frame(&mut target);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("inline-gpu-registry-test"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("inline-gpu-registry-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            registry.draw(
                TypeId::of::<PayloadA>(),
                &target,
                &mut pass,
                prepared.slot,
                0,
                scissor,
                motion.bind_group(),
                Some(&gpu_work),
            );
        }
        registry.finish_frame(&mut target);

        assert_eq!(counters.begins.load(Ordering::Relaxed), 1);
        assert_eq!(counters.prepares.load(Ordering::Relaxed), 1);
        assert_eq!(counters.draws.load(Ordering::Relaxed), 1);
        assert_eq!(counters.finishes.load(Ordering::Relaxed), 1);
        assert_eq!(counters.last_value.load(Ordering::Relaxed), 7);
    }
}
