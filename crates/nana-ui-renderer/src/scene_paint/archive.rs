//! Lazy, scope-pinned zlib archive reader for precompiled shader assets.

use std::sync::{Arc, Mutex, Weak};

pub(super) struct ArchiveLease {
    bytes: Arc<Vec<u8>>,
}

impl ArchiveLease {
    pub(super) fn as_slice(&self) -> &[u8] {
        &self.bytes
    }
}

#[derive(Default)]
struct ArchiveState {
    cache: Option<Weak<Vec<u8>>>,
    pin_depth: usize,
    pinned: Option<Arc<Vec<u8>>>,
}

pub(super) struct ZlibArchive {
    compressed: &'static [u8],
    uncompressed_len: usize,
    label: &'static str,
    state: Mutex<ArchiveState>,
}

impl ZlibArchive {
    pub(super) const fn new(
        compressed: &'static [u8],
        uncompressed_len: usize,
        label: &'static str,
    ) -> Self {
        Self {
            compressed,
            uncompressed_len,
            label,
            state: Mutex::new(ArchiveState {
                cache: None,
                pin_depth: 0,
                pinned: None,
            }),
        }
    }

    pub(super) fn enter_scope(&self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.pin_depth += 1;
    }

    pub(super) fn exit_scope(&self) {
        let released = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.pin_depth = guard.pin_depth.saturating_sub(1);
            if guard.pin_depth == 0 {
                guard.pinned.take()
            } else {
                None
            }
        };
        drop(released);
    }

    pub(super) fn lease(&self) -> Result<ArchiveLease, String> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(bytes) = guard.pinned.as_ref() {
            return Ok(ArchiveLease {
                bytes: Arc::clone(bytes),
            });
        }
        if let Some(bytes) = guard.cache.as_ref().and_then(Weak::upgrade) {
            if guard.pin_depth > 0 {
                guard.pinned = Some(Arc::clone(&bytes));
            }
            return Ok(ArchiveLease { bytes });
        }
        let mut raw = Vec::with_capacity(self.uncompressed_len);
        let mut decoder = flate2::read::ZlibDecoder::new(self.compressed);
        std::io::Read::read_to_end(&mut decoder, &mut raw).map_err(|error| {
            format!(
                "failed to decompress precompiled {} archive: {error}",
                self.label
            )
        })?;
        let bytes = Arc::new(raw);
        guard.cache = Some(Arc::downgrade(&bytes));
        if guard.pin_depth > 0 {
            guard.pinned = Some(Arc::clone(&bytes));
        }
        Ok(ArchiveLease { bytes })
    }

    #[cfg(test)]
    pub(super) fn resident_bytes(&self) -> usize {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .pinned
            .as_ref()
            .map(|arc| arc.len())
            .or_else(|| {
                guard
                    .cache
                    .as_ref()
                    .and_then(Weak::upgrade)
                    .map(|arc| arc.len())
            })
            .unwrap_or(0)
    }
}
