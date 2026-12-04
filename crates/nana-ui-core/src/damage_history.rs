//! Bounded ring buffer of per-revision damage rectangles.
//!
//! Shared by `nana-ui-scene` mutation tracking and host texture slot damage
//! tracking.

use std::collections::VecDeque;

/// Maximum number of per-revision damage entries retained before older
/// revisions fall off the ring buffer and require full invalidation.
pub const DAMAGE_HISTORY_CAPACITY: usize = 32;

/// Ring buffer recording the last [`DAMAGE_HISTORY_CAPACITY`] revision deltas.
///
/// Each entry pairs a monotonically increasing revision with either a bounded
/// damage region (`Some(rect)`) or a full-surface invalidation (`None`).
#[derive(Debug, Clone)]
pub struct DamageHistory<R> {
    rev: u64,
    entries: VecDeque<(u64, Option<R>)>,
}

impl<R> Default for DamageHistory<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R> DamageHistory<R> {
    pub fn new() -> Self {
        Self {
            rev: 0,
            entries: VecDeque::with_capacity(DAMAGE_HISTORY_CAPACITY),
        }
    }

    /// Create a fresh history seeded strictly after `retired_rev`, recording a
    /// full-surface invalidation immediately so prior retired revisions (and
    /// `u64::MAX` saturation) can never be treated as incrementally valid.
    pub fn with_initial_invalidation(retired_rev: u64) -> Self {
        let mut history = Self {
            rev: if retired_rev == u64::MAX {
                0
            } else {
                retired_rev
            },
            entries: VecDeque::with_capacity(DAMAGE_HISTORY_CAPACITY),
        };
        history.invalidate_full();
        history
    }

    pub const fn rev(&self) -> u64 {
        self.rev
    }

    /// Forget everything and start again from revision 0. Revisions handed
    /// out before are met again afterwards, so nothing may still hold one.
    pub fn clear(&mut self) {
        self.rev = 0;
        self.entries.clear();
    }

    /// Append a delta for the next revision and return that revision.
    /// Passing `None` records a full invalidation at the new revision.
    pub fn record(&mut self, rect: Option<R>) -> u64 {
        self.rev = self.rev.saturating_add(1);
        if self.entries.len() >= DAMAGE_HISTORY_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back((self.rev, rect));
        self.rev
    }

    /// Discard prior incremental history and record a full invalidation at
    /// the next revision.
    pub fn invalidate_full(&mut self) -> u64 {
        self.entries.clear();
        self.record(None)
    }

    /// Return the union of all deltas strictly after `after_rev`, or `None` if
    /// any intervening revision was a full invalidation or fell off the ring.
    ///
    /// Returns `Some(empty)` when `after_rev == self.rev`.
    pub fn union_since(
        &self,
        after_rev: u64,
        empty: R,
        mut union: impl FnMut(R, R) -> R,
    ) -> Option<R>
    where
        R: Copy,
    {
        if after_rev == self.rev {
            return Some(empty);
        }
        if after_rev == 0 || after_rev > self.rev {
            return None;
        }
        let earliest = self.entries.front()?.0;
        if after_rev.saturating_add(1) < earliest {
            return None;
        }
        let mut combined = empty;
        for &(rev, rect) in &self.entries {
            if rev > after_rev {
                combined = union(combined, rect?);
            }
        }
        Some(combined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::PhysicalRect;

    const EMPTY: PhysicalRect = PhysicalRect {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    fn rect(x: u32, y: u32, width: u32, height: u32) -> PhysicalRect {
        PhysicalRect {
            x,
            y,
            width,
            height,
        }
    }

    fn union_physical(a: PhysicalRect, b: PhysicalRect) -> PhysicalRect {
        if a.width == 0 || a.height == 0 {
            return b;
        }
        if b.width == 0 || b.height == 0 {
            return a;
        }
        let x0 = a.x.min(b.x);
        let y0 = a.y.min(b.y);
        let x1 = a.x.saturating_add(a.width).max(b.x.saturating_add(b.width));
        let y1 =
            a.y.saturating_add(a.height)
                .max(b.y.saturating_add(b.height));
        PhysicalRect {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }

    #[test]
    fn records_unions_invalidates_and_overflows_cleanly() {
        let mut history = DamageHistory::new();
        assert_eq!(history.rev(), 0);
        assert_eq!(history.union_since(0, EMPTY, union_physical), Some(EMPTY));

        let r1 = history.invalidate_full();
        assert_eq!(r1, 1);
        assert_eq!(history.union_since(0, EMPTY, union_physical), None);
        assert_eq!(history.union_since(r1, EMPTY, union_physical), Some(EMPTY));

        let r2 = history.record(Some(rect(10, 20, 30, 40)));
        let r3 = history.record(Some(rect(25, 10, 20, 30)));
        assert_eq!(
            history.union_since(r1, EMPTY, union_physical),
            Some(rect(10, 10, 35, 50))
        );
        assert_eq!(
            history.union_since(r2, EMPTY, union_physical),
            Some(rect(25, 10, 20, 30))
        );
        assert_eq!(history.union_since(r3, EMPTY, union_physical), Some(EMPTY));
        assert_eq!(history.union_since(r3 + 1, EMPTY, union_physical), None);

        // Full invalidation breaks queries crossing it, while newer queries resume.
        let r4 = history.invalidate_full();
        assert_eq!(history.union_since(r3, EMPTY, union_physical), None);
        let r5 = history.record(Some(rect(5, 5, 10, 10)));
        assert_eq!(history.union_since(r3, EMPTY, union_physical), None);
        assert_eq!(
            history.union_since(r4, EMPTY, union_physical),
            Some(rect(5, 5, 10, 10))
        );

        // Overflow past capacity (32) drops old base revisions.
        for i in 0..35 {
            history.record(Some(rect(i, 0, 1, 1)));
        }
        assert_eq!(history.union_since(r5, EMPTY, union_physical), None);
        let latest = history.rev();
        assert!(
            history
                .union_since(
                    latest - DAMAGE_HISTORY_CAPACITY as u64,
                    EMPTY,
                    union_physical
                )
                .is_some()
        );
        assert_eq!(
            history.union_since(
                latest - DAMAGE_HISTORY_CAPACITY as u64 - 1,
                EMPTY,
                union_physical
            ),
            None
        );

        history.clear();
        assert_eq!(history.rev(), 0);
        assert_eq!(history.union_since(0, EMPTY, union_physical), Some(EMPTY));
    }

    #[test]
    fn with_initial_invalidation_rejects_prior_revs_and_guards_u64_max() {
        let mut history = DamageHistory::with_initial_invalidation(5);
        assert_eq!(history.rev(), 6);
        assert_eq!(history.union_since(5, EMPTY, union_physical), None);
        assert_eq!(history.union_since(4, EMPTY, union_physical), None);
        assert_eq!(history.union_since(6, EMPTY, union_physical), Some(EMPTY));

        let r7 = history.record(Some(rect(2, 3, 4, 5)));
        assert_eq!(r7, 7);
        assert_eq!(history.union_since(5, EMPTY, union_physical), None);
        assert_eq!(
            history.union_since(6, EMPTY, union_physical),
            Some(rect(2, 3, 4, 5))
        );

        let max_seeded: DamageHistory<PhysicalRect> =
            DamageHistory::with_initial_invalidation(u64::MAX);
        assert_eq!(max_seeded.rev(), 1);
        assert_eq!(
            max_seeded.union_since(u64::MAX, EMPTY, union_physical),
            None
        );
        assert_eq!(max_seeded.union_since(0, EMPTY, union_physical), None);
        assert_eq!(
            max_seeded.union_since(1, EMPTY, union_physical),
            Some(EMPTY)
        );
    }
}
