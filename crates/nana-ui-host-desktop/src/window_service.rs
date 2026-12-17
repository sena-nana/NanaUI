//! Desktop extension for `nana-ui-renderer::window_service` adding native
//! raw-window-handle queries.

use nana_ui_platform::WindowId;

pub use nana_ui_renderer::window_service::{
    HostRequest, Reply, Request as RendererRequest, SurfacePresentMode, WindowCapture,
    WindowCursor, WindowDescriptor, WindowEffects, WindowError, WindowHandle, WindowInteraction,
    WindowLevel, WindowRequest, WindowService, WindowSurfaceInfo, WindowSurfacePreference,
    pair_for_host,
};

pub(crate) type NativeCallback =
    Box<dyn for<'a> FnOnce(Result<raw_window_handle::WindowHandle<'a>, WindowError>) + Send>;

pub(crate) enum DesktopHostWindowRequest {
    Native(WindowId, u64, NativeCallback),
}

pub(crate) const fn surface_present_mode_from_wgpu(mode: wgpu::PresentMode) -> SurfacePresentMode {
    match mode {
        wgpu::PresentMode::AutoVsync => SurfacePresentMode::AutoVsync,
        wgpu::PresentMode::AutoNoVsync => SurfacePresentMode::AutoNoVsync,
        wgpu::PresentMode::Fifo => SurfacePresentMode::Fifo,
        wgpu::PresentMode::FifoRelaxed => SurfacePresentMode::FifoRelaxed,
        wgpu::PresentMode::Immediate => SurfacePresentMode::Immediate,
        wgpu::PresentMode::Mailbox => SurfacePresentMode::Mailbox,
    }
}

#[cfg(target_os = "windows")]
pub(crate) const fn surface_present_mode_to_wgpu(mode: SurfacePresentMode) -> wgpu::PresentMode {
    match mode {
        SurfacePresentMode::AutoVsync => wgpu::PresentMode::AutoVsync,
        SurfacePresentMode::AutoNoVsync => wgpu::PresentMode::AutoNoVsync,
        SurfacePresentMode::Fifo => wgpu::PresentMode::Fifo,
        SurfacePresentMode::FifoRelaxed => wgpu::PresentMode::FifoRelaxed,
        SurfacePresentMode::Immediate => wgpu::PresentMode::Immediate,
        SurfacePresentMode::Mailbox => wgpu::PresentMode::Mailbox,
    }
}

/// Desktop native-handle query extension for [`WindowHandle`].
pub trait DesktopWindowHandleExt {
    /// Runs on the window thread. The borrowed native handle is valid only
    /// during the callback; do not retain raw pointers or use them after return.
    fn with_native_handle<R: Send + 'static>(
        &self,
        callback: impl for<'a> FnOnce(raw_window_handle::WindowHandle<'a>) -> R + Send + 'static,
    ) -> WindowRequest<R>;
}

impl DesktopWindowHandleExt for WindowHandle {
    fn with_native_handle<R: Send + 'static>(
        &self,
        callback: impl for<'a> FnOnce(raw_window_handle::WindowHandle<'a>) -> R + Send + 'static,
    ) -> WindowRequest<R> {
        let (request, reply) = pair_for_host(self.service().host_thread());
        let native: NativeCallback = Box::new(
            move |handle: Result<raw_window_handle::WindowHandle<'_>, WindowError>| {
                reply.finish(handle.map(callback))
            },
        );
        self.service().submit_host(
            Box::new(DesktopHostWindowRequest::Native(
                self.id(),
                self.generation(),
                native,
            )),
            |payload, error| {
                if let Ok(req) = payload.downcast::<DesktopHostWindowRequest>()
                    && let DesktopHostWindowRequest::Native(_, _, callback) = *req
                {
                    callback(Err(error));
                }
            },
        );
        request
    }
}
