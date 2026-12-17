//! Thread-safe window requests extending `nana_ui_headless::window_service`
//! with GPU surface and native-handle host queries.

use std::ops::Deref;
use std::sync::{Arc, mpsc};

use nana_ui_platform::{
    DisplayInfo, InputRegionOutcome, InputRegionSnapshot, MaterialEffect, MaterialOutcome,
    WindowId, WindowInteractionCapabilities,
};

#[cfg(feature = "hosted")]
pub(crate) use nana_ui_headless::window_service::{
    Control, validate_descriptor, validate_popup_anchor, validate_size,
};
pub use nana_ui_headless::window_service::{
    HostRequest, Reply, Request as HeadlessRequest, SurfacePresentMode, WindowCapture,
    WindowCursor, WindowDescriptor, WindowEffects, WindowError, WindowInteraction, WindowLevel,
    WindowRequest, WindowSurfacePreference, pair_for_host,
};

pub(crate) fn surface_present_mode_from_wgpu(mode: wgpu::PresentMode) -> SurfacePresentMode {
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
pub(crate) fn surface_present_mode_to_wgpu(mode: SurfacePresentMode) -> wgpu::PresentMode {
    match mode {
        SurfacePresentMode::AutoVsync => wgpu::PresentMode::AutoVsync,
        SurfacePresentMode::AutoNoVsync => wgpu::PresentMode::AutoNoVsync,
        SurfacePresentMode::Fifo => wgpu::PresentMode::Fifo,
        SurfacePresentMode::FifoRelaxed => wgpu::PresentMode::FifoRelaxed,
        SurfacePresentMode::Immediate => wgpu::PresentMode::Immediate,
        SurfacePresentMode::Mailbox => wgpu::PresentMode::Mailbox,
    }
}

/// An explicit host-thread query of the configured surface and its display.
/// This does not acquire a drawable, reconfigure the surface or wait for GPU work.
/// Automatic modes retain their automatic identity; display pacing and the
/// backend's final automatic choice are not inferred from them.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowSurfaceInfo {
    pub extent: [u32; 2],
    pub format: nana_gpu::GpuTextureFormat,
    pub color_space: crate::ScenePresentationColorSpace,
    pub present_mode: SurfacePresentMode,
    pub alpha_mode: crate::SurfaceAlphaMode,
    pub desired_maximum_frame_latency: u32,
    pub device_generation: nana_gpu::DeviceGeneration,
    pub display: Option<DisplayInfo>,
}

#[cfg(feature = "hosted")]
pub(crate) type NativeCallback =
    Box<dyn for<'a> FnOnce(Result<raw_window_handle::WindowHandle<'a>, WindowError>) + Send>;

pub(crate) enum HostWindowRequest {
    SurfaceInfo(WindowId, u64, Reply<WindowSurfaceInfo>),
    #[cfg(feature = "hosted")]
    Native(WindowId, u64, NativeCallback),
}

pub(crate) struct CreateReply(Reply<nana_ui_headless::WindowHandle>, WindowService);

impl CreateReply {
    pub(crate) fn finish(self, value: Result<WindowHandle, WindowError>) {
        self.0.finish(value.map(|handle| handle.inner));
    }
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
pub(crate) enum Request {
    Material(WindowId, u64, MaterialEffect, Reply<MaterialOutcome>),
    InteractionCapabilities(WindowId, u64, Reply<WindowInteractionCapabilities>),
    InteractionOutcome(WindowId, u64, Reply<InputRegionOutcome>),
    InteractionSnapshot(WindowId, u64, Reply<InputRegionSnapshot>),
    Displays(Reply<Vec<DisplayInfo>>),
    SurfaceInfo(WindowId, u64, Reply<WindowSurfaceInfo>),
    PointerPosition(WindowId, u64, Reply<Option<(f32, f32)>>),
    ScreenToContentPoint(WindowId, u64, [f32; 2], Reply<Option<[f32; 2]>>),
    Create(Box<WindowDescriptor>, CreateReply),
    Control(
        WindowId,
        u64,
        Box<nana_ui_headless::window_service::Control>,
        Reply<()>,
    ),
    #[cfg(feature = "hosted")]
    Native(WindowId, u64, NativeCallback),
}

pub(crate) struct WindowRequestReceiver {
    receiver: mpsc::Receiver<HeadlessRequest>,
    service: WindowService,
}

impl WindowRequestReceiver {
    pub(crate) fn try_recv(&self) -> Result<Request, mpsc::TryRecvError> {
        loop {
            let req = self.receiver.try_recv()?;
            if let Some(converted) = self.convert_request(req) {
                return Ok(converted);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<Request, mpsc::RecvTimeoutError> {
        loop {
            let req = self.receiver.recv_timeout(timeout)?;
            if let Some(converted) = self.convert_request(req) {
                return Ok(converted);
            }
        }
    }

    fn convert_request(&self, req: HeadlessRequest) -> Option<Request> {
        match req {
            HeadlessRequest::Material(id, generation, effect, reply) => {
                Some(Request::Material(id, generation, effect, reply))
            }
            HeadlessRequest::InteractionCapabilities(id, generation, reply) => {
                Some(Request::InteractionCapabilities(id, generation, reply))
            }
            HeadlessRequest::InteractionOutcome(id, generation, reply) => {
                Some(Request::InteractionOutcome(id, generation, reply))
            }
            HeadlessRequest::InteractionSnapshot(id, generation, reply) => {
                Some(Request::InteractionSnapshot(id, generation, reply))
            }
            HeadlessRequest::Displays(reply) => Some(Request::Displays(reply)),
            HeadlessRequest::PointerPosition(id, generation, reply) => {
                Some(Request::PointerPosition(id, generation, reply))
            }
            HeadlessRequest::ScreenToContentPoint(id, generation, pos, reply) => {
                Some(Request::ScreenToContentPoint(id, generation, pos, reply))
            }
            HeadlessRequest::Create(desc, reply) => Some(Request::Create(
                desc,
                CreateReply(reply, self.service.clone()),
            )),
            HeadlessRequest::Control(id, generation, control, reply) => {
                Some(Request::Control(id, generation, control, reply))
            }
            HeadlessRequest::Host(host) => {
                let payload = host.into_payload()?;
                let Ok(host_req) = payload.downcast::<HostWindowRequest>() else {
                    return None;
                };
                match *host_req {
                    HostWindowRequest::SurfaceInfo(id, generation, reply) => {
                        Some(Request::SurfaceInfo(id, generation, reply))
                    }
                    #[cfg(feature = "hosted")]
                    HostWindowRequest::Native(id, generation, callback) => {
                        Some(Request::Native(id, generation, callback))
                    }
                }
            }
        }
    }
}

pub(crate) fn handle_headless_host_request(
    host: HostRequest,
    service: &nana_ui_headless::WindowService,
) {
    let Some(payload) = host.into_payload() else {
        return;
    };
    let Ok(host_req) = payload.downcast::<HostWindowRequest>() else {
        return;
    };
    match *host_req {
        HostWindowRequest::SurfaceInfo(id, generation, reply) => {
            let error = if service.is_current(id, generation) {
                WindowError::Unsupported("a headless window has no native surface".into())
            } else {
                WindowError::WindowClosed
            };
            reply.finish(Err(error));
        }
        #[cfg(feature = "hosted")]
        HostWindowRequest::Native(_, _, callback) => {
            callback(Err(WindowError::Unsupported(
                "a headless window has no native handle".into(),
            )));
        }
    }
}

#[derive(Clone)]
pub struct WindowService(nana_ui_headless::WindowService);

impl Deref for WindowService {
    type Target = nana_ui_headless::WindowService;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl WindowService {
    pub(crate) fn from_headless(inner: nana_ui_headless::WindowService) -> Self {
        Self(inner)
    }

    pub(crate) fn channel(wake: Arc<dyn Fn() + Send + Sync>) -> (Self, WindowRequestReceiver) {
        let (inner, receiver) = nana_ui_headless::WindowService::channel(wake);
        let service = Self(inner);
        (service.clone(), WindowRequestReceiver { receiver, service })
    }

    pub fn create_window(&self, descriptor: WindowDescriptor) -> WindowRequest<WindowHandle> {
        let service = self.clone();
        self.0
            .create_window(descriptor)
            .map(move |inner| WindowHandle { inner, service })
    }

    pub(crate) fn handle(&self, id: WindowId) -> WindowHandle {
        WindowHandle {
            inner: self.0.handle(id),
            service: self.clone(),
        }
    }
}

#[derive(Clone)]
pub struct WindowHandle {
    inner: nana_ui_headless::WindowHandle,
    service: WindowService,
}

impl Deref for WindowHandle {
    type Target = nana_ui_headless::WindowHandle;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl WindowHandle {
    /// Query the current surface configuration on the host thread. Call after
    /// the first presentation when comparing measured frames. A closed/reused
    /// window identity or a pending surface recovery returns an error.
    pub fn surface_info(&self) -> WindowRequest<WindowSurfaceInfo> {
        let (request, reply) = pair_for_host(self.service.0.host_thread());
        self.service.0.submit_host(
            Box::new(HostWindowRequest::SurfaceInfo(
                self.inner.id(),
                self.inner.generation(),
                reply,
            )),
            |payload, error| {
                if let Ok(req) = payload.downcast::<HostWindowRequest>()
                    && let HostWindowRequest::SurfaceInfo(_, _, reply) = *req
                {
                    reply.finish(Err(error));
                }
            },
        );
        request
    }

    /// Runs on the window thread. The borrowed native handle is valid only
    /// during the callback; do not retain raw pointers or use them after return.
    #[cfg(feature = "hosted")]
    pub fn with_native_handle<R: Send + 'static>(
        &self,
        callback: impl for<'a> FnOnce(raw_window_handle::WindowHandle<'a>) -> R + Send + 'static,
    ) -> WindowRequest<R> {
        let (request, reply) = pair_for_host(self.service.0.host_thread());
        let native: NativeCallback = Box::new(
            move |handle: Result<raw_window_handle::WindowHandle<'_>, WindowError>| {
                reply.finish(handle.map(callback))
            },
        );
        self.service.0.submit_host(
            Box::new(HostWindowRequest::Native(
                self.inner.id(),
                self.inner.generation(),
                native,
            )),
            |payload, error| {
                if let Ok(req) = payload.downcast::<HostWindowRequest>()
                    && let HostWindowRequest::Native(_, _, callback) = *req
                {
                    callback(Err(error));
                }
            },
        );
        request
    }

    pub(crate) fn service(&self) -> &WindowService {
        &self.service
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturated_queue_rejects_host_queries_without_blocking() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let handle = service.handle(WindowId(7));
        let mut pending = Vec::new();
        loop {
            let mut request = handle.request_redraw();
            if let Some(result) = request.try_take() {
                assert_eq!(result, Err(WindowError::QueueFull));
                break;
            }
            pending.push(request);
            assert!(pending.len() < 10000, "request backlog must be bounded");
        }
        assert!(matches!(
            service
                .create_window(WindowDescriptor::default())
                .try_take(),
            Some(Err(WindowError::QueueFull))
        ));
        #[cfg(feature = "hosted")]
        assert_eq!(
            handle
                .with_native_handle(|_| panic!("rejected native callback must not run"))
                .try_take(),
            Some(Err(WindowError::QueueFull))
        );
        let Request::Control(_, _, _, reply) = rx.try_recv().unwrap() else {
            panic!("expected control");
        };
        reply.finish(Ok(()));
        assert_eq!(pending[0].try_take(), Some(Ok(())));
    }

    #[test]
    fn surface_queries_are_generation_bound_and_fail_when_the_host_stops() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let id = WindowId(17);
        service.register(id);
        let handle = service.handle(id);
        let mut request = handle.surface_info();
        let Request::SurfaceInfo(queried, generation, reply) = rx.try_recv().unwrap() else {
            panic!("surface query expected");
        };
        assert_eq!(queried, id);
        service.unregister(id);
        service.register(id);
        assert!(!service.is_current(queried, generation));
        drop(reply);
        assert_eq!(request.try_take(), Some(Err(WindowError::HostStopped)));
        drop(rx);
        assert_eq!(
            handle.surface_info().try_take(),
            Some(Err(WindowError::HostStopped))
        );
    }

    #[test]
    fn automatic_surface_modes_are_not_reported_as_concrete_modes() {
        for (raw, expected) in [
            (wgpu::PresentMode::AutoVsync, SurfacePresentMode::AutoVsync),
            (
                wgpu::PresentMode::AutoNoVsync,
                SurfacePresentMode::AutoNoVsync,
            ),
            (wgpu::PresentMode::Fifo, SurfacePresentMode::Fifo),
            (
                wgpu::PresentMode::FifoRelaxed,
                SurfacePresentMode::FifoRelaxed,
            ),
            (wgpu::PresentMode::Immediate, SurfacePresentMode::Immediate),
            (wgpu::PresentMode::Mailbox, SurfacePresentMode::Mailbox),
        ] {
            assert_eq!(surface_present_mode_from_wgpu(raw), expected);
        }
    }
}
