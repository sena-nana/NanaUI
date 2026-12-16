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
