use crate::markdown_drawing::MarkdownDrawingCommand;
use crate::{NativeMarkdown, RichTextEvent};
use nana_ui_core::{AlignSpec, BoxSizing, LengthSpec};
use nana_ui_input::{
    CanonicalInputEvent, CursorIcon, DeviceId, EndpointGeneration, HeadlessHostServices,
    InputMetadata, InputPayload, InputSequence, InputSourceId, InputTimestamp, PointerId,
    PointerInput, PointerPhase, PointerType,
};
use nana_ui_runtime::__framework::test_input::{Gesture, PointerFixture, TestInput};
use nana_ui_runtime::__framework::{assert_matches_cold, bundled_face_shaper, product_frame};
use nana_ui_runtime::view::widget;
use nana_ui_runtime::{
    AppContext, Button, DocumentId, Entity, InputModifiers, LayoutViewport, MutationQueue,
    NodeStyle, StableNodeId, Stack, TextInput,
};
use std::sync::{Arc, Mutex};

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

#[cfg(feature = "rich-text")]
#[test]
fn markdown_link_pointer_uses_the_painted_padded_content_and_cancels_stolen_capture() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let mut markdown = NativeMarkdown::from_source("[Open](https://example.com)");
    let layout = Arc::make_mut(&mut markdown.style.layout);
    layout.padding = Some(nana_ui_core::LengthSpec::Px(28.0));
    layout.border_width = Some(3.0);
    let markdown = context.create_component(document, markdown).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    context
        .on(markdown, move |_, event: &RichTextEvent, _| {
            sink.lock().unwrap().push(event.clone())
        })
        .unwrap();
    context.resolve_styles(&[markdown.stable_id()]).unwrap();
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(300.0, 160.0))
        .unwrap();
    context.rebuild_hit_test(document);
    let drawing = NativeMarkdown::layout_in(context.world(), markdown.stable_id())
        .expect("markdown layout")
        .drawing;
    let bounds = drawing
        .commands
        .iter()
        .find_map(|command| match command {
            MarkdownDrawingCommand::Text { bounds, .. } => Some(*bounds),
            _ => None,
        })
        .expect("painted link text");
    let x = bounds.x + 1.0;
    let y = bounds.y + bounds.height / 2.0;
    assert!(bounds.x >= 31.0);
    let mut adapter = TestInput::default();
    adapter
        .dispatch(&mut context, document, &pointer(PointerPhase::Down, x, y))
        .unwrap();
    adapter
        .dispatch(&mut context, document, &pointer(PointerPhase::Up, x, y))
        .unwrap();
    assert!(events.lock().unwrap().iter().any(|event| matches!(event, RichTextEvent::LinkActivated(url) if url.as_ref() == "https://example.com")));
    events.lock().unwrap().clear();
    adapter
        .dispatch(&mut context, document, &pointer(PointerPhase::Down, x, y))
        .unwrap();
    let other = context
        .create_component(document, Button::new("new owner"))
        .unwrap();
    let mut queue = MutationQueue::new();
    queue.capture_pointer(1, other.stable_id());
    context.commit_mutations(queue).unwrap();
    assert!(
        crate::rich_text::end_rich_text_pointer(&mut context, document, 1, x, y, false).unwrap()
    );
    assert_eq!(
        context.world().pointer_capture(document, 1),
        Some(other.stable_id())
    );
    assert!(events.lock().unwrap().is_empty());
}

fn document(id: u64) -> DocumentId {
    DocumentId::new(id).unwrap()
}

fn event(
    source: InputSourceId,
    generation: EndpointGeneration,
    sequence: u64,
    payload: InputPayload,
) -> CanonicalInputEvent {
    CanonicalInputEvent {
        metadata: InputMetadata {
            source,
            device: DeviceId(1),
            generation,
            sequence: InputSequence(sequence),
            timestamp: InputTimestamp(sequence),
        },
        payload,
    }
}

fn routed_pointer(phase: PointerPhase, x: f32, y: f32) -> InputPayload {
    InputPayload::Pointer(PointerInput {
        pointer_id: PointerId(42),
        ..PointerInput::mouse(phase, x, y)
    })
}

#[cfg(feature = "rich-text")]
#[test]
fn native_markdown_hover_cursors_and_scrolled_diagram_click() {
    let mut context = crate::tests::context();
    let doc = document(35);
    let source = InputSourceId(35);
    let generation = EndpointGeneration(1);
    context.bind_input_source(source, generation, doc).unwrap();

    let scroll = context
        .create_component(
            doc,
            nana_ui_runtime::ScrollView::new(nana_ui_runtime::ScrollAxes::Vertical).style({
                let mut style = NodeStyle::default();
                let layout = std::sync::Arc::make_mut(&mut style.layout);
                layout.width = Some(nana_ui_core::LengthSpec::Px(220.0));
                layout.height = Some(nana_ui_core::LengthSpec::Px(260.0));
                style
            }),
        )
        .unwrap();
    let spacer = nana_ui_runtime::Stack::column(0.0).with_layout(|layout| {
        layout.width = Some(nana_ui_core::LengthSpec::Px(200.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(80.0));
        layout.flex_shrink = Some(0.0);
    });
    let spacer = context.create_component(doc, spacer).unwrap();
    context.append_child(scroll, spacer).unwrap();

    let md_src = concat!(
        "Plain text and [link](https://example.test)\n\n",
        "```mermaid\nflowchart LR\nA[Long label one] --> B[Long label two] --> C[Long label three]\n```\n\n",
        "```mermaid\nflowchart TD\nP-->Q\n```",
    );
    let markdown = context
        .create_component(doc, crate::NativeMarkdown::from_source(md_src))
        .unwrap();
    context.append_child(scroll, markdown).unwrap();
    let tail = nana_ui_runtime::Stack::column(0.0).with_layout(|layout| {
        layout.width = Some(nana_ui_core::LengthSpec::Px(200.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(240.0));
        layout.flex_shrink = Some(0.0);
    });
    let tail = context.create_component(doc, tail).unwrap();
    context.append_child(scroll, tail).unwrap();

    let activated = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&activated);
    context
        .on(markdown, move |_, event: &crate::RichTextEvent, _| {
            if let crate::RichTextEvent::DiagramActivated(diagram) = event {
                sink.lock().unwrap().push(diagram.clone());
            }
        })
        .unwrap();

    let viewport = nana_ui_runtime::LayoutViewport::new(300.0, 400.0);
    let settle = |cx: &mut AppContext| {
        let work = cx.take_system_work();
        cx.resolve_styles(&work.style).unwrap();
        cx.shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
            .unwrap();
        cx.layout_document(doc, viewport).unwrap();
        cx.rebuild_hit_test(doc);
    };
    settle(&mut context);
    context
        .scroll_to(scroll, nana_ui_runtime::ScrollOffset { x: 0.0, y: 80.0 })
        .unwrap();
    settle(&mut context);

    let scrolled_y = context
        .world()
        .scroll_offset(scroll.stable_id())
        .unwrap_or_default()
        .y;
    assert!((scrolled_y - 80.0).abs() < 0.5, "scrolled_y={scrolled_y}");

    let id = markdown.stable_id();
    let content =
        nana_ui_runtime::__framework::world_component_content_box(context.world(), id).unwrap();
    let geom = context
        .read(markdown, |view| {
            NativeMarkdown::markdown_layout(context.world(), id, view.blocks(), content)
        })
        .unwrap();
    let wide = geom.blocks[1].diagram_placement().unwrap();
    let small = geom.blocks[2].diagram_placement().unwrap();
    assert!(wide.scale < 1.0);
    assert_eq!(small.scale, 1.0);

    let link_box = geom.blocks[0]
        .graphemes
        .iter()
        .find(|g| g.link.is_some())
        .unwrap()
        .bounds;
    let plain_box = geom.blocks[0].graphemes[0].bounds;
    let to_window = |lx: f32, ly: f32| (lx, ly - scrolled_y);

    let mut services = HeadlessHostServices::new();
    let mut move_to = |seq, lx, ly, services: &mut HeadlessHostServices| {
        let (wx, wy) = to_window(lx, ly);
        context
            .route_input(
                &event(
                    source,
                    generation,
                    seq,
                    routed_pointer(PointerPhase::Move, wx, wy),
                ),
                services,
                None,
            )
            .unwrap();
        services.cursor()
    };

    assert_eq!(
        move_to(1, plain_box.x + 1.0, plain_box.y + 1.0, &mut services),
        CursorIcon::Default
    );
    assert_eq!(
        move_to(2, link_box.x + 1.0, link_box.y + 1.0, &mut services),
        CursorIcon::Pointer
    );
    assert_eq!(
        move_to(
            3,
            wide.bounds.x + wide.bounds.width * 0.5,
            wide.bounds.y + wide.bounds.height * 0.5,
            &mut services,
        ),
        CursorIcon::ZoomIn
    );
    assert_eq!(
        move_to(
            4,
            small.bounds.x + small.bounds.width * 0.5,
            small.bounds.y + small.bounds.height * 0.5,
            &mut services,
        ),
        CursorIcon::Pointer
    );

    let (wx, wy) = to_window(
        wide.bounds.x + wide.bounds.width * 0.5,
        wide.bounds.y + wide.bounds.height * 0.5,
    );
    context
        .route_input(
            &event(
                source,
                generation,
                5,
                routed_pointer(PointerPhase::Down, wx, wy),
            ),
            &mut services,
            None,
        )
        .unwrap();
    context
        .route_input(
            &event(
                source,
                generation,
                6,
                routed_pointer(PointerPhase::Up, wx, wy),
            ),
            &mut services,
            None,
        )
        .unwrap();
    let hits = activated.lock().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].block_index, 1);
    assert!(hits[0].source.contains("Long label one"));
}

#[cfg(feature = "rich-text")]
#[test]
fn constrained_auto_height_contains_wrapped_markdown_and_flow_actions() {
    for (maximum, sizing, declared, minimum) in [
        (
            LengthSpec::Percent(76.0),
            BoxSizing::BorderBox,
            LengthSpec::FitContent,
            None,
        ),
        (
            LengthSpec::min2(
                nana_ui_core::LengthAtom::Percent(76.0),
                nana_ui_core::LengthAtom::Px(620.0),
            ),
            BoxSizing::BorderBox,
            LengthSpec::FitContent,
            None,
        ),
        (
            LengthSpec::Px(620.0),
            BoxSizing::ContentBox,
            LengthSpec::Px(50.0),
            Some(LengthSpec::Px(100.0)),
        ),
        (
            LengthSpec::Px(620.0),
            BoxSizing::BorderBox,
            LengthSpec::Px(50.0),
            Some(LengthSpec::Px(100.0)),
        ),
    ] {
        let document = DocumentId::new(601).unwrap();
        let mut context = crate::tests::context();
        let root = context
            .create_component(document, Stack::fill_column(0.0))
            .unwrap();
        let bubble = context
            .create_detached_component(
                document,
                Stack::column(6.0)
                    .width(declared)
                    .padding_xy(14.0, 10.0)
                    .with_layout(|layout| {
                        layout.max_width = Some(maximum);
                        layout.min_width = minimum;
                        layout.box_sizing = sizing;
                    }),
            )
            .unwrap();
        let markdown = context
            .create_detached_component(
                document,
                NativeMarkdown::parse(&"换行内容需要完整参与父容器的自然高度。".repeat(32)),
            )
            .unwrap();
        NativeMarkdown::assemble(&mut context, markdown).unwrap();
        let actions = context
            .create_detached_component(document, Stack::row(0.0).height(LengthSpec::Px(28.0)))
            .unwrap();
        let following = context
            .create_detached_component(document, Stack::row(0.0).height(LengthSpec::Px(22.0)))
            .unwrap();
        context.append_child(root, bubble).unwrap();
        context.append_child(bubble, markdown).unwrap();
        context.append_child(bubble, actions).unwrap();
        context.append_child(root, following).unwrap();
        for width in [1000.0, 640.0, 400.0, 1000.0] {
            context
                .layout_document(document, LayoutViewport::new(width, 1200.0))
                .unwrap();
            let world = context.world();
            let parent = world.layout_box(bubble.stable_id()).unwrap();
            if minimum.is_some() {
                let expected = if sizing == BoxSizing::ContentBox {
                    128.0
                } else {
                    100.0
                };
                assert_eq!(parent.width, expected);
            }
            let text = world.layout_box(markdown.stable_id()).unwrap();
            let action = world.layout_box(actions.stable_id()).unwrap();
            let next = world.layout_box(following.stable_id()).unwrap();
            assert!(
                action.y >= text.y + text.height,
                "{parent:?} {text:?} {action:?}"
            );
            assert!(
                action.y + action.height + 10.0 <= parent.y + parent.height + 0.1,
                "flow content and padding must fit at {width}: {parent:?} {text:?} {action:?}"
            );
            assert!(
                next.y >= parent.y + parent.height,
                "following row must start after the complete bubble"
            );
        }
    }
}

/// A baseline-aligned row puts markdown on the baseline of its first line of
/// text, whatever block opens it: a box without text (an icon slot) sits on
/// a heading's first line as it does on a paragraph's.
#[cfg(feature = "rich-text")]
#[test]
fn baseline_row_aligns_markdown_on_its_first_line() {
    for source in [
        "### 时间线标题\n\n正文",
        "正文段落第一行",
        "```rust\nlet a = 1;\n```",
    ] {
        let document = DocumentId::new(602).unwrap();
        let mut context = crate::tests::context();
        let root = context
            .create_component(document, Stack::fill_column(0.0))
            .unwrap();
        let row = context
            .create_detached_component(document, Stack::row(8.0).align(AlignSpec::Baseline))
            .unwrap();
        let slot = context
            .create_detached_component(
                document,
                Stack::row(0.0)
                    .width(LengthSpec::Px(28.0))
                    .height(LengthSpec::Px(28.0)),
            )
            .unwrap();
        let markdown = context
            .create_detached_component(document, NativeMarkdown::parse(source))
            .unwrap();
        NativeMarkdown::assemble(&mut context, markdown).unwrap();
        context.append_child(root, row).unwrap();
        context.append_child(row, slot).unwrap();
        context.append_child(row, markdown).unwrap();
        context
            .layout_document(document, LayoutViewport::new(800.0, 600.0))
            .unwrap();
        let world = context.world();
        let slot_box = world.layout_box(slot.stable_id()).unwrap();
        let text_box = world.layout_box(markdown.stable_id()).unwrap();
        let blocks = crate::NativeMarkdownVisual::in_world(world, markdown.stable_id())
            .unwrap()
            .blocks
            .clone();
        let (first, _) = NativeMarkdown::markdown_baselines(
            world,
            markdown.stable_id(),
            &blocks,
            text_box.width,
        )
        .unwrap();
        assert!(
            (text_box.y + first - (slot_box.y + slot_box.height)).abs() < 0.5,
            "{source:?}: slot {slot_box:?} markdown {text_box:?} first baseline {first}"
        );
    }
}

fn viewport() -> LayoutViewport {
    LayoutViewport::new(800.0, 600.0)
}

/// A markdown image that resolves its size makes the document taller: the
/// block list it projects moved, and layout hears of it.
#[cfg(feature = "rich-text")]
#[test]
fn issue263_a_markdown_image_resolving_lays_its_document_out_again() {
    let document = DocumentId::new(1).unwrap();
    let build = |resolved: bool| {
        let mut context = crate::tests::context();
        let root = context
            .create_component(document, nana_ui_runtime::Stack::column(0.0))
            .unwrap();
        let mut markdown =
            crate::NativeMarkdown::from_source("before\n\n![picture](image.png)\n\nafter");
        if resolved {
            markdown.resolve_image("image.png", "data:image/png;base64,test", 200, 80);
        }
        let entity = context
            .create_detached_component(document, markdown)
            .unwrap();
        context.append_child(root, entity).unwrap();
        (context, entity)
    };
    let mut shaper = bundled_face_shaper();
    let (mut context, entity) = build(false);
    product_frame(&mut context, document, viewport(), &mut shaper);
    let before = context.world().layout_box(entity.stable_id()).unwrap();
    context
        .update_component(entity, |markdown, _| {
            markdown.resolve_image("image.png", "data:image/png;base64,test", 200, 80)
        })
        .unwrap();
    let counters = product_frame(&mut context, document, viewport(), &mut shaper);
    assert!(counters.frontier.seeds > 0);
    let after = context.world().layout_box(entity.stable_id()).unwrap();
    assert!(after.height > before.height, "{before:?} -> {after:?}");
    let (mut cold, _) = build(true);
    product_frame(&mut cold, document, viewport(), &mut shaper);
    assert_matches_cold(&mut context, &mut cold, document);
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

#[cfg(feature = "rich-text")]
#[test]
fn markdown_in_a_view_gets_its_fence_children() {
    let (mut cx, document, _) = setup();
    let source = "文字\n\n```rust\nfn main() {}\n```\n";
    let hand = cx
        .create_component(document, NativeMarkdown::from_source(source))
        .unwrap();
    NativeMarkdown::assemble(&mut cx, hand).unwrap();
    let view = cx
        .mount_view_root(document, || widget(NativeMarkdown::from_source(source)))
        .unwrap();
    assert_eq!(shape(&cx, view.roots()[0]), shape(&cx, hand.stable_id()));
    assert!(!children(&cx, hand.stable_id()).is_empty());
}

#[test]
#[cfg(feature = "rich-text")]
fn selection_reads_back_from_editors_and_from_focused_rich_text() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("Nana"))
        .unwrap();
    assert!(context.focus_node(document, input.stable_id()).unwrap());
    assert_eq!(
        context.focused_selected_text(document),
        None,
        "a caret selects nothing"
    );
    assert!(context.select_all_focused_text(document).unwrap());
    assert_eq!(
        context.focused_selected_text(document).as_deref(),
        Some("Nana")
    );
    assert!(
        !context.select_all_focused_text(document).unwrap(),
        "selecting all twice is not a change"
    );
    assert_eq!(
        context.cut_focused_text(document).unwrap().as_deref(),
        Some("Nana")
    );
    assert_eq!(context.world().text(input.stable_id()), Some(""));
    assert_eq!(context.cut_focused_text(document).unwrap(), None);

    let text = context
        .create_component(
            document,
            crate::SelectableRichText::new([crate::RichSpan::plain("Hello")]),
        )
        .unwrap();
    assert!(context.focus_node(document, text.stable_id()).unwrap());
    let area = nana_ui_runtime::LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 20.0,
    };
    let caret = |index: usize| index as f32 * crate::GRAPHEME_ADVANCE + 1.0;
    context
        .read(text, |text| {
            assert!(text.pointer_down(caret(0), 8.0, area));
            assert!(text.pointer_move(caret(4), 8.0, area));
            text.pointer_up(caret(4), 8.0, area)
        })
        .unwrap();
    assert_eq!(
        context.focused_selected_text(document).as_deref(),
        Some("Hell"),
        "a rich-text selection is what a host copy takes"
    );
    assert_eq!(
        context.cut_focused_text(document).unwrap(),
        None,
        "rich text is not editable, so nothing is cut"
    );
}
