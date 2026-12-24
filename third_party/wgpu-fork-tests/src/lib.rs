//! Tests for NanaUI's changes to its wgpu fork (`third_party/wgpu`).
//!
//! The library only holds what the GPU tests share. A test that finds no
//! adapter for its backend skips; `NANA_REQUIRE_WGPU_FORK_TESTS` names the
//! backends (`dx12`, `dx12,vulkan`; `1` for every one) whose tests fail
//! instead, so CI on a machine that has the backend cannot pass by skipping.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

static GPU_TEST_STATE: Mutex<(u64, usize)> = Mutex::new((0, 0));
static GPU_TEST_FREE: Condvar = Condvar::new();

thread_local! {
    static THREAD_TOKEN: u64 = {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    };
}

/// Thread-reentrant process guard serializing GPU test execution across libtest threads.
pub struct GpuTestGuard;

impl Drop for GpuTestGuard {
    fn drop(&mut self) {
        let mut state = GPU_TEST_STATE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.1 = state.1.saturating_sub(1);
        if state.1 == 0 {
            state.0 = 0;
            GPU_TEST_FREE.notify_one();
        }
    }
}

pub fn gpu_lock() -> GpuTestGuard {
    let token = THREAD_TOKEN.with(|token| *token);
    let mut state = GPU_TEST_STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    while state.1 > 0 && state.0 != token {
        state = GPU_TEST_FREE
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner);
    }
    state.0 = token;
    state.1 += 1;
    GpuTestGuard
}

/// The backends whose missing adapter must fail a test instead of skipping it.
fn required_backends() -> wgpu::Backends {
    match std::env::var("NANA_REQUIRE_WGPU_FORK_TESTS").as_deref() {
        Ok("1") => wgpu::Backends::all(),
        Ok(names) => wgpu::Backends::from_comma_list(names),
        Err(_) => wgpu::Backends::empty(),
    }
}

/// Whether any backend is required, which also runs the windowed stress tests.
pub fn adapter_required() -> bool {
    !required_backends().is_empty()
}

/// Skip (or, when required, fail) a test that has no adapter to run on.
pub fn no_adapter(test: &str, backend: wgpu::Backends) {
    assert!(
        !required_backends().intersects(backend),
        "{test}: no {backend:?} adapter, and NANA_REQUIRE_WGPU_FORK_TESTS asks for one"
    );
    println!("{test}: skipped, no {backend:?} adapter");
}

/// An adapter and device on `backend` with `features` (those the adapter
/// offers), or `None` when the backend has no adapter here.
pub fn device(
    backend: wgpu::Backends,
    features: wgpu::Features,
) -> Option<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    type CachedInstances = Mutex<Vec<(u32, wgpu::Instance, Option<wgpu::Adapter>)>>;
    static INSTANCES: OnceLock<CachedInstances> = OnceLock::new();
    let _guard = gpu_lock();
    let cache = INSTANCES.get_or_init(|| Mutex::new(Vec::new()));
    let adapter = {
        let mut entries = cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, _, adapter)) = entries.iter().find(|(bits, _, _)| *bits == backend.bits()) {
            adapter.clone()
        } else {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: backend,
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok();
            entries.push((backend.bits(), instance, adapter.clone()));
            adapter
        }
    }?;
    let required_features = adapter.features() & features;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features,
        required_limits: wgpu::Limits {
            // The least every adapter with the feature has.
            max_immediate_size: if required_features.contains(wgpu::Features::IMMEDIATES) {
                128
            } else {
                0
            },
            ..Default::default()
        },
        ..Default::default()
    }))
    .ok()?;
    Some((adapter, device, queue))
}
