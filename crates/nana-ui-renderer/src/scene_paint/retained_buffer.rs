//! One GPU buffer of rows a frame rebuilds, kept in step with the frame by
//! writing only what changed.
//!
//! A [`RetainedBuffer`] holds the rows the frame is building (`pending`), the
//! rows the buffer is known to hold (`uploaded`), the buffer's capacity and
//! the [`CapacityPolicy`] it follows. [`RetainedBuffer::flush`] brings the
//! buffer to `pending`: it replaces a buffer of the wrong capacity, sends the
//! byte ranges that differ through [`super::buffer_upload`], and makes
//! `uploaded` a copy of `pending`.
//!
//! When a frame may shrink the buffer is the caller's: every flush is told a
//! [`Resize`]. A buffer with a shrink window of its own asks
//! [`RetainedBuffer::tick_shrink`] for it; buffers that share one window ask
//! the one that keeps it, passing whether the others are oversized.
//!
//! A [`RotatedBuffer`] is the same buffer driven the other way, for rows
//! that change little from frame to frame: [`RotatedBuffer::rotate_frame`]
//! starts a frame by taking the rows the frame before sent as what the
//! buffer holds, exchanging the two copies, and [`RotatedBuffer::send`]
//! writes what differs without copying the rows it sent. The two are
//! separate types, so a buffer is driven one way and cannot be driven both.
//!
//! How much room the CPU copies give back is not one rule. A replacement in
//! a frame allowed to shrink lets both copies shrink to the new capacity;
//! beyond that each family keeps what it did before it moved here: quad
//! also shrinks the vectors beside its buffers, and its paint intern table,
//! on a snap; icon shrinks its frame slots when an idle target returns to
//! its floor; mesh, path, text and motion shrink nothing else.
//!
//! Whatever names the buffer itself (a bind group, another target's binding)
//! remembers the [`RetainedBuffer::generation`] it was built against.

use std::sync::atomic::{AtomicU64, Ordering};

use bytemuck::Pod;

use super::{
    buffer_upload::upload_changed_with_work,
    util::{BufferKind, CapacityPolicy, IdleDecay, Realloc, Resize},
};
use crate::gpu_work::{GpuWorkSink, ManagedBuffer};

/// The next [`RetainedBuffer::generation`]. One count for the process, so a
/// generation names one allocation of one buffer: a target rebuilt after its
/// device was lost starts past everything the target before it was given,
/// and whatever outlived that target cannot take the new buffer for the old.
/// Zero is never given out.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_generation() -> u64 {
    NEXT_GENERATION.fetch_add(1, Ordering::Relaxed)
}

/// What one [`RetainedBuffer::flush`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Flushed {
    /// The buffer was replaced: whatever names it is stale, and
    /// [`RetainedBuffer::generation`] moved.
    pub(super) replaced: bool,
    /// Bytes sent to the buffer.
    pub(super) wrote: usize,
}

/// The buffer of a [`RetainedBuffer`] on the GPU: the allocation, what kind
/// of buffer every allocation of it is, and whether the frame's sink counts
/// its replacements.
pub(super) struct GpuRows {
    buffer: ManagedBuffer,
    kind: BufferKind,
    realloc: Realloc,
}

impl GpuRows {
    /// Put a buffer `capacity` rows long in place of this one. Nothing is
    /// carried over.
    pub(super) fn replace(
        &mut self,
        device: &wgpu::Device,
        work: Option<&GpuWorkSink>,
        capacity: usize,
    ) {
        self.kind
            .replace(device, work, &mut self.buffer, capacity, self.realloc);
    }

    pub(super) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }
}

/// Rows of `T` in a buffer `B`, with the CPU copies that let a frame write
/// only what it changed.
///
/// The decisions (capacity, what to write, what the buffer holds afterwards)
/// are the same whatever `B` is; the `*_with` methods take how to replace and
/// how to write, and the methods on `RetainedBuffer<T, GpuRows>` pass the
/// frame's device, queue and sink.
pub(super) struct RetainedBuffer<T, B = GpuRows> {
    backing: B,
    /// Rows the buffer has room for.
    capacity: usize,
    policy: CapacityPolicy,
    shrink: IdleDecay,
    generation: u64,
    pending: Vec<T>,
    /// The rows the buffer holds, from its first: a prefix the next flush may
    /// compare against. Empty when nothing in the buffer can be relied on.
    uploaded: Vec<T>,
}

impl<T: Pod, B> RetainedBuffer<T, B> {
    /// Around a buffer already `capacity` rows long that holds nothing.
    pub(super) fn around(backing: B, capacity: usize, policy: CapacityPolicy) -> Self {
        Self {
            backing,
            capacity,
            policy,
            shrink: IdleDecay::default(),
            generation: next_generation(),
            pending: Vec::new(),
            uploaded: Vec::new(),
        }
    }

    /// Start a frame's rows from nothing. What the buffer holds is kept.
    pub(super) fn begin_frame(&mut self) {
        self.pending.clear();
    }

    /// Append one row and return its index.
    pub(super) fn push(&mut self, row: T) -> u32 {
        self.pending.push(row);
        self.pending.len() as u32 - 1
    }

    /// The frame's rows so far.
    pub(super) fn pending(&self) -> &[T] {
        &self.pending
    }

    /// The frame's rows, for a family that rewrites or resizes them in place.
    pub(super) fn pending_mut(&mut self) -> &mut Vec<T> {
        &mut self.pending
    }

    /// The rows the buffer holds, from its first; none when nothing in it can
    /// be relied on. For a family that asks by its rows' own equality, not
    /// their bytes, whether a frame changed anything: see [`Self::is_current`].
    pub(super) fn uploaded(&self) -> &[T] {
        &self.uploaded
    }

    pub(super) fn len(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Which allocation the buffer is: a new value every time it is
    /// replaced, the same value until then. No two buffers in the process
    /// are ever given the same one, and none is given zero, so a reader that
    /// starts from zero has seen no buffer.
    pub(super) const fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the buffer already holds exactly the frame's rows, byte for
    /// byte, so a flush that replaces nothing writes nothing.
    pub(super) fn is_current(&self) -> bool {
        bytemuck::cast_slice::<T, u8>(&self.pending)
            == bytemuck::cast_slice::<T, u8>(&self.uploaded)
    }

    /// Whether the buffer is past its policy's slack for the frame's rows.
    pub(super) fn oversized(&self) -> bool {
        self.policy.oversized(self.capacity, self.pending.len())
    }

    /// Whether the buffer is larger than a frame with no rows is given.
    pub(super) const fn above_floor(&self) -> bool {
        self.policy.above_floor(self.capacity)
    }

    /// One frame of the shrink window this buffer keeps, counted while it or
    /// any buffer sharing the window (`others_oversized`) is oversized.
    /// Returns `true` on the frame the window elapses.
    pub(super) fn tick_shrink(&mut self, others_oversized: bool) -> bool {
        let oversized = self.oversized() || others_oversized;
        self.shrink.tick_while(oversized)
    }

    /// [`Self::tick_shrink`] for a frame that draws nothing from this
    /// buffer, whatever rows are pending in it: counted while it or a buffer
    /// sharing the window is above its floor.
    pub(super) fn tick_idle(&mut self, others_above_floor: bool) -> bool {
        let above = self.above_floor() || others_above_floor;
        self.shrink.tick_while(above)
    }

    /// Forget what the buffer holds, so the next flush writes every row. For
    /// writes that never reached the buffer: a discarded frame's encoder
    /// copies, a lost surface.
    pub(super) fn invalidate(&mut self) {
        self.uploaded.clear();
    }

    /// Bring the buffer to the capacity a frame needing `needed` rows is
    /// given under `resize`, without writing to it. Returns whether it was
    /// replaced; a replaced buffer holds nothing.
    ///
    /// A replacement in a frame allowed to shrink also lets the CPU copies
    /// give back room past the new capacity.
    pub(super) fn resize_with(
        &mut self,
        needed: usize,
        resize: Resize,
        replace: impl FnOnce(&mut B, usize),
    ) -> bool {
        let Some(capacity) = self.policy.plan(self.capacity, needed, resize) else {
            return false;
        };
        replace(&mut self.backing, capacity);
        self.capacity = capacity;
        self.generation = next_generation();
        self.uploaded.clear();
        if resize != Resize::GrowOnly {
            self.pending.shrink_to(capacity);
            self.uploaded.shrink_to(capacity);
        }
        true
    }

    /// Send what differs between the buffer and the frame's rows. `send` is
    /// given the buffer, the bytes it holds and the bytes it should hold, and
    /// returns how many it wrote.
    pub(super) fn upload_with(&mut self, send: impl FnOnce(&B, &[u8], &[u8]) -> usize) -> usize {
        debug_assert!(self.pending.len() <= self.capacity);
        let wrote = send(
            &self.backing,
            bytemuck::cast_slice(&self.uploaded),
            bytemuck::cast_slice(&self.pending),
        );
        self.uploaded.clone_from(&self.pending);
        wrote
    }
}

impl<T: Pod> RetainedBuffer<T> {
    /// A buffer at its policy's floor, holding nothing.
    pub(super) fn new(
        device: &wgpu::Device,
        kind: BufferKind,
        policy: CapacityPolicy,
        realloc: Realloc,
    ) -> Self {
        debug_assert_eq!(policy.fit(0), policy.floor);
        let backing = GpuRows {
            buffer: kind.create(device, policy.floor),
            kind,
            realloc,
        };
        Self::around(backing, policy.floor, policy)
    }

    pub(super) fn buffer(&self) -> &wgpu::Buffer {
        self.backing.buffer()
    }

    /// [`Self::resize_with`] on the frame's device.
    pub(super) fn resize(
        &mut self,
        device: &wgpu::Device,
        work: Option<&GpuWorkSink>,
        needed: usize,
        resize: Resize,
    ) -> bool {
        self.resize_with(needed, resize, |rows, capacity| {
            rows.replace(device, work, capacity)
        })
    }

    /// Write the byte ranges in which the buffer differs from the frame's
    /// rows, and remember what it now holds. Returns the bytes written. The
    /// buffer must already have room: [`Self::resize`] comes first, and
    /// buffers resized together are resized before either is written.
    pub(super) fn upload(&mut self, queue: &wgpu::Queue, work: Option<&GpuWorkSink>) -> usize {
        self.upload_with(|rows, previous, next| {
            upload_changed_with_work(queue, rows.buffer(), previous, next, work)
        })
    }

    /// Bring the buffer to the frame's rows: [`Self::resize`] for them under
    /// `resize`, then [`Self::upload`].
    pub(super) fn flush(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        work: Option<&GpuWorkSink>,
        resize: Resize,
    ) -> Flushed {
        let replaced = self.resize(device, work, self.pending.len(), resize);
        let wrote = self.upload(queue, work);
        Flushed { replaced, wrote }
    }
}

/// A [`RetainedBuffer`]'s rows driven by rotation: a frame's rows are sent
/// with [`Self::send`], and the next [`Self::rotate_frame`] takes them as
/// what the buffer holds by exchanging the two CPU copies, so no frame
/// copies its rows to remember them.
///
/// Only a frame that was sent becomes what the next is compared with. One
/// that never reached its send (the painter gave up on it) leaves the buffer,
/// and what is known of it, as the last sent frame left them.
pub(super) struct RotatedBuffer<T, B = GpuRows> {
    rows: RetainedBuffer<T, B>,
    /// The frame's rows are in the buffer, from its first: the next rotation
    /// may take them for what it holds.
    sent: bool,
}

impl<T: Pod, B> RotatedBuffer<T, B> {
    #[cfg(test)]
    fn around(backing: B, capacity: usize, policy: CapacityPolicy) -> Self {
        Self {
            rows: RetainedBuffer::around(backing, capacity, policy),
            sent: false,
        }
    }

    /// Start a frame's rows from nothing. If the frame before was sent, its
    /// rows become what the buffer holds; otherwise that stays as it was.
    pub(super) fn rotate_frame(&mut self) {
        if std::mem::take(&mut self.sent) {
            std::mem::swap(&mut self.rows.pending, &mut self.rows.uploaded);
        }
        self.rows.pending.clear();
    }

    /// Append one row and return its index.
    pub(super) fn push(&mut self, row: T) -> u32 {
        self.rows.push(row)
    }

    /// The frame's rows so far.
    pub(super) fn pending(&self) -> &[T] {
        self.rows.pending()
    }

    /// The frame's rows, for a family that appends several at once.
    pub(super) fn pending_mut(&mut self) -> &mut Vec<T> {
        self.rows.pending_mut()
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the buffer is past its policy's slack for the frame's rows.
    pub(super) fn oversized(&self) -> bool {
        self.rows.oversized()
    }

    /// Forget what the buffer holds, so the next send writes every row,
    /// whether this frame's rows were already sent or not.
    ///
    /// Text, the one family rotating its buffers, has no call for it yet:
    /// what it means is held by this module's tests until one does.
    #[cfg(test)]
    fn invalidate(&mut self) {
        self.rows.invalidate();
        self.sent = false;
    }

    /// Send what differs between the buffer and the frame's rows, as
    /// [`RetainedBuffer::upload_with`] does, without copying the rows sent:
    /// the next [`Self::rotate_frame`] takes them over.
    pub(super) fn send_with(&mut self, send: impl FnOnce(&B, &[u8], &[u8]) -> usize) -> usize {
        debug_assert!(self.rows.pending.len() <= self.rows.capacity);
        let wrote = send(
            &self.rows.backing,
            bytemuck::cast_slice(&self.rows.uploaded),
            bytemuck::cast_slice(&self.rows.pending),
        );
        self.sent = true;
        wrote
    }

    /// Take the frame's rows as sent without a write. Only for rows the
    /// buffer cannot hold otherwise, such as a leading zero no frame ever
    /// writes anything else over.
    pub(super) fn assume_sent(&mut self) {
        self.sent = true;
    }
}

impl<T: Pod> RotatedBuffer<T> {
    /// A buffer at its policy's floor, holding nothing.
    pub(super) fn new(
        device: &wgpu::Device,
        kind: BufferKind,
        policy: CapacityPolicy,
        realloc: Realloc,
    ) -> Self {
        Self {
            rows: RetainedBuffer::new(device, kind, policy, realloc),
            sent: false,
        }
    }

    pub(super) fn buffer(&self) -> &wgpu::Buffer {
        self.rows.buffer()
    }

    /// [`RetainedBuffer::resize`].
    pub(super) fn resize(
        &mut self,
        device: &wgpu::Device,
        work: Option<&GpuWorkSink>,
        needed: usize,
        resize: Resize,
    ) -> bool {
        self.rows.resize(device, work, needed, resize)
    }

    /// [`Self::send_with`] through the frame's queue and sink.
    pub(super) fn send(&mut self, queue: &wgpu::Queue, work: Option<&GpuWorkSink>) -> usize {
        self.send_with(|rows, previous, next| {
            upload_changed_with_work(queue, rows.buffer(), previous, next, work)
        })
    }
}

/// Sub-range allocation owned by a cached bucket inside a [`RetainedBuffer`]'s
/// `pending` array.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BufferSpan {
    pub(super) start: u32,
    pub(super) len: u32,
    pub(super) cap: u32,
}

impl BufferSpan {
    pub(super) const fn contiguous(start: u32, len: u32) -> Self {
        Self {
            start,
            len,
            cap: len,
        }
    }

    pub(super) const fn range(self) -> std::ops::Range<u32> {
        self.start..self.start + self.len
    }

    pub(super) const fn is_empty(self) -> bool {
        self.len == 0
    }
}

/// Free-list sub-range allocator backing incremental per-bucket writes into a
/// contiguous `Vec<T>` without shifting neighboring static spans.
#[derive(Default)]
pub(super) struct SpanArena {
    free: Vec<(u32, u32)>,
    dead_slots: u32,
}

impl SpanArena {
    pub(super) fn reset(&mut self) {
        self.free.clear();
        self.dead_slots = 0;
    }

    pub(super) fn release(&mut self, span: BufferSpan) {
        if span.cap == 0 {
            return;
        }
        self.dead_slots = self.dead_slots.saturating_add(span.cap);
        self.free.push((span.start, span.cap));
        if self.free.len() > 1 {
            self.free.sort_unstable_by_key(|&(start, _)| start);
            let mut write = 0usize;
            for read in 1..self.free.len() {
                let (s, c) = self.free[read];
                let prev = &mut self.free[write];
                if prev.0.saturating_add(prev.1) == s {
                    prev.1 = prev.1.saturating_add(c);
                } else {
                    write += 1;
                    self.free[write] = (s, c);
                }
            }
            self.free.truncate(write + 1);
        }
    }

    /// Commit `items` into `buf`, overwriting `prev` in place whenever its
    /// capacity suffices, or reallocating from free ranges / tail without moving
    /// unrelated spans.
    pub(super) fn commit<T: Clone>(
        &mut self,
        buf: &mut Vec<T>,
        fill: T,
        prev: BufferSpan,
        items: &[T],
    ) -> BufferSpan {
        let len = items.len() as u32;
        if len == 0 {
            self.release(prev);
            return BufferSpan::default();
        }
        if len <= prev.cap {
            let start = prev.start as usize;
            buf[start..start + items.len()].clone_from_slice(items);
            if len < prev.cap {
                buf[start + items.len()..start + prev.cap as usize].fill(fill);
            }
            return BufferSpan {
                start: prev.start,
                len,
                cap: prev.cap,
            };
        }
        self.release(prev);
        if let Some(pos) = self.free.iter().position(|&(_, cap)| cap >= len) {
            let (start, cap) = self.free[pos];
            // Split large free blocks when slack exceeds 2x requested size so a
            // small update does not consume a giant retired range.
            if cap >= len.saturating_mul(2) {
                self.free[pos] = (start + len, cap - len);
                self.dead_slots = self.dead_slots.saturating_sub(len);
                let idx = start as usize;
                buf[idx..idx + items.len()].clone_from_slice(items);
                return BufferSpan {
                    start,
                    len,
                    cap: len,
                };
            }
            self.free.remove(pos);
            self.dead_slots = self.dead_slots.saturating_sub(cap);
            let idx = start as usize;
            buf[idx..idx + items.len()].clone_from_slice(items);
            if cap > len {
                buf[idx + items.len()..idx + cap as usize].fill(fill);
            }
            return BufferSpan { start, len, cap };
        }
        let start = buf.len() as u32;
        let cap = if prev.cap == 0 {
            len
        } else {
            len.next_power_of_two()
        };
        buf.extend_from_slice(items);
        if cap > len {
            buf.resize(start as usize + cap as usize, fill);
        }
        BufferSpan { start, len, cap }
    }

    /// Commit `items` and simultaneously update parallel per-row vectors (e.g.
    /// `pending_urls`, `pending_materials`).
    pub(super) fn commit_with_tail<T: Clone>(
        &mut self,
        buf: &mut Vec<T>,
        fill: T,
        prev: BufferSpan,
        items: &[T],
    ) -> BufferSpan {
        self.commit(buf, fill, prev, items)
    }

    pub(super) const fn needs_compact(&self, total_len: usize) -> bool {
        self.dead_slots > 256 && (self.dead_slots as usize).saturating_mul(3) > total_len
    }

    #[cfg(test)]
    pub(super) const fn dead_slots(&self) -> u32 {
        self.dead_slots
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::super::buffer_upload::upload_changed;
    use super::super::util::{SHRINK_IDLE_FRAMES, Slack};
    use super::*;

    type Row = [u32; 4];
    const ROW: usize = std::mem::size_of::<Row>();

    const POLICY: CapacityPolicy = CapacityPolicy {
        floor: 16,
        slack: Slack::AtLeast(4),
    };

    /// A buffer that keeps its bytes, and every replacement and write made to
    /// it. A new allocation is filled with a byte no row holds, so rows it is
    /// owed and never sent show up.
    #[derive(Default)]
    struct Recorder {
        bytes: Vec<u8>,
        replaced: Vec<usize>,
        writes: Vec<Range<usize>>,
    }

    const STALE: u8 = 0xEE;

    fn rows(policy: CapacityPolicy) -> RetainedBuffer<Row, Recorder> {
        let backing = Recorder {
            bytes: vec![STALE; policy.floor * ROW],
            ..Recorder::default()
        };
        RetainedBuffer::around(backing, policy.floor, policy)
    }

    /// Rows `range`, each naming its own index. No byte of one is [`STALE`].
    fn numbered(range: Range<u32>) -> impl Iterator<Item = Row> {
        range.map(|index| [index, 1, 2, 3])
    }

    /// Flush through the recorder, check the buffer holds the frame's rows,
    /// and return what the flush reported with the writes it made.
    fn flush(
        buffer: &mut RetainedBuffer<Row, Recorder>,
        resize: Resize,
    ) -> (Flushed, Vec<Range<usize>>) {
        let cell = std::cell::RefCell::new(Vec::new());
        let needed = buffer.len();
        let replaced = buffer.resize_with(needed, resize, |recorder, capacity| {
            recorder.bytes = vec![STALE; capacity * ROW];
            recorder.replaced.push(capacity);
        });
        let wrote = buffer.upload_with(|recorder, previous, next| {
            upload_changed(previous, next, |offset, bytes| {
                let start = offset as usize;
                assert!(
                    start + bytes.len() <= recorder.bytes.len(),
                    "write past the buffer"
                );
                cell.borrow_mut().push((start, bytes.to_vec()));
            })
        });
        let flushed = Flushed { replaced, wrote };
        let mut writes = Vec::new();
        // The recorder is only shared while the flush runs; apply afterwards.
        let staged = cell.into_inner();
        let recorder = backing_mut(buffer);
        for (start, bytes) in staged {
            recorder.bytes[start..start + bytes.len()].copy_from_slice(&bytes);
            writes.push(start..start + bytes.len());
        }
        recorder.writes.extend(writes.iter().cloned());
        assert_eq!(
            flushed.wrote,
            writes.iter().map(Range::len).sum::<usize>(),
            "reported bytes are the bytes written"
        );
        let held = bytemuck::cast_slice::<Row, u8>(buffer.pending());
        assert_eq!(
            &buffer.backing.bytes[..held.len()],
            held,
            "the buffer holds the frame's rows"
        );
        assert!(buffer.is_current());
        (flushed, writes)
    }

    fn backing_mut(buffer: &mut RetainedBuffer<Row, Recorder>) -> &mut Recorder {
        &mut buffer.backing
    }

    #[test]
    fn the_first_flush_writes_every_row_once() {
        let mut buffer = rows(POLICY);
        assert_eq!(buffer.push([7; 4]), 0);
        assert_eq!(buffer.push([8; 4]), 1);
        buffer.pending_mut().extend(numbered(2..10));
        assert_eq!(buffer.len(), 10);
        let (flushed, writes) = flush(&mut buffer, Resize::GrowOnly);
        assert_eq!(
            flushed,
            Flushed {
                replaced: false,
                wrote: 10 * ROW
            }
        );
        assert_eq!(writes, vec![0..10 * ROW]);
        assert_eq!(buffer.capacity(), 16);
    }

    #[test]
    fn an_unchanged_frame_writes_nothing() {
        let mut buffer = rows(POLICY);
        buffer.pending_mut().extend(numbered(0..12));
        flush(&mut buffer, Resize::GrowOnly);
        let generation = buffer.generation();
        for _ in 0..3 {
            buffer.begin_frame();
            assert!(buffer.is_empty());
            assert!(!buffer.is_current());
            buffer.pending_mut().extend(numbered(0..12));
            assert!(buffer.is_current());
            let (flushed, writes) = flush(&mut buffer, Resize::GrowOnly);
            assert_eq!(
                flushed,
                Flushed {
                    replaced: false,
                    wrote: 0
                }
            );
            assert!(writes.is_empty());
        }
        assert_eq!(buffer.generation(), generation);
    }

    #[test]
    fn a_buffer_too_small_is_replaced_and_rewritten_whole() {
        let mut buffer = rows(POLICY);
        buffer.pending_mut().extend(numbered(0..16));
        flush(&mut buffer, Resize::GrowOnly);
        let before = buffer.generation();

        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..17));
        let (flushed, writes) = flush(&mut buffer, Resize::GrowOnly);
        // Sixteen of the rows are the ones the old buffer held: the new one
        // holds nothing, so all seventeen are sent.
        assert_eq!(
            flushed,
            Flushed {
                replaced: true,
                wrote: 17 * ROW
            }
        );
        assert_eq!(writes, vec![0..17 * ROW]);
        assert_eq!(buffer.capacity(), 32);
        assert_eq!(buffer.backing.replaced, vec![32]);
        let replaced = buffer.generation();
        assert!(replaced > before);

        // Exactly full is not too small.
        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..32));
        let (flushed, _) = flush(&mut buffer, Resize::GrowOnly);
        assert!(!flushed.replaced);
        assert_eq!(buffer.generation(), replaced);
    }

    #[test]
    fn changes_near_each_other_share_one_write_and_far_ones_do_not() {
        let policy = CapacityPolicy {
            floor: 8192,
            slack: Slack::Never,
        };
        let mut buffer = rows(policy);
        buffer.pending_mut().extend(numbered(0..8192));
        flush(&mut buffer, Resize::GrowOnly);

        // Rows 10 and 500 are 8 KB apart, inside the gap one write bridges;
        // row 8000 is 120 KB further on.
        let rows = buffer.pending_mut();
        rows[10][1] = 99;
        rows[500][1] = 99;
        rows[8000][1] = 99;
        let (flushed, writes) = flush(&mut buffer, Resize::GrowOnly);
        assert!(!flushed.replaced);
        assert_eq!(writes.len(), 2);
        assert!(writes[0].start <= 10 * ROW && writes[0].end >= 501 * ROW);
        assert!(writes[0].end < 600 * ROW);
        assert!(writes[1].start <= 8000 * ROW && writes[1].end >= 8001 * ROW);
        assert!(writes[1].len() <= 64);
    }

    #[test]
    fn a_shorter_frame_writes_nothing_and_the_rows_it_dropped_are_owed_again() {
        let mut buffer = rows(POLICY);
        buffer.pending_mut().extend(numbered(0..12));
        flush(&mut buffer, Resize::GrowOnly);

        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..4));
        let (flushed, _) = flush(&mut buffer, Resize::GrowOnly);
        assert_eq!(flushed.wrote, 0);

        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..12));
        let (flushed, writes) = flush(&mut buffer, Resize::GrowOnly);
        assert_eq!(flushed.wrote, 8 * ROW);
        assert_eq!(writes, vec![4 * ROW..12 * ROW]);
    }

    #[test]
    fn invalidate_makes_the_next_flush_write_every_row() {
        let mut buffer = rows(POLICY);
        buffer.pending_mut().extend(numbered(0..12));
        flush(&mut buffer, Resize::GrowOnly);
        let generation = buffer.generation();

        buffer.invalidate();
        assert!(!buffer.is_current());
        // What a discarded frame's writes would have left behind.
        backing_mut(&mut buffer).bytes.fill(STALE);
        let (flushed, writes) = flush(&mut buffer, Resize::GrowOnly);
        assert_eq!(
            flushed,
            Flushed {
                replaced: false,
                wrote: 12 * ROW
            }
        );
        assert_eq!(writes, vec![0..12 * ROW]);
        // The buffer is the same one.
        assert_eq!(buffer.generation(), generation);
        assert!(buffer.backing.replaced.is_empty());
    }

    fn frame(buffer: &mut RetainedBuffer<Row, Recorder>, count: u32) -> Flushed {
        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..count));
        let resize = Resize::shrink_oversized_if(buffer.tick_shrink(false));
        flush(buffer, resize).0
    }

    #[test]
    fn an_oversized_buffer_shrinks_once_its_window_elapses() {
        let mut buffer = rows(POLICY);
        assert!(frame(&mut buffer, 1000).replaced);
        assert_eq!(buffer.capacity(), 1024);
        let grown = buffer.generation();

        // fit(20) = 32, and 1024 >= 4 * 32.
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            let flushed = frame(&mut buffer, 20);
            assert_eq!(
                flushed,
                Flushed {
                    replaced: false,
                    wrote: 0
                }
            );
            assert_eq!(buffer.capacity(), 1024);
        }
        let flushed = frame(&mut buffer, 20);
        assert_eq!(
            flushed,
            Flushed {
                replaced: true,
                wrote: 20 * ROW
            }
        );
        assert_eq!(buffer.capacity(), 32);
        assert_eq!(buffer.backing.replaced, vec![1024, 32]);
        assert!(buffer.generation() > grown);
        // The CPU copies gave their room back with it.
        assert!(buffer.pending.capacity() < 1000);
        assert!(buffer.uploaded.capacity() < 1000);

        // Settled: no second replacement however long it runs.
        for _ in 0..2 * SHRINK_IDLE_FRAMES {
            assert!(!frame(&mut buffer, 20).replaced);
        }
    }

    #[test]
    fn a_frame_that_fills_the_buffer_restarts_the_window() {
        let mut buffer = rows(POLICY);
        frame(&mut buffer, 1000);
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            frame(&mut buffer, 20);
        }
        // 1024 < 4 * fit(300) = 2048: not oversized this frame.
        frame(&mut buffer, 300);
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            assert!(!frame(&mut buffer, 20).replaced);
        }
        assert_eq!(buffer.capacity(), 1024);
        assert!(frame(&mut buffer, 20).replaced);
        assert_eq!(buffer.capacity(), 32);
    }

    #[test]
    fn a_buffer_inside_its_slack_never_shrinks() {
        let mut buffer = rows(POLICY);
        frame(&mut buffer, 100);
        assert_eq!(buffer.capacity(), 128);
        // fit(20) = 32, and 128 >= 4 * 32 is the first oversized capacity;
        // fit(40) = 64 leaves 128 inside the slack.
        for _ in 0..2 * SHRINK_IDLE_FRAMES {
            assert!(!frame(&mut buffer, 40).replaced);
        }
        assert_eq!(buffer.capacity(), 128);
    }

    #[test]
    fn a_shared_window_counts_while_the_other_buffer_is_oversized() {
        let mut buffer = rows(POLICY);
        buffer.pending_mut().extend(numbered(0..10));
        flush(&mut buffer, Resize::GrowOnly);
        assert!(!buffer.oversized());
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            assert!(!buffer.tick_shrink(true));
        }
        assert!(buffer.tick_shrink(true));
        // Elapsed for a buffer already at its fit: a shrink replaces nothing,
        // a snap replaces nothing either.
        let (flushed, _) = flush(&mut buffer, Resize::ShrinkOversized);
        assert!(!flushed.replaced);
        let (flushed, _) = flush(&mut buffer, Resize::SnapToFit);
        assert!(!flushed.replaced);
        // On its own it is not counted at all.
        for _ in 0..2 * SHRINK_IDLE_FRAMES {
            assert!(!buffer.tick_shrink(false));
        }
    }

    #[test]
    fn a_snap_brings_a_buffer_inside_its_slack_to_its_fit() {
        let mut buffer = rows(POLICY);
        frame(&mut buffer, 100);
        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..40));
        assert!(!buffer.oversized());
        let (flushed, writes) = flush(&mut buffer, Resize::SnapToFit);
        assert_eq!(
            flushed,
            Flushed {
                replaced: true,
                wrote: 40 * ROW
            }
        );
        assert_eq!(writes, vec![0..40 * ROW]);
        assert_eq!(buffer.capacity(), 64);
    }

    #[test]
    fn an_idle_buffer_returns_to_its_floor_without_a_write() {
        let mut buffer = rows(POLICY);
        frame(&mut buffer, 100);
        let grown = buffer.generation();
        // Rows stay pending: an idle target is fitted as one needing none.
        assert!(buffer.above_floor());
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            assert!(!buffer.tick_idle(false));
        }
        assert!(buffer.tick_idle(false));
        let replaced = buffer.resize_with(0, Resize::SnapToFit, |recorder, capacity| {
            recorder.bytes = vec![STALE; capacity * ROW];
            recorder.replaced.push(capacity);
        });
        assert!(replaced);
        assert_eq!(buffer.capacity(), 16);
        assert!(buffer.generation() > grown);
        assert_eq!(buffer.backing.writes.len(), 1, "only the first frame wrote");
        assert!(!buffer.above_floor());
        for _ in 0..2 * SHRINK_IDLE_FRAMES {
            assert!(!buffer.tick_idle(false));
        }
        // A buffer sharing the window that is still above its floor counts.
        assert!(!buffer.tick_idle(true));
        assert_eq!(buffer.shrink.elapsed(), 1);

        // The new buffer holds nothing: the same rows as before are owed.
        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..10));
        let (flushed, _) = flush(&mut buffer, Resize::GrowOnly);
        assert_eq!(
            flushed,
            Flushed {
                replaced: false,
                wrote: 10 * ROW
            }
        );
    }

    /// The gate a family puts in front of an upload: a frame as long as the
    /// one the buffer holds is only current when every byte of it is.
    #[test]
    fn rows_of_the_same_length_are_current_only_when_their_bytes_are() {
        let mut buffer = rows(POLICY);
        buffer.pending_mut().extend(numbered(0..12));
        flush(&mut buffer, Resize::GrowOnly);
        assert!(buffer.is_current());

        // One word of the last row.
        buffer.pending_mut()[11][3] = 77;
        assert_eq!(buffer.len(), 12);
        assert!(!buffer.is_current());
        buffer.pending_mut()[11][3] = 3;
        assert!(buffer.is_current());

        // Rebuilt from nothing to the same length with one other row.
        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..5));
        buffer.push([5, 1, 2, 4]);
        buffer.pending_mut().extend(numbered(6..12));
        assert_eq!(buffer.len(), 12);
        assert!(!buffer.is_current());
        let (flushed, _) = flush(&mut buffer, Resize::GrowOnly);
        assert!(flushed.wrote > 0);

        // Shorter and longer frames are not current either.
        buffer.pending_mut().pop();
        assert!(!buffer.is_current());
        buffer.pending_mut().extend(numbered(11..13));
        assert!(!buffer.is_current());
    }

    /// Growing is not a frame allowed to shrink: room a family reserved in
    /// its rows stays.
    #[test]
    fn a_grow_only_replacement_leaves_the_cpu_copies_their_room() {
        let mut buffer = rows(POLICY);
        buffer.pending_mut().reserve(10_000);
        buffer.pending_mut().extend(numbered(0..100));
        let (flushed, _) = flush(&mut buffer, Resize::GrowOnly);
        assert!(flushed.replaced);
        assert_eq!(buffer.capacity(), 128);
        assert!(buffer.pending.capacity() >= 10_000);
    }

    /// What replaces a process-wide epoch has to keep its promise: a buffer
    /// built later, as a rebuilt target's is, never repeats a generation an
    /// earlier one was at.
    #[test]
    fn no_two_buffers_are_ever_at_the_same_generation() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..4 {
            let mut buffer = rows(POLICY);
            assert_ne!(buffer.generation(), 0);
            assert!(seen.insert(buffer.generation()));
            for count in [100, 1000] {
                assert!(frame(&mut buffer, count).replaced);
                assert!(seen.insert(buffer.generation()));
            }
        }
    }

    #[test]
    fn grow_only_leaves_an_oversized_buffer_alone() {
        let mut buffer = rows(POLICY);
        frame(&mut buffer, 1000);
        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..3));
        assert!(buffer.oversized());
        let (flushed, _) = flush(&mut buffer, Resize::GrowOnly);
        assert!(!flushed.replaced);
        assert_eq!(buffer.capacity(), 1024);
    }

    /// The same decisions against a real buffer: what the sink counts is what
    /// the flush reports.
    #[test]
    fn a_gpu_buffer_reports_what_the_sink_counts() {
        let _gpu_guard = crate::test_gpu::lock();
        let (device, queue) = crate::scene_paint::tests::test_device();
        const KIND: BufferKind = BufferKind::storage("nana-ui.scene.test.retained", ROW as u64);
        let mut buffer = RetainedBuffer::<Row>::new(&device, KIND, POLICY, Realloc::Recorded);
        assert_eq!(buffer.buffer().size(), (16 * ROW) as u64);

        let work = GpuWorkSink::new();
        let first = buffer.generation();
        buffer.pending_mut().extend(numbered(0..10));
        let flushed = buffer.flush(&device, &queue, Some(&work), Resize::GrowOnly);
        assert_eq!(
            flushed,
            Flushed {
                replaced: false,
                wrote: 10 * ROW
            }
        );
        let flushed = buffer.flush(&device, &queue, Some(&work), Resize::GrowOnly);
        assert_eq!(
            flushed,
            Flushed {
                replaced: false,
                wrote: 0
            }
        );
        assert_eq!(work.snapshot().gpu_upload_bytes, 10 * ROW);
        assert_eq!(work.snapshot().gpu_buffer_reallocations, 0);

        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(0..40));
        let flushed = buffer.flush(&device, &queue, Some(&work), Resize::GrowOnly);
        assert_eq!(
            flushed,
            Flushed {
                replaced: true,
                wrote: 40 * ROW
            }
        );
        assert_eq!(buffer.buffer().size(), (64 * ROW) as u64);
        let grown = buffer.generation();
        assert!(grown > first);
        assert_eq!(work.snapshot().gpu_upload_bytes, 50 * ROW);
        assert_eq!(work.snapshot().gpu_buffer_reallocations, 1);

        // Idle: back to the floor, counted, nothing written.
        assert!(buffer.resize(&device, Some(&work), 0, Resize::SnapToFit));
        assert_eq!(buffer.buffer().size(), (16 * ROW) as u64);
        assert!(buffer.generation() > grown);
        assert_eq!(work.snapshot().gpu_upload_bytes, 50 * ROW);
        assert_eq!(work.snapshot().gpu_buffer_reallocations, 2);
    }

    /// A family that asks by its rows' own equality reads what the buffer
    /// holds: the rows last sent, and none once they cannot be relied on.
    #[test]
    fn the_rows_the_buffer_holds_are_those_last_sent_until_it_holds_none() {
        let mut buffer = rows(POLICY);
        buffer.pending_mut().extend(numbered(0..10));
        assert!(buffer.uploaded().is_empty());
        flush(&mut buffer, Resize::GrowOnly);
        buffer.begin_frame();
        buffer.pending_mut().extend(numbered(5..8));
        assert_eq!(buffer.uploaded(), numbered(0..10).collect::<Vec<_>>());
        buffer.invalidate();
        assert!(buffer.uploaded().is_empty());
        flush(&mut buffer, Resize::GrowOnly);
        assert_eq!(buffer.uploaded(), numbered(5..8).collect::<Vec<_>>());
        assert!(
            buffer.resize_with(40, Resize::GrowOnly, |recorder, capacity| {
                recorder.bytes = vec![STALE; capacity * ROW];
            })
        );
        assert!(buffer.uploaded().is_empty());
    }

    fn rotated(policy: CapacityPolicy) -> RotatedBuffer<Row, Recorder> {
        let backing = Recorder {
            bytes: vec![STALE; policy.floor * ROW],
            ..Recorder::default()
        };
        RotatedBuffer::around(backing, policy.floor, policy)
    }

    /// Start a frame of `rows`, without sending it.
    fn rotate_to(buffer: &mut RotatedBuffer<Row, Recorder>, rows: impl Iterator<Item = Row>) {
        buffer.rotate_frame();
        buffer.pending_mut().extend(rows);
    }

    /// Resize for the frame's rows and send them through the recorder.
    /// Returns the writes.
    fn send(buffer: &mut RotatedBuffer<Row, Recorder>) -> Vec<Range<usize>> {
        let needed = buffer.len();
        buffer
            .rows
            .resize_with(needed, Resize::GrowOnly, |recorder, capacity| {
                recorder.bytes = vec![STALE; capacity * ROW];
                recorder.replaced.push(capacity);
            });
        let mut staged = Vec::new();
        let wrote = buffer.send_with(|_, previous, next| {
            upload_changed(previous, next, |offset, bytes| {
                staged.push((offset as usize, bytes.to_vec()));
            })
        });
        let mut writes = Vec::new();
        let recorder = &mut buffer.rows.backing;
        for (start, bytes) in staged {
            recorder.bytes[start..start + bytes.len()].copy_from_slice(&bytes);
            writes.push(start..start + bytes.len());
        }
        assert_eq!(wrote, writes.iter().map(Range::len).sum::<usize>());
        let held = bytemuck::cast_slice::<Row, u8>(buffer.pending());
        assert_eq!(
            &buffer.rows.backing.bytes[..held.len()],
            held,
            "the buffer holds the frame's rows"
        );
        writes
    }

    /// Rows 0..10 with row 5 replaced.
    fn changed() -> impl Iterator<Item = Row> {
        numbered(0..5).chain([[9; 4]]).chain(numbered(6..10))
    }

    /// The 64-byte block holding row 5.
    const BLOCK: Range<usize> = 4 * ROW..8 * ROW;

    /// A rotated frame is compared with the frame before it by exchanging
    /// the two copies, never by copying one; a replaced buffer is owed every
    /// row whatever that frame held.
    #[test]
    fn a_rotated_frame_is_compared_with_the_frame_before_it_without_a_copy() {
        let mut buffer = rotated(POLICY);
        rotate_to(&mut buffer, numbered(0..10));
        assert_eq!(send(&mut buffer), vec![0..10 * ROW]);
        let sent = buffer.pending().as_ptr();
        buffer.rotate_frame();
        assert_eq!(buffer.len(), 0);
        assert_eq!(
            buffer.rows.uploaded().as_ptr(),
            sent,
            "exchanged, not copied"
        );
        assert_eq!(buffer.rows.uploaded(), numbered(0..10).collect::<Vec<_>>());

        buffer.pending_mut().extend(numbered(0..10));
        assert_eq!(send(&mut buffer), Vec::<Range<usize>>::new());
        rotate_to(&mut buffer, changed());
        assert_eq!(send(&mut buffer), vec![BLOCK]);

        // The frame before is the one compared with, not an older one.
        rotate_to(&mut buffer, numbered(0..10));
        assert_eq!(send(&mut buffer), vec![BLOCK]);

        rotate_to(&mut buffer, numbered(0..40));
        assert_eq!(send(&mut buffer), vec![0..40 * ROW]);
        assert_eq!(buffer.rows.backing.replaced, [64]);
    }

    /// A frame that never reached its send put nothing in the buffer: the
    /// frame after it is compared with the last frame that was sent.
    #[test]
    fn a_frame_never_sent_is_not_what_the_next_is_compared_with() {
        let mut buffer = rotated(POLICY);
        rotate_to(&mut buffer, numbered(0..10));
        send(&mut buffer);
        // Dropped before its send, twice over.
        rotate_to(&mut buffer, changed());
        rotate_to(&mut buffer, changed());
        // The same rows again are still owed the block that changed.
        rotate_to(&mut buffer, changed());
        assert_eq!(send(&mut buffer), vec![BLOCK]);
        // And the rows the buffer really holds are owed nothing.
        rotate_to(&mut buffer, numbered(0..3));
        rotate_to(&mut buffer, changed());
        assert_eq!(send(&mut buffer), Vec::<Range<usize>>::new());
    }

    /// Unlike a frame dropped, a frame taken as sent without a write is what
    /// the next is compared with.
    #[test]
    fn a_frame_assumed_sent_is_what_the_next_is_compared_with() {
        let mut buffer = rotated(POLICY);
        rotate_to(&mut buffer, numbered(0..10));
        send(&mut buffer);
        rotate_to(&mut buffer, numbered(0..1));
        buffer.assume_sent();
        rotate_to(&mut buffer, numbered(0..10));
        // The one row assumed does not cover a block, so every row is owed;
        // compared with the frame sent before it, none would be.
        assert_eq!(send(&mut buffer), vec![0..10 * ROW]);
    }

    /// Invalidating forgets what the buffer holds whether the frame's rows
    /// were already sent or not: the next send writes every row, and a
    /// rotation in between does not bring them back.
    #[test]
    fn invalidating_a_rotated_buffer_makes_the_next_send_write_every_row() {
        // After the frame's send, as a rollback of that frame is.
        let mut buffer = rotated(POLICY);
        rotate_to(&mut buffer, numbered(0..10));
        send(&mut buffer);
        buffer.invalidate();
        rotate_to(&mut buffer, numbered(0..10));
        assert_eq!(send(&mut buffer), vec![0..10 * ROW]);
        rotate_to(&mut buffer, numbered(0..10));
        assert_eq!(send(&mut buffer), Vec::<Range<usize>>::new());

        // Before it, in the same frame.
        rotate_to(&mut buffer, numbered(0..10));
        buffer.invalidate();
        assert_eq!(send(&mut buffer), vec![0..10 * ROW]);
        rotate_to(&mut buffer, numbered(0..10));
        assert_eq!(send(&mut buffer), Vec::<Range<usize>>::new());
    }

    #[test]
    fn span_arena_overwrites_in_place_and_coalesces_freed_ranges() {
        let mut buf: Vec<u32> = vec![10, 11, 12, 20, 21, 22, 30, 31];
        let mut arena = SpanArena::default();
        let s0 = BufferSpan::contiguous(0, 3);
        let s1 = BufferSpan::contiguous(3, 3);
        let s2 = BufferSpan::contiguous(6, 2);

        // In-place shrink clears trailing slots to `fill`.
        let s1 = arena.commit(&mut buf, 0, s1, &[99, 100]);
        assert_eq!(
            s1,
            BufferSpan {
                start: 3,
                len: 2,
                cap: 3
            }
        );
        assert_eq!(&buf[0..3], &[10, 11, 12]);
        assert_eq!(&buf[3..6], &[99, 100, 0]);
        assert_eq!(&buf[6..8], &[30, 31]);

        // Growing past cap frees old slot to tail and keeps neighbors intact.
        let s1 = arena.commit(&mut buf, 0, s1, &[1, 2, 3, 4]);
        assert_eq!(s1.start, 8);
        assert_eq!(s1.len, 4);
        assert_eq!(&buf[0..3], &[10, 11, 12]);
        assert_eq!(&buf[6..8], &[30, 31]);
        assert_eq!(&buf[8..12], &[1, 2, 3, 4]);
        assert_eq!(arena.dead_slots(), 3);

        // Adjacent freed slots coalesce so a larger request reuses them.
        arena.release(s0);
        arena.release(s2);
        let reused = arena.commit(&mut buf, 0, BufferSpan::default(), &[7, 7, 7, 7, 7]);
        assert_eq!(reused.start, 0);
        assert_eq!(reused.len, 5);
    }
}
