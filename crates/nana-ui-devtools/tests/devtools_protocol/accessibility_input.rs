//! What assistive technology does reaches the program where every other input
//! does: once per action, after the control has handled it.

use std::sync::{Arc, Mutex};

use nana_ui_core::LengthSpec;
use nana_ui_devtools::agent::Target;
use nana_ui_devtools::headless::{HeadlessHost, HeadlessOptions, headless_geometry};
use nana_ui_devtools::offscreen;
use nana_ui_headless::{
    DocumentAccessError, RoutedInput, RuntimeDocument, RuntimeProgramUpdate, WindowDescriptor,
};
use nana_ui_platform::{InputPayload, WindowId};
use nana_ui_renderer::{RuntimeProgram, RuntimeProgramContext};
use nana_ui_runtime::view::widget;
use nana_ui_runtime::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityScrollDirection,
    AccessibilityScrollUnit, Activate, Button, DocumentId, FrameworkError, NodeStyle, RangeChanged,
    ScrollAxes, ScrollView, Select, SelectChanged, SelectOption, StableNodeId, Stack, TextInput,
};
use nana_ui_widgets::RangeField;

/// Controls queue here without a message, as an application's own queue does.
type Queue = Arc<Mutex<Vec<&'static str>>>;

struct Program {
    document: RuntimeDocument,
    queue: Queue,
    /// For each accessibility input, what the queue held.
    observed: Vec<Vec<&'static str>>,
}

impl RuntimeProgram for Program {
    type Message = ();
    type Error = String;

    fn initialize(_: &RuntimeProgramContext<()>) -> Result<(Self, Vec<()>), String> {
        let id = DocumentId::new(1).expect("document 1");
        let mut document = RuntimeDocument::new(id);
        nana_ui_shell::register_builtins(document.context_mut());
        let queue = Queue::default();
        let (pressed, stepped, picked) =
            (Arc::clone(&queue), Arc::clone(&queue), Arc::clone(&queue));
        let mut viewport = NodeStyle::default();
        Arc::make_mut(&mut viewport.layout).height = Some(LengthSpec::Px(40.0));
        document
            .context_mut()
            .mount_view_root(id, || {
                widget(Stack::column(8.0)).key("root").children((
                    widget(Button::new("Press")).key("press").on_cx(
                        move |_: &mut Button, _: &Activate, _| {
                            pressed.lock().unwrap().push("pressed");
                        },
                    ),
                    widget(RangeField::new(4.0, 0.0, 10.0, 1.0).label("Volume"))
                        .key("volume")
                        .on_cx(move |_: &mut RangeField, _: &RangeChanged, _| {
                            stepped.lock().unwrap().push("stepped");
                        }),
                    widget(Select::new(Some("a")).label("Quality").options([
                        SelectOption::new("a", "Low"),
                        SelectOption::new("b", "High"),
                    ]))
                    .key("quality")
                    .on_cx(move |_: &mut Select, _: &SelectChanged, _| {
                        picked.lock().unwrap().push("picked");
                    }),
                    widget(TextInput::new("draft").label("Title")).key("title"),
                    widget(ScrollView::new(ScrollAxes::Vertical).style(viewport))
                        .key("scroll")
                        .children(
                            widget(Stack::column(0.0)).key("rows").children(
                                (0..8)
                                    .map(|row| {
                                        widget(Button::new(format!("row {row}")))
                                            .key(format!("row-{row}"))
                                    })
                                    .collect::<Vec<_>>(),
                            ),
                        ),
                ))
            })
            .map_err(|error| error.to_string())?;
        Ok((
            Self {
                document,
                queue,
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

    fn update(&mut self, (): (), _: &RuntimeProgramContext<()>) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn input_event(
        &mut self,
        _id: WindowId,
        input: RoutedInput<'_>,
        _context: &RuntimeProgramContext<()>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        assert_eq!(input.event.payload, InputPayload::AccessibilityAction);
        assert!(input.disposition.prevent_default);
        self.observed
            .push(std::mem::take(&mut self.queue.lock().unwrap()));
        Ok(RuntimeProgramUpdate::default())
    }
}

#[test]
fn every_accessibility_action_reaches_the_program_once_as_input() {
    let Some(gpu) = offscreen::optional().map(|offscreen| offscreen.gpu) else {
        return;
    };
    let mut host = HeadlessHost::<Program>::new(
        gpu,
        WindowDescriptor::new("Accessibility"),
        headless_geometry((320.0, 400.0), 1.0),
        HeadlessOptions::default(),
    )
    .expect("headless host");
    host.turn();
    let node = |host: &HeadlessHost<Program>, role: &str, label: &str| {
        let target = Target {
            role: Some(role.into()),
            label: Some(label.into()),
            ..Target::default()
        };
        let id = host.resolve_target(WindowId::PRIMARY, &target);
        StableNodeId::new(id.unwrap_or_else(|error| panic!("{role} {label}: {error}"))).unwrap()
    };
    let press = node(&host, "button", "Press");
    let volume = node(&host, "slider", "Volume");
    let quality = node(&host, "combo-box", "Quality");
    let title = node(&host, "text-input", "Title");
    let row = node(&host, "button", "row 0");
    let world = host.program().document.context().world();
    let mut above = std::iter::successors(Some(row), |id| world.node(*id)?.parent);
    let scroll = above.find(|id| world.scroll_metrics(*id).is_some());
    let scroll = scroll.expect("the rows' scroll view");
    // The open list's second row, a virtual node found once it shows.
    let option = StableNodeId::new(u64::MAX).unwrap();

    use AccessibilityAction as A;
    let actions: Vec<(StableNodeId, A, &[&str])> = vec![
        (press, A::Focus, &[]),
        (press, A::Click, &["pressed"]),
        (volume, A::Increment, &["stepped"]),
        (volume, A::Decrement, &["stepped"]),
        (volume, A::SetValue("9".into()), &["stepped"]),
        (quality, A::Expand, &[]),
        (quality, A::Collapse, &[]),
        (quality, A::Expand, &[]),
        (option, A::Click, &["picked"]),
        (title, A::SetValue("done".into()), &[]),
        (
            scroll,
            A::Scroll(
                AccessibilityScrollDirection::Down,
                AccessibilityScrollUnit::Item,
            ),
            &[],
        ),
    ];
    for (target, action, expected) in actions {
        let name = format!("{action:?}");
        let target = if target == option {
            let rows = host.accessibility(WindowId::PRIMARY).into_iter();
            let mut rows = rows.filter(|node| node.label.as_deref() == Some("High"));
            StableNodeId::new(rows.next().expect("the open list's row").id).unwrap()
        } else {
            target
        };
        host.runtime()
            .accessibility_action(
                WindowId::PRIMARY,
                AccessibilityActionRequest { target, action },
            )
            .unwrap();
        // Seen at once, without a frame or a wakeup in between.
        assert_eq!(host.program().observed, [expected.to_vec()], "{name}");
        host.turn();
        host.turn();
        assert_eq!(host.program().observed.len(), 1, "{name}: idle turns");
        host.program_mut().observed.clear();
    }
}
