//! Bounded single-worker FIFO queue, singleflight gate, and stale-while-revalidate
//! TTL background read cache for keeping UI threads non-blocking.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type WorkerJob = Box<dyn FnOnce() + Send + 'static>;

/// Single-threaded bounded FIFO worker for off-UI-thread polling and reads.
///
/// Dropping or calling [`Self::shutdown`] closes the queue and joins the worker
/// thread cleanly.
pub struct BoundedBackgroundWorker {
    tx: Mutex<Option<mpsc::SyncSender<WorkerJob>>>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl BoundedBackgroundWorker {
    /// Spawns a single background thread reading from a bounded `SyncSender` of
    /// capacity `capacity.max(1)`.
    pub fn new(name: impl Into<String>, capacity: usize) -> Self {
        let (tx, rx) = mpsc::sync_channel::<WorkerJob>(capacity.max(1));
        let handle = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            })
            .ok();
        Self {
            tx: Mutex::new(handle.is_some().then_some(tx)),
            join: Mutex::new(handle),
        }
    }

    /// Submits `job` without blocking; returns `false` if the queue is full or
    /// the worker has been shut down.
    pub fn try_submit(&self, job: impl FnOnce() + Send + 'static) -> bool {
        self.try_submit_boxed(Box::new(job))
    }

    /// Submits a pre-boxed `job` without blocking.
    pub fn try_submit_boxed(&self, job: WorkerJob) -> bool {
        let guard = self.tx.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .as_ref()
            .is_some_and(|sender| sender.try_send(job).is_ok())
    }

    /// Closes the channel and joins the worker thread (idempotent).
    pub fn shutdown(&self) {
        let _ = self
            .tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = self
            .join
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for BoundedBackgroundWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Process-wide shared bounded background worker (`capacity = 128`) for
/// callers that do not manage their own worker instance.
pub fn shared_background_worker() -> &'static BoundedBackgroundWorker {
    static WORKER: OnceLock<BoundedBackgroundWorker> = OnceLock::new();
    WORKER.get_or_init(|| BoundedBackgroundWorker::new("nana-background-worker", 128))
}

/// Atomic singleflight gate ensuring at most one in-flight background job runs
/// at a time for a logical poll/refresh source.
#[derive(Debug, Default)]
pub struct SingleflightGate {
    busy: Arc<AtomicBool>,
}

struct ResetBusy(Arc<AtomicBool>);

impl Drop for ResetBusy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl SingleflightGate {
    /// Creates an idle singleflight gate.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a job is currently in flight.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Spawns `work` onto `worker` if no job is already in flight, passing its
    /// result to `deliver`. Returns `false` if already busy or if `worker`
    /// could not accept the job.
    pub fn try_spawn<T: Send + 'static>(
        &self,
        worker: &BoundedBackgroundWorker,
        work: impl FnOnce() -> T + Send + 'static,
        deliver: impl FnOnce(T) + Send + 'static,
    ) -> bool {
        self.try_spawn_with(|job| worker.try_submit_boxed(job), work, deliver)
    }

    /// Spawns `work` through an arbitrary non-blocking `schedule` sink if no job
    /// is already in flight.
    pub fn try_spawn_with<T: Send + 'static>(
        &self,
        schedule: impl FnOnce(WorkerJob) -> bool,
        work: impl FnOnce() -> T + Send + 'static,
        deliver: impl FnOnce(T) + Send + 'static,
    ) -> bool {
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        let flag = Arc::clone(&self.busy);
        let accepted = schedule(Box::new(move || {
            let _reset = ResetBusy(flag);
            let output = work();
            deliver(output);
        }));
        if !accepted {
            self.busy.store(false, Ordering::Release);
        }
        accepted
    }
}

/// Stale-while-revalidate bounded-key TTL cache for off-UI-thread reads.
///
/// Calling [`Self::get`] returns the last cached value immediately (or `None`
/// on the first miss) while refreshing stale entries asynchronously at most
/// once per key until completion.
pub struct TtlBackgroundCache<K, T> {
    max_keys: usize,
    max_age: Duration,
    state: Mutex<Vec<CacheEntry<K, T>>>,
}

struct CacheEntry<K, T> {
    key: K,
    value: Option<T>,
    read_at: Instant,
    reading: bool,
}

impl<K, T> TtlBackgroundCache<K, T>
where
    K: Clone + PartialEq + Send + 'static,
    T: Clone + Send + 'static,
{
    /// Creates a new `const`-constructible TTL cache retaining at most
    /// `max_keys` entries and refreshing entries older than `max_age`.
    pub const fn new(max_keys: usize, max_age: Duration) -> Self {
        Self {
            max_keys: if max_keys == 0 { 1 } else { max_keys },
            max_age,
            state: Mutex::new(Vec::new()),
        }
    }

    /// Reads the cached value for `key` on `worker`, triggering an off-thread
    /// refresh if missing or older than `max_age`.
    pub fn get(
        &'static self,
        key: K,
        worker: &'static BoundedBackgroundWorker,
        read: impl Fn() -> T + Send + Sync + 'static,
    ) -> Option<T> {
        self.get_at(key, Instant::now(), Arc::new(read), |job| {
            worker.try_submit_boxed(job)
        })
    }

    /// Reads the cached value for `key`, scheduling refreshes through `schedule`.
    pub fn get_with(
        &'static self,
        key: K,
        read: impl Fn() -> T + Send + Sync + 'static,
        schedule: impl FnOnce(WorkerJob) -> bool,
    ) -> Option<T> {
        self.get_at(key, Instant::now(), Arc::new(read), schedule)
    }

    /// Stores a fresh value directly for `key` (and updates its timestamp).
    pub fn store(&self, key: K, value: T) {
        self.store_at(key, value, Instant::now());
    }

    /// Invalidates `key` if present.
    pub fn invalidate(&self, key: &K) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.retain(|entry| &entry.key != key);
    }

    /// Clears all cached entries.
    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.clear();
    }

    fn store_at(&self, key: K, value: T, now: Instant) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.retain(|entry| entry.key != key);
        if state.len() >= self.max_keys
            && let Some(oldest) = (0..state.len()).min_by_key(|i| state[*i].read_at)
        {
            state.remove(oldest);
        }
        state.push(CacheEntry {
            key,
            value: Some(value),
            read_at: now,
            reading: false,
        });
    }

    fn get_at(
        &'static self,
        key: K,
        now: Instant,
        read: Arc<dyn Fn() -> T + Send + Sync>,
        schedule: impl FnOnce(WorkerJob) -> bool,
    ) -> Option<T> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = state.iter_mut().find(|entry| entry.key == key) {
            let needs_refresh = !entry.reading
                && (entry.value.is_none() || now.duration_since(entry.read_at) >= self.max_age);
            let value = entry.value.clone();
            if needs_refresh {
                entry.reading = true;
                drop(state);
                self.schedule_refresh(key, read, schedule);
            }
            return value;
        }

        if state.len() >= self.max_keys
            && let Some(oldest) = (0..state.len()).min_by_key(|i| state[*i].read_at)
        {
            state.remove(oldest);
        }
        state.push(CacheEntry {
            key: key.clone(),
            value: None,
            read_at: now,
            reading: true,
        });
        drop(state);
        self.schedule_refresh(key, read, schedule);
        None
    }

    fn schedule_refresh(
        &'static self,
        key: K,
        read: Arc<dyn Fn() -> T + Send + Sync>,
        schedule: impl FnOnce(WorkerJob) -> bool,
    ) {
        let key_for_job = key.clone();
        let accepted = schedule(Box::new(move || {
            let value = read();
            self.store_at(key_for_job, value, Instant::now());
        }));
        if !accepted {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = state.iter_mut().find(|entry| entry.key == key) {
                entry.reading = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn singleflight_gate_prevents_overlap_and_bounded_worker_processes_jobs() {
        let worker = BoundedBackgroundWorker::new("test-bg", 4);
        let gate = SingleflightGate::new();
        let (tx, rx) = mpsc::channel();
        let (block_tx, block_rx) = mpsc::channel::<()>();

        assert!(gate.try_spawn(
            &worker,
            move || {
                let _ = block_rx.recv();
                42usize
            },
            move |v| {
                let _ = tx.send(v);
            }
        ));
        assert!(gate.is_busy());
        // Second concurrent spawn is rejected while first is in flight.
        assert!(!gate.try_spawn(&worker, || 99usize, |_| {}));

        let _ = block_tx.send(());
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), 42);
        // Shutdown drains & resets; gate returns to idle cleanly.
        worker.shutdown();
        assert!(!gate.is_busy());
    }

    #[test]
    fn ttl_background_cache_returns_stale_while_revalidating_and_bounds_keys() {
        static CACHE: TtlBackgroundCache<u32, u32> =
            TtlBackgroundCache::new(2, Duration::from_secs(5));
        let runs = Arc::new(AtomicUsize::new(0));
        let t0 = Instant::now();

        let mut queued: Vec<WorkerJob> = Vec::new();
        assert_eq!(
            CACHE.get_at(
                1,
                t0,
                {
                    let r = Arc::clone(&runs);
                    Arc::new(move || r.fetch_add(1, Ordering::SeqCst) as u32 + 10)
                },
                |job| {
                    queued.push(job);
                    true
                }
            ),
            None
        );
        assert_eq!(queued.len(), 1);
        queued.pop().unwrap()();
        assert_eq!(
            CACHE.get_at(1, t0 + Duration::from_secs(1), Arc::new(|| 999), |_| true),
            Some(10)
        );
        // Expired read returns stale value immediately and queues one refresh.
        assert_eq!(
            CACHE.get_at(1, t0 + Duration::from_secs(10), Arc::new(|| 20), |job| {
                queued.push(job);
                true
            }),
            Some(10)
        );
        assert_eq!(queued.len(), 1);
        queued.pop().unwrap()();
        assert_eq!(
            CACHE.get_at(1, t0 + Duration::from_secs(11), Arc::new(|| 999), |_| true),
            Some(20)
        );

        // Capacity bound evicts oldest key when 3rd key arrives.
        CACHE.store_at(2, 200, t0 + Duration::from_secs(12));
        CACHE.store_at(3, 300, t0 + Duration::from_secs(13));
        assert_eq!(
            CACHE.get_at(1, t0 + Duration::from_secs(14), Arc::new(|| 1), |_| false),
            None
        );
        CACHE.clear();
    }
}
