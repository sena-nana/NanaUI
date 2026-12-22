use crate::{Dock, DockAxis, DockNode};
use nana_ui_core::{AlignSpec, FlexDirection, LayoutStyle, LengthSpec};
use nana_ui_input::{PointerPhase, PointerType};
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, PointerFixture, TestInput};
use nana_ui_runtime::__framework::{
    assert_matches_cold, bundled_face_shaper, measure_trace, product_frame,
};
use nana_ui_runtime::view::{signal, text, widget};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, InputModifiers, LayoutBox, LayoutViewport, MutationQueue,
    NodeKind, NodeStyle, StableNodeId, Stack, Text, TextContent,
};
use std::sync::Arc;

fn pointer(phase: PointerPhase, x: f32, y: f32) -> Gesture {
    pointer_with(phase, x, y, false)
}

fn pointer_with(phase: PointerPhase, x: f32, y: f32, activation_click: bool) -> Gesture {
    Gesture::from(PointerFixture {
        phase,
        pointer_id: 1,
        pointer_type: PointerType::Mouse,
        x,
        y,
        screen_x: x,
        screen_y: y,
        button: 0,
        buttons: u16::from(phase == PointerPhase::Down),
        pressure: 0.0,
        tangential_pressure: 0.0,
        tilt_x: 0,
        tilt_y: 0,
        twist: 0,
        is_primary: true,
        activation_click,
        modifiers: InputModifiers::default(),
    })
}

#[test]
#[cfg(feature = "dock")]
fn pointer_on_dock_handle_changes_split_ratio() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let first = context
        .create_component(document, Text::new("first"))
        .unwrap()
        .stable_id();
    let second = context
        .create_component(document, Text::new("second"))
        .unwrap()
        .stable_id();
    let dock = context
        .create_component(
            document,
            Dock::new(DockNode::split(
                DockAxis::Horizontal,
                0.4,
                DockNode::item("inspector", Some(first)),
                DockNode::item("console", Some(second)),
            )),
        )
        .unwrap();
    Dock::assemble(&mut context, dock).unwrap();
    let handle = context.world().node(dock.stable_id()).unwrap().children[1];
    let mut layout = MutationQueue::new();
    layout.write_layout(
        dock.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 200.0,
        },
    );
    layout.write_layout(
        handle,
        LayoutBox {
            x: 156.8,
            y: 0.0,
            width: 8.0,
            height: 200.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 160.0, 20.0)
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Move, 200.0, 20.0)
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Up, 200.0, 20.0)
            )
            .unwrap()
            .prevent_default
    );
    let ratio = context
        .read(dock, |dock| match &dock.root {
            DockNode::Split { ratio, .. } => *ratio,
            _ => panic!("split"),
        })
        .unwrap();
    assert!((ratio - (0.4_f32 + 40.0 / 392.0).clamp(0.05, 0.95)).abs() < 0.001);
}

#[test]
#[cfg(feature = "dock")]
fn keyboard_arrow_right_on_focused_dock_handle_changes_ratio() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let first = context
        .create_component(document, Text::new("first"))
        .unwrap()
        .stable_id();
    let second = context
        .create_component(document, Text::new("second"))
        .unwrap()
        .stable_id();
    let dock = context
        .create_component(
            document,
            Dock::new(DockNode::split(
                DockAxis::Horizontal,
                0.4,
                DockNode::item("inspector", Some(first)),
                DockNode::item("console", Some(second)),
            )),
        )
        .unwrap();
    Dock::assemble(&mut context, dock).unwrap();
    let handle = context.world().node(dock.stable_id()).unwrap().children[1];
    assert!(context.focus_node(document, handle).unwrap());

    let event = Gesture::from(KeyFixture {
        pressed: true,
        key: "ArrowRight".into(),
        text: None,
        code: "ArrowRight".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    });
    assert!(
        TestInput::default()
            .dispatch(&mut context, document, &event)
            .unwrap()
            .prevent_default
    );
    let ratio = context
        .read(dock, |dock| match &dock.root {
            DockNode::Split { ratio, .. } => *ratio,
            _ => panic!("split"),
        })
        .unwrap();
    assert!((ratio - 0.45).abs() < 0.001);
}

fn setup() -> (AppContext, DocumentId, StableNodeId) {
    let mut cx = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    (cx, document, parent.stable_id())
}

fn node<C: nana_ui_runtime::ComponentView>(
    cx: &AppContext,
    root: StableNodeId,
    path: &str,
) -> Entity<C> {
    let id = cx
        .resolve_assembly_path(root, path)
        .unwrap_or_else(|| panic!("no node at {path}"));
    Entity::from_stable_id(id)
}

fn children(cx: &AppContext, id: StableNodeId) -> Vec<StableNodeId> {
    cx.world().node(id).unwrap().children.to_vec()
}

/// Kind, text and children of `id`, recursively: what two ways of building
/// the same tree must agree on.
fn shape(cx: &AppContext, id: StableNodeId) -> String {
    let node = cx.world().node(id).unwrap();
    let children: Vec<_> = node.children.iter().map(|&c| shape(cx, c)).collect();
    format!(
        "{:?}{:?}[{}]",
        node.kind,
        cx.world().text(id).unwrap_or(""),
        children.join(",")
    )
}

#[cfg(feature = "dock")]
fn dock_layout(
    files: Option<StableNodeId>,
    preview: Option<StableNodeId>,
    log: Option<StableNodeId>,
) -> crate::DockNode {
    DockNode::split(
        DockAxis::Horizontal,
        0.3,
        DockNode::item("files", files),
        DockNode::tabs(
            ["preview", "log"],
            "preview",
            [("preview", preview), ("log", log)],
        ),
    )
}

#[test]
#[cfg(feature = "dock")]
fn dock_panels_are_the_children_keyed_with_their_ids() {
    let (mut cx, document, _) = setup();
    let built = nana_ui_runtime::__framework::cx_build(&mut cx, document, |ui| {
        let files = ui.detached(Text::new("文件"));
        let preview = ui.detached(Text::new("预览"));
        let log = ui.detached(Text::new("日志"));
        ui.child(
            "dock",
            Dock::new(dock_layout(
                Some(files.stable_id()),
                Some(preview.stable_id()),
                Some(log.stable_id()),
            )),
        )
    })
    .unwrap();
    Dock::assemble(&mut cx, built).unwrap();

    let tabs = std::cell::Cell::new(None);
    let view = cx
        .mount_view_root(document, || {
            let stacked = signal(false);
            tabs.set(Some(stacked));
            widget(Dock::new(dock_layout(None, None, None)))
                .bind(move |dock| {
                    if stacked.get() {
                        dock.root = crate::DockNode::tabs(
                            ["files", "preview", "log"],
                            "files",
                            [("files", None), ("preview", None), ("log", None)],
                        );
                    }
                })
                .children((
                    text("文件").key("files"),
                    text("预览").key("preview"),
                    text("日志").key("log"),
                ))
        })
        .unwrap();
    let dock = view.roots()[0];
    assert_eq!(shape(&cx, dock), shape(&cx, built.stable_id()));

    let nodes = cx.world().len();
    tabs.get().unwrap().set(true);
    cx.flush_reactive().unwrap();
    let root = cx
        .read(Entity::<Dock>::from_stable_id(dock), |d| d.root.clone())
        .unwrap();
    assert!(
        matches!(&root, crate::DockNode::Tabs { contents, .. }
            if contents.iter().all(|(_, content)| content.is_some())),
        "every tab keeps its content: {root:?}"
    );
    assert!(cx.world().len() <= nodes + 4, "no panel is rebuilt");
}

/// A document's nodes, ids handed out in order from a document node at 1.
struct Builder {
    queue: MutationQueue,
    document: DocumentId,
    next: u64,
}

impl Builder {
    fn new(document: DocumentId) -> (Self, StableNodeId) {
        let mut builder = Self {
            queue: MutationQueue::new(),
            document,
            next: 1,
        };
        let root = builder.take();
        builder.queue.create(root, document, NodeKind::Document);
        (builder, root)
    }

    fn take(&mut self) -> StableNodeId {
        self.next += 1;
        StableNodeId::new(self.next - 1).unwrap()
    }

    /// An element with no parent yet.
    fn detached(&mut self, layout: LayoutStyle) -> StableNodeId {
        let id = self.take();
        self.queue
            .create(id, self.document, NodeKind::Element { tag: "div".into() });
        self.queue.set_style(
            id,
            NodeStyle {
                layout: Arc::new(layout),
                ..NodeStyle::default()
            },
        );
        id
    }

    fn element(&mut self, parent: StableNodeId, layout: LayoutStyle) -> StableNodeId {
        let id = self.detached(layout);
        self.queue.insert(parent, id, None);
        id
    }

    fn label(&mut self, parent: StableNodeId, value: &str) {
        let id = self.take();
        self.queue.create(id, self.document, NodeKind::Text);
        self.queue.insert(parent, id, None);
        self.queue.set_text(
            id,
            TextContent {
                value: value.into(),
            },
        );
    }
}

/// A real [`Dock`] dragged through its split ratio, which it projects as
/// the flex factors of its frames: the boxes under them that read a frame's
/// width measure again, the ones that read only its height do not.
#[test]
fn issue264_a_dock_split_drag_measures_only_the_width_readers() {
    let document = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(1200.0, 800.0);
    let build = |ratio: f32| {
        let (mut b, root) = Builder::new(document);
        let page = b.element(
            root,
            LayoutStyle {
                direction: Some(FlexDirection::Row),
                align_items: AlignSpec::Stretch,
                width: Some(LengthSpec::Px(900.0)),
                height: Some(LengthSpec::Px(600.0)),
                ..LayoutStyle::default()
            },
        );
        let mut wide = Vec::new();
        let mut tall = Vec::new();
        let mut contents = Vec::new();
        for _ in 0..2 {
            let content = b.detached(LayoutStyle {
                width: Some(LengthSpec::Fill),
                height: Some(LengthSpec::Fill),
                direction: Some(FlexDirection::Column),
                ..LayoutStyle::default()
            });
            let reader = b.element(
                content,
                LayoutStyle {
                    width: Some(LengthSpec::Fill),
                    direction: Some(FlexDirection::Column),
                    ..LayoutStyle::default()
                },
            );
            b.label(
                reader,
                "a paragraph long enough to wrap over a few lines of the pane it sits in",
            );
            wide.push(reader);
            tall.push(b.element(
                content,
                LayoutStyle {
                    width: Some(LengthSpec::Px(40.0)),
                    height: Some(LengthSpec::Percent(25.0)),
                    ..LayoutStyle::default()
                },
            ));
            contents.push(content);
        }
        let mut context = crate::tests::context();
        context.commit_mutations(b.queue).unwrap();
        let dock = context
            .create_component(
                document,
                Dock::new(DockNode::split(
                    DockAxis::Horizontal,
                    ratio,
                    DockNode::item("a", Some(contents[0])),
                    DockNode::item("b", Some(contents[1])),
                )),
            )
            .unwrap();
        Dock::assemble(&mut context, dock).unwrap();
        let mut queue = MutationQueue::new();
        queue.insert(page, dock.stable_id(), None);
        context.commit_mutations(queue).unwrap();
        (context, dock, wide, tall)
    };
    let (mut context, dock, wide, tall) = build(0.5);
    let mut shaper = bundled_face_shaper();
    product_frame(&mut context, document, viewport, &mut shaper);
    let mut ratio = 0.5;
    for step in 1..=20u32 {
        ratio = 0.5 + step as f32 / 100.0;
        context
            .update_component(dock, |dock, _| {
                assert!(dock.root.set_split_ratio_at(&[], ratio));
            })
            .unwrap();
        measure_trace::begin();
        let counters = product_frame(&mut context, document, viewport, &mut shaper);
        let measured = measure_trace::take();
        assert_eq!(counters.frontier.full_document_fallbacks, 0, "{ratio}");
        assert_eq!(counters.frontier.local_subtree_fallbacks, 0, "{ratio}");
        assert_eq!(counters.text.text_nodes_shaped, 0, "{ratio}");
        for id in &tall {
            assert!(
                !measured.contains(id),
                "{ratio}: height reader {id:?} measured"
            );
        }
        assert!(
            wide.iter().all(|id| measured.contains(id)),
            "{ratio}: a width reader kept a stale measurement"
        );
    }
    let (mut cold, _, _, _) = build(ratio);
    product_frame(&mut cold, document, viewport, &mut bundled_face_shaper());
    assert_matches_cold(&mut context, &mut cold, document);
}
