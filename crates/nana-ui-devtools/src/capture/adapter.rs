//! Adapter trait and reusable helpers for RuntimeAgentSession and HeadlessHost.

use std::time::Duration;

use nana_ui_platform::PointerPhase;

use crate::agent::protocol::{KeyStroke, PointerGesture, ThemeName};
use crate::agent::{AgentError, AgentSession, RuntimeAgentSession};
use crate::offscreen::{Size, SnapshotImage};

use super::protocol::{
    CaptureAction, CaptureTarget, PointerPhaseWire, RecordedEvent, ShotRequest, SurfaceRequest,
};

#[cfg(feature = "headless-host")]
use crate::headless::HeadlessHost;
#[cfg(feature = "headless-host")]
use nana_ui_platform::{InputModifiers, InputPayload, KeyState, WheelInput, WheelUnit, WindowId};
#[cfg(feature = "headless-host")]
use nana_ui_renderer::RuntimeProgram;

pub enum CaptureFrame {
    PainterRgba { size: Size<u32>, pixels: Vec<u8> },
    StraightImage(SnapshotImage),
}

pub struct CaptureOutput {
    pub frame: CaptureFrame,
    pub opaque: bool,
    pub scale: f32,
    pub theme: Option<ThemeName>,
}

pub struct CaptureContext<'a> {
    pub frame: u32,
    pub t_ms: u64,
    pub fps: u32,
    pub events: &'a mut Vec<RecordedEvent>,
}

impl<'a> CaptureContext<'a> {
    pub fn emit(&mut self, kind: impl Into<String>, label: Option<String>) {
        self.events.push(RecordedEvent {
            t_ms: self.t_ms,
            kind: kind.into(),
            label,
        });
    }
}

pub trait CaptureAdapter {
    fn begin_shot(&mut self, shot: &ShotRequest) -> Result<(), AgentError>;

    fn step_to(
        &mut self,
        frame: u32,
        t_ms: u64,
        dt: Duration,
        events: &mut Vec<RecordedEvent>,
    ) -> Result<(), AgentError>;

    fn run_action(
        &mut self,
        action: &CaptureAction,
        ctx: &mut CaptureContext<'_>,
    ) -> Result<(), AgentError>;

    fn capture_surface(&mut self, surface: &SurfaceRequest) -> Result<CaptureOutput, AgentError>;

    fn is_quiescent(&self) -> bool {
        true
    }

    fn end_shot(&mut self, _shot: &ShotRequest) -> Result<(), AgentError> {
        Ok(())
    }
}

pub fn advance_runtime_session(
    session: &mut RuntimeAgentSession,
    t_ms: u64,
) -> Result<(), AgentError> {
    let ts = Duration::from_millis(t_ms);
    session.document_mut().context_mut().advance_animations(ts);
    session.document_mut().sync_presentation_clock(ts);
    session.flush()?;
    Ok(())
}

fn pointer_phase(phase: PointerPhaseWire) -> PointerPhase {
    match phase {
        PointerPhaseWire::Move => PointerPhase::Move,
        PointerPhaseWire::Down => PointerPhase::Down,
        PointerPhaseWire::Up => PointerPhase::Up,
        PointerPhaseWire::Cancel => PointerPhase::Cancel,
    }
}

fn resolve_point(
    session: &dyn AgentSession,
    target: &CaptureTarget,
) -> Result<(u64, Option<(f32, f32)>), AgentError> {
    let wire = target.to_agent_target();
    let node = session.resolve(&wire)?;
    Ok((node, session.node_center(node)))
}

pub fn apply_action_to_runtime_session(
    session: &mut RuntimeAgentSession,
    action: &CaptureAction,
) -> Result<(), AgentError> {
    match action {
        CaptureAction::Click { target, button, .. } => {
            let button = button.unwrap_or(0);
            let wire = target.to_agent_target();
            if let Some((x, y)) = wire.point() {
                session.pointer(PointerGesture::Click { x, y, button })?;
                return Ok(());
            }
            let (node, center) = resolve_point(session, target)?;
            if button == 0 {
                session.activate(node)?;
            } else {
                let (x, y) =
                    center.ok_or_else(|| AgentError(format!("node {node} has no geometry")))?;
                session.pointer(PointerGesture::Click { x, y, button })?;
            }
            Ok(())
        }
        CaptureAction::Hover { target, .. } => {
            let wire = target.to_agent_target();
            let point = match wire.point() {
                Some(p) => p,
                None => {
                    let (node, center) = resolve_point(session, target)?;
                    center.ok_or_else(|| AgentError(format!("node {node} has no geometry")))?
                }
            };
            session.hover_xy(point.0, point.1)
        }
        CaptureAction::Pointer {
            phase,
            x,
            y,
            button,
            buttons,
            ..
        } => {
            let button = button.unwrap_or(match phase {
                PointerPhaseWire::Move => -1,
                _ => 0,
            });
            let buttons = buttons.unwrap_or(match phase {
                PointerPhaseWire::Down => 1,
                _ => 0,
            });
            session.pointer_event(pointer_phase(*phase), *x, *y, button, buttons)?;
            session.flush()?;
            Ok(())
        }
        CaptureAction::Scroll { x, y, dx, dy, .. } => {
            let info = session.describe();
            session.scroll_by(
                x.unwrap_or(info.width as f32 * 0.5),
                y.unwrap_or(info.height as f32 * 0.5),
                *dx,
                *dy,
            )
        }
        CaptureAction::Key {
            key,
            code,
            alt,
            ctrl,
            meta,
            shift,
            ..
        } => session.keyboard(KeyStroke {
            key: key.clone(),
            code: code.clone().unwrap_or_else(|| key.clone()),
            alt: *alt,
            ctrl: *ctrl,
            meta: *meta,
            shift: *shift,
        }),
        CaptureAction::Type { text, .. } => session.type_text(text),
        CaptureAction::SetValue { target, value, .. } => {
            let node = session.resolve(&target.to_agent_target())?;
            session.set_value(node, value)?;
            Ok(())
        }
        CaptureAction::SetField {
            target,
            field,
            value,
            ..
        } => {
            let node = session.resolve(&target.to_agent_target())?;
            session.set_field(node, field, value)
        }
        CaptureAction::Viewport {
            width,
            height,
            scale,
            ..
        } => {
            let info = session.describe();
            session.set_viewport(
                width.unwrap_or(info.width),
                height.unwrap_or(info.height),
                scale.unwrap_or(info.scale),
            )
        }
        CaptureAction::Theme { mode } => session.set_theme(*mode),
        CaptureAction::Clear { clear, .. } => {
            let color = match clear {
                super::protocol::ClearSpec::Theme => None,
                super::protocol::ClearSpec::Transparent => Some([0.0, 0.0, 0.0, 0.0]),
                super::protocol::ClearSpec::Rgba(rgba) => Some(*rgba),
            };
            session.set_clear(color);
            Ok(())
        }
        CaptureAction::WaitQuiescent { .. } => {
            session.flush()?;
            Ok(())
        }
        CaptureAction::Mark { .. } => Ok(()),
        CaptureAction::Typing { .. } | CaptureAction::Drag { .. } => Err(AgentError(
            "macro action must be expanded by recorder before dispatch".into(),
        )),
        CaptureAction::App { cmd, .. } => Err(AgentError(format!(
            "unhandled app action {cmd:?} for RuntimeAgentSession"
        ))),
    }
}

#[cfg(feature = "headless-host")]
pub fn apply_action_to_headless_host<P: RuntimeProgram>(
    host: &mut HeadlessHost<P>,
    window: WindowId,
    action: &CaptureAction,
) -> Result<(), AgentError> {
    match action {
        CaptureAction::Click { target, button, .. } => {
            let button = button.unwrap_or(0);
            let wire = target.to_agent_target();
            if let Some(point) = wire.point() {
                host.click_button(window, point, button)
            } else if button == 0 {
                host.activate_target(window, &wire).map(drop)
            } else {
                let point = host.target_point(window, &wire)?;
                host.click_button(window, point, button)
            }
        }
        CaptureAction::Hover { target, .. } => host.hover_target(window, &target.to_agent_target()),
        CaptureAction::Pointer {
            phase,
            x,
            y,
            button,
            buttons,
            ..
        } => {
            let button = button.unwrap_or(match phase {
                PointerPhaseWire::Move => -1,
                _ => 0,
            });
            let buttons = buttons.unwrap_or(match phase {
                PointerPhaseWire::Down => 1,
                _ => 0,
            });
            host.mouse(
                window,
                pointer_phase(*phase),
                (*x, *y),
                button,
                buttons,
                InputModifiers::default(),
            )
        }
        CaptureAction::Scroll { x, y, dx, dy, .. } => {
            let (cx, cy) = match (x, y) {
                (Some(x), Some(y)) => (*x, *y),
                _ => (200.0, 200.0),
            };
            host.input(
                window,
                InputPayload::Wheel(WheelInput {
                    pointer_id: nana_ui_platform::PointerId(1),
                    x: cx,
                    y: cy,
                    delta_x: *dx,
                    delta_y: *dy,
                    unit: WheelUnit::Pixels,
                    modifiers: InputModifiers::default(),
                }),
                None,
            )
        }
        CaptureAction::Key {
            key,
            code,
            alt,
            ctrl,
            meta,
            shift,
            ..
        } => {
            let physical = code.as_deref().unwrap_or(key.as_str());
            let modifiers = InputModifiers {
                alt: *alt,
                control: *ctrl,
                meta: *meta,
                shift: *shift,
            };
            host.key(
                window,
                (key, physical),
                KeyState::Pressed,
                false,
                modifiers,
                None,
            )?;
            host.key(
                window,
                (key, physical),
                KeyState::Released,
                false,
                modifiers,
                None,
            )
        }
        CaptureAction::Type { text, .. } => host.type_text(window, text),
        CaptureAction::SetValue { target, value, .. } => host
            .set_value(window, &target.to_agent_target(), value)
            .map(drop),
        CaptureAction::SetField {
            target,
            field,
            value,
            ..
        } => host
            .set_field(window, &target.to_agent_target(), field, value)
            .map(drop),
        CaptureAction::WaitQuiescent { max_steps } => {
            host.turn_until_quiescent(Duration::from_millis(16), max_steps.unwrap_or(120));
            Ok(())
        }
        CaptureAction::Mark { .. } => Ok(()),
        CaptureAction::Viewport { .. }
        | CaptureAction::Theme { .. }
        | CaptureAction::Clear { .. } => Err(AgentError(
            "viewport/theme/clear actions must be handled by the host program adapter".into(),
        )),
        CaptureAction::Typing { .. } | CaptureAction::Drag { .. } => Err(AgentError(
            "macro action must be expanded by recorder before dispatch".into(),
        )),
        CaptureAction::App { cmd, .. } => Err(AgentError(format!(
            "unhandled app action {cmd:?} for HeadlessHost"
        ))),
    }
}

pub struct RuntimeDocumentCaptureAdapter<F> {
    build: F,
    session: Option<RuntimeAgentSession>,
    theme: Option<ThemeName>,
    scale: f32,
}

impl<F> RuntimeDocumentCaptureAdapter<F>
where
    F: FnMut(&ShotRequest) -> Result<RuntimeAgentSession, AgentError>,
{
    pub fn new(build: F) -> Self {
        Self {
            build,
            session: None,
            theme: None,
            scale: 1.0,
        }
    }

    fn session_mut(&mut self) -> Result<&mut RuntimeAgentSession, AgentError> {
        self.session
            .as_mut()
            .ok_or_else(|| AgentError("no active capture shot".into()))
    }
}

impl<F> CaptureAdapter for RuntimeDocumentCaptureAdapter<F>
where
    F: FnMut(&ShotRequest) -> Result<RuntimeAgentSession, AgentError>,
{
    fn begin_shot(&mut self, shot: &ShotRequest) -> Result<(), AgentError> {
        let mut session = (self.build)(shot)?;
        if let Some(theme) = shot.theme {
            session.set_theme(theme)?;
        }
        let clear = match shot.clear {
            super::protocol::ClearSpec::Theme => None,
            super::protocol::ClearSpec::Transparent => Some([0.0, 0.0, 0.0, 0.0]),
            super::protocol::ClearSpec::Rgba(rgba) => Some(rgba),
        };
        session.set_clear(clear);
        session.flush()?;
        self.theme = shot.theme;
        self.scale = session.describe().scale;
        self.session = Some(session);
        Ok(())
    }

    fn step_to(
        &mut self,
        _frame: u32,
        t_ms: u64,
        _dt: Duration,
        _events: &mut Vec<RecordedEvent>,
    ) -> Result<(), AgentError> {
        let session = self.session_mut()?;
        advance_runtime_session(session, t_ms)
    }

    fn run_action(
        &mut self,
        action: &CaptureAction,
        _ctx: &mut CaptureContext<'_>,
    ) -> Result<(), AgentError> {
        if let CaptureAction::Theme { mode } = action {
            self.theme = Some(*mode);
        }
        let session = self.session_mut()?;
        apply_action_to_runtime_session(session, action)?;
        self.scale = session.describe().scale;
        Ok(())
    }

    fn capture_surface(&mut self, surface: &SurfaceRequest) -> Result<CaptureOutput, AgentError> {
        let theme = self.theme;
        let session = self.session_mut()?;
        if let Some(clear) = surface.clear {
            let color = match clear {
                super::protocol::ClearSpec::Theme => None,
                super::protocol::ClearSpec::Transparent => Some([0.0, 0.0, 0.0, 0.0]),
                super::protocol::ClearSpec::Rgba(rgba) => Some(rgba),
            };
            session.set_clear(color);
        }
        let (size, pixels) = session.screenshot_rgba()?;
        let info = session.describe();
        let opaque = info.clear[3] >= 0.999;
        Ok(CaptureOutput {
            frame: CaptureFrame::PainterRgba { size, pixels },
            opaque,
            scale: info.scale,
            theme,
        })
    }

    fn end_shot(&mut self, _shot: &ShotRequest) -> Result<(), AgentError> {
        self.session = None;
        Ok(())
    }
}
