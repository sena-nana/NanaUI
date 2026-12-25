//! A hash for GPU rows interned by their bits.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Folds a row's words through a 128-bit product. Rows are what the painter
/// packed, not input chosen to collide, and a map still compares the whole
/// row, so SipHash's cost buys nothing here.
///
/// The product is folded rather than cut to its low half: rows are mostly
/// floats, whose low bits are mostly zero, and those are the bits a map
/// picks a bucket by.
#[derive(Default, Clone, Copy)]
pub(super) struct RowHasher(u64);

impl RowHasher {
    fn mix(&mut self, word: u64) {
        let product = u128::from(self.0.rotate_left(5) ^ word ^ 0x9e37_79b9_7f4a_7c15)
            * 0xd6e8_feb8_6659_fd93;
        self.0 = product as u64 ^ (product >> 64) as u64;
    }
}

impl Hasher for RowHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, tail) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.mix(u64::from_le_bytes(*chunk));
        }
        if !tail.is_empty() {
            let mut last = [0u8; 8];
            last[..tail.len()].copy_from_slice(tail);
            self.mix(u64::from_le_bytes(last));
        }
    }

    fn write_usize(&mut self, n: usize) {
        self.mix(n as u64);
    }

    fn finish(&self) -> u64 {
        // A row's last words went through one product only.
        let mut last = *self;
        last.mix(0);
        last.0
    }
}

/// Row bits to the index the row was interned at.
pub(super) type RowMap<K> = HashMap<K, u32, BuildHasherDefault<RowHasher>>;

#[cfg(test)]
mod tests {
    use std::hash::{BuildHasher, BuildHasherDefault};

    use super::RowHasher;

    /// Rows that differ in one float spread over a map's buckets (the low
    /// bits of the hash) and its tags (the top seven).
    #[test]
    fn rows_a_float_apart_spread_over_buckets_and_tags() {
        let hasher = BuildHasherDefault::<RowHasher>::default();
        for lane in 0..12 {
            let mut buckets = std::collections::HashSet::new();
            let mut tags = std::collections::HashSet::new();
            for step in 0..1024 {
                let mut row = [0u32; 12];
                row[lane] = (step as f32 * 8.0).to_bits();
                let hash = hasher.hash_one(row);
                buckets.insert(hash & 1023);
                tags.insert(hash >> 57);
            }
            // Random hashes fill about 647 of 1024 buckets.
            assert!(
                buckets.len() > 550,
                "lane {lane}: {} buckets",
                buckets.len()
            );
            assert!(tags.len() > 120, "lane {lane}: {} tags", tags.len());
        }
    }
}
