//! GPU device for unit tests.
//!
//! The whole test process shares one `wgpu::Device`, created on first use.
//! Creating devices while tests run deadlocks on Windows with the NVIDIA Vulkan
//! ICD: device creation loads libraries under the driver's lock while
//! libtest's per-test threads exit under the loader lock, and `cargo test`
//! hangs with every worker stuck in a GPU test. Tests only rely on their own
//! painters, targets and resources, never on owning the device.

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

/// Thread-reentrant process guard serializing GPU test execution across libtest worker threads.
pub(crate) struct GpuTestGuard;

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

pub(crate) fn lock() -> GpuTestGuard {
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

use nana_gpu::{
    __framework, GpuContext, GpuTexture, GpuTextureDescriptor, GpuTextureFormat, GpuTextureUsages,
};

/// A sampled RGBA8 texture on the test device.
pub(crate) fn texture(width: u32, height: u32) -> GpuTexture {
    context()
        .create_texture(&GpuTextureDescriptor {
            label: Some("nana-ui test texture"),
            width,
            height,
            format: GpuTextureFormat::RGBA8_UNORM,
            usage: GpuTextureUsages::SAMPLED | GpuTextureUsages::COPY_DST,
        })
        .expect("test texture")
}

/// Process-wide WGPU adapter; keeps `wgpu::Instance` alive until process exit.
fn shared_adapter() -> &'static wgpu::Adapter {
    static ADAPTER: OnceLock<(wgpu::Instance, wgpu::Adapter)> = OnceLock::new();
    let _guard = lock();
    &ADAPTER
        .get_or_init(|| {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::from_env().unwrap_or_default(),
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let adapter = pollster::block_on(wgpu::util::initialize_adapter_from_env_or_default(
                &instance, None,
            ))
            .expect("GPU tests require a WGPU adapter");
            (instance, adapter)
        })
        .1
}

/// The process-wide test device as the GPU contract sees it.
pub(crate) fn context() -> GpuContext {
    static CONTEXT: OnceLock<GpuContext> = OnceLock::new();
    CONTEXT.get_or_init(fresh_context).clone()
}

/// A device of its own, created as [`context`]'s was.
pub(crate) fn fresh_context() -> GpuContext {
    let _guard = lock();
    let adapter = shared_adapter().clone();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("nana-ui test device"),
        // What the hosted context asks for too, when the adapter has it.
        // Without the precompiled stages a DX12 device compiles every family
        // with FXC, and an isolated child test times out before it paints.
        required_features: (adapter.features()
            & (wgpu::Features::DUAL_SOURCE_BLENDING | wgpu::Features::PIPELINE_CACHE))
            | __framework::precompiled_stage_features(&adapter),
        required_limits: wgpu::Limits::default(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        trace: wgpu::Trace::Off,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
    }))
    .expect("GPU tests require a WGPU device");
    __framework::adopt(adapter, device, queue)
}
