//! Retained GPU path vertex/index/instance arena (PathBuffers).

use super::gradient::{
    GpuGradient, GradientSpace, INITIAL_GRADIENT_SPACES, INITIAL_GRADIENT_STOPS, INITIAL_GRADIENTS,
    PackedGradient,
};
use super::*;

/// One custom-paint path vertex (Issue #217), retained on the GPU as the
/// mesh was built: node-local, before any transform. Matches
/// `PathVertexInput` in `path.wgsl`. What a frame changes (where the node
/// is, its opacity and clip) is a [`GpuPathInstance`].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(in crate::scene_paint) struct GpuPathVertex {
    position: [f32; 2],
    /// [`nana_ui_scene::PathVertex::extrude`], in node space; the vertex
    /// shader carries it to the screen (`path_screen_extrude`).
    extrude: [f32; 2],
    /// Gradient-space position; read only under a gradient.
    paint_pos: [f32; 2],
    coverage: f32,
    /// Row of this vertex's packed linear straight-alpha RGBA in the path
    /// color table, which holds one 16-byte row per distinct vertex colour of
    /// a mesh.
    color_index: u32,
}

const _: () = assert!(std::mem::size_of::<GpuPathVertex>() == 32);

/// What one path draw adds to its retained vertices this frame. Matches
/// `PathInstanceInput` in `path.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(in crate::scene_paint) struct GpuPathInstance {
    /// The linear part of the node-to-scene affine.
    pub(super) abcd: [f32; 4],
    /// Its translation, then the mesh's origin in the node's layout space.
    pub(super) ef_origin: [f32; 4],
    pub(super) opacity: f32,
    pub(super) clip_index: u32,
    pub(super) gradient: u32,
    /// The node's `mask-image` as a gradient of the palette, evaluated at the
    /// fragment through the gradient's `space`; `NO_GRADIENT` for none.
    pub(super) mask: u32,
    pub(super) motion_origin: [f32; 2],
    pub(super) motion_ids: [u32; 2],
}

const _: () = assert!(std::mem::size_of::<GpuPathInstance>() == 64);

impl GpuPathInstance {
    /// Bitwise, so equal draws share an instance (and can merge) whatever
    /// their floats hold.
    fn same(&self, other: &Self) -> bool {
        bytemuck::bytes_of(self) == bytemuck::bytes_of(other)
    }
}

const INITIAL_PATH_VERTICES: usize = 256;
const INITIAL_PATH_COLORS: usize = 64;
const INITIAL_PATH_INDICES: usize = 768;
const INITIAL_PATH_INSTANCES: usize = 16;
const PATH_GRADIENTS: BufferKind = BufferKind::storage(
    "nana-ui.scene.mesh.gradients",
    std::mem::size_of::<GpuGradient>() as u64,
);
const PATH_GRADIENT_STOPS: BufferKind = BufferKind::storage(
    "nana-ui.scene.mesh.gradient_stops",
    std::mem::size_of::<f32>() as u64,
);
const PATH_GRADIENT_SPACES: BufferKind = BufferKind::storage(
    "nana-ui.scene.mesh.gradient_spaces",
    std::mem::size_of::<GradientSpace>() as u64,
);
const PATH_VERTICES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.mesh.vertices",
    std::mem::size_of::<GpuPathVertex>() as u64,
);
const PATH_COLORS: BufferKind = BufferKind::storage(
    "nana-ui.scene.mesh.colors",
    std::mem::size_of::<[f32; 4]>() as u64,
);
const PATH_INDICES: BufferKind = BufferKind::index(
    "nana-ui.scene.mesh.indices",
    std::mem::size_of::<u32>() as u64,
);
const PATH_INSTANCES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.mesh.path_instances",
    std::mem::size_of::<GpuPathInstance>() as u64,
);
/// The gradient-family tables and instances share one shrink window, counted
/// while any is at least four times its fit.
const PATH_GRADIENT_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_GRADIENTS,
    slack: Slack::AtLeast(4),
};
const PATH_GRADIENT_STOP_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_GRADIENT_STOPS,
    slack: Slack::AtLeast(4),
};
const PATH_GRADIENT_SPACE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_GRADIENT_SPACES,
    slack: Slack::AtLeast(4),
};
const PATH_INSTANCE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PATH_INSTANCES,
    slack: Slack::AtLeast(4),
};
/// The arena's two buffers share another window, counted while either is
/// more than four times its fit: one at exactly four times stays.
const PATH_VERTEX_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PATH_VERTICES,
    slack: Slack::MoreThan(4),
};
const PATH_COLOR_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PATH_COLORS,
    slack: Slack::MoreThan(4),
};
const PATH_INDEX_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PATH_INDICES,
    slack: Slack::MoreThan(4),
};
/// Frames a retained mesh stays on the GPU after the last frame that drew it.
const PATH_RETAIN_FRAMES: u64 = 120;
/// Retained path bytes past which a frame keeps only the meshes the frame
/// before it drew.
const PATH_ARENA_BUDGET: usize = 64 << 20;
/// Dead vertices the arena carries before it is compacted, whatever it holds.
const PATH_COMPACT_MIN_VERTICES: u32 = 16 * 1024;

#[derive(Clone, Debug)]
pub(in crate::scene_paint) struct PathRange {
    pub first_index: u32,
    pub index_count: u32,
    /// The draw's [`GpuPathInstance`]. Ranges merge only within one.
    pub instance: u32,
    /// Cache key when painted with a [`ResolvedPattern`].
    pub pattern: Option<String>,
}

/// A cheap fingerprint of what a mesh puts in the arena: a hash of its
/// bounds, explicit solid and a few sampled vertices and indices, with its
/// vertex and index counts. Meshes that share one are compared in full
/// before they share a range.
type Probe = (u64, u32, u32);

/// A retained mesh the scene holds.
pub(super) struct ResidentPath {
    /// While this is held the mesh's allocation cannot be reused, so its
    /// address keys the entry for as long as the entry lives.
    pub(super) mesh: Weak<nana_ui_scene::PathMesh>,
    pub(super) slot: u64,
}

/// One range of the path arena, shared by every mesh with its content.
pub(super) struct PathSlot {
    /// The mesh the range is written from, one the scene holds while any
    /// does. Once none does, the slot keeps it one more frame, its bytes
    /// still on the GPU, for a mesh re-recorded with the same content to
    /// be compared with and take the range over.
    pub(super) mesh: Arc<nana_ui_scene::PathMesh>,
    pub(super) probe: Probe,
    /// A mesh the scene holds names the slot.
    pub(super) held: bool,
    pub(super) first_vertex: u32,
    pub(super) vertex_count: u32,
    /// The slot's rows in the path color table, in the same order the
    /// slots were placed.
    pub(super) first_color: u32,
    pub(super) color_count: u32,
    /// Packed linear straight-alpha rows for this mesh's distinct vertex
    /// colours, first use first: what `append_retained` copies to the arena.
    pub(super) palette: Vec<[f32; 4]>,
    pub(super) first_index: u32,
    pub(super) index_count: u32,
    /// The last frame that drew it.
    pub(super) frame: u64,
}

/// Custom-paint path triangles, retained on the GPU per mesh. A mesh's
/// vertices and indices are written once, when a frame first draws it, at
/// a range of one shared arena, node-local; each draw then only sends a
/// [`GpuPathInstance`], so a scroll or a compositor scale moves no vertex.
/// Meshes with the same content share a range, so a mesh re-recorded with
/// unchanged geometry takes over the one its predecessor left.
/// Separate from the stroke instances, but drawn with the same globals and
/// clip palette.
pub(super) const STAGE_GRAD_BIT: u32 = 1 << 31;

#[derive(Default)]
pub(super) struct PathStage {
    pub(super) active: bool,
    pub(super) instances: Vec<GpuPathInstance>,
    pub(super) gradients: Vec<PackedGradient>,
    pub(super) gradient_intern: HashMap<usize, u32>,
}

pub(in crate::scene_paint) struct PathBuffers {
    /// Gradient headers. Keeps the shrink window shared by all three tables.
    pub(super) gradients: RetainedBuffer<GpuGradient>,
    /// All gradients' stops, five `f32`s each.
    pub(super) gradient_stops: RetainedBuffer<f32>,
    /// Scene-to-gradient maps used only by node masks.
    pub(super) gradient_spaces: RetainedBuffer<GradientSpace>,
    /// Gradients already queued this frame, by the resolved gradient they
    /// came from: a mesh repainted every frame shares one.
    pub(super) gradient_intern: HashMap<usize, u32>,
    pub(super) vertices: ManagedBuffer,
    pub(super) vertex_capacity: usize,
    /// Distinct vertex colours of the retained meshes, 16 bytes a row.
    pub(super) colors: ManagedBuffer,
    pub(super) color_capacity: usize,
    pub(super) indices: ManagedBuffer,
    pub(super) index_capacity: usize,
    pub(super) resident: HashMap<usize, ResidentPath>,
    pub(super) slots: HashMap<u64, PathSlot>,
    /// The slots with each [`Probe`].
    pub(super) probes: HashMap<Probe, Vec<u64>>,
    pub(super) next_slot: u64,
    /// The arena's used ends; what lies below them and no slot names is dead.
    pub(super) vertex_end: u32,
    pub(super) color_end: u32,
    pub(super) index_end: u32,
    pub(super) live_vertices: u32,
    pub(super) live_colors: u32,
    pub(super) live_indices: u32,
    pub(super) frame: u64,
    /// Slots placed since the last upload, in arena order, not yet written.
    pub(super) unwritten: Vec<u64>,
    /// Every slot must be written again: the arena was compacted or replaced.
    pub(super) rewrite: bool,
    pub(super) instances: RetainedBuffer<GpuPathInstance>,
    pub(super) bucket_inst_start: usize,
    pub(super) inst_arena: crate::scene_paint::retained_buffer::SpanArena,
    pub(super) grad_arena: crate::scene_paint::retained_buffer::SpanArena,
    pub(super) stop_arena: crate::scene_paint::retained_buffer::SpanArena,
    pub(super) space_arena: crate::scene_paint::retained_buffer::SpanArena,
    pub(super) static_grad_end: u32,
    pub(super) stage: PathStage,
    scratch_headers: Vec<GpuGradient>,
    scratch_stops: Vec<f32>,
    scratch_spaces: Vec<GradientSpace>,
    pub(super) arena_shrink: IdleDecay,
    pub(super) scratch_vertices: Vec<GpuPathVertex>,
    pub(super) scratch_colors: Vec<[f32; 4]>,
    pub(super) scratch_indices: Vec<u32>,
    /// [`MeshPipeline::transform_paths_on_cpu`]: this frame's moved copies.
    #[cfg(test)]
    pub(super) cpu_transformed: Option<Vec<Arc<nana_ui_scene::PathMesh>>>,
}

impl PathBuffers {
    pub(in crate::scene_paint) fn new(device: &wgpu::Device) -> Self {
        Self {
            gradients: RetainedBuffer::new(
                device,
                PATH_GRADIENTS,
                PATH_GRADIENT_CAPACITY,
                Realloc::Recorded,
            ),
            gradient_stops: RetainedBuffer::new(
                device,
                PATH_GRADIENT_STOPS,
                PATH_GRADIENT_STOP_CAPACITY,
                Realloc::Recorded,
            ),
            gradient_spaces: RetainedBuffer::new(
                device,
                PATH_GRADIENT_SPACES,
                PATH_GRADIENT_SPACE_CAPACITY,
                Realloc::Recorded,
            ),
            gradient_intern: HashMap::new(),
            vertices: PATH_VERTICES.create(device, INITIAL_PATH_VERTICES),
            vertex_capacity: INITIAL_PATH_VERTICES,
            colors: PATH_COLORS.create(device, INITIAL_PATH_COLORS),
            color_capacity: INITIAL_PATH_COLORS,
            indices: PATH_INDICES.create(device, INITIAL_PATH_INDICES),
            index_capacity: INITIAL_PATH_INDICES,
            resident: HashMap::new(),
            slots: HashMap::new(),
            probes: HashMap::new(),
            next_slot: 0,
            vertex_end: 0,
            color_end: 0,
            index_end: 0,
            live_vertices: 0,
            live_colors: 0,
            live_indices: 0,
            frame: 0,
            unwritten: Vec::new(),
            rewrite: false,
            instances: RetainedBuffer::new(
                device,
                PATH_INSTANCES,
                PATH_INSTANCE_CAPACITY,
                Realloc::Recorded,
            ),
            bucket_inst_start: 0,
            inst_arena: crate::scene_paint::retained_buffer::SpanArena::default(),
            grad_arena: crate::scene_paint::retained_buffer::SpanArena::default(),
            stop_arena: crate::scene_paint::retained_buffer::SpanArena::default(),
            space_arena: crate::scene_paint::retained_buffer::SpanArena::default(),
            static_grad_end: 0,
            stage: PathStage::default(),
            scratch_headers: Vec::new(),
            scratch_stops: Vec::new(),
            scratch_spaces: Vec::new(),
            arena_shrink: IdleDecay::default(),
            scratch_vertices: Vec::new(),
            scratch_colors: Vec::new(),
            scratch_indices: Vec::new(),
            #[cfg(test)]
            cpu_transformed: None,
        }
    }

    /// Meshes retained and the bytes their arena allocates.
    pub(in crate::scene_paint) fn counters(&self) -> (u64, u64) {
        (
            self.resident.len() as u64,
            (self.vertex_capacity * std::mem::size_of::<GpuPathVertex>()
                + self.color_capacity * std::mem::size_of::<[f32; 4]>()
                + self.index_capacity * std::mem::size_of::<u32>()) as u64,
        )
    }

    pub(in crate::scene_paint) fn live_bytes(&self) -> usize {
        self.live_vertices as usize * std::mem::size_of::<GpuPathVertex>()
            + self.live_colors as usize * std::mem::size_of::<[f32; 4]>()
            + self.live_indices as usize * std::mem::size_of::<u32>()
    }

    /// Start a frame: drop the meshes the scene let go of, the ranges no
    /// held mesh names unless the last frame drew them, those no frame drew
    /// for [`PATH_RETAIN_FRAMES`], and over [`PATH_ARENA_BUDGET`] every one
    /// the last frame did not draw; compact the arena once it is mostly dead.
    /// Draw ranges are handed out after this, so they stay valid.
    pub(in crate::scene_paint) fn begin_frame(&mut self) {
        self.gradients.begin_frame();
        self.gradient_stops.begin_frame();
        self.gradient_spaces.begin_frame();
        self.gradient_intern.clear();
        self.instances.begin_frame();
        self.bucket_inst_start = 0;
        self.inst_arena.reset();
        self.grad_arena.reset();
        self.stop_arena.reset();
        self.space_arena.reset();
        self.static_grad_end = 0;
        self.stage.active = false;
        self.stage.instances.clear();
        self.stage.gradients.clear();
        self.stage.gradient_intern.clear();
        self.sweep_slots(true);
    }

    fn sweep_slots(&mut self, allow_compact: bool) {
        #[cfg(test)]
        if let Some(kept) = self.cpu_transformed.as_mut() {
            kept.clear();
        }
        self.frame += 1;
        let frame = self.frame;
        let over_budget = self.live_bytes() > PATH_ARENA_BUDGET;
        let slots = &self.slots;
        self.resident.retain(|_, entry| {
            // The slot's own reference does not keep a mesh in the scene.
            let ours = slots
                .get(&entry.slot)
                .is_some_and(|slot| std::ptr::eq(Arc::as_ptr(&slot.mesh), entry.mesh.as_ptr()));
            entry.mesh.strong_count() > usize::from(ours)
        });
        for slot in self.slots.values_mut() {
            slot.held = false;
        }
        for entry in self.resident.values() {
            if let Some(slot) = self.slots.get_mut(&entry.slot) {
                slot.held = true;
                if !allow_compact {
                    slot.frame = frame;
                }
                // Hold a mesh the scene holds, not one it let go of.
                if Arc::strong_count(&slot.mesh) == 1
                    && let Some(mesh) = entry.mesh.upgrade()
                {
                    slot.mesh = mesh;
                }
            }
        }
        let (mut live_vertices, mut live_colors, mut live_indices) = (0u32, 0u32, 0u32);
        let probes = &mut self.probes;
        self.slots.retain(|id, slot| {
            // Unheld, a range lingers one frame after its last draw: a mesh
            // re-recorded with the same content takes it over.
            let keep = (slot.held || slot.frame + 1 >= frame)
                && slot.frame + PATH_RETAIN_FRAMES >= frame
                && !(over_budget && slot.frame + 1 < frame);
            if keep {
                live_vertices += slot.vertex_count;
                live_colors += slot.color_count;
                live_indices += slot.index_count;
            } else if let Some(ids) = probes.get_mut(&slot.probe) {
                ids.retain(|other| other != id);
                if ids.is_empty() {
                    probes.remove(&slot.probe);
                }
            }
            keep
        });
        let slots = &self.slots;
        self.resident
            .retain(|_, entry| slots.contains_key(&entry.slot));
        self.live_vertices = live_vertices;
        self.live_colors = live_colors;
        self.live_indices = live_indices;
        if allow_compact || self.slots.is_empty() {
            let dead_vertices = self.vertex_end - live_vertices;
            let dead_colors = self.color_end - live_colors;
            let dead_indices = self.index_end - live_indices;
            if (live_vertices == 0 && self.vertex_end > 0)
                || dead_vertices > live_vertices.max(PATH_COMPACT_MIN_VERTICES)
                || dead_colors > live_colors.max(PATH_COMPACT_MIN_VERTICES)
                || dead_indices > live_indices.max(3 * PATH_COMPACT_MIN_VERTICES)
            {
                self.compact();
            }
        }
    }

    /// Pack the live slots at the start of the arena, in the order they
    /// were placed, so ranges that were adjacent stay adjacent. An unheld
    /// slot moves too, but is written only once a mesh takes it over.
    fn compact(&mut self) {
        let mut order: Vec<(u32, u64)> = self
            .slots
            .iter()
            .map(|(key, slot)| (slot.first_vertex, *key))
            .collect();
        order.sort_unstable();
        let (mut vertex, mut color, mut index) = (0u32, 0u32, 0u32);
        for (_, key) in &order {
            let slot = self.slots.get_mut(key).expect("listed slot");
            slot.first_vertex = vertex;
            slot.first_color = color;
            slot.first_index = index;
            vertex += slot.vertex_count;
            color += slot.color_count;
            index += slot.index_count;
        }
        self.vertex_end = vertex;
        self.color_end = color;
        self.index_end = index;
        self.unwritten.clear();
        self.rewrite = !self.slots.is_empty();
    }

    /// The arena range of `mesh`'s indices: the one a mesh with the same
    /// content holds or just let go of, or a new one, written at upload.
    pub(in crate::scene_paint) fn resident(
        &mut self,
        mesh: &Arc<nana_ui_scene::PathMesh>,
    ) -> (u32, u32) {
        let key = Arc::as_ptr(mesh) as usize;
        let id = match self.resident.get(&key) {
            Some(entry) => entry.slot,
            None => {
                let slot = self.share_or_place(mesh);
                self.resident.insert(
                    key,
                    ResidentPath {
                        mesh: Arc::downgrade(mesh),
                        slot,
                    },
                );
                slot
            }
        };
        let frame = self.frame;
        let slot = self.slots.get_mut(&id).expect("a resident mesh's slot");
        slot.held = true;
        // Taking over a range: let the mesh the scene dropped go.
        if Arc::strong_count(&slot.mesh) == 1 && !Arc::ptr_eq(&slot.mesh, mesh) {
            slot.mesh = Arc::clone(mesh);
        }
        slot.frame = frame;
        (slot.first_index, slot.index_count)
    }

    /// The slot of a mesh with `mesh`'s content, or a new one. Only a mesh
    /// new to the painter comes here, so only a frame that records meshes
    /// pays for the probe, and for the full comparison only on a match.
    pub(in crate::scene_paint) fn share_or_place(
        &mut self,
        mesh: &Arc<nana_ui_scene::PathMesh>,
    ) -> u64 {
        let probe = mesh_probe(mesh);
        if let Some(ids) = self.probes.get(&probe)
            && let Some(&id) = ids
                .iter()
                .find(|id| same_content(&self.slots[*id].mesh, mesh))
        {
            return id;
        }
        let id = self.next_slot;
        self.next_slot += 1;
        let (_, vertex_count, index_count) = probe;
        let palette = vertex_color_palette(mesh);
        let color_count = palette.len() as u32;
        self.slots.insert(
            id,
            PathSlot {
                mesh: Arc::clone(mesh),
                probe,
                held: true,
                first_vertex: self.vertex_end,
                vertex_count,
                first_color: self.color_end,
                color_count,
                palette,
                first_index: self.index_end,
                index_count,
                frame: self.frame,
            },
        );
        self.probes.entry(probe).or_default().push(id);
        self.vertex_end += vertex_count;
        self.color_end += color_count;
        self.index_end += index_count;
        self.live_vertices += vertex_count;
        self.live_colors += color_count;
        self.live_indices += index_count;
        if !self.rewrite {
            self.unwritten.push(id);
        }
        id
    }

    /// Queue `instance`, sharing the last one when it is the same draw state:
    /// the meshes of one node then draw as one.
    pub(in crate::scene_paint) fn instance(&mut self, instance: GpuPathInstance) -> u32 {
        if self.stage.active {
            if let Some(last) = self.stage.instances.last()
                && last.same(&instance)
            {
                return self.stage.instances.len() as u32 - 1;
            }
            let idx = self.stage.instances.len() as u32;
            self.stage.instances.push(instance);
            return idx;
        }
        if self.instances.len() > self.bucket_inst_start
            && let Some(last) = self.instances.pending().last()
            && last.same(&instance)
        {
            return self.instances.len() as u32 - 1;
        }
        self.instances.push(instance)
    }

    pub(super) fn mark_bucket_boundary(&mut self) {
        self.bucket_inst_start = self.instances.len();
    }

    pub(super) fn begin_incremental_frame(&mut self) {
        self.sweep_slots(false);
    }

    pub(super) fn finish_cold_build(&mut self) {
        self.inst_arena.reset();
        self.grad_arena.reset();
        self.stop_arena.reset();
        self.space_arena.reset();
        self.static_grad_end = self.gradients.len() as u32;
    }

    pub(super) fn begin_stage(&mut self) {
        self.stage.active = true;
        self.stage.instances.clear();
        self.stage.gradients.clear();
        self.stage.gradient_intern.clear();
    }

    fn append_gradient(&mut self, gradient: PackedGradient) -> u32 {
        let stop_start = self.gradient_stops.len() as u32;
        let space_start = self.gradient_spaces.len() as u32;
        self.gradient_stops
            .pending_mut()
            .extend_from_slice(gradient.stop_words());
        let mut header = gradient.header;
        header.stop_start = stop_start;
        if let Some(space) = gradient.space {
            self.gradient_spaces.pending_mut().push(space);
            header.mask_space = space_start;
        }
        self.gradients.push(header)
    }

    pub(super) fn push_gradient(&mut self, gradient: PackedGradient) -> u32 {
        if self.stage.active {
            let idx = self.stage.gradients.len() as u32;
            self.stage.gradients.push(gradient);
            STAGE_GRAD_BIT | idx
        } else {
            self.append_gradient(gradient)
        }
    }

    pub(super) fn intern_resolved_gradient(
        &mut self,
        resolved: &Arc<nana_ui_runtime::ResolvedGradient>,
    ) -> u32 {
        let key = Arc::as_ptr(resolved) as usize;
        if self.stage.active {
            if let Some(&idx) = self.gradient_intern.get(&key)
                && idx < self.static_grad_end
            {
                return idx;
            }
            if let Some(&local_idx) = self.stage.gradient_intern.get(&key) {
                return STAGE_GRAD_BIT | local_idx;
            }
            let local_idx = self.stage.gradients.len() as u32;
            self.stage
                .gradients
                .push(PackedGradient::from_resolved(resolved));
            self.stage.gradient_intern.insert(key, local_idx);
            STAGE_GRAD_BIT | local_idx
        } else {
            if let Some(&index) = self.gradient_intern.get(&key) {
                return index;
            }
            let index = self.append_gradient(PackedGradient::from_resolved(resolved));
            self.gradient_intern.insert(key, index);
            index
        }
    }

    pub(super) fn commit_stage(
        &mut self,
        prev_inst: crate::scene_paint::retained_buffer::BufferSpan,
        prev_grad: crate::scene_paint::retained_buffer::BufferSpan,
        prev_spaces: crate::scene_paint::retained_buffer::BufferSpan,
        prev_stops: crate::scene_paint::retained_buffer::BufferSpan,
        clip_span: crate::scene_paint::retained_buffer::BufferSpan,
    ) -> (
        crate::scene_paint::retained_buffer::BufferSpan,
        crate::scene_paint::retained_buffer::BufferSpan,
        crate::scene_paint::retained_buffer::BufferSpan,
        crate::scene_paint::retained_buffer::BufferSpan,
    ) {
        self.stage.active = false;
        self.scratch_stops.clear();
        self.scratch_spaces.clear();
        for gradient in &self.stage.gradients {
            self.scratch_stops.extend_from_slice(gradient.stop_words());
            if let Some(space) = gradient.space {
                self.scratch_spaces.push(space);
            }
        }
        let space_span = self.space_arena.commit(
            self.gradient_spaces.pending_mut(),
            [[0.0; 4]; 2],
            prev_spaces,
            &self.scratch_spaces,
        );
        let stop_span = self.stop_arena.commit(
            self.gradient_stops.pending_mut(),
            0.0,
            prev_stops,
            &self.scratch_stops,
        );
        self.scratch_headers.clear();
        let mut stop_start = stop_span.start;
        let mut space_start = space_span.start;
        for gradient in &self.stage.gradients {
            let mut header = gradient.header;
            header.stop_start = stop_start;
            if gradient.space.is_some() {
                header.mask_space = space_start;
                space_start += 1;
            } else {
                header.mask_space = 0;
            }
            self.scratch_headers.push(header);
            stop_start += gradient.stop_words().len() as u32;
        }
        let grad_span = self.grad_arena.commit(
            self.gradients.pending_mut(),
            GpuGradient::zeroed(),
            prev_grad,
            &self.scratch_headers,
        );
        for inst in &mut self.stage.instances {
            if inst.clip_index != u32::MAX && (inst.clip_index & (1 << 31)) != 0 {
                inst.clip_index = clip_span.start + (inst.clip_index & !(1 << 31));
            }
            if inst.gradient != super::gradient::NO_GRADIENT
                && (inst.gradient & STAGE_GRAD_BIT) != 0
            {
                inst.gradient = grad_span.start + (inst.gradient & !STAGE_GRAD_BIT);
            }
            if inst.mask != super::gradient::NO_GRADIENT && (inst.mask & STAGE_GRAD_BIT) != 0 {
                inst.mask = grad_span.start + (inst.mask & !STAGE_GRAD_BIT);
            }
        }
        let inst_span = self.inst_arena.commit(
            self.instances.pending_mut(),
            GpuPathInstance::zeroed(),
            prev_inst,
            &self.stage.instances,
        );
        self.stage.instances.clear();
        self.stage.gradients.clear();
        self.stage.gradient_intern.clear();
        (inst_span, grad_span, space_span, stop_span)
    }

    pub(super) fn release_bucket(
        &mut self,
        inst: crate::scene_paint::retained_buffer::BufferSpan,
        grad: crate::scene_paint::retained_buffer::BufferSpan,
        spaces: crate::scene_paint::retained_buffer::BufferSpan,
        stops: crate::scene_paint::retained_buffer::BufferSpan,
    ) {
        self.inst_arena.release(inst);
        self.grad_arena.release(grad);
        self.space_arena.release(spaces);
        self.stop_arena.release(stops);
    }

    pub(super) fn needs_compact(&self) -> bool {
        let dead_vertices = self.vertex_end.saturating_sub(self.live_vertices);
        let dead_colors = self.color_end.saturating_sub(self.live_colors);
        let dead_indices = self.index_end.saturating_sub(self.live_indices);
        let arena_needs_compact = (self.live_vertices == 0 && self.vertex_end > 0)
            || dead_vertices > self.live_vertices.max(PATH_COMPACT_MIN_VERTICES)
            || dead_colors > self.live_colors.max(PATH_COMPACT_MIN_VERTICES)
            || dead_indices > self.live_indices.max(3 * PATH_COMPACT_MIN_VERTICES);
        self.inst_arena.needs_compact(self.instances.len())
            || self.grad_arena.needs_compact(self.gradients.len())
            || self.space_arena.needs_compact(self.gradient_spaces.len())
            || self.stop_arena.needs_compact(self.gradient_stops.len())
            || arena_needs_compact
    }

    pub(in crate::scene_paint) fn upload_incremental(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> (bool, bool) {
        let (gradients, spaces, stops, instances) = (
            self.gradients.len(),
            self.gradient_spaces.len(),
            self.gradient_stops.len(),
            self.instances.len(),
        );
        let mut rebind = self
            .gradients
            .resize(device, gpu_work, gradients, Resize::GrowOnly);
        rebind |= self
            .gradient_spaces
            .resize(device, gpu_work, spaces, Resize::GrowOnly);
        rebind |= self
            .gradient_stops
            .resize(device, gpu_work, stops, Resize::GrowOnly);
        let headers_dirty = self.gradients.pending() != self.gradients.uploaded();
        let spaces_dirty = self.gradient_spaces.pending() != self.gradient_spaces.uploaded();
        let stops_dirty = self.gradient_stops.pending() != self.gradient_stops.uploaded();
        if headers_dirty {
            self.gradients.upload(queue, gpu_work);
        }
        if spaces_dirty {
            self.gradient_spaces.upload(queue, gpu_work);
        }
        if stops_dirty {
            self.gradient_stops.upload(queue, gpu_work);
        }
        self.instances
            .resize(device, gpu_work, instances, Resize::GrowOnly);
        let insts_dirty = self.instances.pending() != self.instances.uploaded();
        if insts_dirty {
            self.instances.upload(queue, gpu_work);
        }
        let had_unwritten = !self.unwritten.is_empty() || self.rewrite;
        rebind |= self.upload_arena(device, queue, gpu_work);
        (
            rebind,
            headers_dirty || spaces_dirty || stops_dirty || insts_dirty || had_unwritten,
        )
    }

    /// Returns whether a buffer the bind group names (a gradient table or the
    /// path color table) was replaced.
    pub(in crate::scene_paint) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> bool {
        let (gradients, spaces, stops, instances) = (
            self.gradients.len(),
            self.gradient_spaces.len(),
            self.gradient_stops.len(),
            self.instances.len(),
        );
        let shrink_buffers = self.gradients.tick_shrink(
            self.instances.oversized()
                || self.gradient_stops.oversized()
                || self.gradient_spaces.oversized(),
        );
        let resize = Resize::shrink_oversized_if(shrink_buffers);
        let mut rebind = self.gradients.resize(device, gpu_work, gradients, resize);
        rebind |= self
            .gradient_spaces
            .resize(device, gpu_work, spaces, resize);
        rebind |= self.gradient_stops.resize(device, gpu_work, stops, resize);
        // Each table by its rows' own equality, as it always was: a zero
        // that changed sign is not sent.
        if self.gradients.pending() != self.gradients.uploaded() {
            self.gradients.upload(queue, gpu_work);
        }
        if self.gradient_spaces.pending() != self.gradient_spaces.uploaded() {
            self.gradient_spaces.upload(queue, gpu_work);
        }
        if self.gradient_stops.pending() != self.gradient_stops.uploaded() {
            self.gradient_stops.upload(queue, gpu_work);
        }
        rebind |= self.upload_arena(device, queue, gpu_work);
        self.instances.resize(device, gpu_work, instances, resize);
        if self.instances.pending() != self.instances.uploaded() {
            self.instances.upload(queue, gpu_work);
        }
        rebind
    }

    /// Write the meshes placed since the last upload, or every one when the
    /// arena moved, growing it first, or shrinking it once it sits below a
    /// quarter used for [`scene_paint::util::SHRINK_IDLE_FRAMES`].
    /// Returns whether the path color buffer was replaced, which invalidates
    /// the bind group that names it.
    fn upload_arena(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> bool {
        let (vertices, colors, indices) = (
            self.vertex_end as usize,
            self.color_end as usize,
            self.index_end as usize,
        );
        let shrink_arena = self.arena_shrink.tick_while(
            PATH_VERTEX_CAPACITY.oversized(self.vertex_capacity, vertices)
                || PATH_COLOR_CAPACITY.oversized(self.color_capacity, colors)
                || PATH_INDEX_CAPACITY.oversized(self.index_capacity, indices),
        );
        let resize = Resize::shrink_oversized_if(shrink_arena);
        if let Some(capacity) = PATH_VERTEX_CAPACITY.plan(self.vertex_capacity, vertices, resize) {
            self.vertex_capacity = capacity;
            PATH_VERTICES.replace(
                device,
                gpu_work,
                &mut self.vertices,
                capacity,
                Realloc::Recorded,
            );
            self.rewrite = true;
        }
        let mut colors_replaced = false;
        if let Some(capacity) = PATH_COLOR_CAPACITY.plan(self.color_capacity, colors, resize) {
            self.color_capacity = capacity;
            PATH_COLORS.replace(
                device,
                gpu_work,
                &mut self.colors,
                capacity,
                Realloc::Recorded,
            );
            self.rewrite = true;
            colors_replaced = true;
        }
        if let Some(capacity) = PATH_INDEX_CAPACITY.plan(self.index_capacity, indices, resize) {
            self.index_capacity = capacity;
            PATH_INDICES.replace(
                device,
                gpu_work,
                &mut self.indices,
                capacity,
                Realloc::Recorded,
            );
            self.rewrite = true;
        }
        let mut keys = std::mem::take(&mut self.unwritten);
        if self.rewrite {
            keys.clear();
            keys.extend(self.slots.keys().copied());
            keys.compact_sort_by_key(|key| self.slots[key].first_vertex);
            self.rewrite = false;
        }
        if keys.is_empty() {
            self.unwritten = keys;
            return colors_replaced;
        }
        // Meshes placed one after another are written as one run.
        let mut run: Option<(u32, u32, u32)> = None;
        for key in &keys {
            let Some(entry) = self.slots.get(key) else {
                continue;
            };
            // Kept only for a re-recorded mesh to take over, and none did:
            // not drawn, and dropped at the next frame.
            if !entry.held && entry.frame != self.frame {
                continue;
            }
            let (first_vertex, first_color, first_index) =
                (entry.first_vertex, entry.first_color, entry.first_index);
            match run {
                Some((vertex, color, index))
                    if vertex + self.scratch_vertices.len() as u32 == first_vertex
                        && color + self.scratch_colors.len() as u32 == first_color
                        && index + self.scratch_indices.len() as u32 == first_index => {}
                _ => {
                    if let Some((vertex, color, index)) = run {
                        Self::write_run(
                            &mut self.scratch_vertices,
                            &mut self.scratch_colors,
                            &mut self.scratch_indices,
                            &self.vertices,
                            &self.colors,
                            &self.indices,
                            queue,
                            vertex,
                            color,
                            index,
                            gpu_work,
                        );
                    }
                    run = Some((first_vertex, first_color, first_index));
                }
            }
            append_retained(
                entry,
                first_vertex,
                first_color,
                &mut self.scratch_vertices,
                &mut self.scratch_colors,
                &mut self.scratch_indices,
            );
        }
        if let Some((vertex, color, index)) = run {
            Self::write_run(
                &mut self.scratch_vertices,
                &mut self.scratch_colors,
                &mut self.scratch_indices,
                &self.vertices,
                &self.colors,
                &self.indices,
                queue,
                vertex,
                color,
                index,
                gpu_work,
            );
            if let Some(work) = gpu_work {
                work.record_batch_rebuild();
            }
        }
        keys.clear();
        self.unwritten = keys;
        colors_replaced
    }

    #[allow(clippy::too_many_arguments)]
    fn write_run(
        scratch_vertices: &mut Vec<GpuPathVertex>,
        scratch_colors: &mut Vec<[f32; 4]>,
        scratch_indices: &mut Vec<u32>,
        vertices: &wgpu::Buffer,
        colors: &wgpu::Buffer,
        indices: &wgpu::Buffer,
        queue: &wgpu::Queue,
        first_vertex: u32,
        first_color: u32,
        first_index: u32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let write = |buffer: &wgpu::Buffer, offset: u64, bytes: &[u8]| {
            if bytes.is_empty() {
                return;
            }
            if let Some(work) = gpu_work {
                work.write_buffer(queue, buffer, offset, bytes);
            } else {
                queue.write_buffer(buffer, offset, bytes);
            }
        };
        write(
            vertices,
            u64::from(first_vertex) * std::mem::size_of::<GpuPathVertex>() as u64,
            bytemuck::cast_slice(scratch_vertices),
        );
        write(
            colors,
            u64::from(first_color) * std::mem::size_of::<[f32; 4]>() as u64,
            bytemuck::cast_slice(scratch_colors),
        );
        write(
            indices,
            u64::from(first_index) * std::mem::size_of::<u32>() as u64,
            bytemuck::cast_slice(scratch_indices),
        );
        scratch_vertices.clear();
        scratch_colors.clear();
        scratch_indices.clear();
    }
}

/// `mesh` placed at `origin` and moved through `affine` on the CPU, its
/// fringe carried as [`screen_extrude`] does: what the GPU drew before path
/// vertices stayed node-local.
#[cfg(test)]
pub(super) fn cpu_transformed(
    mesh: &nana_ui_scene::PathMesh,
    origin: [f32; 2],
    [a, b, c, d, e, f]: [f32; 6],
) -> nana_ui_scene::PathMesh {
    let mut moved = mesh.clone();
    for vertex in &mut moved.vertices {
        let x = vertex.position[0] + origin[0];
        let y = vertex.position[1] + origin[1];
        vertex.position = [a * x + c * y + e, b * x + d * y + f];
        vertex.extrude = screen_extrude([a, b, c, d], vertex.extrude);
    }
    moved
}

/// The [`Probe`] of `mesh`: a few of its vertices and indices, evenly
/// spaced, so it costs the same for any size of mesh.
// Kept out of line so profiles can tell it from the draw it serves.
#[inline(never)]
fn mesh_probe(mesh: &nana_ui_scene::PathMesh) -> Probe {
    const SAMPLES: usize = 8;
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    fn fold(a: u64, b: u64) -> u64 {
        let product = u128::from(a) * u128::from(b);
        product as u64 ^ (product >> 64) as u64
    }
    fn bits([a, b]: [f32; 2]) -> u64 {
        u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32)
    }
    let bounds = mesh.bounds;
    let mut hash = fold(
        bits([bounds.x, bounds.y]) ^ K,
        bits([bounds.width, bounds.height]) ^ K.rotate_left(32),
    );
    if let Some(color) = mesh.paint_color {
        let [r, g, b, a] = pack_paint_color(color);
        hash = fold(hash ^ bits([r, g]), bits([b, a]) ^ K);
    }
    let vertices = &mesh.vertices;
    for sample in 0..SAMPLES.min(vertices.len()) {
        let vertex = &vertices[sample * vertices.len() / SAMPLES.min(vertices.len())];
        let [r, g, b, a] = vertex.color;
        hash = fold(hash ^ bits(vertex.position), bits(vertex.extrude) ^ K);
        hash = fold(hash ^ bits([r, g]), bits([b, a]) ^ K);
        hash = fold(
            hash ^ bits(vertex.paint_pos),
            u64::from(vertex.coverage.to_bits()) ^ K,
        );
    }
    let indices = &mesh.indices;
    for sample in 0..SAMPLES.min(indices.len()) {
        let index = indices[sample * indices.len() / SAMPLES.min(indices.len())];
        hash = fold(hash ^ u64::from(index), K);
    }
    (hash, vertices.len() as u32, indices.len() as u32)
}

/// Whether `a` and `b` put the same bytes in the arena. Bitwise, a chunk
/// of vertices at a time without a branch per field, so it runs at memory
/// speed: the derived float comparison is several times slower.
#[inline(never)]
fn same_content(a: &nana_ui_scene::PathMesh, b: &nana_ui_scene::PathMesh) -> bool {
    fn differ(p: &nana_ui_scene::PathVertex, q: &nana_ui_scene::PathVertex) -> u32 {
        let pair = |x: [f32; 2], y: [f32; 2]| {
            (x[0].to_bits() ^ y[0].to_bits()) | (x[1].to_bits() ^ y[1].to_bits())
        };
        pair(p.position, q.position)
            | pair(p.extrude, q.extrude)
            | pair(p.paint_pos, q.paint_pos)
            | (p.coverage.to_bits() ^ q.coverage.to_bits())
            | pair([p.color[0], p.color[1]], [q.color[0], q.color[1]])
            | pair([p.color[2], p.color[3]], [q.color[2], q.color[3]])
    }
    a.vertices.len() == b.vertices.len()
        && a.paint_color == b.paint_color
        && a.indices == b.indices
        && a.vertices
            .chunks(64)
            .zip(b.vertices.chunks(64))
            .all(|(x, y)| x.iter().zip(y).fold(0, |acc, (p, q)| acc | differ(p, q)) == 0)
}

/// A vertex's packed linear straight-alpha colour, or the mesh's explicit
/// authoring colour with only the vertex's alpha when it has one.
fn packed_vertex_color(paint: Option<[f32; 4]>, color: [f32; 4]) -> [f32; 4] {
    if let Some([r, g, b, _]) = paint {
        [r, g, b, color[3]]
    } else {
        pack_linear(color)
    }
}

/// `mesh`'s distinct vertex colours, one packed row each in first-use order.
fn vertex_color_palette(mesh: &nana_ui_scene::PathMesh) -> Vec<[f32; 4]> {
    let paint = mesh.paint_color.map(pack_paint_color);
    let mut index: HashMap<[u32; 4], u32> = HashMap::new();
    let mut palette: Vec<[f32; 4]> = Vec::new();
    let mut last = ([f32::NAN; 4], [0u32; 4]);
    for vertex in &mesh.vertices {
        // A mesh is mostly one colour: convert it to linear once, not
        // three `powf`s a vertex.
        if vertex.color == last.0 {
            continue;
        }
        let packed = packed_vertex_color(paint, vertex.color);
        last = (vertex.color, packed.map(f32::to_bits));
        index.entry(last.1).or_insert_with(|| {
            let row = palette.len() as u32;
            palette.push(packed);
            row
        });
    }
    palette
}

/// `slot`'s mesh as the arena holds it: vertices node-local, their colour
/// rows in the path color table at `first_color`, and indices into the
/// vertex arena at `first_vertex`.
fn append_retained(
    slot: &PathSlot,
    first_vertex: u32,
    first_color: u32,
    vertices: &mut Vec<GpuPathVertex>,
    colors: &mut Vec<[f32; 4]>,
    indices: &mut Vec<u32>,
) {
    let mesh = &slot.mesh;
    let paint = mesh.paint_color.map(pack_paint_color);
    let rows: HashMap<[u32; 4], u32> = slot
        .palette
        .iter()
        .enumerate()
        .map(|(row, color)| (color.map(f32::to_bits), row as u32))
        .collect();
    let mut last = ([f32::NAN; 4], 0u32);
    for vertex in &mesh.vertices {
        if vertex.color != last.0 {
            let packed = packed_vertex_color(paint, vertex.color).map(f32::to_bits);
            last = (vertex.color, rows[&packed]);
        }
        vertices.push(GpuPathVertex {
            position: vertex.position,
            extrude: vertex.extrude,
            paint_pos: vertex.paint_pos,
            coverage: vertex.coverage,
            color_index: first_color + last.1,
        });
    }
    colors.extend_from_slice(&slot.palette);
    indices.extend(mesh.indices.iter().map(|index| first_vertex + index));
}

/// A mesh vertex's AA extrude, built in node space to push its edges one
/// pixel out, carried through the linear part `[a, b, c, d]` of the draw
/// transform so the edges still move one pixel on screen.
///
/// The extrude is a miter: along the bisector of the two edge normals, as
/// long as `1 / cos` of half the angle between them (a straight edge's is
/// its unit normal). That gives both normals back. Each maps by the inverse
/// transpose — not the matrix itself: under `scaleX(0.01)` a vertical edge's
/// normal stays one pixel long rather than shrinking to a hundredth — and
/// the miter is rebuilt on screen from the two. A degenerate transform has
/// no screen normal and gets no fringe.
///
/// The reference for `path_screen_extrude` in `path.wgsl`, which does this
/// per vertex on the GPU so a mesh's vertices stay node-local.
#[cfg(test)]
pub(super) fn screen_extrude([a, b, c, d]: [f32; 4], extrude: [f32; 2]) -> [f32; 2] {
    const MITER_LIMIT: f32 = 4.0;
    let det = a * d - b * c;
    let length = (extrude[0] * extrude[0] + extrude[1] * extrude[1]).sqrt();
    if !det.is_finite() || det.abs() < 1e-12 || length.is_nan() || length <= 1e-12 {
        return [0.0, 0.0];
    }
    if a == d && b == -c {
        // A rotation and uniform scale, as nearly every node is under: the
        // miter just turns with it.
        let k = (a * a + b * b).sqrt();
        return [
            (a * extrude[0] + c * extrude[1]) / k,
            (b * extrude[0] + d * extrude[1]) / k,
        ];
    }
    let bisector = [extrude[0] / length, extrude[1] / length];
    let cos = (1.0 / length).min(1.0);
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let normal = |sin: f32| {
        let n = [
            bisector[0] * cos - bisector[1] * sin,
            bisector[0] * sin + bisector[1] * cos,
        ];
        let mapped = [(d * n[0] - b * n[1]) / det, (-c * n[0] + a * n[1]) / det];
        let len = (mapped[0] * mapped[0] + mapped[1] * mapped[1]).sqrt();
        if len.is_nan() || len <= 1e-12 {
            None
        } else {
            Some([mapped[0] / len, mapped[1] / len])
        }
    };
    let (Some(n1), Some(n2)) = (normal(sin), normal(-sin)) else {
        return [0.0, 0.0];
    };
    let denominator = 1.0 + n1[0] * n2[0] + n1[1] * n2[1];
    let miter = if denominator > 1e-3 {
        [(n1[0] + n2[0]) / denominator, (n1[1] + n2[1]) / denominator]
    } else {
        n1
    };
    let reach = (miter[0] * miter[0] + miter[1] * miter[1]).sqrt();
    if reach > MITER_LIMIT {
        [
            miter[0] * MITER_LIMIT / reach,
            miter[1] * MITER_LIMIT / reach,
        ]
    } else {
        miter
    }
}
