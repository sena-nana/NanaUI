//! Generic deadline / timer coalescer and periodic timer helpers.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Returns the earlier of two optional [`Instant`] deadlines.
pub fn min_deadline(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// Computes a bounded coalesced deadline (`min(now + debounce, first + max_wait)`),
/// matching burst-coalescing persistence and timer patterns.
pub fn coalesce_deadline(
    first: Instant,
    now: Instant,
    debounce: Duration,
    max_wait: Duration,
) -> Instant {
    (now + debounce).min(first + max_wait)
}

/// Manages keyed one-shot or burst-coalesced wakeup deadlines and surfaces a
/// single earliest [`Self::next_deadline`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadlineCoalescer<K: Ord + Clone> {
    entries: BTreeMap<K, CoalescedSlot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CoalescedSlot {
    first: Instant,
    deadline: Instant,
}

impl<K: Ord + Clone> Default for DeadlineCoalescer<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Ord + Clone> DeadlineCoalescer<K> {
    /// Creates an empty deadline coalescer.
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Number of pending deadlines.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no pending deadlines.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Schedules an exact deadline for `key`, keeping the earlier deadline if
    /// `key` was already scheduled unless `replace` is desired via [`Self::set`].
    pub fn schedule(&mut self, key: K, deadline: Instant) {
        self.entries
            .entry(key)
            .and_modify(|slot| slot.deadline = slot.deadline.min(deadline))
            .or_insert(CoalescedSlot {
                first: deadline,
                deadline,
            });
    }

    /// Sets `key`'s deadline unconditionally.
    pub fn set(&mut self, key: K, deadline: Instant) {
        self.entries.insert(
            key,
            CoalescedSlot {
                first: deadline,
                deadline,
            },
        );
    }

    /// Burst-coalesces `key` from `now`: pushes the deadline forward by
    /// `debounce` without exceeding `first + max_wait`.
    pub fn schedule_coalesced(
        &mut self,
        key: K,
        now: Instant,
        debounce: Duration,
        max_wait: Duration,
    ) -> Instant {
        match self.entries.get_mut(&key) {
            Some(slot) => {
                slot.deadline = coalesce_deadline(slot.first, now, debounce, max_wait);
                slot.deadline
            }
            None => {
                let deadline = coalesce_deadline(now, now, debounce, max_wait);
                self.entries.insert(
                    key,
                    CoalescedSlot {
                        first: now,
                        deadline,
                    },
                );
                deadline
            }
        }
    }

    /// Cancels `key` if scheduled. Returns `true` if a deadline was removed.
    pub fn cancel(&mut self, key: &K) -> bool {
        self.entries.remove(key).is_some()
    }

    /// Earliest pending deadline across all keys.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.entries.values().map(|slot| slot.deadline).min()
    }

    /// Drains and returns every key whose deadline is at or before `now` in key order.
    pub fn drain_due(&mut self, now: Instant) -> Vec<K> {
        let due: Vec<K> = self
            .entries
            .iter()
            .filter_map(|(k, slot)| (slot.deadline <= now).then_some(k.clone()))
            .collect();
        for key in &due {
            self.entries.remove(key);
        }
        due
    }
}

/// Fixed-interval timer helper for periodic wakeups without drift accumulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeriodicTimer {
    interval: Duration,
    next: Instant,
}

impl PeriodicTimer {
    /// Creates a timer first due at `now + interval`.
    pub fn new(now: Instant, interval: Duration) -> Self {
        Self {
            interval,
            next: now + interval,
        }
    }

    /// Creates a timer immediately due at `now`.
    pub fn immediate(now: Instant, interval: Duration) -> Self {
        Self {
            interval,
            next: now,
        }
    }

    /// Next scheduled wakeup time.
    pub fn next_deadline(&self) -> Instant {
        self.next
    }

    /// Returns `true` when `now >= self.next_deadline()` and advances the next
    /// deadline to `now + interval` (coalescing missed ticks).
    pub fn poll_due(&mut self, now: Instant) -> bool {
        if now >= self.next {
            self.next = now + self.interval;
            true
        } else {
            false
        }
    }

    /// Resets the next deadline to `now + interval`.
    pub fn reset(&mut self, now: Instant) {
        self.next = now + self.interval;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadline_coalescer_merges_debounces_and_drains_due_keys() {
        let t0 = Instant::now();
        let mut coalescer = DeadlineCoalescer::new();
        let d1 = coalescer.schedule_coalesced(
            "save",
            t0,
            Duration::from_millis(250),
            Duration::from_secs(2),
        );
        assert_eq!(d1, t0 + Duration::from_millis(250));

        // Burst extend caps at first + 2s.
        let d2 = coalescer.schedule_coalesced(
            "save",
            t0 + Duration::from_millis(1900),
            Duration::from_millis(250),
            Duration::from_secs(2),
        );
        assert_eq!(d2, t0 + Duration::from_secs(2));

        coalescer.schedule("ping", t0 + Duration::from_millis(500));
        assert_eq!(
            coalescer.next_deadline(),
            Some(t0 + Duration::from_millis(500))
        );
        assert_eq!(
            coalescer.drain_due(t0 + Duration::from_millis(600)),
            vec!["ping"]
        );
        assert_eq!(coalescer.next_deadline(), Some(t0 + Duration::from_secs(2)));
        assert_eq!(
            coalescer.drain_due(t0 + Duration::from_secs(2)),
            vec!["save"]
        );
        assert!(coalescer.is_empty());
    }

    #[test]
    fn periodic_timer_and_min_deadline_behave_cleanly() {
        let t0 = Instant::now();
        let mut timer = PeriodicTimer::new(t0, Duration::from_secs(1));
        assert!(!timer.poll_due(t0 + Duration::from_millis(500)));
        assert!(timer.poll_due(t0 + Duration::from_millis(1500)));
        assert_eq!(timer.next_deadline(), t0 + Duration::from_millis(2500));
        assert_eq!(
            min_deadline(
                Some(t0 + Duration::from_secs(3)),
                Some(timer.next_deadline())
            ),
            Some(t0 + Duration::from_millis(2500))
        );
        assert_eq!(min_deadline(None, Some(t0)), Some(t0));
    }
}
