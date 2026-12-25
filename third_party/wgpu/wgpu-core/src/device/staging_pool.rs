//! NanaUI fork: staging buffers kept for reuse.

use alloc::{boxed::Box, vec::Vec};

/// Raw [`StagingBuffer`]s whose uploads the GPU has finished, by size class.
///
/// Every `Queue::write_buffer` takes a staging buffer. Metal has no cheap way
/// to make one: each is an allocation of its own in the driver, mapped and
/// unmapped from the GPU. An application that updates the same buffers every
/// frame asks for the same sizes every frame, so the buffers go around.
///
/// The other backends carve staging buffers out of larger memory blocks and do
/// not use the pool.
///
/// [`StagingBuffer`]: crate::resource::StagingBuffer
pub(crate) struct StagingPool {
    /// Free buffers of `MIN_CAPACITY << index` bytes.
    free: [Vec<Box<dyn hal::DynBuffer>>; CLASSES],
    free_bytes: u64,
}

const MIN_CAPACITY: u64 = 256;
const CLASSES: usize = 13;
/// Larger uploads (textures, whole meshes) are rare: they get exactly what
/// they need and give it back.
const MAX_CAPACITY: u64 = MIN_CAPACITY << (CLASSES - 1);
/// What the pool may hold on to; anything beyond is destroyed.
const MAX_FREE_BYTES: u64 = 8 << 20;

impl StagingPool {
    pub(crate) fn new() -> Self {
        Self {
            free: [const { Vec::new() }; CLASSES],
            free_bytes: 0,
        }
    }

    /// The capacity to allocate for `size` bytes, or `None` if a buffer of that
    /// size is not worth keeping.
    pub(crate) fn capacity_for(size: u64) -> Option<u64> {
        (size <= MAX_CAPACITY).then(|| size.max(MIN_CAPACITY).next_power_of_two())
    }

    fn class(capacity: u64) -> usize {
        (capacity / MIN_CAPACITY).trailing_zeros() as usize
    }

    /// Takes a free buffer of `capacity` bytes, as returned by `capacity_for`.
    pub(crate) fn take(&mut self, capacity: u64) -> Option<Box<dyn hal::DynBuffer>> {
        let raw = self.free[Self::class(capacity)].pop()?;
        self.free_bytes -= capacity;
        Some(raw)
    }

    /// Keeps a buffer the GPU is done with, or hands it back if the pool is full.
    pub(crate) fn put(
        &mut self,
        capacity: u64,
        raw: Box<dyn hal::DynBuffer>,
    ) -> Option<Box<dyn hal::DynBuffer>> {
        if self.free_bytes + capacity > MAX_FREE_BYTES {
            return Some(raw);
        }
        self.free_bytes += capacity;
        self.free[Self::class(capacity)].push(raw);
        None
    }

    pub(crate) fn drain(&mut self) -> impl Iterator<Item = Box<dyn hal::DynBuffer>> + '_ {
        self.free_bytes = 0;
        self.free.iter_mut().flat_map(|class| class.drain(..))
    }
}
