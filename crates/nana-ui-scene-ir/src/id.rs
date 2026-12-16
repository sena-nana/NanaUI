//! Stable node identifiers, integer hashers, and retained node kind tags.

use std::collections::{HashMap, HashSet};

/// Stable external node identity. Zero is reserved so missing/default IDs
/// cannot accidentally address a live node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StableNodeId(std::num::NonZeroU64);

impl StableNodeId {
    pub const fn new(value: u64) -> Option<Self> {
        match std::num::NonZeroU64::new(value) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }

    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

/// Hashing for keys that are already integers: node ids, slot numbers, a hash
/// something else computed.
///
/// The default hasher is SipHash — a keyed MAC, which is the right default for
/// a map whose keys come off the wire and a poor one for a counter nobody
/// outside the process can choose. Scene paint asks such maps several times per
/// primitive per frame; a sampling profile of a transform animation put SipHash
/// alone at a tenth of the painter's time.
///
/// The mixing step is rustc's: rotate, xor the word in, multiply by an odd
/// constant. Ids are a dense counter, so the work is spreading them, not
/// hiding them.
#[derive(Debug, Default, Clone, Copy)]
pub struct IdHasher(u64);

impl IdHasher {
    const SEED: u64 = 0x517c_c1b7_2722_0a95;

    fn add(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(Self::SEED);
    }
}

impl std::hash::Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.add(u64::from(*byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }

    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }

    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }
}

/// What a map or set keyed by integers hashes with. See [`IdHasher`].
pub type BuildIdHasher = std::hash::BuildHasherDefault<IdHasher>;

/// [`HashMap`] keyed by node, hashed by [`IdHasher`].
pub type NodeMap<V> = HashMap<StableNodeId, V, BuildIdHasher>;

/// [`HashSet`] of nodes, hashed by [`IdHasher`].
pub type NodeSet = HashSet<StableNodeId, BuildIdHasher>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Element { tag: String },
    Text,
    Comment,
}
