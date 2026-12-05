use std::{
    collections::HashMap,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use nana_gpu::{
    __framework, DeviceGeneration, GpuContext, GpuError, GpuTexture, GpuTextureFormat,
    GpuTextureRegion, GpuTextureUsages,
};
use wgpu;

use crate::geometry::PhysicalRect;
use crate::painted_demand::SharedPaintedDemand;
use nana_ui_core::DamageHistory;
use nana_ui_runtime::TextureSlotName;

#[doc(hidden)]
pub use crate::scene_paint::host_texture::GpuTexturePipeline;

static NEXT_HOST_TEXTURE_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

/// A stable handle to a host-owned, filterable 2D [`GpuTexture`].
///
/// The handle remains valid while the host updates the content in place or
/// replaces the underlying texture. `generation` changes only when the
/// texture is replaced, while `version` changes for every content
/// invalidation.
///
/// Registering a handle under a [`HostTextureRegistry`] slot is all a host
/// does to show it: every view of that slot samples whatever the slot holds
/// at paint time, so a re-registration (new pixels, a rebuilt device) needs no
/// view update.
#[derive(Debug, Clone)]
pub struct HostTexture {
    state: Arc<HostTextureState>,
}

#[derive(Debug)]
struct HostTextureState {
    instance_identity: u64,
    version: AtomicU64,
    texture: VersionedResource<HostTextureResource>,
}

pub(crate) type HostTextureLifetime = Arc<dyn std::fmt::Debug + Send + Sync>;

#[derive(Debug, Clone)]
struct HostTextureResource {
    texture: GpuTexture,
    lifetime: Option<HostTextureLifetime>,
    provenance: Option<crate::output::OutputProvenance>,
}

#[derive(Debug)]
pub(crate) struct HostTextureSnapshot {
    pub(crate) id: u64,
    pub(crate) generation: u64,
    pub(crate) instance_identity: u64,
    pub(crate) view: wgpu::TextureView,
    pub(crate) gpu_texture: nana_gpu::__framework::GpuTextureWeak,
    pub(crate) lifetime: Option<HostTextureLifetime>,
}

#[derive(Debug)]
struct VersionedResource<T> {
    state: RwLock<VersionedResourceState<T>>,
}

#[derive(Debug)]
struct VersionedResourceState<T> {
    generation: u64,
    resource: T,
}

impl<T> VersionedResource<T> {
    fn new(generation: u64, resource: T) -> Self {
        Self {
            state: RwLock::new(VersionedResourceState {
                generation,
                resource,
            }),
        }
    }

    fn generation(&self) -> u64 {
        self.state
            .read()
            .expect("versioned resource lock")
            .generation
    }

    fn replace(&self, resource: T) -> u64 {
        self.replace_with(|_| resource)
    }

    fn replace_with(&self, resource: impl FnOnce(u64) -> T) -> u64 {
        let mut state = self.state.write().expect("versioned resource lock");
        let generation = state.generation.saturating_add(1);
        state.resource = resource(generation);
        state.generation = generation;
        generation
    }
}

impl<T: Clone> VersionedResource<T> {
    fn snapshot(&self) -> (u64, T) {
        let state = self.state.read().expect("versioned resource lock");
        (state.generation, state.resource.clone())
    }
}

impl HostTexture {
    /// Sample `texture`. It must have been created with
    /// [`GpuTextureUsages::SAMPLED`](nana_gpu::GpuTextureUsages::SAMPLED).
    pub fn new(texture: &GpuTexture) -> Self {
        Self {
            state: Arc::new(HostTextureState {
                instance_identity: next_host_texture_instance_id(),
                version: AtomicU64::new(0),
                texture: VersionedResource::new(
                    0,
                    HostTextureResource {
                        texture: texture.clone(),
                        lifetime: None,
                        provenance: None,
                    },
                ),
            }),
        }
    }

    /// Process-unique identity of this handle, allocated on creation. Clones
    /// share it; a new handle for the same slot gets a new one. It is the
    /// painter's cache key, not the registry slot name that views sample.
    pub fn id(&self) -> u64 {
        self.state.instance_identity
    }

    /// Same as [`Self::id`].
    pub fn instance_identity(&self) -> u64 {
        self.state.instance_identity
    }

    pub fn generation(&self) -> u64 {
        self.state.texture.generation()
    }

    /// The device the current texture lives on. A painter on another device
    /// refuses the frame instead of sampling it.
    pub fn device_generation(&self) -> DeviceGeneration {
        self.state
            .texture
            .state
            .read()
            .expect("versioned resource lock")
            .resource
            .texture
            .generation()
    }

    pub(crate) fn format(&self) -> nana_gpu::GpuTextureFormat {
        self.state
            .texture
            .state
            .read()
            .expect("versioned resource lock")
            .resource
            .texture
            .format()
    }

    /// Returns the monotonically increasing content version.
    pub fn version(&self) -> u64 {
        self.state.version.load(Ordering::Acquire)
    }

    /// Marks the current view as containing new host-rendered content.
    pub fn invalidate(&self) -> u64 {
        self.state.version.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Replaces the sampled texture and invalidates the content in one
    /// operation.
    ///
    /// The stable handle is intentionally retained so the Scene painter
    /// observes the replacement without rebuilding layout.
    pub fn replace_texture(&self, texture: &GpuTexture) -> u64 {
        self.state.texture.replace(HostTextureResource {
            texture: texture.clone(),
            lifetime: None,
            provenance: None,
        });
        self.invalidate()
    }

    /// Atomically replace both a producer resource and the lease that prevents
    /// its storage being recycled. Registry clones retain this same ownership.
    pub(crate) fn replace_retained_texture(
        &self,
        texture: &GpuTexture,
        lifetime: HostTextureLifetime,
        provenance: crate::output::OutputProvenance,
    ) -> u64 {
        self.state.texture.replace(HostTextureResource {
            texture: texture.clone(),
            lifetime: Some(lifetime),
            provenance: Some(provenance),
        });
        self.invalidate()
    }

    pub(crate) fn new_retained(
        texture: &GpuTexture,
        lifetime: HostTextureLifetime,
        provenance: crate::output::OutputProvenance,
    ) -> Self {
        let handle = Self::new(texture);
        {
            let mut state = handle
                .state
                .texture
                .state
                .write()
                .expect("versioned resource lock");
            state.resource.lifetime = Some(lifetime);
            state.resource.provenance = Some(provenance);
        }
        handle
    }

    fn frozen_output_resource(&self) -> (Self, Option<crate::output::OutputProvenance>) {
        let (generation, resource) = self.state.texture.snapshot();
        let provenance = resource.provenance.clone();
        (
            Self {
                state: Arc::new(HostTextureState {
                    instance_identity: self.state.instance_identity,
                    version: AtomicU64::new(self.version()),
                    texture: VersionedResource::new(generation, resource),
                }),
            },
            provenance,
        )
    }

    pub(crate) fn snapshot(&self) -> HostTextureSnapshot {
        let (generation, texture) = self.state.texture.snapshot();
        HostTextureSnapshot {
            id: self.id(),
            generation,
            instance_identity: self.state.instance_identity,
            view: __framework::texture_view(&texture.texture).clone(),
            gpu_texture: __framework::texture_weak(&texture.texture),
            lifetime: texture.lifetime,
        }
    }

    fn same_handle(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    pub(crate) fn gpu_texture(&self) -> GpuTexture {
        self.state
            .texture
            .state
            .read()
            .expect("versioned resource lock")
            .resource
            .texture
            .clone()
    }

    pub(crate) fn has_retained_lifetime(&self) -> bool {
        let state = self
            .state
            .texture
            .state
            .read()
            .expect("versioned resource lock");
        state.resource.lifetime.is_some() || state.resource.provenance.is_some()
    }
}

/// Pixel colour and alpha encoding of CPU-decoded RGBA8 bytes uploaded to a
/// [`HostTexture`] slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum HostTextureRgba8Format {
    /// sRGB-encoded RGB with straight (unpremultiplied) alpha — the standard
    /// output of PNG / JPEG / WebP decoders.
    ///
    /// When every pixel is opaque (`alpha == 255`), the bytes upload directly
    /// to `RGBA8_UNORM_SRGB` with [`HostTextureAlphaMode::Opaque`]. When any
    /// pixel has `alpha < 255`, RGB is linearized and premultiplied by alpha
    /// into `RGBA8_UNORM` with [`HostTextureAlphaMode::Premultiplied`] so
    /// translucent edges never bleed unpremultiplied RGB.
    #[default]
    SrgbStraight,
    /// sRGB-encoded RGB whose alpha channel is ignored (treated as opaque).
    /// Uploads directly to `RGBA8_UNORM_SRGB` with [`HostTextureAlphaMode::Opaque`].
    SrgbOpaque,
    /// Linear-light RGB already premultiplied by alpha.
    /// Uploads directly to `RGBA8_UNORM` with [`HostTextureAlphaMode::Premultiplied`].
    LinearPremultiplied,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HostTextureAlphaMode {
    #[default]
    Premultiplied,
    Opaque,
}

impl HostTextureAlphaMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Premultiplied => "premultiplied",
            Self::Opaque => "opaque",
        }
    }
}

/// Slot metadata plus the host-owned WGPU view used by `<nana-gpu>`.
#[derive(Debug, Clone)]
pub struct HostTextureBinding {
    pub slot: TextureSlotName,
    pub texture: HostTexture,
    pub width: u32,
    pub height: u32,
    pub alpha_mode: HostTextureAlphaMode,
}

impl HostTextureBinding {
    pub fn aspect_ratio(&self) -> f32 {
        if self.width == 0 || self.height == 0 {
            1.0
        } else {
            self.width as f32 / self.height as f32
        }
    }
}

#[derive(Debug, Default)]
struct RegistryBindings {
    active: HashMap<TextureSlotName, RegisteredHostTextureBinding>,
    /// Monotonic revision floors for previously unbound slots so remove ->
    /// register never resets a slot's `DamageHistory` revision back to 1.
    retired_revs: HashMap<TextureSlotName, u64>,
}

/// Shared slot registry. It stores texture views only; Device/Queue ownership
/// remains with the hosted renderer.
#[derive(Debug, Clone, Default)]
pub struct HostTextureRegistry {
    bindings: Arc<RwLock<RegistryBindings>>,
    /// 每个 slot 当前的绘制需求(见 [`crate::painted_demand`])。与
    /// `bindings` 分开放:画家每次全新 prepare 写这里,而 `bindings` 在同一段
    /// 时间里正被读,合用一把锁会互相挡。
    painted: SharedPaintedDemand,
    revision: Arc<AtomicU64>,
    observers: Arc<TextureObservers>,
    painted_observers: Arc<TextureObservers>,
}

#[derive(Debug, Clone)]
struct RegisteredHostTextureBinding {
    binding: HostTextureBinding,
    generation: u64,
    version: u64,
    damage: DamageHistory<PhysicalRect>,
}

impl RegisteredHostTextureBinding {
    fn new(
        binding: HostTextureBinding,
        previous: Option<&Self>,
        retired_rev: u64,
        damage: Option<PhysicalRect>,
    ) -> Self {
        let generation = binding.texture.generation();
        let version = binding.texture.version();
        let damage_history = match previous {
            Some(prev) => {
                let same_geometry = prev.binding.width == binding.width
                    && prev.binding.height == binding.height
                    && prev.binding.alpha_mode == binding.alpha_mode;
                let mut history = prev.damage.clone();
                if same_geometry {
                    history.record(damage);
                } else {
                    history.invalidate_full();
                }
                history
            }
            None => DamageHistory::with_initial_invalidation(retired_rev),
        };
        Self {
            binding,
            generation,
            version,
            damage: damage_history,
        }
    }

    fn note_invalidate(&mut self) {
        self.damage.invalidate_full();
    }

    fn matches(&self, binding: &HostTextureBinding) -> bool {
        self.binding.texture.same_handle(&binding.texture)
            && self.generation == binding.texture.generation()
            && self.version == binding.texture.version()
            && self.binding.width == binding.width
            && self.binding.height == binding.height
            && self.binding.alpha_mode == binding.alpha_mode
    }
}

type TextureObserver = Arc<dyn Fn(&str) + Send + Sync>;
#[derive(Default)]
struct TextureObservers {
    next: AtomicU64,
    callbacks: RwLock<HashMap<u64, TextureObserver>>,
}
impl std::fmt::Debug for TextureObservers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextureObservers").finish_non_exhaustive()
    }
}

fn subscribe_to(
    observers: &Arc<TextureObservers>,
    callback: impl Fn(&str) + Send + Sync + 'static,
) -> TextureSubscription {
    let id = observers.next.fetch_add(1, Ordering::Relaxed);
    observers
        .callbacks
        .write()
        .expect("texture observers")
        .insert(id, Arc::new(callback));
    TextureSubscription {
        observers: Arc::clone(observers),
        id,
    }
}

/// Call every observer once per slot. The callbacks are snapshotted first so a
/// callback may subscribe or unsubscribe without deadlocking.
fn notify_to(observers: &TextureObservers, slots: &[impl AsRef<str>]) {
    if slots.is_empty() {
        return;
    }
    let callbacks = observers
        .callbacks
        .read()
        .expect("texture observers")
        .values()
        .cloned()
        .collect::<Vec<_>>();
    for slot in slots {
        for callback in &callbacks {
            callback(slot.as_ref());
        }
    }
}

/// Dropping a subscription disconnects its host notification.
pub struct TextureSubscription {
    observers: Arc<TextureObservers>,
    id: u64,
}
impl TextureSubscription {
    /// Whether this subscription listens to `registry` (clones share observers).
    #[cfg(feature = "hosted")]
    pub(crate) fn observes(&self, registry: &HostTextureRegistry) -> bool {
        Arc::ptr_eq(&self.observers, &registry.observers)
    }
}
impl Drop for TextureSubscription {
    fn drop(&mut self) {
        if let Ok(mut callbacks) = self.observers.callbacks.write() {
            callbacks.remove(&self.id);
        }
    }
}

/// Stable named texture slot. Clones address the same current registration.
#[derive(Debug, Clone)]
pub struct TextureSlot {
    registry: HostTextureRegistry,
    name: TextureSlotName,
}
impl TextureSlot {
    pub fn name(&self) -> &TextureSlotName {
        &self.name
    }
    pub fn invalidate(&self) -> Option<u64> {
        self.registry.invalidate(&self.name)
    }
    pub fn replace(
        &self,
        texture: HostTexture,
        width: u32,
        height: u32,
        alpha: HostTextureAlphaMode,
    ) -> HostTextureBinding {
        self.registry
            .register(self.name.clone(), texture, width, height, alpha)
    }
    pub fn replace_with_damage(
        &self,
        texture: HostTexture,
        width: u32,
        height: u32,
        alpha: HostTextureAlphaMode,
        damage: Option<PhysicalRect>,
    ) -> HostTextureBinding {
        self.registry
            .register_with_damage(self.name.clone(), texture, width, height, alpha, damage)
    }
    pub fn remove(&self) -> Option<HostTextureBinding> {
        self.registry.remove(&self.name)
    }

    /// Upload or update a tightly-packed CPU-decoded RGBA8 image in this slot.
    pub fn upload_rgba8(
        &self,
        gpu: &GpuContext,
        width: u32,
        height: u32,
        format: HostTextureRgba8Format,
        bytes: &[u8],
    ) -> Result<HostTextureBinding, GpuError> {
        self.registry
            .upload_rgba8(gpu, self.name.clone(), width, height, format, bytes)
    }

    /// Upload or update a CPU-decoded RGBA8 image with an explicit row stride in
    /// bytes in this slot.
    pub fn upload_rgba8_with_stride(
        &self,
        gpu: &GpuContext,
        width: u32,
        height: u32,
        bytes_per_row: u32,
        format: HostTextureRgba8Format,
        bytes: &[u8],
    ) -> Result<HostTextureBinding, GpuError> {
        self.registry.upload_rgba8_with_stride(
            gpu,
            self.name.clone(),
            width,
            height,
            bytes_per_row,
            format,
            bytes,
        )
    }
}

impl HostTextureRegistry {
    /// 这个 slot 当前的绘制需求:所有绘制目标最近一次全新绘制里,画到它的
    /// 各个节点的设备像素尺寸逐边取最大。没有任何节点画到它时为 `None`。
    ///
    /// 它是**画完之后**的事实:`fitted` 之后的目标矩形、节点自己的变换、
    /// 以及当时的缩放因子都已经算进去了。消费方要按真实像素准备内容
    /// (放大、超分、重新解码)时读它,比自己从布局盒加 `ContentFit` 反推
    /// 准确——反推拿到的是**上一帧的布局**,窗口改尺寸时会差一帧,而且不
    /// 包含节点的变换。
    ///
    /// 同一个 slot 被多个节点共享时,纹理只有一份,按最大的消费者准备,
    /// 较小的消费者靠 mip 与过滤缩小;结果与绘制顺序无关。复用上一帧的
    /// 绘制不改这里。尺寸为 0 的一边表示节点在树上但没有可见面积。
    pub fn painted_extent(&self, slot: impl AsRef<str>) -> Option<[u32; 2]> {
        self.painted.read().ok()?.extent(slot.as_ref())
    }

    /// 绘制需求的修订号。任何 slot 的 [`Self::painted_extent`] 变化时递增。
    pub fn painted_revision(&self) -> u64 {
        self.painted
            .read()
            .map(|demand| demand.revision())
            .unwrap_or(0)
    }

    /// 修订号 `revision` 之后绘制需求变过的 slot 追加进 `out`,返回当前修订号。
    /// 消费方只需处理这些 slot,不必每帧扫全部。
    pub fn painted_changes_since(&self, revision: u64, out: &mut Vec<Arc<str>>) -> u64 {
        let Ok(demand) = self.painted.read() else {
            return revision;
        };
        if demand.revision() > revision {
            demand.changes_since(revision, out);
        }
        demand.revision()
    }

    /// 绘制需求变化时回调(每个变化的 slot 一次,在画家线程上)。需求变化
    /// 本身不重绘窗口:按新尺寸准备好内容并重新登记纹理的,是消费方。
    pub fn subscribe_painted(
        &self,
        callback: impl Fn(&str) + Send + Sync + 'static,
    ) -> TextureSubscription {
        subscribe_to(&self.painted_observers, callback)
    }

    pub(crate) fn commit_painted(&self, channel: u64, pass: &mut crate::painted_demand::Extents) {
        // Steady-state frames re-commit the same pass; settle those under the
        // read lock so they never contend with readers.
        if self
            .painted
            .read()
            .is_ok_and(|demand| demand.unchanged(channel, pass))
        {
            pass.clear();
            return;
        }
        let changed = match self.painted.write() {
            Ok(mut demand) => demand.commit(channel, pass),
            Err(_) => return,
        };
        notify_to(&self.painted_observers, &changed);
    }

    pub(crate) fn retire_painted_channel(&self, channel: u64) {
        let changed = match self.painted.write() {
            Ok(mut demand) => demand.retire(channel),
            Err(_) => return,
        };
        notify_to(&self.painted_observers, &changed);
    }

    pub(crate) fn same_registry(&self, other: &HostTextureRegistry) -> bool {
        Arc::ptr_eq(&self.painted, &other.painted)
    }

    pub fn slot(&self, name: impl Into<TextureSlotName>) -> TextureSlot {
        TextureSlot {
            registry: self.clone(),
            name: name.into(),
        }
    }

    pub fn subscribe(
        &self,
        callback: impl Fn(&str) + Send + Sync + 'static,
    ) -> TextureSubscription {
        subscribe_to(&self.observers, callback)
    }

    fn notify(&self, slot: &str) {
        notify_to(&self.observers, &[slot]);
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &self,
        slot: impl Into<TextureSlotName>,
        texture: HostTexture,
        width: u32,
        height: u32,
        alpha_mode: HostTextureAlphaMode,
    ) -> HostTextureBinding {
        self.register_with_damage(slot, texture, width, height, alpha_mode, None)
    }

    /// Replace a slot binding and record an optional source-texel dirty
    /// rectangle relative to the immediately preceding binding on the same slot.
    pub fn register_with_damage(
        &self,
        slot: impl Into<TextureSlotName>,
        texture: HostTexture,
        width: u32,
        height: u32,
        alpha_mode: HostTextureAlphaMode,
        damage: Option<PhysicalRect>,
    ) -> HostTextureBinding {
        let slot = slot.into();
        let binding = HostTextureBinding {
            slot: slot.clone(),
            texture,
            width: width.max(1),
            height: height.max(1),
            alpha_mode,
        };
        let mut bindings = self.bindings.write().expect("host texture registry");
        if let Some(current) = bindings.active.get(&slot)
            && current.matches(&binding)
        {
            return current.binding.clone();
        }
        let retired_rev = bindings.retired_revs.get(&slot).copied().unwrap_or(0);
        let next = RegisteredHostTextureBinding::new(
            binding.clone(),
            bindings.active.get(&slot),
            retired_rev,
            damage,
        );
        bindings.active.insert(slot, next);
        self.revision.fetch_add(1, Ordering::AcqRel);
        drop(bindings);
        self.notify(binding.slot.as_str());
        binding
    }

    /// Returns `(current_damage_rev, union_damage)` for `slot` covering all
    /// updates strictly after `after_rev` (`None` inside the pair means full
    /// slot damage; `Some(empty)` when `after_rev == current_damage_rev`).
    pub fn slot_damage_since(
        &self,
        slot: impl AsRef<str>,
        after_rev: u64,
    ) -> Option<(u64, Option<PhysicalRect>)> {
        let bindings = self.bindings.read().ok()?;
        let entry = bindings.active.get(slot.as_ref())?;
        let current = entry.damage.rev();
        let union = entry.damage.union_since(
            after_rev,
            PhysicalRect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            crate::gpu_view::union_physical,
        );
        Some((current, union))
    }

    /// Snapshot every currently-registered slot's damage revision into `out`.
    pub(crate) fn snapshot_damage_revisions(
        &self,
        out: &mut std::collections::HashMap<TextureSlotName, u64>,
    ) {
        out.clear();
        let Ok(bindings) = self.bindings.read() else {
            return;
        };
        for (slot, entry) in bindings.active.iter() {
            out.insert(slot.clone(), entry.damage.rev());
        }
    }

    pub fn get(&self, slot: impl AsRef<str>) -> Option<HostTextureBinding> {
        let slot = slot.as_ref();
        self.bindings
            .read()
            .ok()
            .and_then(|bindings| bindings.active.get(slot).map(|entry| entry.binding.clone()))
    }

    /// Refresh a retained attachment only while this exact handle still owns
    /// its slot. Replacing an owner and refreshing its version are serialized
    /// by the same lock; a withdrawn/replaced attachment cannot be revived.
    pub(crate) fn register_if_instance(
        &self,
        slot: &str,
        texture: HostTexture,
        width: u32,
        height: u32,
        alpha_mode: HostTextureAlphaMode,
    ) -> bool {
        let mut bindings = self.bindings.write().expect("host texture registry");
        let Some(current) = bindings.active.get(slot) else {
            return false;
        };
        if current.binding.texture.instance_identity() != texture.instance_identity() {
            return false;
        }
        let binding = HostTextureBinding {
            slot: TextureSlotName::from(slot),
            texture,
            width: width.max(1),
            height: height.max(1),
            alpha_mode,
        };
        if current.matches(&binding) {
            return true;
        }
        let next = RegisteredHostTextureBinding::new(binding.clone(), Some(current), 0, None);
        bindings.active.insert(binding.slot.clone(), next);
        self.revision.fetch_add(1, Ordering::AcqRel);
        drop(bindings);
        self.notify(slot);
        true
    }

    /// Freeze only resources referenced by this output's Scene. The painter
    /// uses these exact views/leases, so a concurrent producer replacement
    /// cannot change the ancestry after validation. Painted demand and its
    /// observers remain attached to the original registry.
    pub(crate) fn snapshot_output_bindings<'a>(
        &self,
        slots: impl Iterator<Item = &'a str>,
    ) -> (Self, Vec<crate::output::OutputProvenance>) {
        let bindings = self.bindings.read().expect("host texture registry");
        let mut frozen = HashMap::new();
        let mut provenance = Vec::new();
        for slot in slots {
            if frozen.contains_key(slot) {
                continue;
            }
            let Some(entry) = bindings.active.get(slot) else {
                continue;
            };
            let mut entry = entry.clone();
            let (texture, dependency) = entry.binding.texture.frozen_output_resource();
            entry.binding.texture = texture;
            entry.generation = entry.binding.texture.generation();
            entry.version = entry.binding.texture.version();
            if let Some(dependency) = dependency {
                provenance.push(dependency);
            }
            frozen.insert(TextureSlotName::from(slot), entry);
        }
        (
            Self {
                bindings: Arc::new(RwLock::new(RegistryBindings {
                    active: frozen,
                    retired_revs: HashMap::new(),
                })),
                painted: Arc::clone(&self.painted),
                revision: Arc::new(AtomicU64::new(self.revision.load(Ordering::Acquire))),
                observers: Arc::clone(&self.observers),
                painted_observers: Arc::clone(&self.painted_observers),
            },
            provenance,
        )
    }

    pub fn remove(&self, slot: impl AsRef<str>) -> Option<HostTextureBinding> {
        let slot = slot.as_ref();
        // 连同绘制需求一起丢掉:slot 被重新登记时,在它第一次被画之前读到
        // 旧尺寸比读到 `None` 更难排查。
        if let Ok(mut painted) = self.painted.write() {
            painted.remove(slot);
        }
        let removed = {
            let mut bindings = self.bindings.write().ok()?;
            let entry = bindings.active.remove(slot)?;
            bindings
                .retired_revs
                .insert(TextureSlotName::from(slot), entry.damage.rev());
            entry.binding
        };
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.notify(slot);
        Some(removed)
    }

    /// Revoke an attachment only while this exact shared handle owns its slot.
    /// Identity checking and removal share one write lock, so a concurrent
    /// replacement cannot be mistaken for the attachment being detached.
    pub(crate) fn remove_if_instance(
        &self,
        slot: &str,
        instance: u64,
    ) -> Option<HostTextureBinding> {
        let removed = {
            let mut bindings = self.bindings.write().ok()?;
            if bindings
                .active
                .get(slot)?
                .binding
                .texture
                .instance_identity()
                != instance
            {
                return None;
            }
            let entry = bindings.active.remove(slot)?;
            bindings
                .retired_revs
                .insert(TextureSlotName::from(slot), entry.damage.rev());
            // Prevent a new owner registering between removal and clearing
            // its predecessor's painted demand. No callbacks run under locks.
            if let Ok(mut painted) = self.painted.write() {
                painted.remove(slot);
            }
            self.revision.fetch_add(1, Ordering::AcqRel);
            entry.binding
        };
        self.notify(slot);
        Some(removed)
    }

    /// Marks a slot's content as changed while retaining its texture view.
    /// Consumers can compare [`Self::revision`] to schedule the next frame.
    pub fn invalidate(&self, slot: impl AsRef<str>) -> Option<u64> {
        let slot = slot.as_ref();
        let mut bindings = self.bindings.write().ok()?;
        let binding = bindings.active.get_mut(slot)?;
        let version = binding.binding.texture.invalidate();
        binding.generation = binding.binding.texture.generation();
        binding.version = version;
        binding.note_invalidate();
        self.revision.fetch_add(1, Ordering::AcqRel);
        drop(bindings);
        self.notify(slot);
        Some(version)
    }

    /// Device-loss boundary: every prior texture handle becomes unresolved.
    pub fn invalidate_all(&self) -> usize {
        let Ok(mut bindings) = self.bindings.write() else {
            return 0;
        };
        let count = bindings.active.len();
        let drained: Vec<_> = bindings.active.drain().collect();
        for (slot, entry) in drained {
            bindings.retired_revs.insert(slot, entry.damage.rev());
        }
        drop(bindings);
        if let Ok(mut painted) = self.painted.write() {
            painted.clear();
        }
        if count > 0 {
            self.revision.fetch_add(1, Ordering::AcqRel);
            self.notify("");
        }
        count
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Identity of only the bindings this presentation can sample. Include
    /// missing slots so adding a previously unresolved texture invalidates it;
    /// unrelated producers sharing this registry must leave static output idle.
    pub(crate) fn output_revision<'a>(&self, slots: impl Iterator<Item = &'a str>) -> u64 {
        use std::hash::{Hash, Hasher};
        let bindings = self.bindings.read().expect("host texture registry");
        let mut revision = std::collections::hash_map::DefaultHasher::new();
        for slot in slots {
            slot.hash(&mut revision);
            let binding = bindings.active.get(slot).map(|entry| &entry.binding);
            binding.is_some().hash(&mut revision);
            if let Some(binding) = binding {
                binding.texture.instance_identity().hash(&mut revision);
                binding.texture.generation().hash(&mut revision);
                binding.texture.version().hash(&mut revision);
                binding.width.hash(&mut revision);
                binding.height.hash(&mut revision);
                binding.alpha_mode.as_str().hash(&mut revision);
            }
        }
        revision.finish()
    }

    pub fn len(&self) -> usize {
        self.bindings
            .read()
            .map(|bindings| bindings.active.len())
            .unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Upload or update a tightly-packed CPU-decoded RGBA8 image (`width * height * 4`
    /// bytes) under `slot`.
    ///
    /// Safe to call from background decode threads as well as the UI thread;
    /// observers are notified on registration or in-place update so windows
    /// sampling `slot` redraw automatically.
    pub fn upload_rgba8(
        &self,
        gpu: &GpuContext,
        slot: impl Into<TextureSlotName>,
        width: u32,
        height: u32,
        format: HostTextureRgba8Format,
        bytes: &[u8],
    ) -> Result<HostTextureBinding, GpuError> {
        let max = gpu.capabilities().max_texture_dimension_2d();
        if width == 0 || height == 0 || width > max || height > max {
            return Err(GpuError::InvalidExtent { width, height, max });
        }
        let bytes_per_row =
            width
                .checked_mul(4)
                .ok_or(GpuError::InvalidExtent { width, height, max })?;
        self.upload_rgba8_with_stride(gpu, slot, width, height, bytes_per_row, format, bytes)
    }

    /// Upload or update a CPU-decoded RGBA8 image with an explicit row stride in
    /// bytes under `slot`.
    ///
    /// When `slot` already holds a non-retained [`HostTexture`] on `gpu`'s
    /// device with matching dimensions, pixel format, and usages, pixels are
    /// written into the existing texture in place and the slot is invalidated.
    /// Otherwise a new texture is allocated on `gpu` and registered under `slot`.
    #[allow(clippy::too_many_arguments)]
    pub fn upload_rgba8_with_stride(
        &self,
        gpu: &GpuContext,
        slot: impl Into<TextureSlotName>,
        width: u32,
        height: u32,
        bytes_per_row: u32,
        format: HostTextureRgba8Format,
        bytes: &[u8],
    ) -> Result<HostTextureBinding, GpuError> {
        let (gpu_format, alpha_mode, upload_bytes, upload_stride) =
            prepare_rgba8_upload(gpu, width, height, bytes_per_row, format, bytes)?;
        let slot = slot.into();
        let candidate = {
            let bindings = self.bindings.read().expect("host texture registry");
            bindings.active.get(&slot).and_then(|entry| {
                let binding = &entry.binding;
                if binding.width == width
                    && binding.height == height
                    && binding.alpha_mode == alpha_mode
                    && !binding.texture.has_retained_lifetime()
                {
                    let gpu_tex = binding.texture.gpu_texture();
                    if gpu_tex.generation() == gpu.generation()
                        && gpu_tex.size() == (width, height)
                        && gpu_tex.format() == gpu_format
                        && gpu_tex
                            .usage()
                            .contains(GpuTextureUsages::SAMPLED | GpuTextureUsages::COPY_DST)
                    {
                        return Some((
                            binding.texture.clone(),
                            binding.texture.generation(),
                            gpu_tex,
                        ));
                    }
                }
                None
            })
        };
        if let Some((candidate_host, candidate_gen, candidate_gpu_tex)) = candidate {
            gpu.write_texture(
                &candidate_gpu_tex,
                GpuTextureRegion::full(width, height),
                &upload_bytes,
                upload_stride,
            )?;
            let mut bindings = self.bindings.write().expect("host texture registry");
            if let Some(entry) = bindings.active.get_mut(&slot)
                && entry.binding.texture.same_handle(&candidate_host)
                && entry.binding.texture.generation() == candidate_gen
                && !entry.binding.texture.has_retained_lifetime()
            {
                let version = entry.binding.texture.invalidate();
                entry.generation = entry.binding.texture.generation();
                entry.version = version;
                entry.note_invalidate();
                let binding = entry.binding.clone();
                self.revision.fetch_add(1, Ordering::AcqRel);
                drop(bindings);
                self.notify(slot.as_str());
                return Ok(binding);
            }
        }
        let texture = gpu.create_rgba8_texture(
            Some(slot.as_str()),
            width,
            height,
            gpu_format,
            &upload_bytes,
            upload_stride,
        )?;
        Ok(self.register(slot, HostTexture::new(&texture), width, height, alpha_mode))
    }
}

#[allow(clippy::type_complexity)]
fn prepare_rgba8_upload<'a>(
    gpu: &GpuContext,
    width: u32,
    height: u32,
    bytes_per_row: u32,
    format: HostTextureRgba8Format,
    bytes: &'a [u8],
) -> Result<
    (
        GpuTextureFormat,
        HostTextureAlphaMode,
        std::borrow::Cow<'a, [u8]>,
        u32,
    ),
    GpuError,
> {
    let max = gpu.capabilities().max_texture_dimension_2d();
    if width == 0 || height == 0 || width > max || height > max {
        return Err(GpuError::InvalidExtent { width, height, max });
    }
    let row_bytes = width.checked_mul(4).ok_or(GpuError::RegionOutOfBounds)?;
    if bytes_per_row < row_bytes {
        return Err(GpuError::RowTooShort {
            needed: row_bytes,
            provided: bytes_per_row,
        });
    }
    let needed = (bytes_per_row as usize)
        .checked_mul(height as usize - 1)
        .and_then(|rows| rows.checked_add(row_bytes as usize))
        .ok_or(GpuError::RegionOutOfBounds)?;
    if bytes.len() < needed {
        return Err(GpuError::DataTooShort {
            needed,
            provided: bytes.len(),
        });
    }
    match format {
        HostTextureRgba8Format::SrgbOpaque => Ok((
            GpuTextureFormat::RGBA8_UNORM_SRGB,
            HostTextureAlphaMode::Opaque,
            std::borrow::Cow::Borrowed(bytes),
            bytes_per_row,
        )),
        HostTextureRgba8Format::LinearPremultiplied => Ok((
            GpuTextureFormat::RGBA8_UNORM,
            HostTextureAlphaMode::Premultiplied,
            std::borrow::Cow::Borrowed(bytes),
            bytes_per_row,
        )),
        HostTextureRgba8Format::SrgbStraight => {
            if rgba8_rows_all_opaque(width, height, bytes_per_row, bytes) {
                Ok((
                    GpuTextureFormat::RGBA8_UNORM_SRGB,
                    HostTextureAlphaMode::Opaque,
                    std::borrow::Cow::Borrowed(bytes),
                    bytes_per_row,
                ))
            } else {
                let premul = premultiply_srgb_straight_rgba8(width, height, bytes_per_row, bytes);
                Ok((
                    GpuTextureFormat::RGBA8_UNORM,
                    HostTextureAlphaMode::Premultiplied,
                    std::borrow::Cow::Owned(premul),
                    row_bytes,
                ))
            }
        }
    }
}

fn rgba8_rows_all_opaque(width: u32, height: u32, bytes_per_row: u32, bytes: &[u8]) -> bool {
    let row_bytes = width as usize * 4;
    let stride = bytes_per_row as usize;
    for y in 0..height as usize {
        let row = &bytes[y * stride..y * stride + row_bytes];
        let (chunks, _) = row.as_chunks::<4>();
        if chunks.iter().any(|px| px[3] != 255) {
            return false;
        }
    }
    true
}

fn srgb_u8_to_linear(value: u8) -> f32 {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let table = LUT.get_or_init(|| {
        std::array::from_fn(|i| {
            let u = i as f32 / 255.0;
            if u <= 0.04045 {
                u / 12.92
            } else {
                ((u + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    table[value as usize]
}

fn premultiply_srgb_straight_rgba8(
    width: u32,
    height: u32,
    bytes_per_row: u32,
    bytes: &[u8],
) -> Vec<u8> {
    let row_bytes = width as usize * 4;
    let stride = bytes_per_row as usize;
    let mut out = Vec::with_capacity(row_bytes * height as usize);
    for y in 0..height as usize {
        let row = &bytes[y * stride..y * stride + row_bytes];
        let (chunks, _) = row.as_chunks::<4>();
        for &[r, g, b, a] in chunks {
            if a == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let alpha = f32::from(a) / 255.0;
                let pr = (srgb_u8_to_linear(r) * alpha * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let pg = (srgb_u8_to_linear(g) * alpha * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let pb = (srgb_u8_to_linear(b) * alpha * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                out.extend_from_slice(&[pr, pg, pb, a]);
            }
        }
    }
    out
}

fn next_host_texture_instance_id() -> u64 {
    // Zero is never issued, and exhaustion fails closed instead of reusing an
    // identity that may still exist in a renderer cache.
    NEXT_HOST_TEXTURE_INSTANCE_ID
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .expect("host texture instance identity space exhausted")
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, thread};

    use super::{
        HostTexture, HostTextureAlphaMode, HostTextureRegistry, HostTextureRgba8Format,
        VersionedResource,
    };
    use crate::geometry::PhysicalRect;

    #[test]
    fn versioned_resource_snapshots_generation_and_resource_atomically() {
        let resource = Arc::new(VersionedResource::new(0, 0));
        let writer = Arc::clone(&resource);
        let writer = thread::spawn(move || {
            for _ in 0..1_000 {
                writer.replace_with(|generation| generation);
            }
        });
        for _ in 0..1_000 {
            let (generation, value) = resource.snapshot();
            assert_eq!(generation, value);
        }
        writer.join().unwrap();
        assert_eq!(resource.snapshot(), (1_000, 1_000));
    }

    #[test]
    fn replacing_a_host_view_advances_generation_and_version_together() {
        let texture = HostTexture::new(&test_texture());

        assert_eq!(texture.replace_texture(&test_texture()), 1);
        let snapshot = texture.snapshot();
        assert_eq!(snapshot.generation, 1);
        assert_eq!(texture.version(), 1);
    }

    #[test]
    fn video_host_texture_slot_prunes_released_bindings() {
        let (_, queue) = test_device();
        let registry = HostTextureRegistry::new();
        let first = HostTexture::new(&test_texture());
        let second = HostTexture::new(&test_texture());
        registry.register(
            "video:1",
            first,
            32,
            18,
            HostTextureAlphaMode::Premultiplied,
        );
        registry.register(
            "video:2",
            second,
            32,
            18,
            HostTextureAlphaMode::Premultiplied,
        );
        assert_eq!(registry.len(), 2);
        assert!(registry.remove("video:2").is_some());
        assert!(registry.get("video:2").is_none());
        assert!(registry.get("video:1").is_some());
        let _ = queue;
        assert_eq!(
            registry.len(),
            1,
            "prune must drop released video slots only"
        );
    }

    #[test]
    fn video_host_texture_resize_advances_generation_on_same_device() {
        let (_, queue) = test_device();
        let registry = HostTextureRegistry::new();
        let texture = HostTexture::new(&test_texture());
        let binding = registry.register(
            "video:7",
            texture.clone(),
            32,
            18,
            HostTextureAlphaMode::Premultiplied,
        );
        assert_eq!(binding.texture.generation(), 0);
        let next_generation = texture.replace_texture(&test_texture());
        assert_eq!(next_generation, 1);
        registry.register(
            "video:7",
            texture,
            64,
            36,
            HostTextureAlphaMode::Premultiplied,
        );
        let replaced = registry.get("video:7").expect("video slot remains");
        assert_eq!(replaced.texture.generation(), 1);
        assert_eq!((replaced.width, replaced.height), (64, 36));
        let _ = queue;
    }

    #[test]
    fn slot_damage_since_tracks_updates_resets_and_invalidation() {
        let _ = test_device();
        let registry = HostTextureRegistry::new();
        let slot = registry.slot("stage");
        let tex = test_host_texture();
        slot.replace_with_damage(
            tex.clone(),
            64,
            64,
            HostTextureAlphaMode::Premultiplied,
            None,
        );
        let (rev1, dmg0) = registry.slot_damage_since("stage", 0).unwrap();
        assert_eq!(rev1, 1);
        assert_eq!(dmg0, None);
        assert_eq!(
            registry.slot_damage_since("stage", rev1),
            Some((
                rev1,
                Some(PhysicalRect {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0
                })
            ))
        );

        let r_a = PhysicalRect {
            x: 4,
            y: 6,
            width: 10,
            height: 12,
        };
        let r_b = PhysicalRect {
            x: 16,
            y: 8,
            width: 8,
            height: 14,
        };
        tex.replace_texture(&test_texture());
        slot.replace_with_damage(
            tex.clone(),
            64,
            64,
            HostTextureAlphaMode::Premultiplied,
            Some(r_a),
        );
        tex.replace_texture(&test_texture());
        slot.replace_with_damage(
            tex.clone(),
            64,
            64,
            HostTextureAlphaMode::Premultiplied,
            Some(r_b),
        );
        let (rev3, union_ab) = registry.slot_damage_since("stage", rev1).unwrap();
        assert_eq!(rev3, 3);
        assert_eq!(
            union_ab,
            Some(PhysicalRect {
                x: 4,
                y: 6,
                width: 20,
                height: 16,
            })
        );

        // Invalidate resets incremental history to full frame.
        slot.invalidate();
        let (rev4, after_inv) = registry.slot_damage_since("stage", rev3).unwrap();
        assert_eq!(rev4, 4);
        assert_eq!(after_inv, None);

        // Size change also forces full-frame damage.
        tex.replace_texture(&test_texture());
        slot.replace_with_damage(tex, 128, 64, HostTextureAlphaMode::Premultiplied, Some(r_a));
        let (rev5, after_resize) = registry.slot_damage_since("stage", rev4).unwrap();
        assert_eq!(rev5, 5);
        assert_eq!(after_resize, None);
    }

    fn test_host_texture() -> HostTexture {
        HostTexture::new(&test_texture())
    }

    fn test_texture() -> nana_gpu::GpuTexture {
        crate::test_gpu::texture(1, 1)
    }

    fn test_device() -> (wgpu::Device, wgpu::Queue) {
        crate::test_gpu::device()
    }

    #[test]
    fn host_texture_registry_rgba8_upload_reuses_and_notifies_across_threads() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let gpu = crate::test_gpu::context();
        let registry = HostTextureRegistry::new();
        let notifications = Arc::new(AtomicUsize::new(0));
        let notified = Arc::clone(&notifications);
        let _sub = registry.subscribe(move |slot| {
            if slot == "browser-preview" {
                notified.fetch_add(1, Ordering::Relaxed);
            }
        });

        // Opaque straight-sRGB pixels stay on RGBA8_UNORM_SRGB + Opaque without conversion.
        let opaque = [255, 0, 0, 255, 0, 255, 0, 255];
        let first = registry
            .upload_rgba8(
                &gpu,
                "browser-preview",
                2,
                1,
                HostTextureRgba8Format::SrgbStraight,
                &opaque,
            )
            .expect("initial opaque upload");
        assert_eq!(first.alpha_mode, HostTextureAlphaMode::Opaque);
        assert_eq!(
            first.texture.format(),
            nana_gpu::GpuTextureFormat::RGBA8_UNORM_SRGB
        );
        assert_eq!(notifications.load(Ordering::Relaxed), 1);

        // Background-thread same-size opaque update reuses the HostTexture handle in place.
        let bg_gpu = gpu.clone();
        let slot = registry.slot("browser-preview");
        let second = std::thread::spawn(move || {
            slot.upload_rgba8(
                &bg_gpu,
                2,
                1,
                HostTextureRgba8Format::SrgbStraight,
                &[0, 0, 255, 255, 255, 255, 0, 255],
            )
            .expect("background in-place update")
        })
        .join()
        .unwrap();
        assert_eq!(second.texture.id(), first.texture.id());
        assert_eq!(second.texture.version(), 1);
        assert_eq!(notifications.load(Ordering::Relaxed), 2);

        // Translucent straight-sRGB pixels linearize & premultiply into RGBA8_UNORM.
        let translucent = [255, 0, 0, 128, 255, 0, 0, 0];
        let third = registry
            .upload_rgba8(
                &gpu,
                "browser-preview",
                2,
                1,
                HostTextureRgba8Format::SrgbStraight,
                &translucent,
            )
            .expect("translucent upload");
        assert_eq!(third.alpha_mode, HostTextureAlphaMode::Premultiplied);
        assert_eq!(
            third.texture.format(),
            nana_gpu::GpuTextureFormat::RGBA8_UNORM
        );
        assert_ne!(third.texture.id(), first.texture.id());
        assert_eq!(notifications.load(Ordering::Relaxed), 3);

        // Removing the slot clears the binding and notifies subscribers.
        assert!(registry.remove("browser-preview").is_some());
        assert!(registry.get("browser-preview").is_none());
        assert_eq!(notifications.load(Ordering::Relaxed), 4);
    }

    #[cfg(feature = "hosted")]
    #[test]
    fn runtime_application_window_uploads_updates_and_removes_rgba8_slots() {
        use crate::{ApplicationState, ApplicationWindow, RuntimeApplication};

        struct DummyState;
        impl ApplicationState for DummyState {
            type Message = ();
            type Error = String;
            fn initialize(_: &crate::RuntimeProgramContext<()>) -> Result<Self, String> {
                Ok(Self)
            }
            fn build(
                &mut self,
                _: &mut ApplicationWindow,
                _: &crate::RuntimeProgramContext<()>,
            ) -> Result<(), String> {
                Ok(())
            }
        }

        let gpu = crate::test_gpu::context();
        let window_id = nana_ui_platform::WindowId::PRIMARY;
        let window = ApplicationWindow::new();
        let binding = window
            .upload_rgba8_texture(
                &gpu,
                "preview",
                2,
                2,
                HostTextureRgba8Format::SrgbOpaque,
                &[128u8; 16],
            )
            .expect("window upload");
        assert_eq!(binding.width, 2);
        assert_eq!(binding.height, 2);
        assert_eq!(binding.alpha_mode, HostTextureAlphaMode::Opaque);

        let app = RuntimeApplication {
            state: DummyState,
            windows: std::collections::HashMap::from([(window_id, window)]),
        };
        let updated = app
            .upload_rgba8_texture(
                window_id,
                &gpu,
                "preview",
                2,
                2,
                HostTextureRgba8Format::SrgbOpaque,
                &[200u8; 16],
            )
            .expect("app update")
            .expect("primary window open");
        assert_eq!(updated.texture.id(), binding.texture.id());
        assert_eq!(updated.texture.version(), 1);

        assert!(app.remove_host_texture(window_id, "preview").is_some());
        assert!(
            app.host_textures_for(window_id)
                .expect("primary registry")
                .is_empty()
        );
    }
}
