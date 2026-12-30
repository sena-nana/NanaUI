//! What a box paints by what is above it: whether a box over it shows a back
//! face it hides, and whether its parent paints its text. None of it is
//! extracted again when only the box above changes, and it has to paint what
//! a document built that way at once paints.
use std::sync::Arc;

use nana_ui::RuntimeDocument;
use nana_ui_core::{
    BackfaceVisibility, LayoutStyle, LengthSpec, PaintMat4, SemanticColorRole, TransformStyle,
};
use nana_ui_runtime::{
    DocumentId, LayoutViewport, MutationQueue, NodeKind, NodeStyle, StableNodeId, TextContent,
};
use nana_ui_scene::ScenePrimitiveKind;

const STAGE: u64 = 1;
const CARD: u64 = 2;
const FACE: u64 = 3;
const LEAF: u64 = 4;

fn id(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn sized(width: f32, height: f32) -> LayoutStyle {
    LayoutStyle {
        width: Some(LengthSpec::Px(width)),
        height: Some(LengthSpec::Px(height)),
        ..LayoutStyle::default()
    }
}

fn painted(layout: LayoutStyle) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(layout),
        ..NodeStyle::default()
    }
    .with_background(Some(SemanticColorRole::Accent))
}

fn turned(degrees: f32, backface: BackfaceVisibility) -> NodeStyle {
    let mut layout = sized(100.0, 100.0);
    layout.transforms = TransformStyle {
        transform_3d: (degrees != 0.0).then(|| PaintMat4::rotate_y(degrees.to_radians())),
        backface_visibility: backface,
        ..TransformStyle::default()
    }
    .into();
    painted(layout)
}

fn element(queue: &mut MutationQueue, value: u64, parent: Option<u64>, style: NodeStyle) {
    let document = DocumentId::new(1).unwrap();
    queue.create(id(value), document, NodeKind::Element { tag: "div".into() });
    queue.set_style(id(value), style);
    if let Some(parent) = parent {
        queue.insert(id(parent), id(value), None);
    }
}

fn commit(runtime: &mut RuntimeDocument, edit: impl FnOnce(&mut MutationQueue)) {
    let mut queue = MutationQueue::new();
    edit(&mut queue);
    runtime.context_mut().commit_mutations(queue).unwrap();
    let document = runtime.document();
    runtime
        .flush_with(|context, work| {
            if !work.layout_frontier_seeds.is_empty() {
                context.layout_document(document, LayoutViewport::new(400.0, 300.0))?;
            }
            Ok(())
        })
        .unwrap();
}

fn built(build: impl FnOnce(&mut MutationQueue)) -> RuntimeDocument {
    let mut runtime = RuntimeDocument::new(DocumentId::new(1).unwrap());
    commit(&mut runtime, build);
    runtime
}

/// What is painted, in paint order: whose, where and which text.
fn paint(runtime: &RuntimeDocument) -> Vec<String> {
    let scene = runtime.scene();
    scene
        .primitives()
        .map(|primitive| {
            let text = match &primitive.kind {
                ScenePrimitiveKind::Text { content, .. } => content.to_string(),
                _ => String::new(),
            };
            let bounds = scene.primitive_layout_bounds(primitive);
            let node = primitive.node.get();
            format!("{node}/{} {bounds:?} {text}", primitive.id.slot)
        })
        .collect()
}

/// A card on a stage with perspective, a face in it and a leaf in that.
fn card(card: NodeStyle, face: NodeStyle) -> RuntimeDocument {
    built(|queue| {
        let mut stage = sized(400.0, 300.0);
        stage.transforms = TransformStyle {
            css_perspective: Some(800.0),
            ..TransformStyle::default()
        }
        .into();
        element(queue, STAGE, None, painted(stage));
        element(queue, CARD, Some(STAGE), card);
        element(queue, FACE, Some(CARD), face);
        element(queue, LEAF, Some(FACE), painted(sized(20.0, 20.0)));
    })
}

#[test]
fn what_a_card_holds_turns_away_and_back_with_it() {
    use BackfaceVisibility::{Hidden, Visible};
    let face = || painted(sized(50.0, 50.0));
    let mut runtime = card(turned(0.0, Hidden), face());
    assert_eq!(paint(&runtime).len(), 4);
    // Turned away, back again, and shown from behind.
    for (degrees, backface, count) in [
        (180.0, Hidden, 1),
        (0.0, Hidden, 4),
        (180.0, Hidden, 1),
        (180.0, Visible, 4),
        (180.0, Hidden, 1),
    ] {
        commit(&mut runtime, |queue| {
            queue.set_style(id(CARD), turned(degrees, backface))
        });
        let what = format!("{degrees} {backface:?}");
        assert_eq!(
            paint(&runtime),
            paint(&card(turned(degrees, backface), face())),
            "{what}"
        );
        assert_eq!(paint(&runtime).len(), count, "{what}");
    }
}

#[test]
fn a_face_is_hidden_by_the_box_that_turns_it() {
    use BackfaceVisibility::{Hidden, Visible};
    let mut runtime = card(turned(0.0, Visible), turned(0.0, Hidden));
    for (degrees, count) in [(180.0, 2), (0.0, 4)] {
        commit(&mut runtime, |queue| {
            queue.set_style(id(CARD), turned(degrees, Visible))
        });
        let cold = card(turned(degrees, Visible), turned(0.0, Hidden));
        assert_eq!(paint(&runtime), paint(&cold), "{degrees}");
        assert_eq!(paint(&runtime).len(), count, "{degrees}");
    }
}

#[test]
fn what_leaves_a_card_turned_away_is_painted() {
    let away = || turned(180.0, BackfaceVisibility::Hidden);
    let face = || painted(sized(50.0, 50.0));
    let mut runtime = card(away(), face());
    assert_eq!(paint(&runtime).len(), 1);
    commit(&mut runtime, |queue| {
        queue.insert(id(STAGE), id(FACE), None)
    });
    assert_eq!(paint(&runtime).len(), 3, "the stage, the face and its leaf");
    commit(&mut runtime, |queue| queue.insert(id(CARD), id(FACE), None));
    assert_eq!(paint(&runtime).len(), 1, "back in what faces away");
}

#[test]
fn text_is_painted_once_as_its_parent_gains_and_loses_its_own() {
    let document = DocumentId::new(1).unwrap();
    let text = |value: &str| TextContent {
        value: value.into(),
    };
    let build = |own: &str| {
        built(|queue| {
            element(queue, STAGE, None, painted(sized(400.0, 300.0)));
            element(queue, CARD, Some(STAGE), painted(sized(100.0, 20.0)));
            queue.set_text(id(CARD), text(own));
            queue.create(id(FACE), document, NodeKind::Text);
            queue.set_text(id(FACE), text("A"));
            queue.insert(id(CARD), id(FACE), None);
        })
    };
    let texts = |runtime: &RuntimeDocument| {
        runtime
            .scene()
            .primitives()
            .filter(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Text { .. }))
            .map(|primitive| primitive.node.get())
            .collect::<Vec<_>>()
    };
    let mut runtime = build("A");
    assert_eq!(texts(&runtime), [CARD]);
    for (own, painter) in [("", FACE), ("A", CARD), ("", FACE)] {
        commit(&mut runtime, |queue| queue.set_text(id(CARD), text(own)));
        assert_eq!(paint(&runtime), paint(&build(own)), "{own:?}");
        assert_eq!(texts(&runtime), [painter], "{own:?}");
    }
    // Written while the parent paints it, it is what shows once it does not.
    commit(&mut runtime, |queue| queue.set_text(id(CARD), text("A")));
    commit(&mut runtime, |queue| queue.set_text(id(FACE), text("B")));
    assert_eq!(texts(&runtime), [CARD]);
    commit(&mut runtime, |queue| queue.set_text(id(CARD), text("")));
    assert_eq!(texts(&runtime), [FACE]);
    assert!(paint(&runtime).iter().any(|line| line.ends_with(" B")));
}
