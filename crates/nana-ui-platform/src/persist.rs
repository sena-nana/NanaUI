//! Persistence backend, view-state scoping, and file-backed [`KvBackend`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// Reserved physical namespace for application `localStorage` entries.
pub const APP_STORAGE_PREFIX: &str = "nana.app.";
/// Reserved physical namespace for canonical framework view state.
pub const VIEW_STATE_PREFIX: &str = "nana.view.v1.";
/// Reserved physical namespace for application/user settings.
pub const SETTINGS_PREFIX: &str = "nana.settings.v1.";

/// Stable scope component; serialized as an opaque string, never an Entity.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct RestorationScopeId(String);
impl RestorationScopeId {
    pub fn new(value: impl Into<String>) -> Result<Self, StoreError> {
        let value = value.into();
        if value.is_empty() || value.contains('\0') {
            return Err(StoreError::new("invalid restoration scope"));
        }
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl<'de> Deserialize<'de> for RestorationScopeId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::new(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}
pub type RestorationKey = RestorationScopeId;
pub type ViewStateSchemaVersion = u32;

/// Structural path encoding keeps arbitrary user keys and sibling scopes distinct.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RestorationPath(Vec<RestorationScopeId>);
impl RestorationPath {
    pub fn new(parts: impl IntoIterator<Item = RestorationScopeId>) -> Self {
        Self(parts.into_iter().collect())
    }
    pub fn root() -> Self {
        Self::default()
    }
    pub fn push(&self, part: RestorationScopeId) -> Self {
        let mut next = self.0.clone();
        next.push(part);
        Self(next)
    }
    pub fn key(&self) -> String {
        self.0
            .iter()
            .map(|p| format!("{}:{}", p.0.len(), p.0))
            .collect()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewStateEnvelope {
    pub schema_version: ViewStateSchemaVersion,
    pub payload: String,
}

#[derive(Debug, PartialEq, Eq)]
enum ViewStateRead {
    Missing,
    Valid(String),
    Invalid,
}

/// Frontend capability: no access to raw physical keys or backend flush.
#[derive(Debug, Clone)]
pub struct LocalStorageAdapter {
    backend: SharedStore,
}
impl LocalStorageAdapter {
    pub fn new(backend: SharedStore) -> Self {
        Self { backend }
    }
    fn physical(key: &str) -> String {
        format!("{APP_STORAGE_PREFIX}{key}")
    }
    pub fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.backend.get(&Self::physical(key))
    }
    pub fn set(&self, key: &str, value: String) -> Result<(), StoreError> {
        self.backend.set(&Self::physical(key), value)
    }
    pub fn remove(&self, key: &str) -> Result<(), StoreError> {
        self.backend.remove(&Self::physical(key))
    }
    pub fn clear(&self) -> Result<(), StoreError> {
        for key in self.keys()? {
            self.remove(&key)?;
        }
        Ok(())
    }
    pub fn keys(&self) -> Result<Vec<String>, StoreError> {
        Ok(self
            .backend
            .keys()?
            .into_iter()
            .filter_map(|k| k.strip_prefix(APP_STORAGE_PREFIX).map(ToOwned::to_owned))
            .collect())
    }
}

/// Canonical view-state capability, independently scoped from settings and app KV.
#[derive(Debug, Clone)]
pub struct ViewStateStore {
    backend: SharedStore,
    scope: RestorationPath,
}
impl ViewStateStore {
    pub fn new(backend: SharedStore, scope: RestorationPath) -> Self {
        Self { backend, scope }
    }
    pub fn scope(&self) -> &RestorationPath {
        &self.scope
    }
    fn physical(&self, path: &RestorationPath) -> String {
        format!("{VIEW_STATE_PREFIX}{}/{}", self.scope.key(), path.key())
    }
    pub fn child(&self, part: RestorationScopeId) -> Self {
        Self::new(Arc::clone(&self.backend), self.scope.push(part))
    }
    fn read_state(
        &self,
        path: &RestorationPath,
        version: u32,
    ) -> Result<ViewStateRead, StoreError> {
        let key = self.physical(path);
        let Some(raw) = self.backend.get(&key)? else {
            return Ok(ViewStateRead::Missing);
        };
        match serde_json::from_str::<ViewStateEnvelope>(&raw) {
            Ok(v) if v.schema_version == version => Ok(ViewStateRead::Valid(v.payload)),
            Ok(_) => {
                nana_diagnostics::metric!(
                    nana_diagnostics::framework::persistence::SCHEMA_MISMATCHES
                );
                self.backend.remove(&key)?;
                Ok(ViewStateRead::Invalid)
            }
            _ => {
                nana_diagnostics::metric!(nana_diagnostics::framework::persistence::CORRUPTIONS);
                self.backend.remove(&key)?;
                Ok(ViewStateRead::Invalid)
            }
        }
    }
    pub fn read(&self, path: &RestorationPath, version: u32) -> Result<Option<String>, StoreError> {
        match self.read_state(path, version)? {
            ViewStateRead::Missing => {
                nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_MISSES);
                Ok(None)
            }
            ViewStateRead::Valid(payload) => {
                nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_HITS);
                Ok(Some(payload))
            }
            ViewStateRead::Invalid => {
                nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_MISSES);
                Ok(None)
            }
        }
    }
    pub fn write(
        &self,
        path: &RestorationPath,
        schema_version: u32,
        payload: String,
    ) -> Result<(), StoreError> {
        let value = serde_json::to_string(&ViewStateEnvelope {
            schema_version,
            payload,
        })
        .map_err(|e| StoreError::new(e.to_string()))?;
        self.backend.set(&self.physical(path), value)
    }
    pub fn remove(&self, path: &RestorationPath) -> Result<(), StoreError> {
        self.backend.remove(&self.physical(path))
    }
    /// Remove the view state of this scope and every scope below it.
    ///
    /// Scope keys are length-prefixed segments (`7:profile`, then `1:a` for a
    /// child), so a descendant's key always starts with this scope's key and
    /// no unrelated scope's key can.
    pub fn reset_scope(&self) -> Result<(), StoreError> {
        let prefix = format!("{VIEW_STATE_PREFIX}{}", self.scope.key());
        for key in self
            .backend
            .keys()?
            .into_iter()
            .filter(|key| key.starts_with(&prefix))
        {
            self.backend.remove(&key)?;
        }
        Ok(())
    }
    /// Import a legacy value only after its domain codec accepts it. Canonical
    /// data wins, including a damaged canonical entry (never resurrect legacy).
    pub fn restore<T>(
        &self,
        kind: &str,
        key: &str,
        version: u32,
        decode: impl Fn(&str) -> Option<T>,
    ) -> Result<Option<T>, StoreError> {
        let path =
            RestorationPath::new([RestorationScopeId::new(kind)?, RestorationKey::new(key)?]);
        let legacy = format!("nana.{kind}.{key}");
        match self.read_state(&path, version)? {
            ViewStateRead::Valid(raw) => {
                let result = decode(&raw);
                if result.is_some() {
                    nana_diagnostics::metric!(
                        nana_diagnostics::framework::persistence::RESTORE_HITS
                    );
                } else {
                    self.remove(&path)?;
                    nana_diagnostics::metric!(
                        nana_diagnostics::framework::persistence::CORRUPTIONS
                    );
                    nana_diagnostics::metric!(
                        nana_diagnostics::framework::persistence::RESTORE_MISSES
                    );
                }
                self.backend.remove(&legacy)?;
                return Ok(result);
            }
            ViewStateRead::Invalid => {
                nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_MISSES);
                self.backend.remove(&legacy)?;
                return Ok(None);
            }
            ViewStateRead::Missing => {}
        }
        let Some(raw) = self.backend.get(&legacy)? else {
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_MISSES);
            return Ok(None);
        };
        let result = decode(&raw);
        if result.is_some() {
            self.write(&path, version, raw)?;
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::MIGRATIONS);
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_HITS);
        } else {
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::CORRUPTIONS);
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_MISSES);
        }
        self.backend.remove(&legacy)?;
        Ok(result)
    }
    pub fn save(
        &self,
        kind: &str,
        key: &str,
        version: u32,
        payload: String,
    ) -> Result<(), StoreError> {
        let path =
            RestorationPath::new([RestorationScopeId::new(kind)?, RestorationKey::new(key)?]);
        self.write(&path, version, payload)?;
        self.backend.remove(&format!("nana.{kind}.{key}"))
    }
}

/// User/application settings are not restoration data.
#[derive(Debug, Clone)]
pub struct AppSettings {
    backend: SharedStore,
}
impl AppSettings {
    pub fn new(backend: SharedStore) -> Self {
        Self { backend }
    }
    pub fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.backend.get(&format!("{SETTINGS_PREFIX}{key}"))
    }
    pub fn set(&self, key: &str, value: String) -> Result<(), StoreError> {
        self.backend.set(&format!("{SETTINGS_PREFIX}{key}"), value)
    }
    pub fn restore_appearance<T>(
        &self,
        key: &str,
        decode: impl Fn(&str) -> Option<T>,
    ) -> Result<Option<T>, StoreError> {
        let legacy = format!("nana.appearance.{key}");
        if let Some(raw) = self.get(key)? {
            self.backend.remove(&legacy)?;
            let result = decode(&raw);
            if result.is_some() {
                nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_HITS);
            } else {
                self.backend.remove(&format!("{SETTINGS_PREFIX}{key}"))?;
                nana_diagnostics::metric!(nana_diagnostics::framework::persistence::CORRUPTIONS);
                nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_MISSES);
            }
            return Ok(result);
        }
        let Some(raw) = self.backend.get(&legacy)? else {
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_MISSES);
            return Ok(None);
        };
        let result = decode(&raw);
        if result.is_some() {
            self.set(key, raw)?;
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::MIGRATIONS);
        }
        if result.is_some() {
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_HITS);
        } else {
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::CORRUPTIONS);
            nana_diagnostics::metric!(nana_diagnostics::framework::persistence::RESTORE_MISSES);
        }
        self.backend.remove(&legacy)?;
        Ok(result)
    }
}

/// Failure from a [`KvBackend`] operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    pub message: String,
}

impl StoreError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn poisoned() -> Self {
        Self::new("persistent store poisoned")
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for StoreError {}

/// UTF-8 physical string map. Frontend `localStorage` access is restricted to
/// [`APP_STORAGE_PREFIX`] by [`LocalStorageAdapter`]; framework capabilities
/// use [`ViewStateStore`] and [`AppSettings`] instead.
pub trait KvBackend: Send + Sync + fmt::Debug {
    fn get(&self, key: &str) -> Result<Option<String>, StoreError>;
    fn set(&self, key: &str, value: String) -> Result<(), StoreError>;
    fn remove(&self, key: &str) -> Result<(), StoreError>;
    fn clear(&self) -> Result<(), StoreError>;
    fn keys(&self) -> Result<Vec<String>, StoreError>;
    fn flush(&self) -> Result<(), StoreError>;

    /// Ask for pending writes to reach storage soon, without waiting for
    /// them. Backends that write asynchronously start a write and return;
    /// the default is a plain [`Self::flush`].
    fn flush_soon(&self) -> Result<(), StoreError> {
        self.flush()
    }

    /// Statistics for the most recent successful flush, when the backend can
    /// report its encoded and physical write sizes precisely.
    fn last_flush_stats(&self) -> Option<FlushStats> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlushStats {
    pub encoded_bytes: u64,
    pub written_bytes: u64,
}

/// Shared store handle installed into host APIs and `RuntimeProgramContext`.
pub type SharedStore = Arc<dyn KvBackend>;

/// Wrap any [`KvBackend`] for injection.
pub fn shared_store<S: KvBackend + 'static>(store: S) -> SharedStore {
    Arc::new(store)
}

/// The store as an application program sees it (`RuntimeProgramContext::store`).
///
/// Reads and writes pass through. `flush` only asks for an early write and
/// never waits, so program code on the UI thread cannot block on disk; the
/// host keeps the bounded shutdown flush. `clear` removes the program's own
/// keys and leaves the framework's namespaces (window geometry, view state,
/// settings, script localStorage) alone.
#[derive(Debug)]
pub struct ProgramStore(SharedStore);

impl ProgramStore {
    pub fn share(inner: SharedStore) -> SharedStore {
        Arc::new(Self(inner))
    }
}

impl KvBackend for ProgramStore {
    fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.0.get(key)
    }
    fn set(&self, key: &str, value: String) -> Result<(), StoreError> {
        self.0.set(key, value)
    }
    fn remove(&self, key: &str) -> Result<(), StoreError> {
        self.0.remove(key)
    }
    fn clear(&self) -> Result<(), StoreError> {
        for key in self.0.keys()? {
            let framework = [
                "nana.dock.",
                "nana.appearance.",
                "nana.window.",
                APP_STORAGE_PREFIX,
                VIEW_STATE_PREFIX,
                SETTINGS_PREFIX,
            ]
            .iter()
            .any(|prefix| key.starts_with(prefix));
            if !framework {
                self.0.remove(&key)?;
            }
        }
        Ok(())
    }
    fn keys(&self) -> Result<Vec<String>, StoreError> {
        self.0.keys()
    }
    fn flush(&self) -> Result<(), StoreError> {
        self.0.flush_soon()
    }
    fn flush_soon(&self) -> Result<(), StoreError> {
        self.0.flush_soon()
    }
}

/// Default memory-only store. Values vanish when the last handle is dropped.
pub fn memory_store() -> SharedStore {
    shared_store(MemoryStore::new())
}

/// In-process [`KvBackend`]. Default when the host does not inject one.
#[derive(Debug, Default)]
pub struct MemoryStore {
    entries: Mutex<BTreeMap<String, String>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl KvBackend for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        let entries = self.entries.lock().map_err(|_| StoreError::poisoned())?;
        Ok(entries.get(key).cloned())
    }

    fn set(&self, key: &str, value: String) -> Result<(), StoreError> {
        let mut entries = self.entries.lock().map_err(|_| StoreError::poisoned())?;
        if entries.get(key).is_some_and(|current| current == &value) {
            return Ok(());
        }
        entries.insert(key.to_string(), value);
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<(), StoreError> {
        let mut entries = self.entries.lock().map_err(|_| StoreError::poisoned())?;
        entries.remove(key);
        Ok(())
    }

    fn clear(&self) -> Result<(), StoreError> {
        let mut entries = self.entries.lock().map_err(|_| StoreError::poisoned())?;
        entries.clear();
        Ok(())
    }

    fn keys(&self) -> Result<Vec<String>, StoreError> {
        let entries = self.entries.lock().map_err(|_| StoreError::poisoned())?;
        Ok(entries.keys().cloned().collect())
    }

    fn flush(&self) -> Result<(), StoreError> {
        Ok(())
    }
}

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const STORAGE_FILE: &str = "local-storage.bin";
const STORAGE_MAGIC: &[u8; 4] = b"NANA";
const STORAGE_VERSION: u8 = 2;

/// One binary map file (`local-storage.bin`) inside a host-chosen directory.
#[derive(Debug)]
pub struct FileStore {
    dir: PathBuf,
    cache: Mutex<StoreCache>,
    flush: Mutex<()>,
    last_flush: Mutex<Option<FlushStats>>,
}

#[derive(Debug, Default)]
struct StoreCache {
    entries: BTreeMap<String, String>,
    dirty: bool,
    loaded: bool,
    generation: u64,
}

impl FileStore {
    /// Create or open a directory holding `local-storage.bin`.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(|error| StoreError::new(error.to_string()))?;
        let store = Self {
            dir,
            cache: Mutex::new(StoreCache::default()),
            flush: Mutex::new(()),
            last_flush: Mutex::new(None),
        };
        store.load(&mut *store.cache.lock().map_err(|_| StoreError::poisoned())?)?;
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self) -> PathBuf {
        self.dir.join(STORAGE_FILE)
    }

    fn load(&self, cache: &mut StoreCache) -> Result<(), StoreError> {
        if cache.loaded {
            return Ok(());
        }
        let path = self.path();
        let loaded = match fs::read(&path) {
            Ok(raw) => match decode_map(&raw) {
                Some(entries) => StoreCache {
                    entries,
                    dirty: raw.get(4) == Some(&1),
                    loaded: true,
                    generation: 1,
                },
                None => {
                    // Kept aside for inspection; the application starts from
                    // empty storage rather than failing.
                    nana_diagnostics::metric!(
                        nana_diagnostics::framework::persistence::CORRUPTIONS
                    );
                    let _ = replace_file(&path, &path.with_extension("bin.corrupt"));
                    StoreCache {
                        entries: BTreeMap::new(),
                        dirty: false,
                        loaded: true,
                        generation: 1,
                    }
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => StoreCache {
                entries: BTreeMap::new(),
                dirty: false,
                loaded: true,
                generation: 1,
            },
            Err(error) => return Err(StoreError::new(error.to_string())),
        };
        let _ = fs::remove_file(tmp_path(&path));
        *cache = loaded;
        Ok(())
    }

    fn write_payload(path: &Path, payload: &[u8]) -> Result<FlushStats, StoreError> {
        let stats = FlushStats {
            encoded_bytes: payload.len() as u64,
            written_bytes: payload.len() as u64,
        };
        let tmp = tmp_path(path);
        if let Err(error) = (|| -> Result<(), StoreError> {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp)
                .map_err(|error| StoreError::new(error.to_string()))?;
            file.write_all(payload)
                .map_err(|error| StoreError::new(error.to_string()))?;
            file.sync_all()
                .map_err(|error| StoreError::new(error.to_string()))?;
            Ok(())
        })() {
            let _ = fs::remove_file(&tmp);
            return Err(error);
        }
        replace_file(&tmp, path)?;
        Ok(stats)
    }
}

impl KvBackend for FileStore {
    fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        let mut cache = self.cache.lock().map_err(|_| StoreError::poisoned())?;
        self.load(&mut cache)?;
        Ok(cache.entries.get(key).cloned())
    }

    fn set(&self, key: &str, value: String) -> Result<(), StoreError> {
        let mut cache = self.cache.lock().map_err(|_| StoreError::poisoned())?;
        self.load(&mut cache)?;
        if cache
            .entries
            .get(key)
            .is_some_and(|current| current == &value)
        {
            return Ok(());
        }
        cache.entries.insert(key.to_string(), value);
        cache.dirty = true;
        cache.generation = cache.generation.wrapping_add(1);
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<(), StoreError> {
        let mut cache = self.cache.lock().map_err(|_| StoreError::poisoned())?;
        self.load(&mut cache)?;
        if cache.entries.remove(key).is_some() {
            cache.dirty = true;
            cache.generation = cache.generation.wrapping_add(1);
        }
        Ok(())
    }

    fn clear(&self) -> Result<(), StoreError> {
        let mut cache = self.cache.lock().map_err(|_| StoreError::poisoned())?;
        self.load(&mut cache)?;
        if !cache.entries.is_empty() {
            cache.entries.clear();
            cache.dirty = true;
            cache.generation = cache.generation.wrapping_add(1);
        }
        Ok(())
    }

    fn keys(&self) -> Result<Vec<String>, StoreError> {
        let mut cache = self.cache.lock().map_err(|_| StoreError::poisoned())?;
        self.load(&mut cache)?;
        Ok(cache.entries.keys().cloned().collect())
    }

    fn flush(&self) -> Result<(), StoreError> {
        let _flush = self.flush.lock().map_err(|_| StoreError::poisoned())?;
        let (path, payload, flushed_generation) = {
            let cache = self.cache.lock().map_err(|_| StoreError::poisoned())?;
            if !cache.loaded || !cache.dirty {
                return Ok(());
            }
            (self.path(), encode_map(&cache.entries)?, cache.generation)
        };
        let stats = Self::write_payload(&path, &payload)?;
        let mut cache = self.cache.lock().map_err(|_| StoreError::poisoned())?;
        if cache.generation == flushed_generation {
            cache.dirty = false;
        }
        *self.last_flush.lock().map_err(|_| StoreError::poisoned())? = Some(stats);
        Ok(())
    }

    fn last_flush_stats(&self) -> Option<FlushStats> {
        self.last_flush.lock().ok().and_then(|stats| *stats)
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    path.with_extension("bin.tmp")
}

fn replace_file(from: &Path, to: &Path) -> Result<(), StoreError> {
    if from == to {
        return Ok(());
    }
    #[cfg(windows)]
    {
        replace_file_windows(from, to)
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to).map_err(|error| StoreError::new(error.to_string()))?;
        // The rename is durable only once the directory entry is: without
        // this a crash can bring back the old file after a reported flush.
        if let Some(dir) = to.parent() {
            let _ = fs::File::open(dir).and_then(|dir| dir.sync_all());
        }
        Ok(())
    }
}

#[cfg(windows)]
fn replace_file_windows(from: &Path, to: &Path) -> Result<(), StoreError> {
    use std::os::windows::ffi::OsStrExt;

    fn wide(path: &Path) -> Result<Vec<u16>, StoreError> {
        let mut buf: Vec<u16> = path.as_os_str().encode_wide().collect();
        if buf.contains(&0) {
            return Err(StoreError::new("path contains NUL"));
        }
        buf.push(0);
        Ok(buf)
    }

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }

    let from_w = wide(from)?;
    let to_w = wide(to)?;
    let ok = unsafe {
        MoveFileExW(
            from_w.as_ptr(),
            to_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        Err(StoreError::new(io::Error::last_os_error().to_string()))
    } else {
        Ok(())
    }
}

fn encode_map(entries: &BTreeMap<String, String>) -> Result<Vec<u8>, StoreError> {
    let count = u32::try_from(entries.len())
        .map_err(|_| StoreError::new("localStorage map has too many keys"))?;
    let mut buf = Vec::new();
    buf.extend_from_slice(STORAGE_MAGIC);
    buf.push(STORAGE_VERSION);
    buf.extend_from_slice(&count.to_le_bytes());
    for (key, value) in entries {
        let key_bytes = key.as_bytes();
        let value_bytes = value.as_bytes();
        let key_len = u32::try_from(key_bytes.len())
            .map_err(|_| StoreError::new("localStorage key is too large"))?;
        let value_len = u32::try_from(value_bytes.len())
            .map_err(|_| StoreError::new("localStorage value is too large"))?;
        buf.extend_from_slice(&key_len.to_le_bytes());
        buf.extend_from_slice(key_bytes);
        buf.extend_from_slice(&value_len.to_le_bytes());
        buf.extend_from_slice(value_bytes);
    }
    Ok(buf)
}

fn decode_map(bytes: &[u8]) -> Option<BTreeMap<String, String>> {
    let mut i: usize = 0;
    let magic_end = i.checked_add(4)?;
    let magic = bytes.get(i..magic_end)?;
    i = magic_end;
    if magic != STORAGE_MAGIC {
        return None;
    }
    let version = *bytes.get(i)?;
    i = i.checked_add(1)?;
    if version != 1 && version != STORAGE_VERSION {
        return None;
    }
    let count = u32_le(bytes, &mut i)?;
    let mut entries = BTreeMap::new();
    for _ in 0..count {
        let key = utf8_len_prefixed(bytes, &mut i)?;
        let value = utf8_len_prefixed(bytes, &mut i)?;
        let key = if version == 1 && !is_legacy_framework_key(&key) {
            format!("{}{key}", APP_STORAGE_PREFIX)
        } else {
            key
        };
        if entries.insert(key, value).is_some() {
            return None;
        }
    }
    if i != bytes.len() {
        return None;
    }
    Some(entries)
}

fn is_legacy_framework_key(key: &str) -> bool {
    key.starts_with("nana.dock.")
        || key.starts_with("nana.appearance.")
        || key.starts_with("nana.window.")
}

fn u32_le(bytes: &[u8], i: &mut usize) -> Option<u32> {
    let end = i.checked_add(4)?;
    let slice = bytes.get(*i..end)?;
    *i = end;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn utf8_len_prefixed(bytes: &[u8], i: &mut usize) -> Option<String> {
    let len = u32_le(bytes, i)? as usize;
    let end = i.checked_add(len)?;
    let slice = bytes.get(*i..end)?;
    *i = end;
    String::from_utf8(slice.to_vec()).ok()
}

pub(crate) fn valid_app_id(app_id: &str) -> bool {
    !app_id.is_empty()
        && !app_id.starts_with(['/', '\\'])
        && !app_id.contains('\0')
        && app_id
            .split(['/', '\\'])
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Host-chosen application data directory. The framework never writes here
/// unless the host opens a [`FileStore`] on the returned path.
///
/// New code should resolve [`crate::ApplicationPaths`] and use its `data`
/// location, which this matches on desktop platforms for installed (not
/// portable) layouts.
///
/// - macOS: `~/Library/Application Support/{app_id}`
/// - Windows: `%APPDATA%/{app_id}`
/// - Linux: `$XDG_DATA_HOME/{app_id}` or `~/.local/share/{app_id}`
/// - Android: `Context.getFilesDir()` (the `app_id` is ignored; the process is
///   already sandboxed)
/// - OHOS: `None`. The sandbox's files directory is only known to the
///   ArkTS `Context`; the host resolves it and opens the store itself.
pub fn app_data_dir(app_id: &str) -> Option<PathBuf> {
    if !valid_app_id(app_id) {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library/Application Support")
                .join(app_id),
        )
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("APPDATA")?;
        Some(PathBuf::from(base).join(app_id))
    }
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            return Some(PathBuf::from(xdg).join(app_id));
        }
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join(".local/share").join(app_id))
    }
    #[cfg(target_os = "android")]
    {
        let _ = app_id;
        android_dir("getFilesDir")
    }
    #[cfg(any(
        target_env = "ohos",
        not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "android"
        ))
    ))]
    {
        let _ = app_id;
        None
    }
}

/// `Context.<method>()` → `File.getAbsolutePath()`, for the `()Ljava/io/File;`
/// directory getters (`getFilesDir`, `getCacheDir`).
#[cfg(target_os = "android")]
pub(crate) fn android_dir(method: &str) -> Option<PathBuf> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| android_dir_inner(method))).ok()?
}

#[cfg(target_os = "android")]
fn android_dir_inner(method: &str) -> Option<PathBuf> {
    use std::mem::ManuallyDrop;

    use jni::JavaVM;
    use jni::objects::{JObject, JString};

    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let context =
        ManuallyDrop::new(unsafe { JObject::from_raw(ctx.context() as jni::sys::jobject) });
    let files = env
        .call_method(&*context, method, "()Ljava/io/File;", &[])
        .ok()?
        .l()
        .ok()?;
    if files.is_null() {
        return None;
    }
    let path = env
        .call_method(files, "getAbsolutePath", "()Ljava/lang/String;", &[])
        .ok()?
        .l()
        .ok()?;
    let path = JString::from(path);
    let path = env.get_string(&path).ok()?;
    Some(PathBuf::from(path.to_str().ok()?))
}

/// Logical window frame recorded under the canonical view-state namespace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedWindowGeometry {
    pub version: u8,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub maximized: bool,
}

impl Default for PersistedWindowGeometry {
    fn default() -> Self {
        Self {
            version: 1,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            maximized: false,
        }
    }
}

impl PersistedWindowGeometry {
    pub fn from_descriptor(settings: &crate::WindowDescriptor) -> Self {
        let (x, y) = settings.initial_position.unwrap_or((0.0, 0.0));
        Self {
            version: 1,
            x,
            y,
            width: settings.initial_size.0,
            height: settings.initial_size.1,
            maximized: settings.maximized,
        }
    }

    pub fn apply(&self, settings: &mut crate::WindowDescriptor) {
        let defaults = Self::from_descriptor(settings);
        if self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
        {
            settings.initial_size = (self.width, self.height);
        }
        if self.x.is_finite() && self.y.is_finite() {
            settings.initial_position = Some((self.x, self.y));
        }
        // maximized on the descriptor's own frame was never a live zoom.
        settings.maximized = self.maximized
            && (self.x, self.y, self.width, self.height)
                != (defaults.x, defaults.y, defaults.width, defaults.height);
    }

    pub fn load(store: &ViewStateStore, key: &str) -> Result<Option<Self>, StoreError> {
        store.restore("window", key, 1, |raw| {
            let v: Self = serde_json::from_str(raw).ok()?;
            (v.version == 1
                && v.width.is_finite()
                && v.height.is_finite()
                && v.width > 0.0
                && v.height > 0.0
                && v.x.is_finite()
                && v.y.is_finite())
            .then_some(v)
        })
    }

    pub fn save(&self, store: &ViewStateStore, key: &str) -> Result<(), StoreError> {
        let json =
            serde_json::to_string(self).map_err(|error| StoreError::new(error.to_string()))?;
        store.save("window", key, 1, json)
    }
}

/// Overlay stored geometry onto a descriptor when `persist_key` is set.
pub fn restore_window_geometry(settings: &mut crate::WindowDescriptor, store: &ViewStateStore) {
    let Some(key) = settings.persist_key.as_deref() else {
        return;
    };
    let Ok(Some(persisted)) = PersistedWindowGeometry::load(store, key) else {
        return;
    };
    persisted.apply(settings);
}

/// Win32 iconic windows often report outer origin near `-32000` before
/// `is_minimized` is true. Real multi-monitor origins never go this far.
fn looks_iconic(geometry: &crate::WindowGeometry) -> bool {
    const ICONIC_ORIGIN: f32 = -16_000.0;
    match geometry.logical_position {
        Some((x, y)) => {
            !x.is_finite() || !y.is_finite() || x <= ICONIC_ORIGIN || y <= ICONIC_ORIGIN
        }
        None => false,
    }
}

/// Record live geometry. Fullscreen and minimized frames are skipped so a
/// later restore does not reopen covering a display or at a minimized origin.
pub fn persist_live_window_geometry(
    store: &ViewStateStore,
    settings: &crate::WindowDescriptor,
    geometry: &crate::WindowGeometry,
    fullscreen: bool,
    minimized: bool,
) -> Result<(), StoreError> {
    let Some(key) = settings.persist_key.as_deref() else {
        return Ok(());
    };
    if fullscreen || minimized || looks_iconic(geometry) {
        return Ok(());
    }
    let mut persisted = PersistedWindowGeometry::load(store, key)?
        .unwrap_or_else(|| PersistedWindowGeometry::from_descriptor(settings));
    if !geometry.maximized {
        if let Some((x, y)) = geometry.logical_position {
            persisted.x = f64::from(x);
            persisted.y = f64::from(y);
        }
        persisted.width = f64::from(geometry.logical_size.0);
        persisted.height = f64::from(geometry.logical_size.1);
    }
    persisted.maximized = geometry.maximized;
    persisted.save(store, key)
}

/// Persistence helpers for [`nana_ui_core::AppearanceSettings`].
pub trait AppearanceSettingsStoreExt {
    /// Write this appearance into the application settings namespace.
    fn save_to_store(&self, store: &AppSettings, key: &str) -> Result<(), StoreError>;

    /// Restore from the application settings namespace. Returns `false` when absent.
    fn restore_from_store(&mut self, store: &AppSettings, key: &str) -> Result<bool, StoreError>;
}

impl AppearanceSettingsStoreExt for nana_ui_core::AppearanceSettings {
    fn save_to_store(&self, store: &AppSettings, key: &str) -> Result<(), StoreError> {
        let json = self
            .to_json()
            .map_err(|error| StoreError::new(error.to_string()))?;
        store.set(key, json)
    }

    fn restore_from_store(&mut self, store: &AppSettings, key: &str) -> Result<bool, StoreError> {
        let Some(restored) =
            store.restore_appearance(key, |raw| serde_json::from_str::<Self>(raw).ok())?
        else {
            return Ok(false);
        };
        *self = restored;
        Ok(true)
    }
}

#[cfg(test)]
mod core_persist_tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip_is_one_map() {
        let store = MemoryStore::new();
        store.set("who", "nana".into()).unwrap();
        store.set("doc", "{\"n\":1}".into()).unwrap();
        assert_eq!(store.get("who").unwrap().as_deref(), Some("nana"));
        assert_eq!(store.get("doc").unwrap().as_deref(), Some("{\"n\":1}"));
        assert_eq!(
            store.keys().unwrap(),
            vec!["doc".to_string(), "who".to_string()]
        );
        store.remove("who").unwrap();
        assert_eq!(store.get("who").unwrap(), None);
        store.set("a", "1".into()).unwrap();
        store.set("nana.dock.gallery", "layout".into()).unwrap();
        store.clear().unwrap();
        assert!(store.keys().unwrap().is_empty());
    }

    #[test]
    fn last_write_wins_on_the_same_key() {
        let store = MemoryStore::new();
        store.set("session", "plain".into()).unwrap();
        store.set("session", "{\"user\":\"nana\"}".into()).unwrap();
        assert_eq!(
            store.get("session").unwrap().as_deref(),
            Some("{\"user\":\"nana\"}")
        );
    }
}

#[cfg(test)]
mod authority_tests {
    use super::*;
    fn path(s: &str) -> RestorationPath {
        RestorationPath::new([RestorationScopeId::new(s).unwrap()])
    }
    #[test]
    fn paths_and_reset_are_structural() {
        let backend = memory_store();
        let root = ViewStateStore::new(backend, RestorationPath::root());
        let a = root.child(RestorationScopeId::new("profile/a").unwrap());
        let b = root
            .child(RestorationScopeId::new("profile").unwrap())
            .child(RestorationScopeId::new("a").unwrap());
        a.write(&path("main"), 1, "a".into()).unwrap();
        b.write(&path("main"), 1, "b".into()).unwrap();
        a.reset_scope().unwrap();
        assert_eq!(b.read(&path("main"), 1).unwrap().as_deref(), Some("b"));
        root.reset_scope().unwrap();
        assert_eq!(b.read(&path("main"), 1).unwrap(), None);
    }
    #[test]
    fn resetting_a_scope_resets_its_children_and_nothing_beside_it() {
        let backend = memory_store();
        let root = ViewStateStore::new(backend, RestorationPath::root());
        let profile = root.child(RestorationScopeId::new("profile").unwrap());
        let child = profile.child(RestorationScopeId::new("a").unwrap());
        // One segment whose text merely starts with the parent's.
        let lookalike = root.child(RestorationScopeId::new("profile1:a").unwrap());
        profile.write(&path("main"), 1, "p".into()).unwrap();
        child.write(&path("main"), 1, "c".into()).unwrap();
        lookalike.write(&path("main"), 1, "l".into()).unwrap();
        profile.reset_scope().unwrap();
        assert_eq!(profile.read(&path("main"), 1).unwrap(), None);
        assert_eq!(child.read(&path("main"), 1).unwrap(), None);
        assert_eq!(
            lookalike.read(&path("main"), 1).unwrap().as_deref(),
            Some("l")
        );
    }
    #[test]
    fn a_program_store_never_clears_framework_keys() {
        let backend = memory_store();
        backend.set("nana.window.main", "w".into()).unwrap();
        backend.set("nana.view.v1./1:x", "v".into()).unwrap();
        backend.set("nana.app.theme", "t".into()).unwrap();
        backend.set("recent-files", "r".into()).unwrap();
        let program = ProgramStore::share(Arc::clone(&backend));
        program.clear().unwrap();
        assert_eq!(
            backend.keys().unwrap().len(),
            3,
            "only the program's own key goes"
        );
        assert_eq!(backend.get("recent-files").unwrap(), None);
    }
    #[test]
    fn migration_is_once_and_bad_entry_is_local() {
        let backend = memory_store();
        backend.set("nana.window.main", "42".into()).unwrap();
        backend.set("nana.window.bad", "bad".into()).unwrap();
        let store = ViewStateStore::new(backend.clone(), RestorationPath::root());
        assert_eq!(
            store
                .restore("window", "main", 1, |s| s.parse::<u32>().ok())
                .unwrap(),
            Some(42)
        );
        assert_eq!(
            store
                .restore("window", "bad", 1, |s| s.parse::<u32>().ok())
                .unwrap(),
            None
        );
        assert_eq!(backend.get("nana.window.main").unwrap(), None);
        backend.set("nana.window.main", "99".into()).unwrap();
        assert_eq!(
            store
                .restore("window", "main", 1, |s| s.parse::<u32>().ok())
                .unwrap(),
            Some(42)
        );
        assert_eq!(
            store
                .restore("window", "main", 2, |s| s.parse::<u32>().ok())
                .unwrap(),
            None
        );
    }
    #[test]
    fn canonical_schema_or_payload_failure_resets_only_that_scope() {
        let backend = memory_store();
        let root = ViewStateStore::new(backend.clone(), RestorationPath::root());
        let first = root.child(RestorationScopeId::new("profile/one").unwrap());
        let second = root.child(RestorationScopeId::new("profile/two").unwrap());
        let state = path("window");
        first.write(&state, 1, "one".into()).unwrap();
        second.write(&state, 1, "two".into()).unwrap();
        backend
            .set(
                &first.physical(&state),
                r#"{"schema_version":99,"payload":"old"}"#.into(),
            )
            .unwrap();
        assert_eq!(first.read(&state, 1).unwrap(), None);
        assert_eq!(second.read(&state, 1).unwrap().as_deref(), Some("two"));
        first.write(&state, 1, "one".into()).unwrap();
        backend
            .set(&first.physical(&state), "malformed".into())
            .unwrap();
        assert_eq!(first.read(&state, 1).unwrap(), None);
        assert_eq!(second.read(&state, 1).unwrap().as_deref(), Some("two"));
    }
    #[test]
    fn app_clear_cannot_reset_views_or_settings() {
        let backend = memory_store();
        let views = ViewStateStore::new(backend.clone(), RestorationPath::root());
        let app = LocalStorageAdapter::new(backend.clone());
        let settings = AppSettings::new(backend);
        views.write(&path("dock"), 1, "layout".into()).unwrap();
        settings.set("appearance", "dark".into()).unwrap();
        app.set("nana.view.v1.4:dock", "forged".into()).unwrap();
        app.clear().unwrap();
        assert_eq!(
            views.read(&path("dock"), 1).unwrap().as_deref(),
            Some("layout")
        );
        assert_eq!(settings.get("appearance").unwrap().as_deref(), Some("dark"));
    }

    #[test]
    fn malformed_canonical_appearance_is_removed_locally() {
        let backend = memory_store();
        let settings = AppSettings::new(backend.clone());
        settings.set("appearance", "not-json".into()).unwrap();
        assert!(
            settings
                .restore_appearance("appearance", |raw| Some(raw.to_owned()))
                .unwrap()
                .is_some()
        );
        settings.set("appearance", "not-json".into()).unwrap();
        assert!(
            settings
                .restore_appearance("appearance", |raw| raw.parse::<u64>().ok())
                .unwrap()
                .is_none()
        );
        assert_eq!(settings.get("appearance").unwrap(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A directory no other test in this run can be handed.
    ///
    /// The timestamp alone is not enough: `SystemTime::now` is not
    /// nanosecond-resolution on every platform, so two tests starting in the
    /// same tick got the same directory and one would then read the other's
    /// deliberately corrupted file. The counter is what makes it unique; the
    /// timestamp only keeps two *runs* apart.
    fn unique_dir() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nana-file-store-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn file_store_reopens_after_drop() {
        let dir = unique_dir();
        {
            let store = FileStore::open(&dir).unwrap();
            store.set("who", "nana".into()).unwrap();
            store.flush().unwrap();
        }
        let store = FileStore::open(&dir).unwrap();
        assert_eq!(store.get("who").unwrap().as_deref(), Some("nana"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn file_store_writes_atomically() {
        let dir = unique_dir();
        let store = FileStore::open(&dir).unwrap();
        store.set("k", "v".into()).unwrap();
        store.flush().unwrap();
        let bin = dir.join(STORAGE_FILE);
        assert!(bin.is_file());
        assert!(!tmp_path(&bin).exists());
        let entries = decode_map(&fs::read(&bin).unwrap()).expect("valid map");
        assert_eq!(entries.get("k").map(String::as_str), Some("v"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn file_store_recovers_from_corrupt_file() {
        let dir = unique_dir();
        let path = dir.join(STORAGE_FILE);
        fs::write(&path, "not-a-map").unwrap();
        let store = FileStore::open(&dir).unwrap();
        assert_eq!(store.get("k").unwrap(), None);
        store.set("k", "ok".into()).unwrap();
        store.flush().unwrap();
        assert!(dir.join("local-storage.bin.corrupt").is_file());
        assert_eq!(store.get("k").unwrap().as_deref(), Some("ok"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn persisted_window_geometry_roundtrip() {
        let backend = memory_store();
        let store = ViewStateStore::new(backend.clone(), RestorationPath::root());
        let mut settings = crate::WindowDescriptor::new("nana");
        settings.persist_key = Some("main".into());
        settings.initial_size = (800.0, 600.0);
        settings.initial_position = Some((40.0, 50.0));
        PersistedWindowGeometry::from_descriptor(&settings)
            .save(&store, "main")
            .unwrap();
        let mut restored = crate::WindowDescriptor::new("nana");
        restored.persist_key = Some("main".into());
        restore_window_geometry(&mut restored, &store);
        assert_eq!(restored.initial_size, (800.0, 600.0));
        assert_eq!(restored.initial_position, Some((40.0, 50.0)));
    }

    #[test]
    fn file_store_overwrites_existing_file() {
        let dir = unique_dir();
        {
            let store = FileStore::open(&dir).unwrap();
            store.set("k", "first".into()).unwrap();
            store.flush().unwrap();
            store.set("k", "second".into()).unwrap();
            store.flush().unwrap();
        }
        let store = FileStore::open(&dir).unwrap();
        assert_eq!(store.get("k").unwrap().as_deref(), Some("second"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn decode_map_rejects_truncated_payload() {
        assert!(decode_map(b"NANA").is_none());
        let mut truncated =
            encode_map(&BTreeMap::from([("k".to_string(), "v".to_string())])).unwrap();
        truncated.pop();
        assert!(decode_map(&truncated).is_none());
    }

    fn geometry(x: f32, y: f32, width: f32, height: f32, maximized: bool) -> crate::WindowGeometry {
        crate::WindowGeometry {
            physical_position: Some((x as i32, y as i32)),
            physical_size: (width as u32, height as u32),
            logical_position: Some((x, y)),
            logical_size: (width, height),
            scale_factor: 1.0,
            maximized,
            ..crate::WindowGeometry::default()
        }
    }

    #[test]
    fn invalid_window_json_does_not_block_later_saves() {
        let backend = memory_store();
        let store = ViewStateStore::new(backend.clone(), RestorationPath::root());
        backend
            .set("nana.window.main", "not-geometry".into())
            .unwrap();
        let mut settings = crate::WindowDescriptor::new("nana");
        settings.persist_key = Some("main".into());
        restore_window_geometry(&mut settings, &store);
        assert_eq!(
            settings.initial_size,
            crate::WindowDescriptor::new("nana").initial_size
        );
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(40.0, 50.0, 640.0, 480.0, false),
            false,
            false,
        )
        .unwrap();
        let mut restored = crate::WindowDescriptor::new("nana");
        restored.persist_key = Some("main".into());
        restore_window_geometry(&mut restored, &store);
        assert_eq!(restored.initial_size, (640.0, 480.0));
        assert_eq!(restored.initial_position, Some((40.0, 50.0)));
    }

    #[test]
    fn fullscreen_does_not_replace_saved_geometry() {
        let backend = memory_store();
        let store = ViewStateStore::new(backend.clone(), RestorationPath::root());
        let mut settings = crate::WindowDescriptor::new("nana");
        settings.persist_key = Some("main".into());
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(10.0, 20.0, 800.0, 600.0, false),
            false,
            false,
        )
        .unwrap();
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(0.0, 0.0, 1920.0, 1080.0, false),
            true,
            false,
        )
        .unwrap();
        let mut restored = crate::WindowDescriptor::new("nana");
        restored.persist_key = Some("main".into());
        restore_window_geometry(&mut restored, &store);
        assert_eq!(restored.initial_size, (800.0, 600.0));
        assert_eq!(restored.initial_position, Some((10.0, 20.0)));
    }

    #[test]
    fn maximized_keeps_last_normal_size() {
        let backend = memory_store();
        let store = ViewStateStore::new(backend.clone(), RestorationPath::root());
        let mut settings = crate::WindowDescriptor::new("nana");
        settings.persist_key = Some("main".into());
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(10.0, 20.0, 800.0, 600.0, false),
            false,
            false,
        )
        .unwrap();
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(0.0, 0.0, 1920.0, 1080.0, true),
            false,
            false,
        )
        .unwrap();
        let mut restored = crate::WindowDescriptor::new("nana");
        restored.persist_key = Some("main".into());
        restore_window_geometry(&mut restored, &store);
        assert_eq!(restored.initial_size, (800.0, 600.0));
        assert_eq!(restored.initial_position, Some((10.0, 20.0)));
        assert!(restored.maximized);
    }

    #[test]
    fn maximized_on_the_descriptor_frame_is_not_a_zoom() {
        let backend = memory_store();
        let store = ViewStateStore::new(backend.clone(), RestorationPath::root());
        let mut settings = crate::WindowDescriptor::new("nana");
        settings.persist_key = Some("main".into());
        settings.initial_size = (1280.0, 800.0);
        let mut poisoned = PersistedWindowGeometry::from_descriptor(&settings);
        poisoned.maximized = true;
        poisoned.save(&store, "main").unwrap();

        let mut restored = crate::WindowDescriptor::new("nana");
        restored.persist_key = Some("main".into());
        restored.initial_size = (1280.0, 800.0);
        restore_window_geometry(&mut restored, &store);
        assert_eq!(restored.initial_size, (1280.0, 800.0));
        assert_eq!(restored.initial_position, Some((0.0, 0.0)));
        assert!(!restored.maximized);
    }

    #[test]
    fn minimized_does_not_replace_saved_geometry() {
        let backend = memory_store();
        let store = ViewStateStore::new(backend.clone(), RestorationPath::root());
        let mut settings = crate::WindowDescriptor::new("nana");
        settings.persist_key = Some("main".into());
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(10.0, 20.0, 800.0, 600.0, false),
            false,
            false,
        )
        .unwrap();
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(-32000.0, -32000.0, 160.0, 28.0, false),
            false,
            true,
        )
        .unwrap();
        let mut restored = crate::WindowDescriptor::new("nana");
        restored.persist_key = Some("main".into());
        restore_window_geometry(&mut restored, &store);
        assert_eq!(restored.initial_size, (800.0, 600.0));
        assert_eq!(restored.initial_position, Some((10.0, 20.0)));
    }

    #[test]
    fn iconic_origin_is_skipped_without_minimized_flag() {
        let backend = memory_store();
        let store = ViewStateStore::new(backend.clone(), RestorationPath::root());
        let mut settings = crate::WindowDescriptor::new("nana");
        settings.persist_key = Some("main".into());
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(10.0, 20.0, 800.0, 600.0, false),
            false,
            false,
        )
        .unwrap();
        persist_live_window_geometry(
            &store,
            &settings,
            &geometry(-32000.0, -32000.0, 160.0, 28.0, false),
            false,
            false,
        )
        .unwrap();
        let mut restored = crate::WindowDescriptor::new("nana");
        restored.persist_key = Some("main".into());
        restore_window_geometry(&mut restored, &store);
        assert_eq!(restored.initial_size, (800.0, 600.0));
        assert_eq!(restored.initial_position, Some((10.0, 20.0)));
    }

    #[test]
    fn file_store_drops_leftover_tmp() {
        let dir = unique_dir();
        let dest = dir.join(STORAGE_FILE);
        let tmp = tmp_path(&dest);
        fs::write(
            &dest,
            encode_map(&BTreeMap::from([("k".to_string(), "old".to_string())])).unwrap(),
        )
        .unwrap();
        fs::write(&tmp, b"partial").unwrap();
        let store = FileStore::open(&dir).unwrap();
        assert_eq!(store.get("k").unwrap().as_deref(), Some("old"));
        assert!(!tmp.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn replace_file_overwrites_existing_dest() {
        let dir = unique_dir();
        let dest = dir.join("local-storage.bin");
        let tmp = tmp_path(&dest);
        fs::write(&dest, b"old").unwrap();
        fs::write(&tmp, b"new").unwrap();
        replace_file(&tmp, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"new");
        assert!(!tmp.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn appearance_settings_roundtrip_through_store() {
        use nana_ui_core::AppearanceSettings;
        let store = AppSettings::new(memory_store());
        let original = AppearanceSettings::default();
        original
            .save_to_store(&store, "gallery")
            .expect("appearance saves");
        let mut restored = AppearanceSettings::new(4.0);
        assert!(
            restored
                .restore_from_store(&store, "gallery")
                .expect("appearance restores")
        );
        assert_eq!(
            restored.to_json().unwrap(),
            original.to_json().unwrap(),
            "store roundtrip must preserve appearance JSON"
        );
        assert!(
            !restored
                .restore_from_store(&store, "missing")
                .expect("missing key")
        );
    }
}
