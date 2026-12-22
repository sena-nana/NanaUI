//! Native regression probe for anchored popup windows.
//!
//! Opens an owner and a popup hung above it, then drives the real host: the
//! popup must follow the owner, flip when the owner nears the top of the work
//! area, clamp at the work area's edge, cap an oversized request, survive
//! focus moving between owner and popup, and be dismissed when focus leaves
//! both or an unconsumed Escape arrives. Each check prints one JSON line; the
//! process exits non-zero when a check fails or the 30 s wall-clock cap ends.
//!
//! Focus checks need the probe to be allowed to take the foreground. When the
//! system withholds it they are reported as `skipped`, not passed.
use nana_ui::runtime::{
    DocumentId, FrameworkError, PopoverAlignment, PopoverPlacement, RuntimeDocument, Stack, Text,
    view::widget,
};
use nana_ui::{
    DocumentAccessError, PopupAnchor, PopupDismissReason, PopupLightDismiss, PopupPlacement,
    RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate, WindowDescriptor, WindowHandle,
    WindowRequest, run_runtime,
};
use nana_ui_platform::{WindowEvent, WindowGeometry, WindowId, host::WindowCommand};
use std::{
    collections::BTreeMap,
    convert::Infallible,
    io::{self, Write},
    time::Duration,
};

const OWNER: WindowId = WindowId::PRIMARY;
const POPUP: WindowId = WindowId(1);
const ELSEWHERE: WindowId = WindowId(2);
const OWNER_SIZE: (f64, f64) = (600.0, 120.0);
const POPUP_SIZE: (f64, f64) = (320.0, 200.0);
const SETTLE: Duration = Duration::from_millis(450);
const WALL_CLOCK_CAP: Duration = Duration::from_secs(30);
const STEPS: u32 = 10;

#[derive(Clone, Copy, Debug)]
enum Message {
    /// Perform step `n`'s action.
    Act(u32),
    /// Judge step `n` from what the host reported since.
    Check(u32),
    Timeout,
}

#[derive(Default)]
struct Probe {
    documents: BTreeMap<WindowId, RuntimeDocument>,
    windows: BTreeMap<WindowId, WindowHandle>,
    geometry: BTreeMap<WindowId, WindowGeometry>,
    focused: BTreeMap<WindowId, bool>,
    placed: Option<Result<PopupPlacement, String>>,
    dismissed: Vec<PopupDismissReason>,
    popup_hidden: bool,
    escape_seen_by_program: Option<bool>,
    /// Requests a step made, kept so a refusal is reported with its check.
    requests: Vec<(&'static str, WindowRequest<()>)>,
    failed: bool,
    skipped: u32,
}

fn report(value: serde_json::Value) {
    println!("{value}");
    io::stdout().flush().unwrap();
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.5
}

fn anchor() -> PopupAnchor {
    PopupAnchor::owner()
        .side(PopoverPlacement::Top)
        .align(PopoverAlignment::Start)
        .light_dismiss(PopupLightDismiss::Hide)
}

impl Probe {
    fn verdict(&mut self, check: &str, pass: bool, detail: serde_json::Value) {
        self.failed |= !pass;
        report(serde_json::json!({"check": check, "pass": pass, "detail": detail}));
    }

    fn skip(&mut self, check: &str, why: &str) {
        self.skipped += 1;
        report(serde_json::json!({"check": check, "skipped": why}));
    }

    fn owner_origin(&self) -> (f64, f64) {
        let position = self.geometry[&OWNER].logical_position.unwrap_or_default();
        (f64::from(position.0), f64::from(position.1))
    }

    /// The solved frame, and whether the native popup actually sits there.
    fn placement(&self) -> Option<(PopupPlacement, bool)> {
        let placed = self.placed.clone()?.ok()?;
        let actual = self.geometry.get(&POPUP)?.logical_position?;
        let in_place = near(f64::from(actual.0), placed.position.0)
            && near(f64::from(actual.1), placed.position.1);
        Some((placed, in_place))
    }

    fn group_focused(&self) -> bool {
        [OWNER, POPUP]
            .iter()
            .any(|id| self.focused.get(id).copied().unwrap_or(false))
    }

    fn request(&mut self, what: &'static str, request: WindowRequest<()>) {
        self.requests.push((what, request));
    }

    /// What the host answered to the step's requests; an unanswered or
    /// refused request fails the step.
    fn request_outcomes(&mut self) -> (bool, Vec<String>) {
        let mut ok = true;
        let outcomes = std::mem::take(&mut self.requests)
            .into_iter()
            .map(|(what, mut request)| {
                let outcome = request.try_take();
                ok &= matches!(outcome, Some(Ok(())));
                format!("{what}: {outcome:?}")
            })
            .collect();
        (ok, outcomes)
    }

    fn act(&mut self, step: u32) -> Vec<WindowCommand> {
        let owner = self.windows[&OWNER].clone();
        let popup = self.windows.get(&POPUP).cloned();
        match step {
            1 => {
                return vec![WindowCommand::Open {
                    id: POPUP,
                    settings: WindowDescriptor::popup(
                        "NanaUI anchored popup",
                        OWNER,
                        anchor(),
                        POPUP_SIZE,
                    )
                    .focus_on_show(false),
                }];
            }
            2 => self.request("owner.set_position", owner.set_position((300.0, 60.0))),
            3 => self.request("owner.set_position", owner.set_position((-200.0, 400.0))),
            4 => {
                self.request("owner.set_position", owner.set_position((300.0, 400.0)));
                let popup = popup.expect("the popup opened in step 1");
                self.request("popup.set_size", popup.set_size((5000.0, 100.0)));
            }
            5 => {
                let popup = popup.expect("the popup opened in step 1");
                self.request("popup.set_size", popup.set_size(POPUP_SIZE));
                self.request("owner.focus", owner.focus());
            }
            6 => {
                let popup = popup.expect("the popup opened in step 1");
                self.request("popup.focus", popup.focus());
            }
            7 => self.request("owner.focus", owner.focus()),
            8 => {
                self.dismissed.clear();
                return vec![WindowCommand::Open {
                    id: ELSEWHERE,
                    settings: WindowDescriptor::new("NanaUI unrelated window")
                        .initial_size(240.0, 160.0)
                        .minimum_size(120.0, 80.0),
                }];
            }
            9 => {
                self.dismissed.clear();
                let popup = popup.expect("the popup opened in step 1");
                self.request("popup.set_visible", popup.set_visible(true));
                self.request("owner.set_position", owner.set_position((300.0, 500.0)));
                self.request("owner.focus", owner.focus());
            }
            10 => {
                self.dismissed.clear();
                self.escape_seen_by_program = None;
                post_escape(&owner);
            }
            _ => {}
        }
        Vec::new()
    }

    fn check(&mut self, step: u32) {
        let owner = self.owner_origin();
        let placement = self.placement();
        let (requests_ok, requests) = self.request_outcomes();
        if !requests_ok {
            self.failed = true;
        }
        let detail = serde_json::json!({
            "requests": requests,
            "owner": owner,
            "placed": format!("{:?}", self.placed),
            "popup": format!("{:?}", self.geometry.get(&POPUP).and_then(|g| g.logical_position)),
            "focused": format!("{:?}", self.focused),
            "dismissed": format!("{:?}", self.dismissed),
            "popup_hidden": self.popup_hidden,
        });
        match step {
            1 => {
                let pass = placement.is_some_and(|(placed, in_place)| {
                    in_place
                        && placed.side == PopoverPlacement::Top
                        && near(placed.position.0, owner.0)
                        && near(placed.position.1, owner.1 - 8.0 - POPUP_SIZE.1)
                        && near(placed.size.0, POPUP_SIZE.0)
                });
                self.verdict("placed_above_owner", pass, detail);
            }
            2 => {
                let pass = placement.is_some_and(|(placed, in_place)| {
                    in_place
                        && placed.side == PopoverPlacement::Bottom
                        && near(placed.position.1, owner.1 + OWNER_SIZE.1 + 8.0)
                });
                self.verdict("follows_owner_and_flips", pass, detail);
            }
            3 => {
                // The owner hangs off the left edge; the popup stays inside
                // the work area holding the owner's centre, one margin in.
                let pass = placement.is_some_and(|(placed, in_place)| {
                    in_place
                        && placed.side == PopoverPlacement::Top
                        && placed.position.0 > owner.0 + 1.5
                });
                self.verdict("clamped_at_work_area_edge", pass, detail);
            }
            4 => {
                let pass = placement.is_some_and(|(placed, in_place)| {
                    in_place && placed.size.0 < 5000.0 && near(placed.size.1, 100.0)
                }) && self
                    .geometry
                    .get(&POPUP)
                    .is_some_and(|geometry| f64::from(geometry.logical_size.0) < 5000.0);
                self.verdict("oversized_request_is_capped", pass, detail);
            }
            5 => {
                let pass = placement.is_some_and(|(placed, in_place)| {
                    in_place && near(placed.size.0, POPUP_SIZE.0)
                });
                self.verdict("size_request_restores", pass, detail);
            }
            6 | 7 => {
                let name = if step == 6 {
                    "focus_to_popup_keeps_it_open"
                } else {
                    "focus_back_to_owner_keeps_it_open"
                };
                if !self.group_focused() {
                    self.skip(name, "the system did not give this process the foreground");
                } else {
                    let pass = self.dismissed.is_empty() && !self.popup_hidden;
                    self.verdict(name, pass, detail);
                }
            }
            8 => {
                if !self.focused.get(&ELSEWHERE).copied().unwrap_or(false) {
                    self.skip(
                        "focus_leaving_the_group_dismisses",
                        "the unrelated window did not take focus",
                    );
                } else {
                    let pass =
                        self.dismissed == [PopupDismissReason::FocusLost] && self.popup_hidden;
                    self.verdict("focus_leaving_the_group_dismisses", pass, detail);
                }
            }
            9 => {
                let pass = !self.popup_hidden
                    && placement.is_some_and(|(placed, in_place)| {
                        in_place && near(placed.position.1, owner.1 - 8.0 - POPUP_SIZE.1)
                    });
                self.verdict("shown_again_in_place", pass, detail);
            }
            10 => match self.escape_seen_by_program {
                None => self.skip(
                    "escape_dismisses",
                    "the posted key did not reach the window",
                ),
                Some(consumed) => {
                    let pass = consumed
                        && self.dismissed == [PopupDismissReason::Escape]
                        && self.popup_hidden;
                    self.verdict("escape_dismisses", pass, detail);
                }
            },
            _ => {}
        }
    }
}

/// Deliver `message` after `delay`, from a thread of its own.
fn later(context: &RuntimeProgramContext<Message>, delay: Duration, message: Message) {
    let context = context.clone();
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        context.dispatch(message);
    });
}

/// Post an Escape press to `window` only; nothing is sent to the desktop.
fn post_escape(window: &WindowHandle) {
    #[cfg(target_os = "windows")]
    use nana_ui::DesktopWindowHandleExt as _;
    #[cfg(target_os = "windows")]
    drop(window.with_native_handle(|handle| {
        use raw_window_handle::RawWindowHandle;
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};
        if let RawWindowHandle::Win32(handle) = handle.as_raw() {
            let hwnd = HWND(handle.hwnd.get() as *mut _);
            // VK_ESCAPE, scan code 1.
            let down = LPARAM(1 | (1 << 16));
            let up = LPARAM(1 | (1 << 16) | (1 << 30) | (1 << 31));
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(0x1B), down);
                let _ = PostMessageW(Some(hwnd), WM_KEYUP, WPARAM(0x1B), up);
            }
        }
    }));
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

impl RuntimeProgram for Probe {
    type Message = Message;
    type Error = Infallible;

    fn initialize(
        context: &RuntimeProgramContext<Message>,
    ) -> Result<(Self, Vec<Message>), Infallible> {
        let mut documents = BTreeMap::new();
        for (index, id, label) in [
            (1, OWNER, "Owner"),
            (2, POPUP, "Anchored popup"),
            (3, ELSEWHERE, "Elsewhere"),
        ] {
            let doc_id = DocumentId::new(index).unwrap();
            let mut doc = RuntimeDocument::new(doc_id);
            doc.context_mut()
                .mount_view_root(doc_id, move || {
                    widget(Stack::fill_column(12.0)).children(widget(Text::new(label)))
                })
                .unwrap();
            documents.insert(id, doc);
        }
        later(context, SETTLE, Message::Act(1));
        let watchdog = context.clone();
        std::thread::spawn(move || {
            std::thread::sleep(WALL_CLOCK_CAP);
            watchdog.dispatch(Message::Timeout);
        });
        Ok((
            Self {
                documents,
                ..Self::default()
            },
            vec![],
        ))
    }

    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        Ok(self.documents.get(&id).map(f))
    }

    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        Ok(self.documents.get_mut(&id).map(f))
    }

    fn update(
        &mut self,
        message: Message,
        context: &RuntimeProgramContext<Message>,
    ) -> RuntimeProgramUpdate {
        let window_commands = match message {
            // Each step is judged a settle time after its action returned, so
            // a slow action (the first popup compiles its painter) delays the
            // script instead of failing it.
            Message::Act(step) if step > STEPS => {
                later(context, Duration::ZERO, Message::Check(0));
                Vec::new()
            }
            Message::Act(step) => {
                let commands = self.act(step);
                later(context, SETTLE, Message::Check(step));
                commands
            }
            Message::Check(0) => {
                report(serde_json::json!({
                    "result": if self.failed { "fail" } else { "pass" },
                    "skipped": self.skipped,
                }));
                if self.failed {
                    std::process::exit(1);
                }
                return RuntimeProgramUpdate::exit();
            }
            Message::Check(step) => {
                self.check(step);
                later(context, Duration::from_millis(50), Message::Act(step + 1));
                Vec::new()
            }
            Message::Timeout => {
                report(serde_json::json!({"result": "fail", "reason": "wall-clock cap"}));
                std::process::exit(2);
            }
        };
        RuntimeProgramUpdate {
            window_commands,
            ..RuntimeProgramUpdate::default()
        }
    }

    fn input_event(
        &mut self,
        id: WindowId,
        input: nana_ui::RoutedInput<'_>,
        _: &RuntimeProgramContext<Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        if id == OWNER
            && matches!(&input.event.payload, nana_ui::InputPayload::Key(key)
                if key.is_pressed() && key.logical.0 == "Escape")
        {
            self.escape_seen_by_program = Some(input.disposition.prevent_default);
        }
        Ok(RuntimeProgramUpdate::default())
    }

    fn window_event(
        &mut self,
        event: WindowEvent,
        context: &RuntimeProgramContext<Message>,
    ) -> RuntimeProgramUpdate {
        match event {
            WindowEvent::Ready { id, geometry } => {
                self.windows.insert(id, context.window());
                self.geometry.insert(id, geometry);
            }
            WindowEvent::Moved { id, geometry } | WindowEvent::Resized { id, geometry } => {
                self.geometry.insert(id, geometry);
            }
            WindowEvent::FocusChanged { id, focused } => {
                self.focused.insert(id, focused);
            }
            WindowEvent::VisibilityChanged { id: POPUP, hidden } => self.popup_hidden = hidden,
            WindowEvent::PopupPlaced { id: POPUP, result } => {
                report(
                    serde_json::json!({"event": "PopupPlaced", "result": format!("{result:?}")}),
                );
                self.placed = Some(result);
            }
            WindowEvent::PopupDismissed { id: POPUP, reason } => {
                report(
                    serde_json::json!({"event": "PopupDismissed", "reason": format!("{reason:?}")}),
                );
                self.dismissed.push(reason);
            }
            WindowEvent::OpenFailed { error, .. } => {
                report(serde_json::json!({"result": "fail", "reason": error}));
                std::process::exit(3);
            }
            WindowEvent::CloseRequested { id: OWNER } => return RuntimeProgramUpdate::exit(),
            _ => {}
        }
        RuntimeProgramUpdate::default()
    }
}

fn main() -> Result<(), nana_ui::HostedRunError> {
    let mut settings = WindowDescriptor::new("NanaUI anchored popup owner")
        .initial_size(OWNER_SIZE.0, OWNER_SIZE.1)
        .minimum_size(200.0, 80.0);
    settings.initial_position = Some((300.0, 400.0));
    run_runtime::<Probe>(settings)
}
