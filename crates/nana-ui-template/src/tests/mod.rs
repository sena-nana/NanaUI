//! Tests of whole templates; what they share is here.

mod attacks;
mod controls;
mod expressions;
mod hostile;
mod instances;
mod interactions;
mod refusals;
mod styling;

use nana_ui_core::ThemeAppearance;
use nana_ui_headless::{NanaTextShaper, RuntimeDocument};
use nana_ui_input::{
    CommittedText, HeadlessHostServices, InputModifiers, InputPayload, KeyInput, KeyState,
    LogicalKey, PhysicalKey, PointerId, PointerInput, PointerPhase, PointerType,
};
use nana_ui_runtime::view::{IntoView, column, text};
use nana_ui_runtime::{DocumentId, FrameworkError, HeadlessInput, LayoutViewport, StableNodeId};
use serde_json::Value;

use crate::{
    AllowList, Attr, Component, Diagnostic, DiagnosticKind, Limits, MountedTemplate, Template,
};

/// What a host like the one templates are made for registers.
pub(super) fn host() -> AllowList {
    let mut allow = AllowList::new();
    allow.data("asset").unwrap();
    allow
        .formatter("count", |values| {
            Some(format!("{} items", values.first()?.as_u64()?))
        })
        .unwrap();
    for (name, value) in [
        ("--text", "theme(text)"),
        ("--bg-elev", "theme(surface)"),
        ("--accent", "theme(accent)"),
        ("--border-soft", "theme(border-soft)"),
        ("--radius-sm", "theme(radius-sm)"),
        ("--space", "6px"),
    ] {
        allow.variable(name, value).unwrap();
    }
    allow
        .component(
            Component::new("AssetImage", |props| {
                let image = props
                    .get("asset")
                    .map(|asset| format!("image:{}", asset["id"].as_str().unwrap_or("none")));
                props.style(text(image), |image| image).into_any()
            })
            .attr(Attr::json("asset").reads(["id", "kind"]))
            .attr(Attr::one_of("fit", ["cover", "contain"])),
        )
        .unwrap();
    allow
}

pub(super) fn parse(source: &str) -> Result<Template, Vec<Diagnostic>> {
    Template::parse(source, &Limits::default(), &host())
}

/// A file with `markup` as its template.
pub(super) fn file(markup: &str) -> String {
    format!("<template>{markup}</template>")
}

pub(super) fn template(markup: &str) -> Template {
    parse(&file(markup)).unwrap_or_else(|found| panic!("{markup}: {found:?}"))
}

/// The findings `source` is refused with.
pub(super) fn refused(source: &str) -> Vec<Diagnostic> {
    match parse(source) {
        Ok(_) => panic!("accepted: {source}"),
        Err(found) => {
            assert!(!found.is_empty(), "refused without a reason: {source}");
            found
        }
    }
}

/// Assert that `source` is refused for one reason, at `line`:`column`.
#[track_caller]
pub(super) fn refused_at(source: &str, kind: DiagnosticKind, line: u32, column: u32) {
    let found = refused(source);
    assert!(
        found.len() == 1
            && found[0].kind == kind
            && (found[0].line, found[0].column) == (line, column),
        "expected one {kind:?} at {line}:{column} for {source}\nfound {found:#?}"
    );
}

/// A document to mount templates in.
pub(super) struct Stage {
    pub document: RuntimeDocument,
    pub parent: StableNodeId,
    shaper: NanaTextShaper,
    input: HeadlessInput,
}

impl Stage {
    pub fn new() -> Self {
        let id = DocumentId::allocate();
        let mut document = RuntimeDocument::new(id);
        let view = document
            .context_mut()
            .mount_view_root(id, || column())
            .unwrap();
        let input = HeadlessInput::bind(document.context_mut(), id);
        Self {
            document,
            parent: view.roots()[0],
            shaper: NanaTextShaper::default(),
            input,
        }
    }

    pub fn mount(&mut self, template: &Template, data: Value) -> MountedTemplate {
        let mounted = template
            .mount(self.document.context_mut(), self.parent, data)
            .unwrap();
        self.settle();
        mounted
    }

    pub fn unmount(&mut self, mounted: MountedTemplate) {
        mounted.unmount(self.document.context_mut()).unwrap();
        self.settle();
    }

    pub fn settle(&mut self) {
        self.try_settle().unwrap();
    }

    pub fn try_settle(&mut self) -> Result<(), FrameworkError> {
        self.document
            .flush(LayoutViewport::new(400.0, 300.0), &mut self.shaper)
            .map(drop)
    }

    pub fn theme(&mut self, appearance: ThemeAppearance) {
        self.document
            .context_mut()
            .set_preset_theme(appearance)
            .unwrap();
        self.settle();
    }

    fn send(&mut self, payload: InputPayload) {
        let event = self.input.stamp(payload);
        let mut host = HeadlessHostServices::default();
        self.document
            .context_mut()
            .route_input(&event, &mut host, Some(&mut self.shaper))
            .unwrap();
        self.settle();
    }

    pub fn pointer(&mut self, phase: PointerPhase, x: f32, y: f32) {
        self.send(InputPayload::Pointer(PointerInput {
            phase,
            pointer_id: PointerId(1),
            pointer_type: PointerType::Mouse,
            x,
            y,
            screen_x: x,
            screen_y: y,
            button: 0,
            buttons: u16::from(phase != PointerPhase::Up),
            pressure: 0.5,
            tangential_pressure: 0.0,
            tilt_x: 0,
            tilt_y: 0,
            twist: 0,
            is_primary: true,
            activation_click: false,
            click_count: u8::from(phase == PointerPhase::Down),
            modifiers: InputModifiers::default(),
        }));
    }

    /// Press and release in the middle of `id`.
    pub fn click(&mut self, id: StableNodeId) {
        let at = self.document.context().world().layout_box(id).unwrap();
        let (x, y) = (at.x + at.width / 2.0, at.y + at.height / 2.0);
        self.pointer(PointerPhase::Down, x, y);
        self.pointer(PointerPhase::Up, x, y);
    }

    /// Press a key that types nothing.
    pub fn key(&mut self, key: &'static str) {
        self.send(InputPayload::Key(KeyInput {
            physical: PhysicalKey(key.into()),
            logical: LogicalKey(key.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers: InputModifiers::default(),
        }));
    }

    pub fn type_text(&mut self, text: &str) {
        self.send(InputPayload::Text(CommittedText {
            text: text.to_owned(),
            key: None,
        }));
    }

    /// `id` and everything under it, in order.
    pub fn nodes(&self, id: StableNodeId) -> Vec<StableNodeId> {
        let world = self.document.context().world();
        let mut out = Vec::new();
        let mut next = vec![id];
        while let Some(id) = next.pop() {
            out.push(id);
            next.extend(world.node(id).unwrap().children.into_iter().rev());
        }
        out
    }

    /// The nodes of a mounted template, without the container around it.
    pub fn shown(&self, mounted: &MountedTemplate) -> Vec<StableNodeId> {
        self.nodes(mounted.roots()[0]).split_off(1)
    }

    /// Everything the mounted template shows as text, node by node.
    pub fn texts(&self, mounted: &MountedTemplate) -> Vec<String> {
        let world = self.document.context().world();
        self.shown(mounted)
            .into_iter()
            .filter_map(|id| world.text(id))
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

/// The text a template of one `<Text>` shows for `data`.
pub(super) fn shown(expression: &str, data: Value) -> String {
    let template = template(&format!("<Text>{{{{ {expression} }}}}</Text>"));
    let mut stage = Stage::new();
    let mounted = stage.mount(&template, data);
    stage.texts(&mounted).concat()
}
