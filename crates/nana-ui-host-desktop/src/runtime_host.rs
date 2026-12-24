//! Desktop host extensions for [`RuntimeProgramContext`] and [`run_runtime`].

use std::sync::Arc;
use std::time::Instant;

use nana_ui_platform::{CanonicalInputEvent, InputClaim, WindowId};

pub use nana_ui_headless::program::{
    FrameDemand, HeadlessProgramContext, HostFailure, RoutedInput, RuntimeProgramUpdate,
    RuntimeRedraw, RuntimeTaskError, WindowDescriptor,
};
pub use nana_ui_renderer::runtime_host::{
    ReportHostFailure, RuntimeProgram, RuntimeProgramContext,
};

#[derive(Clone, Default)]
struct DesktopContextData {
    notifications: Option<nana_window::NotificationHost>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    wgpu_instance: Option<wgpu::Instance>,
}

fn desktop_data<Message: Send + 'static>(
    context: &RuntimeProgramContext<Message>,
) -> Option<&DesktopContextData> {
    context.desktop_data::<DesktopContextData>()
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) fn with_surface_instance<Message: Send + 'static>(
    context: RuntimeProgramContext<Message>,
    instance: wgpu::Instance,
) -> RuntimeProgramContext<Message> {
    let mut data = desktop_data(&context).cloned().unwrap_or_default();
    data.wgpu_instance = Some(instance);
    context.with_desktop_data(Some(Arc::new(data)))
}

pub(crate) fn with_notifications<Message: Send + 'static>(
    context: RuntimeProgramContext<Message>,
    notifications: &nana_window::NotificationHost,
) -> RuntimeProgramContext<Message> {
    let mut data = desktop_data(&context).cloned().unwrap_or_default();
    data.notifications = Some(notifications.clone());
    context.with_desktop_data(Some(Arc::new(data)))
}

/// Desktop-host extension methods for [`RuntimeProgramContext`].
pub trait DesktopProgramContextExt {
    /// Host-owned desktop notification service, when running under the Scene
    /// host (`NotificationHost`). `None` in headless test harnesses.
    fn notifications(&self) -> Option<&nana_window::NotificationHost>;

    /// Creates a swapchain surface bound to `visual` using the host's shared
    /// WGPU instance and GPU context.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn create_native_surface(
        &self,
        visual: &crate::NativeVisual,
    ) -> Result<crate::NativeSurface, String>;

    /// Whether this window can show native content below its UI now: a
    /// composition target on Windows, a surface with alpha on macOS. The
    /// answer moves with the window's material and its fallbacks.
    fn native_content_available(&self) -> bool;
}

impl<Message: Send + 'static> DesktopProgramContextExt for RuntimeProgramContext<Message> {
    fn notifications(&self) -> Option<&nana_window::NotificationHost> {
        desktop_data(self).and_then(|data| data.notifications.as_ref())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn create_native_surface(
        &self,
        visual: &crate::NativeVisual,
    ) -> Result<crate::NativeSurface, String> {
        let Some(instance) = desktop_data(self).and_then(|d| d.wgpu_instance.as_ref()) else {
            return Err("native composition surface requires a hosted GPU instance".into());
        };
        crate::NativeSurface::create(instance, self.gpu().clone(), visual)
    }

    fn native_content_available(&self) -> bool {
        let presentation = self.presentation();
        if cfg!(target_os = "windows") {
            presentation.surface_target() == nana_ui_renderer::WindowSurfaceTarget::Composition
        } else {
            cfg!(target_os = "macos")
                && !matches!(
                    presentation.alpha_mode(),
                    nana_ui_renderer::SurfaceAlphaMode::Opaque
                        | nana_ui_renderer::SurfaceAlphaMode::Auto
                )
        }
    }
}

/// Register built-in widget, shell, and code-editor component descriptors and
/// runtime capability hooks on a live hosted [`AppContext`].
pub(crate) fn register_hosted_builtins(cx: &mut nana_ui_runtime::AppContext) {
    nana_ui_shell::register_builtins(cx);
    #[cfg(feature = "code-editor")]
    nana_ui_code_editor::register_capabilities(cx);
}

/// Host boundary: report failed access after the document scope has ended.
pub(crate) trait HostDocumentAccess: RuntimeProgram {
    fn read_document<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&nana_ui_headless::RuntimeDocument) -> R,
    ) -> Option<R> {
        match self.with_document(id, f) {
            Ok(value) => value,
            Err(error) => {
                self.report_host_failure(HostFailure::DocumentAccess {
                    window: id,
                    error: error.to_string(),
                });
                None
            }
        }
    }

    fn write_document<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut nana_ui_headless::RuntimeDocument) -> R,
    ) -> Option<R> {
        match self.with_document_mut(id, f) {
            Ok(value) => value,
            Err(error) => {
                self.report_host_failure(HostFailure::DocumentAccess {
                    window: id,
                    error: error.to_string(),
                });
                None
            }
        }
    }
}

impl<T: RuntimeProgram> HostDocumentAccess for T {}

/// Run `Program` on the Nana Scene host with default [`crate::StartupOptions`].
pub fn run_runtime<Program: RuntimeProgram>(
    settings: WindowDescriptor,
) -> Result<(), crate::HostedRunError> {
    crate::run_runtime_with::<Program>(settings, crate::StartupOptions::default())
}

pub(crate) fn capture_input<P: RuntimeProgram>(
    program: &mut P,
    id: WindowId,
    event: &CanonicalInputEvent,
    context: &RuntimeProgramContext<P::Message>,
) -> InputClaim {
    let Some(probe) = program
        .read_document(id, |document| document.context().probe_input(event))
        .flatten()
    else {
        return InputClaim::Pass;
    };
    program.claim_input(id, probe, context)
}

/// Per-target demand; ordinary controls need no periodic clock.
#[derive(Default)]
pub(crate) struct FrameSchedule {
    demand: FrameDemand,
    deadline: Option<Instant>,
    requested: Option<Instant>,
    owed: Option<Instant>,
    /// When the last presented frame began: `min_present_interval` counts
    /// from here.
    last_frame_began: Option<Instant>,
    redraw_pending_at: Option<Instant>,
}

impl FrameSchedule {
    pub(crate) fn due(&self, demand: FrameDemand, now: Instant) -> bool {
        earliest(self.armed_deadline(demand, now), self.owed)
            .is_some_and(|deadline| deadline <= now)
    }

    pub(crate) fn update(&mut self, demand: FrameDemand, now: Instant) -> (bool, Option<Instant>) {
        self.arm(demand, now);
        let due = self.deadline.is_some_and(|deadline| deadline <= now);
        if due {
            self.deadline = match demand {
                FrameDemand::Continuous(fps) => {
                    let hit = self.deadline.expect("due continuous deadline");
                    next_continuous_deadline(hit, now, continuous_period(fps))
                }
                _ => None,
            };
        }
        (due, self.deadline)
    }

    pub(crate) fn arm(&mut self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        if self.demand != demand {
            self.demand = demand;
            self.deadline = Self::fresh_deadline(demand, now);
        }
        earliest(self.deadline, self.owed)
    }

    pub(crate) fn defer(&mut self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        self.requested = None;
        self.owed = None;
        self.demand = demand;
        self.deadline = match demand {
            FrameDemand::OnDemand => None,
            FrameDemand::At(at) => {
                let retry = now + PRESENT_RETRY;
                Some(if at > retry { at } else { retry })
            }
            FrameDemand::Continuous(fps) => {
                next_continuous_deadline(now, now, continuous_period(fps))
            }
        };
        self.deadline
    }

    pub(crate) fn retry(&mut self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        let deferred = self.defer(demand, now);
        self.owed = Some(now + PRESENT_RETRY);
        earliest(deferred, self.owed)
    }

    pub(crate) fn advance_served(&mut self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        self.requested = None;
        self.owed = None;
        match demand {
            FrameDemand::Continuous(_) => self.update(demand, now).1,
            _ => self.arm(demand, now),
        }
    }

    pub(crate) fn note_requested(&mut self, demand: FrameDemand, now: Instant) -> Instant {
        let requested = *self.requested.get_or_insert(now);
        requested + unserved_frame_grace(demand)
    }

    pub(crate) fn renew_request(&mut self, now: Instant) {
        self.requested = Some(now);
    }

    pub(crate) fn clear_requested(&mut self) {
        self.requested = None;
    }

    pub(crate) fn requested_watchdog(&self, demand: FrameDemand) -> Option<Instant> {
        self.requested
            .map(|requested| requested + unserved_frame_grace(demand))
    }

    /// A frame that began at `began` was presented.
    ///
    /// The next `min_present_interval` counts from when this frame began,
    /// not from when its present returned. Counted from the end, the frame's
    /// own work stretched every period: a 60 Hz window drawing 2 ms frames
    /// presented every 18.5 ms, and showed a frame twice every few vblanks.
    pub(crate) fn note_presented(&mut self, began: Instant) {
        self.last_frame_began = Some(began);
        self.redraw_pending_at = None;
        self.requested = None;
    }

    pub(crate) fn clear_pending_redraw(&mut self) {
        self.redraw_pending_at = None;
    }

    pub(crate) fn pace_deadline(
        &self,
        min_interval: Option<std::time::Duration>,
        now: Instant,
    ) -> Option<Instant> {
        let (Some(last), Some(interval)) = (self.last_frame_began, min_interval) else {
            return None;
        };
        let earliest = last + interval;
        (now < earliest).then_some(earliest)
    }

    pub(crate) fn request_redraw(
        &mut self,
        min_interval: Option<std::time::Duration>,
        now: Instant,
    ) -> Option<Instant> {
        if let Some(deadline) = self.pace_deadline(min_interval, now) {
            self.redraw_pending_at = Some(deadline);
            return Some(deadline);
        }
        self.redraw_pending_at = None;
        None
    }

    pub(crate) fn take_due_deferred_redraw(
        &mut self,
        min_interval: Option<std::time::Duration>,
        now: Instant,
    ) -> bool {
        let Some(pending) = self.redraw_pending_at else {
            return false;
        };
        let deadline = self.pace_deadline(min_interval, now).unwrap_or(pending);
        if now >= deadline {
            self.redraw_pending_at = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn pending_redraw_wakeup(
        &self,
        min_interval: Option<std::time::Duration>,
        now: Instant,
    ) -> Option<Instant> {
        self.redraw_pending_at
            .map(|pending| self.pace_deadline(min_interval, now).unwrap_or(pending))
    }

    #[cfg(test)]
    pub(crate) fn requested_at(&self) -> Option<Instant> {
        self.requested
    }

    fn armed_deadline(&self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        if self.demand == demand {
            self.deadline
        } else {
            Self::fresh_deadline(demand, now)
        }
    }

    fn fresh_deadline(demand: FrameDemand, now: Instant) -> Option<Instant> {
        match demand {
            FrameDemand::OnDemand => None,
            FrameDemand::At(at) => Some(at),
            FrameDemand::Continuous(_) => Some(now),
        }
    }
}

fn earliest(left: Option<Instant>, right: Option<Instant>) -> Option<Instant> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (one, None) | (None, one) => one,
    }
}

const PRESENT_RETRY: std::time::Duration = std::time::Duration::from_millis(16);

fn unserved_frame_grace(demand: FrameDemand) -> std::time::Duration {
    match demand {
        FrameDemand::Continuous(fps) => continuous_period(fps),
        FrameDemand::OnDemand | FrameDemand::At(_) => PRESENT_RETRY,
    }
}

fn continuous_period(fps: std::num::NonZeroU32) -> std::time::Duration {
    std::time::Duration::from_secs_f64(1.0 / f64::from(fps.get()))
        .max(std::time::Duration::from_nanos(1))
}

fn next_continuous_deadline(
    hit: Instant,
    now: Instant,
    period: std::time::Duration,
) -> Option<Instant> {
    let (next, missed) = continuous_deadline_after(hit, now, period)?;
    if missed > 0 {
        nana_diagnostics::metric!(nana_diagnostics::framework::host::FRAMES_DROPPED, missed);
    }
    Some(next)
}

fn continuous_deadline_after(
    hit: Instant,
    now: Instant,
    period: std::time::Duration,
) -> Option<(Instant, u64)> {
    let mut next = hit.checked_add(period)?;
    let mut missed = 0;
    while next <= now {
        next = next.checked_add(period)?;
        missed += 1;
    }
    Some((next, missed))
}

#[cfg(test)]
mod frame_schedule_tests {
    use super::FrameDemand;
    use super::FrameSchedule;
    use std::num::NonZeroU32;
    use std::time::{Duration, Instant};

    #[test]
    fn continuous_schedule_advances_once_when_caught_up_and_skips_stalled_slots() {
        let start = Instant::now();
        let period = Duration::from_secs_f64(1.0 / 60.0);
        let mut schedule = FrameSchedule::default();
        let fps = NonZeroU32::new(60).unwrap();

        let (due, deadline) = schedule.update(FrameDemand::Continuous(fps), start);
        assert!(due);
        assert_eq!(deadline, Some(start + period));

        let (due, deadline) = schedule.update(
            FrameDemand::Continuous(fps),
            start + period * 3 + Duration::from_millis(2),
        );
        assert!(due);
        assert_eq!(deadline, Some(start + period * 4));
    }
}
