use nana_ui_core::{LayoutStyle, LengthSpec, PositionSpec, SemanticColorRole};
use nana_ui_devtools::agent::RuntimeAgentSession;
use nana_ui_devtools::offscreen;
use nana_ui_headless::RuntimeDocument;
use nana_ui_runtime::view::{node_ref, widget};
use nana_ui_runtime::{
    DocumentId, NodeStyle, Stack, Text, TextArea, TextCompletion, TextSelection,
};
use nana_ui_scene::{PrimitiveId, RenderOperation, ScenePrimitiveKind, SceneRect};
use std::sync::Arc;

fn covered_text_pixels(text: &str) -> Vec<u8> {
    let mut document = RuntimeDocument::new(DocumentId::new(1).unwrap());
    let id = document.document();
    document
        .context_mut()
        .mount_view_root(id, || {
            let layout = Arc::new(LayoutStyle {
                position: PositionSpec::Absolute,
                offset_left: Some(LengthSpec::Px(0.0)),
                offset_top: Some(LengthSpec::Px(0.0)),
                width: Some(LengthSpec::Px(256.0)),
                height: Some(LengthSpec::Px(128.0)),
                ..Default::default()
            });
            let mut label = Text::new(text);
            label.style.layout = layout.clone();
            let cover = Stack::column(0.0).style(
                NodeStyle {
                    layout,
                    ..Default::default()
                }
                .with_background(Some(SemanticColorRole::Accent)),
            );
            // A document root, so it paints: the text must be what is
            // hidden, not the whole tree.
            widget(
                Stack::column(0.0)
                    .width(LengthSpec::Px(256.0))
                    .height(LengthSpec::Px(128.0)),
            )
            .children((widget(label), widget(cover)))
        })
        .unwrap();
    RuntimeAgentSession::new(document, 256, 128)
        .unwrap()
        .screenshot_rgba()
        .unwrap()
        .1
}

#[test]
fn later_opaque_surface_occludes_earlier_text_pixels() {
    if !offscreen::pixels_available() {
        return;
    }
    let with_text = covered_text_pixels("MMMMMMMM\nMMMMMMMM");
    let without_text = covered_text_pixels("");
    assert_eq!(
        with_text, without_text,
        "text below an opaque surface cannot remain visible"
    );
}

#[test]
fn bottom_docked_textarea_completion_popup_flips_above_and_paints_over_siblings() {
    if !offscreen::pixels_available() {
        return;
    }

    let render_case = |with_completions: bool| {
        let mut document = RuntimeDocument::new(DocumentId::new(1).unwrap());
        let id = document.document();
        let editor_ref = node_ref();
        let sibling_ref = node_ref();
        document
            .context_mut()
            .mount_view_root(id, move || {
                let mut area = TextArea::new("/").auto_grow(2, 4);
                area.state.selection = TextSelection::caret(1);
                if with_completions {
                    let items: Arc<[TextCompletion]> = (0..6)
                        .map(|index| TextCompletion::new(format!("/cmd{index}"), "cmd"))
                        .collect::<Vec<_>>()
                        .into();
                    area = area.completions(items);
                }
                let area_widget = widget(area)
                    .node_ref(editor_ref)
                    .width(LengthSpec::Px(296.0))
                    .height(LengthSpec::Px(44.0));

                // Following sibling intentionally overlaps both below and above the
                // composer area (y = 80..240) so any z-order regression paints over
                // the flipped popup.
                let overlay_sibling = Stack::column(0.0).style(
                    NodeStyle {
                        layout: Arc::new(LayoutStyle {
                            position: PositionSpec::Absolute,
                            offset_left: Some(LengthSpec::Px(0.0)),
                            offset_top: Some(LengthSpec::Px(80.0)),
                            width: Some(LengthSpec::Px(320.0)),
                            height: Some(LengthSpec::Px(160.0)),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }
                    .with_background(Some(SemanticColorRole::Accent)),
                );

                widget(
                    Stack::column(0.0)
                        .width(LengthSpec::Px(320.0))
                        .height(LengthSpec::Px(240.0)),
                )
                .children((
                    widget(
                        Stack::column(0.0)
                            .width(LengthSpec::Px(320.0))
                            .height(LengthSpec::Px(160.0)),
                    ),
                    area_widget,
                    widget(overlay_sibling).node_ref(sibling_ref),
                ))
            })
            .unwrap();

        let editor_id = editor_ref.get_untracked().expect("editor id");
        let sibling_id = sibling_ref.get_untracked().expect("sibling id");
        document
            .context_mut()
            .focus_node(id, editor_id)
            .expect("focus editor");

        let mut session = RuntimeAgentSession::new(document, 320, 240).unwrap();
        let (_, pixels) = session.screenshot_rgba().unwrap();
        (session, editor_id, sibling_id, pixels)
    };

    let (session_with, editor_id, sibling_id, pixels_with) = render_case(true);
    let (_, _, _, pixels_without) = render_case(false);

    let world = session_with.document().context().world();
    let editor_box = world.layout_box(editor_id).expect("editor layout box");
    let popup = world
        .text_input_geometry(editor_id)
        .and_then(|g| g.completion_popup)
        .expect("completion popup geometry");
    assert!(
        popup.panel.y >= 2.0 && popup.panel.y < editor_box.y,
        "popup should flip above bottom-docked editor (editor y={}), got {:?}",
        editor_box.y,
        popup.panel
    );
    assert!(
        popup.panel.y + popup.panel.height <= editor_box.y + 8.0,
        "flipped popup should sit above caret line, got {:?}",
        popup.panel
    );

    let scene = session_with.document().scene();
    let ops = scene
        .visible_operations(SceneRect {
            x: 0.0,
            y: 0.0,
            width: 320.0,
            height: 240.0,
        })
        .unwrap();
    let sibling_pos = ops
        .iter()
        .position(|op| matches!(op, RenderOperation::Draw(prim) if prim.node == sibling_id))
        .expect("following sibling primitive");
    let popup_pos = ops
        .iter()
        .position(|op| {
            matches!(
                op,
                RenderOperation::Draw(prim)
                    if *prim
                        == PrimitiveId {
                            node: editor_id,
                            slot: 90,
                        }
            )
        })
        .expect("completion popup panel primitive");
    assert!(
        popup_pos > sibling_pos,
        "completion popup (pos={popup_pos}) must paint above following sibling (pos={sibling_pos})"
    );
    assert!(
        matches!(
            scene
                .primitive(PrimitiveId {
                    node: editor_id,
                    slot: 90,
                })
                .map(|p| &p.kind),
            Some(ScenePrimitiveKind::Quad { .. })
        ),
        "slot 90 completion quad present"
    );

    // Sample pixels inside the flipped popup region above the editor (which sits
    // directly over the Accent following sibling at y >= 80): they must differ
    // from the no-popup baseline, proving the popup actually painted on top.
    let x0 = (popup.panel.x.max(0.0) as usize + 4).min(319);
    let y0 = (popup.panel.y.max(80.0) as usize + 4).min(239);
    let x1 = ((popup.panel.x + popup.panel.width) as usize).min(319);
    let y1 = ((popup.panel.y + popup.panel.height) as usize).min(239);
    let mut diff_pixels = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = (y * 320 + x) * 4;
            if pixels_with[idx..idx + 4] != pixels_without[idx..idx + 4] {
                diff_pixels += 1;
            }
        }
    }
    assert!(
        diff_pixels > 100,
        "flipped completion popup must visibly paint over the following sibling (diff_pixels={diff_pixels})"
    );
}
