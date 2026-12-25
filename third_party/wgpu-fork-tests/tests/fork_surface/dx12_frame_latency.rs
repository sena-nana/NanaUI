//! `dx12::Surface::reserve_frame_latency`: a producer learns whether a frame
//! may start without waiting for the compositor in the acquire.
use crate::support;

use std::time::{Duration, Instant};

use nana_wgpu_fork_tests::no_adapter;
use support::{create_window, pump, surface};
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

fn reserve(surface: &wgpu::Surface<'_>) -> bool {
    // SAFETY: the hal surface does not outlive this call.
    let surface = unsafe { surface.as_hal::<wgpu::hal::api::Dx12>() }.expect("DX12 surface");
    surface
        .reserve_frame_latency(Duration::ZERO)
        .expect("frame-latency wait")
}

#[test]
fn dx12_reserve_frame_latency_never_waits() {
    const NAME: &str = "dx12_reserve_frame_latency_never_waits";
    let _gpu_guard = nana_wgpu_fork_tests::gpu_lock();
    let window = create_window();
    pump();

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let surface = surface(&instance, window).expect("DXGI makes a surface for any window");
    let device = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(&surface),
        ..Default::default()
    }))
    .ok()
    .and_then(|adapter| {
        let device = pollster::block_on(adapter.request_device(&Default::default())).ok()?;
        Some((adapter, device.0))
    });
    let Some((adapter, device)) = device else {
        unsafe { DestroyWindow(window).unwrap() };
        no_adapter(NAME, wgpu::Backends::DX12);
        return;
    };

    assert!(reserve(&surface), "an unconfigured surface has no signal");
    let capabilities = surface.get_capabilities(&adapter);
    surface.configure(
        &device,
        &wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: capabilities.formats[0],
            color_space: Default::default(),
            width: 160,
            height: 120,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: capabilities.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        },
    );

    // The one signal is taken once, however often it is asked for.
    assert!(reserve(&surface));
    assert!(reserve(&surface));
    let started = Instant::now();
    let frame = surface.get_current_texture();
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "the acquire waited for a second signal"
    );
    assert!(matches!(
        frame,
        wgpu::CurrentSurfaceTexture::Success(_) | wgpu::CurrentSurfaceTexture::Suboptimal(_)
    ));
    // Only a present gives the signal back, so there is no room now, and
    // finding that out does not wait.
    drop(frame);
    let started = Instant::now();
    assert!(!reserve(&surface));
    assert!(started.elapsed() < Duration::from_millis(500));

    drop(surface);
    unsafe { DestroyWindow(window).unwrap() };
}
