//! Host-owned persistence lane. Only the worker calls the physical backend.
use crate::persist::{FlushStats, KvBackend, SharedStore, StoreError};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Debug, Default, Clone, Copy)]
pub struct PersistenceWork {
    pub generation: u64,
    pub completed_generation: u64,
    pub writes_started: u64,
    pub writes_completed: u64,
    pub writes_coalesced: u64,
    pub failures: u64,
}
#[derive(Debug)]
struct State {
    entries: BTreeMap<String, String>,
    entries_bytes: u64,
    pending_clear: bool,
    pending_ops: BTreeMap<String, Option<String>>,
    work: PersistenceWork,
    deadline: Option<Instant>,
    first_dirty: Option<Instant>,
    force: bool,
    stop: bool,
    error: Option<StoreError>,
    /// A bounded wait already timed out on a write that has not finished;
    /// later waits return at once instead of blocking again on the same IO.
    stalled: bool,
}
#[derive(Debug)]
struct Lane {
    state: Mutex<State>,
    wake: Condvar,
}
/// One coordinator per physical backend, shared by all windows and domains.
/// Construct before entering the event loop. Dropping requests a final write
/// and waits at most two seconds; a blocked IO call is never joined on the UI.
#[derive(Debug)]
pub struct PersistenceCoordinator {
    owner: Arc<Owner>,
}
#[derive(Debug)]
struct Owner {
    lane: Arc<Lane>,
    identity: usize,
    hosts: std::sync::atomic::AtomicUsize,
    stopping: AtomicBool,
    finished: AtomicBool,
}
fn registry() -> &'static Mutex<HashMap<usize, Arc<Owner>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<usize, Arc<Owner>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}
impl PersistenceCoordinator {
    pub fn new(backend: SharedStore) -> Result<Self, StoreError> {
        let identity = Arc::as_ptr(&backend) as *const () as usize;
        let mut known = registry().lock().map_err(|_| StoreError::poisoned())?;
        if let Some(owner) = known.get(&identity).cloned() {
            if owner.stopping.load(Ordering::Acquire) {
                if owner.finished.load(Ordering::Acquire) {
                    known.remove(&identity);
                } else {
                    return Err(StoreError::new("persistence backend is stopping"));
                }
            }
            if !owner.stopping.load(Ordering::Acquire) {
                owner.hosts.fetch_add(1, Ordering::AcqRel);
                return Ok(Self { owner });
            }
            if !owner.finished.load(Ordering::Acquire) {
                return Err(StoreError::new("persistence backend is stopping"));
            }
        }
        let mut entries = BTreeMap::new();
        let mut entries_bytes = 0u64;
        for key in backend.keys()? {
            if let Some(value) = backend.get(&key)? {
                entries_bytes += key.len() as u64 + value.len() as u64;
                entries.insert(key, value);
            }
        }
        let lane = Arc::new(Lane {
            state: Mutex::new(State {
                entries,
                entries_bytes,
                pending_clear: false,
                pending_ops: BTreeMap::new(),
                work: PersistenceWork::default(),
                deadline: None,
                first_dirty: None,
                force: false,
                stop: false,
                error: None,
                stalled: false,
            }),
            wake: Condvar::new(),
        });
        let owner = Arc::new(Owner {
            lane,
            identity,
            hosts: std::sync::atomic::AtomicUsize::new(1),
            stopping: AtomicBool::new(false),
            finished: AtomicBool::new(false),
        });
        let worker = owner.clone();
        std::thread::Builder::new()
            .name("nana-persistence".into())
            .spawn(move || run(worker, backend))
            .map_err(|e| StoreError::new(e.to_string()))?;
        known.insert(identity, owner.clone());
        Ok(Self { owner })
    }
    pub fn work(&self) -> PersistenceWork {
        self.owner
            .lane
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .work
    }
    pub fn flush_timeout(&self, timeout: Duration) -> Result<(), StoreError> {
        let until = Instant::now() + timeout;
        let mut state = self
            .owner
            .lane
            .state
            .lock()
            .map_err(|_| StoreError::poisoned())?;
        let target = state.work.generation;
        if state.work.completed_generation >= target {
            return Ok(());
        }
        if state.stalled {
            return Err(StoreError::new("persistence flush timed out"));
        }
        state.force = true;
        state.error = None;
        self.owner.lane.wake.notify_all();
        loop {
            if state.work.completed_generation >= target {
                return Ok(());
            }
            if let Some(error) = state.error.clone() {
                return Err(error);
            }
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                state.stalled = true;
                nana_diagnostics::event!(nana_diagnostics::framework::persistence::FLUSH_TIMED_OUT);
                return Err(StoreError::new("persistence flush timed out"));
            }
            state = self
                .owner
                .lane
                .wake
                .wait_timeout(state, remaining)
                .map_err(|_| StoreError::poisoned())?
                .0;
        }
    }
    fn mutate(&self, change: impl FnOnce(&mut State) -> bool) -> Result<(), StoreError> {
        let mut state = self
            .owner
            .lane
            .state
            .lock()
            .map_err(|_| StoreError::poisoned())?;
        if !change(&mut state) {
            return Ok(());
        }
        if state.work.generation > state.work.completed_generation {
            state.work.writes_coalesced += 1;
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::WRITES_COALESCED);
        }
        state.work.generation += 1;
        nana_diagnostics::metric!(
            nana_diagnostics::framework::persistence::PENDING_GENERATION,
            state.work.generation
        );
        let now = Instant::now();
        let first = *state.first_dirty.get_or_insert(now);
        state.deadline =
            Some((now + Duration::from_millis(250)).min(first + Duration::from_secs(2)));
        self.owner.lane.wake.notify_all();
        Ok(())
    }
}
impl KvBackend for PersistenceCoordinator {
    fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .owner
            .lane
            .state
            .lock()
            .map_err(|_| StoreError::poisoned())?
            .entries
            .get(key)
            .cloned())
    }
    fn keys(&self) -> Result<Vec<String>, StoreError> {
        Ok(self
            .owner
            .lane
            .state
            .lock()
            .map_err(|_| StoreError::poisoned())?
            .entries
            .keys()
            .cloned()
            .collect())
    }
    fn set(&self, key: &str, value: String) -> Result<(), StoreError> {
        self.mutate(|state| {
            if let Some(current) = state.entries.get_mut(key) {
                if *current == value {
                    return false;
                }
                state.entries_bytes =
                    state.entries_bytes - current.len() as u64 + value.len() as u64;
                *current = value.clone();
            } else {
                state.entries_bytes += key.len() as u64 + value.len() as u64;
                state.entries.insert(key.into(), value.clone());
            }
            state.pending_ops.insert(key.into(), Some(value));
            true
        })
    }
    fn remove(&self, key: &str) -> Result<(), StoreError> {
        self.mutate(|state| {
            let Some(removed) = state.entries.remove(key) else {
                return false;
            };
            state.entries_bytes -= key.len() as u64 + removed.len() as u64;
            state.pending_ops.insert(key.into(), None);
            true
        })
    }
    fn clear(&self) -> Result<(), StoreError> {
        self.mutate(|state| {
            if state.entries.is_empty() {
                return false;
            }
            state.entries.clear();
            state.entries_bytes = 0;
            state.pending_clear = true;
            state.pending_ops.clear();
            true
        })
    }
    fn flush(&self) -> Result<(), StoreError> {
        self.flush_timeout(Duration::from_secs(2))
    }
    fn flush_soon(&self) -> Result<(), StoreError> {
        let mut state = self
            .owner
            .lane
            .state
            .lock()
            .map_err(|_| StoreError::poisoned())?;
        if state.work.completed_generation < state.work.generation {
            state.force = true;
            self.owner.lane.wake.notify_all();
        }
        Ok(())
    }
}
impl Drop for PersistenceCoordinator {
    fn drop(&mut self) {
        {
            // Under the registry lock, as in `new`: a host attaching now
            // either sees this owner still running or sees it stopping.
            let _known = registry().lock().unwrap_or_else(|e| e.into_inner());
            if self.owner.hosts.fetch_sub(1, Ordering::AcqRel) != 1 {
                return;
            }
            self.owner.stopping.store(true, Ordering::Release);
        }
        {
            let mut state = self
                .owner
                .lane
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state.stop = true;
            state.force = true;
        }
        self.owner.lane.wake.notify_all();
        let deadline = Instant::now() + Duration::from_secs(2);
        if self.flush_timeout(Duration::from_secs(2)).is_ok() {
            // The last write landed; the worker exits right after. Wait for
            // that too (it is no IO), so a coordinator made on this backend
            // next finds it finished instead of stopping.
            let mut state = self
                .owner
                .lane
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            while !self.owner.finished.load(Ordering::Acquire) {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                state = self
                    .owner
                    .lane
                    .wake
                    .wait_timeout(state, left)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        }
        if self.owner.finished.load(Ordering::Acquire) {
            let mut known = registry().lock().unwrap_or_else(|e| e.into_inner());
            if known
                .get(&self.owner.identity)
                .is_some_and(|registered| Arc::ptr_eq(registered, &self.owner))
            {
                known.remove(&self.owner.identity);
            }
        }
    }
}
fn run(owner: Arc<Owner>, backend: SharedStore) {
    let lane = owner.lane.clone();
    loop {
        let (pending_clear, pending_ops, snapshot_bytes, generation, stopping) = {
            let mut state = lane.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if state.work.generation == state.work.completed_generation {
                    if state.stop {
                        // The owner remains registered until this point so a
                        // new host cannot race the worker's final exit.
                        finish_owner(&owner);
                        lane.wake.notify_all();
                        return;
                    }
                    state = lane.wake.wait(state).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                if !state.force && !state.stop {
                    let wait = state
                        .deadline
                        .unwrap_or_else(Instant::now)
                        .saturating_duration_since(Instant::now());
                    if !wait.is_zero() {
                        state = lane
                            .wake
                            .wait_timeout(state, wait)
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                        continue;
                    }
                }
                break;
            }
            state.force = false;
            state.first_dirty = None;
            state.deadline = None;
            state.work.writes_started += 1;
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::WRITES_STARTED);
            (
                std::mem::take(&mut state.pending_clear),
                std::mem::take(&mut state.pending_ops),
                state.entries_bytes,
                state.work.generation,
                state.stop,
            )
        };
        let started = Instant::now();
        let result = (|| {
            if pending_clear {
                backend.clear()?;
            }
            for (key, value) in &pending_ops {
                match value {
                    Some(value) => backend.set(key, value.clone())?,
                    None => backend.remove(key)?,
                }
            }
            backend.flush()
        })();
        let mut state = lane.state.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(()) => {
                state.work.completed_generation = generation;
                state.stalled = false;
                state.work.writes_completed += 1;
                let stats = backend.last_flush_stats().unwrap_or(FlushStats {
                    encoded_bytes: snapshot_bytes,
                    written_bytes: snapshot_bytes,
                });
                nana_diagnostics::metric!(
                    nana_diagnostics::framework::persistence::WRITES_COMPLETED
                );
                nana_diagnostics::metric!(
                    nana_diagnostics::framework::persistence::BYTES_WRITTEN,
                    stats.written_bytes
                );
                nana_diagnostics::metric!(
                    nana_diagnostics::framework::persistence::ENCODED_BYTES,
                    stats.encoded_bytes
                );
                nana_diagnostics::metric!(
                    nana_diagnostics::framework::persistence::FLUSH_NS,
                    started.elapsed()
                );
                state.error = None;
            }
            Err(error) => {
                // Re-queue failed ops beneath any newer writes so recovery retries them.
                if !state.pending_clear {
                    if pending_clear {
                        state.pending_clear = true;
                    }
                    for (key, value) in pending_ops {
                        state.pending_ops.entry(key).or_insert(value);
                    }
                }
                // The write a wait timed out on has ended: later waits retry
                // and report this error instead of timing out at once.
                state.stalled = false;
                state.work.failures += 1;
                state.error = Some(error);
                nana_diagnostics::event!(nana_diagnostics::framework::persistence::FAILURE);
                state.deadline = Some(Instant::now() + Duration::from_secs(2));
            }
        }
        lane.wake.notify_all();
        if stopping && state.error.is_some() {
            finish_owner(&owner);
            lane.wake.notify_all();
            return;
        }
    }
}

fn finish_owner(owner: &Arc<Owner>) {
    owner.finished.store(true, Ordering::Release);
    let mut known = registry().lock().unwrap_or_else(|e| e.into_inner());
    if known
        .get(&owner.identity)
        .is_some_and(|registered| Arc::ptr_eq(registered, owner))
    {
        known.remove(&owner.identity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::{KvBackend, RestorationPath, ViewStateStore, memory_store, shared_store};
    use crate::{FileStore, WindowDescriptor, WindowGeometry, persist_live_window_geometry};
    #[test]
    fn bursts_coalesce_and_idle_does_no_work() {
        for count in [100, 1000] {
            let backend = memory_store();
            let lane = PersistenceCoordinator::new(backend.clone()).unwrap();
            for i in 0..count {
                lane.set("window", i.to_string()).unwrap();
            }
            lane.flush_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(
                backend.get("window").unwrap(),
                Some((count - 1).to_string())
            );
            assert_eq!(lane.work().writes_started, 1);
            assert_eq!(lane.work().writes_completed, 1);
            let settled = lane.work();
            lane.set("window", (count - 1).to_string()).unwrap();
            lane.flush_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(lane.work().writes_started, settled.writes_started);
        }
    }

    #[test]
    fn geometry_persistence_storm_never_flushes_synchronously_and_coalesces_file_writes() {
        let dir = std::env::temp_dir().join(format!(
            "nana-persistence-storm-{}-{}",
            std::process::id(),
            unique_test_id()
        ));
        let file_store = shared_store(FileStore::open(&dir).unwrap());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let backend = shared_store(Blocked {
            store: file_store,
            entered: entered_tx,
            release: Mutex::new(release_rx),
            release_once: true,
            released: AtomicBool::new(false),
        });
        let lane = Arc::new(PersistenceCoordinator::new(backend).unwrap());
        let mut settings = WindowDescriptor::new("storm");
        settings.persist_key = Some("main".into());
        let store = ViewStateStore::new(lane.clone(), RestorationPath::root());

        persist_live_window_geometry(&store, &settings, &storm_geometry(0), None, false, false)
            .unwrap();
        let flushing = Arc::clone(&lane);
        let waiter = std::thread::spawn(move || flushing.flush_timeout(Duration::from_secs(2)));
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let started = Instant::now();
        for step in 1..=64 {
            persist_live_window_geometry(
                &store,
                &settings,
                &storm_geometry(step),
                None,
                false,
                false,
            )
            .unwrap();
        }
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "geometry persistence synchronously waited for FileStore flush"
        );

        release_tx.send(()).unwrap();
        waiter.join().unwrap().unwrap();
        lane.flush_timeout(Duration::from_secs(2)).unwrap();
        let work = lane.work();
        assert!(work.writes_coalesced >= 64);
        assert!(work.writes_started <= 2);
        assert_eq!(work.writes_started, work.writes_completed);
        let reopened = FileStore::open(&dir).unwrap();
        let restored = ViewStateStore::new(shared_store(reopened), RestorationPath::root());
        let persisted = crate::PersistedWindowGeometry::load(&restored, "main")
            .unwrap()
            .unwrap();
        assert_eq!(persisted.x, 64.0);
        assert_eq!(persisted.y, -64.0);
        assert_eq!(persisted.width, 864.0);
        assert_eq!(persisted.height, 664.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn storm_geometry(step: u32) -> WindowGeometry {
        WindowGeometry {
            logical_position: Some((step as f32, -(step as f32))),
            logical_size: (800.0 + step as f32, 600.0 + step as f32),
            ..WindowGeometry::default()
        }
    }

    fn unique_test_id() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    #[test]
    fn dropping_flushes_latest_generation() {
        let backend = memory_store();
        {
            let lane = PersistenceCoordinator::new(backend.clone()).unwrap();
            lane.set("last", "saved".into()).unwrap();
        }
        assert_eq!(backend.get("last").unwrap().as_deref(), Some("saved"));
    }
    #[test]
    fn hosts_sharing_a_backend_share_one_snapshot_and_worker() {
        let backend = memory_store();
        let first = PersistenceCoordinator::new(backend.clone()).unwrap();
        let second = PersistenceCoordinator::new(backend.clone()).unwrap();
        first.set("profile/a", "one".into()).unwrap();
        second.set("profile/b", "two".into()).unwrap();
        assert_eq!(first.work().generation, 2);
        drop(first);
        second.flush_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(backend.get("profile/a").unwrap().as_deref(), Some("one"));
        assert_eq!(backend.get("profile/b").unwrap().as_deref(), Some("two"));
        assert_eq!(second.work().writes_started, 1);
    }
    #[test]
    fn stopping_backend_cannot_be_taken_over_during_final_flush() {
        let backend = memory_store();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let shared = shared_store(Blocked {
            store: backend,
            entered: entered_tx,
            release: Mutex::new(release_rx),
            release_once: false,
            released: AtomicBool::new(false),
        });
        let lane = PersistenceCoordinator::new(shared.clone()).unwrap();
        lane.set("key", "value".into()).unwrap();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(lane);
            done_tx.send(()).unwrap();
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(PersistenceCoordinator::new(shared.clone()).is_err());
        release_tx.send(()).unwrap();
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(PersistenceCoordinator::new(shared).is_ok());
    }
    #[derive(Debug)]
    struct Failing {
        store: SharedStore,
        fail: Arc<AtomicBool>,
    }
    impl KvBackend for Failing {
        fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
            self.store.get(key)
        }
        fn set(&self, key: &str, value: String) -> Result<(), StoreError> {
            self.store.set(key, value)
        }
        fn remove(&self, key: &str) -> Result<(), StoreError> {
            self.store.remove(key)
        }
        fn clear(&self) -> Result<(), StoreError> {
            self.store.clear()
        }
        fn keys(&self) -> Result<Vec<String>, StoreError> {
            self.store.keys()
        }
        fn flush(&self) -> Result<(), StoreError> {
            if self.fail.load(Ordering::Acquire) {
                Err(StoreError::new("injected persistence failure"))
            } else {
                self.store.flush()
            }
        }
    }
    #[test]
    fn failed_write_keeps_memory_and_retries_after_recovery() {
        let backend = memory_store();
        let fail = Arc::new(AtomicBool::new(true));
        let shared = shared_store(Failing {
            store: backend.clone(),
            fail: fail.clone(),
        });
        let lane = PersistenceCoordinator::new(shared).unwrap();
        lane.set("latest", "memory-value".into()).unwrap();
        assert!(lane.flush_timeout(Duration::from_secs(2)).is_err());
        assert_eq!(lane.get("latest").unwrap().as_deref(), Some("memory-value"));
        assert_eq!(lane.work().failures, 1);
        fail.store(false, Ordering::Release);
        lane.flush_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            backend.get("latest").unwrap().as_deref(),
            Some("memory-value")
        );
        assert_eq!(lane.work().completed_generation, 1);
    }
    #[test]
    fn a_timed_out_wait_does_not_block_again_until_the_write_lands() {
        let memory = memory_store();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let backend = shared_store(Blocked {
            store: memory.clone(),
            entered: entered_tx,
            release: Mutex::new(release_rx),
            release_once: true,
            released: AtomicBool::new(false),
        });
        let lane = PersistenceCoordinator::new(backend).unwrap();
        lane.set("key", "value".into()).unwrap();
        // flush_soon starts the write and returns while the IO is blocked.
        let started = Instant::now();
        lane.flush_soon().unwrap();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(started.elapsed() < Duration::from_millis(200));
        assert!(lane.flush_timeout(Duration::from_millis(50)).is_err());
        // The same stuck write: the next bounded wait returns at once.
        let started = Instant::now();
        assert!(lane.flush_timeout(Duration::from_secs(2)).is_err());
        assert!(started.elapsed() < Duration::from_millis(200));
        release_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while lane.work().writes_completed == 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(memory.get("key").unwrap().as_deref(), Some("value"));
        // Once it lands, waits block again for new writes.
        lane.set("key", "next".into()).unwrap();
        lane.flush_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(memory.get("key").unwrap().as_deref(), Some("next"));
    }
    #[test]
    fn a_failed_write_after_a_timed_out_wait_is_retried_by_the_next_wait() {
        let memory = memory_store();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let backend = shared_store(BlockedThenFails {
            store: memory.clone(),
            entered: entered_tx,
            release: Mutex::new(release_rx),
            failed: AtomicBool::new(false),
        });
        let lane = PersistenceCoordinator::new(backend).unwrap();
        lane.set("key", "value".into()).unwrap();
        lane.flush_soon().unwrap();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(lane.flush_timeout(Duration::from_millis(20)).is_err());
        release_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while lane.work().failures == 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(lane.work().failures, 1);
        lane.flush_timeout(Duration::from_secs(2))
            .expect("the next wait retries the failed write");
        assert_eq!(memory.get("key").unwrap().as_deref(), Some("value"));
    }
    #[derive(Debug)]
    struct BlockedThenFails {
        store: SharedStore,
        entered: std::sync::mpsc::Sender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
        failed: AtomicBool,
    }
    impl KvBackend for BlockedThenFails {
        fn get(&self, k: &str) -> Result<Option<String>, StoreError> {
            self.store.get(k)
        }
        fn set(&self, k: &str, v: String) -> Result<(), StoreError> {
            self.store.set(k, v)
        }
        fn remove(&self, k: &str) -> Result<(), StoreError> {
            self.store.remove(k)
        }
        fn clear(&self) -> Result<(), StoreError> {
            self.store.clear()
        }
        fn keys(&self) -> Result<Vec<String>, StoreError> {
            self.store.keys()
        }
        fn flush(&self) -> Result<(), StoreError> {
            if self.failed.swap(true, Ordering::AcqRel) {
                return self.store.flush();
            }
            self.entered.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            Err(StoreError::new("disk full"))
        }
    }
    #[test]
    fn a_coordinator_made_right_after_the_last_one_drops_attaches() {
        let backend = memory_store();
        for round in 0..50 {
            let lane = PersistenceCoordinator::new(backend.clone()).unwrap();
            lane.set("round", round.to_string()).unwrap();
            drop(lane);
        }
        let lane = PersistenceCoordinator::new(backend.clone()).unwrap();
        assert_eq!(lane.get("round").unwrap().as_deref(), Some("49"));
    }
    #[derive(Debug)]
    struct Blocked {
        store: SharedStore,
        entered: std::sync::mpsc::Sender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
        release_once: bool,
        released: AtomicBool,
    }
    impl KvBackend for Blocked {
        fn get(&self, k: &str) -> Result<Option<String>, StoreError> {
            self.store.get(k)
        }
        fn set(&self, k: &str, v: String) -> Result<(), StoreError> {
            self.store.set(k, v)
        }
        fn remove(&self, k: &str) -> Result<(), StoreError> {
            self.store.remove(k)
        }
        fn clear(&self) -> Result<(), StoreError> {
            self.store.clear()
        }
        fn keys(&self) -> Result<Vec<String>, StoreError> {
            self.store.keys()
        }
        fn flush(&self) -> Result<(), StoreError> {
            self.entered.send(()).unwrap();
            if !self.release_once || !self.released.swap(true, Ordering::AcqRel) {
                self.release.lock().unwrap().recv().unwrap();
            }
            self.store.flush()
        }
    }
    #[test]
    fn in_flight_write_cannot_acknowledge_newer_state() {
        let backend = memory_store();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let lane = PersistenceCoordinator::new(shared_store(Blocked {
            store: backend.clone(),
            entered: entered_tx,
            release: Mutex::new(release_rx),
            release_once: false,
            released: AtomicBool::new(false),
        }))
        .unwrap();
        lane.set("key", "old".into()).unwrap();
        assert!(lane.flush_timeout(Duration::from_millis(10)).is_err());
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        lane.set("key", "new".into()).unwrap();
        assert_eq!(lane.get("key").unwrap().as_deref(), Some("new"));
        release_tx.send(()).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(lane.work().completed_generation, 1);
        release_tx.send(()).unwrap();
        lane.flush_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(backend.get("key").unwrap().as_deref(), Some("new"));
        assert_eq!(lane.work().completed_generation, 2);
    }
}
