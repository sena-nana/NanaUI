//! The capture phase through a host: `HeadlessRuntime` (and the devtools
//! host built on it) offers presses to `RuntimeProgram::claim_input` before
//! routing them, exactly as a native window does.

use nana_ui::headless::{HeadlessOptions, HeadlessRuntime, headless_geometry};
use nana_ui::runtime::{
    Activate, Button, DocumentId, Entity, FrameworkError, RuntimeDocument, StableNodeId,
};
use nana_ui::{
    DocumentAccessError, GpuContext, InputClaim, InputDisposition, InputProbe, RoutedInput,
    RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate, WindowDescriptor, wgpu,
};
use nana_ui_platform::{InputPayload, PointerInput, PointerPhase, WindowId};

enum Message {}

struct ClaimProgram {
    document: RuntimeDocument,
    button: Entity<Button>,
    /// Claim primary presses on the button.
    claim: bool,
    offered: Vec<Option<StableNodeId>>,
    observed: Vec<(PointerPhase, InputDisposition)>,
}

impl RuntimeProgram for ClaimProgram {
    type Message = Message;
    type Error = String;

    fn initialize(
        _context: &RuntimeProgramContext<Message>,
    ) -> Result<(Self, Vec<Message>), String> {
        let doc_id = DocumentId::new(1).ok_or_else(|| String::from("invalid document id"))?;
        let mut document = RuntimeDocument::new(doc_id);
        let button = document
            .context_mut()
            .create_component(doc_id, Button::new("Build"))
            .map_err(|error| error.to_string())?;
        document
            .context_mut()
            .on(button, |button, _event: &Activate, _cx| {
                button.label = "Running".into();
            })
            .map_err(|error| error.to_string())?;
        Ok((
            Self {
                document,
                button,
                claim: true,
                offered: Vec::new(),
                observed: Vec::new(),
            },
            Vec::new(),
        ))
    }

    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        Ok((id == WindowId::PRIMARY).then(|| f(&self.document)))
    }

    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        Ok((id == WindowId::PRIMARY).then(|| f(&mut self.document)))
    }

    fn update(
        &mut self,
        message: Message,
        _context: &RuntimeProgramContext<Message>,
    ) -> RuntimeProgramUpdate {
        match message {}
    }

    fn claim_input(
        &mut self,
        _id: WindowId,
        probe: InputProbe<'_>,
        _context: &RuntimeProgramContext<Message>,
    ) -> InputClaim {
        self.offered.push(probe.pointer_hit);
        if self.claim && probe.pointer_hit == Some(self.button.stable_id()) {
            InputClaim::Claim
        } else {
            InputClaim::Pass
        }
    }

    fn input_event(
        &mut self,
        _id: WindowId,
        input: RoutedInput<'_>,
        _context: &RuntimeProgramContext<Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        if let InputPayload::Pointer(pointer) = &input.event.payload {
            self.observed.push((pointer.phase, input.disposition));
        }
        Ok(RuntimeProgramUpdate::default())
    }
}

fn gpu_context() -> GpuContext {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .expect("actual GPU adapter required");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("actual GPU required");
    GpuContext::from_wgpu(adapter, device, queue)
}

fn click(host: &mut HeadlessRuntime<ClaimProgram>, (x, y): (f32, f32)) {
    for phase in [PointerPhase::Move, PointerPhase::Down, PointerPhase::Up] {
        let pointer = PointerInput {
            buttons: u16::from(phase == PointerPhase::Down),
            ..PointerInput::mouse(phase, x, y)
        };
        host.input(WindowId::PRIMARY, InputPayload::Pointer(pointer), None)
            .unwrap();
    }
    host.turn();
}

fn label(host: &HeadlessRuntime<ClaimProgram>) -> Option<String> {
    let program = host.program();
    program
        .document
        .context()
        .world()
        .text(program.button.stable_id())
        .map(str::to_owned)
}

#[test]
fn a_press_the_program_claims_never_activates_the_button_under_it() {
    let mut host = HeadlessRuntime::<ClaimProgram>::new(
        gpu_context(),
        WindowDescriptor::new("Claim"),
        headless_geometry((320.0, 240.0), 1.0),
        HeadlessOptions::default(),
    )
    .expect("initialize headless runtime");
    host.turn();
    let button = host.program().button.stable_id();
    let bounds = host
        .program()
        .document
        .context()
        .world()
        .layout_box(button)
        .expect("the button is laid out");
    let center = (
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height / 2.0,
    );

    click(&mut host, center);
    let program = host.program();
    // Only the press is offered, and it names the button.
    assert_eq!(program.offered, [Some(button)]);
    let observed: Vec<_> = program
        .observed
        .iter()
        .map(|(phase, disposition)| (*phase, disposition.claimed))
        .collect();
    assert_eq!(
        observed,
        [
            (PointerPhase::Move, false),
            (PointerPhase::Down, true),
            (PointerPhase::Up, true),
        ]
    );
    assert_eq!(label(&host).as_deref(), Some("Build"));

    // Passed, the same click activates it.
    host.program_mut().claim = false;
    host.program_mut().observed.clear();
    click(&mut host, center);
    assert!(
        host.program()
            .observed
            .iter()
            .all(|(_, disposition)| !disposition.claimed)
    );
    assert_eq!(label(&host).as_deref(), Some("Running"));
}
