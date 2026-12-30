//! Per-glyph presentation on the product path: it costs no text work, asks
//! for frames only while something still moves, and moves inline objects the
//! way the shader moves the glyphs around them.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use nana_text::font::{FaceDescriptor, FallbackPolicy, FontSystem, GenericFamily, font_blob};
use nana_text::{NativeTextEngine, SharedTextEngine};
use nana_ui::RuntimeDocument;
use nana_ui_core::{
    GlyphEffect, GlyphIntro, GlyphPresentation, LayoutStyle, LengthSpec, MaterialProgram,
    MaterialRef, PresentationMask, PresentationMaskSpace, RevealSchedule, RichObject,
    RichSpanStyle, RichText, WritingModeSpec,
};
use nana_ui_runtime::{
    AnimatableProperty, AnimationId, AnimationSpec, DocumentId, Easing, Entity, LayoutViewport,
    MotionTo, MotionValue, MutationQueue, NanaTextEngineShaper, NodeKind, NodeStyle, StableNodeId,
    TextShaper,
};
use nana_ui_scene::ScenePrimitiveKind;
use nana_ui_widgets::RichTextView;

fn engine() -> SharedTextEngine {
    let mut policy = FallbackPolicy::empty();
    policy.set_generic(GenericFamily::SansSerif, ["Noto Sans SC"]);
    let mut fonts = FontSystem::with_policy(policy);
    fonts
        .register_bytes(
            font_blob(nana_ui_core::fonts::UI_FONT_REGULAR),
            &FaceDescriptor::default(),
        )
        .expect("the bundled UI face registers");
    Arc::new(Mutex::new(NativeTextEngine::new(fonts)))
}

fn viewport() -> LayoutViewport {
    LayoutViewport::new(400.0, 300.0)
}

fn settle(runtime: &mut RuntimeDocument, shaper: &mut impl TextShaper) {
    for _ in 0..4 {
        runtime.flush(viewport(), shaper).unwrap();
    }
}

fn document(value: RichText) -> (RuntimeDocument, Entity<RichTextView>) {
    document_in(value, WritingModeSpec::HorizontalTb)
}

fn document_in(
    value: RichText,
    writing_mode: WritingModeSpec,
) -> (RuntimeDocument, Entity<RichTextView>) {
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let mut queue = MutationQueue::new();
    let root = StableNodeId::new(1).unwrap();
    queue.create(root, document, NodeKind::Document);
    let column = StableNodeId::new(2).unwrap();
    queue.create(column, document, NodeKind::Element { tag: "div".into() });
    queue.insert(root, column, None);
    queue.set_style(
        column,
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(400.0)),
                writing_mode: Some(writing_mode),
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        },
    );
    runtime.context_mut().commit_mutations(queue).unwrap();
    let view = runtime
        .context_mut()
        .create_component(document, RichTextView::new(value).font_size(20.0))
        .unwrap();
    let mut queue = MutationQueue::new();
    queue.insert(column, view.stable_id(), None);
    runtime.context_mut().commit_mutations(queue).unwrap();
    (runtime, view)
}

fn at(runtime: &mut RuntimeDocument, shaper: &mut impl TextShaper, now: Duration) {
    runtime.sync_presentation_clock(now);
    runtime.flush(viewport(), shaper).unwrap();
}

#[test]
fn a_reveal_costs_no_text_work_and_asks_for_frames_only_until_it_ends() {
    let (mut runtime, view) = document(RichText::new("你好呀"));
    let mut shaper = NanaTextEngineShaper::new(engine());
    settle(&mut runtime, &mut shaper);
    assert!(!runtime.compositor_needs_tick());
    let before = runtime.context().world().last_text_work_counters();
    let reveal =
        RevealSchedule::uniform(Duration::from_secs(2), 3, 0.1).intro(GlyphIntro::fade(0.1));
    RichTextView::set_presentation(runtime.context_mut(), view, Vec::new(), Some(reveal)).unwrap();
    at(&mut runtime, &mut shaper, Duration::from_secs(2));
    let work = runtime.context().world().last_text_work_counters();
    if work != before {
        assert_eq!(work.text_nodes_shaped, 0, "a reveal shapes nothing");
        assert_eq!(work.layouts_created, 0, "nor lays anything out");
    }
    let presentation = runtime
        .scene()
        .primitives()
        .find_map(|primitive| match &primitive.kind {
            ScenePrimitiveKind::Text { presentation, .. } if primitive.node == view.stable_id() => {
                presentation.clone()
            }
            _ => None,
        })
        .expect("the text primitive carries the presentation");
    assert!(presentation.reveal.is_some());
    assert!(
        runtime.compositor_needs_tick(),
        "a reveal in progress keeps frames coming"
    );
    at(&mut runtime, &mut shaper, Duration::from_millis(2350));
    assert!(
        !runtime.compositor_needs_tick(),
        "a finished reveal stops them"
    );
}

#[test]
fn the_frame_that_ends_a_reveal_is_painted_again() {
    for intro in [GlyphIntro::fade(0.1), GlyphIntro::fade(0.0)] {
        let (mut runtime, view) = document(RichText::new("你好呀"));
        let mut shaper = NanaTextEngineShaper::new(engine());
        settle(&mut runtime, &mut shaper);
        let reveal = RevealSchedule::uniform(Duration::from_secs(2), 3, 0.1).intro(intro);
        RichTextView::set_presentation(runtime.context_mut(), view, Vec::new(), Some(reveal))
            .unwrap();
        at(&mut runtime, &mut shaper, Duration::from_secs(2));
        // The last glyph is due at 2.2 s: here it is still hidden, or has
        // only begun to fade in.
        at(&mut runtime, &mut shaper, Duration::from_millis(2190));
        let (instance, epoch) = (
            runtime.scene().instance_id(),
            runtime
                .scene()
                .change_stamp(nana_ui_scene::SceneChanges::PRESENTATION_RESTARTED),
        );
        assert!(runtime.compositor_needs_tick());
        at(&mut runtime, &mut shaper, Duration::from_millis(2350));
        assert!(!runtime.compositor_needs_tick());
        assert!(
            runtime.scene().instance_id() != instance
                || runtime
                    .scene()
                    .change_stamp(nana_ui_scene::SceneChanges::PRESENTATION_RESTARTED)
                    != epoch,
            "the painter keys the frame it keeps on these: unchanged, the \
             finished reveal would never be drawn"
        );
        let epoch = runtime
            .scene()
            .change_stamp(nana_ui_scene::SceneChanges::PRESENTATION_RESTARTED);
        at(&mut runtime, &mut shaper, Duration::from_millis(2500));
        assert_eq!(
            runtime
                .scene()
                .change_stamp(nana_ui_scene::SceneChanges::PRESENTATION_RESTARTED),
            epoch,
            "and a scene at rest stays painted"
        );
    }
}

#[test]
fn a_looping_effect_keeps_presenting_and_clearing_it_stops() {
    let value = RichText::new("wavy text").with_span(0..4, RichSpanStyle::new().effect(0));
    let (mut runtime, view) = document(value);
    let mut shaper = NanaTextEngineShaper::new(engine());
    settle(&mut runtime, &mut shaper);
    RichTextView::set_presentation(
        runtime.context_mut(),
        view,
        vec![GlyphEffect::wave(3.0)],
        None,
    )
    .unwrap();
    at(&mut runtime, &mut shaper, Duration::from_secs(100));
    assert!(runtime.compositor_needs_tick());
    let effects = runtime
        .scene()
        .primitives()
        .find_map(|primitive| match &primitive.kind {
            ScenePrimitiveKind::Text { presentation, .. } if primitive.node == view.stable_id() => {
                presentation.clone()
            }
            _ => None,
        })
        .expect("presented");
    assert_eq!(effects.cluster_effects.len(), "wavy text".len());
    assert_eq!(effects.cluster_effects[0], 0);
    assert_eq!(
        effects.cluster_effects[5],
        u16::MAX,
        "only the span plays it"
    );
    RichTextView::clear_presentation(runtime.context_mut(), view).unwrap();
    at(&mut runtime, &mut shaper, Duration::from_secs(101));
    assert!(!runtime.compositor_needs_tick());
}

#[test]
fn an_inline_sticker_reveals_with_its_place_in_the_text() {
    let value = RichText::builder()
        .plain("ab")
        .object(RichObject::image(3, "file:///s/a.png", 20.0, 20.0))
        .build();
    let (mut runtime, view) = document(value);
    let mut shaper = NanaTextEngineShaper::new(engine());
    settle(&mut runtime, &mut shaper);
    let reveal = RevealSchedule::uniform(Duration::from_secs(5), 3, 0.5);
    RichTextView::set_presentation(runtime.context_mut(), view, Vec::new(), Some(reveal)).unwrap();
    let sticker_opacity = |runtime: &RuntimeDocument| {
        runtime
            .scene()
            .primitives()
            .find(|primitive| {
                primitive.node == view.stable_id()
                    && matches!(primitive.kind, ScenePrimitiveKind::Quad { .. })
            })
            .map(|primitive| primitive.opacity)
            .expect("the sticker paints")
    };
    at(&mut runtime, &mut shaper, Duration::from_millis(5600));
    assert_eq!(
        sticker_opacity(&runtime),
        0.0,
        "its turn is the third grapheme, at 1.0s"
    );
    at(&mut runtime, &mut shaper, Duration::from_millis(6100));
    assert_eq!(sticker_opacity(&runtime), 1.0);
}

/// A container that fades is an isolated group for as long as it does, and
/// the frames it becomes one and stops being one build the primitives under
/// it again. The sticker's is built where the text lays it out and has to be
/// presented again in that frame, or it shows before its turn in the reveal.
#[test]
fn a_sticker_keeps_its_turn_in_a_reveal_while_its_container_fades() {
    let value = RichText::builder()
        .plain("ab")
        .object(RichObject::image(3, "file:///s/a.png", 20.0, 20.0))
        .build();
    let (mut runtime, view) = document(value);
    let mut shaper = NanaTextEngineShaper::new(engine());
    settle(&mut runtime, &mut shaper);
    let reveal = RevealSchedule::uniform(Duration::from_secs(5), 3, 0.5);
    RichTextView::set_presentation(runtime.context_mut(), view, Vec::new(), Some(reveal)).unwrap();
    let sticker_opacity = |runtime: &RuntimeDocument| {
        runtime
            .scene()
            .primitives()
            .find(|primitive| {
                primitive.node == view.stable_id()
                    && matches!(primitive.kind, ScenePrimitiveKind::Quad { .. })
            })
            .map(|primitive| primitive.opacity)
            .expect("the sticker paints")
    };
    at(&mut runtime, &mut shaper, Duration::from_millis(5600));
    assert_eq!(sticker_opacity(&runtime), 0.0);

    let column = StableNodeId::new(2).unwrap();
    assert!(runtime.scene().opacity_groups(view.stable_id()).is_empty());
    let mut queue = MutationQueue::new();
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            column,
            Duration::from_millis(5600),
            Duration::from_millis(100),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.5),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    runtime.context_mut().commit_mutations(queue).unwrap();
    let mut isolated = Vec::new();
    for millis in (5616..5900).step_by(16) {
        let now = Duration::from_millis(millis);
        runtime.context_mut().advance_animations(now);
        at(&mut runtime, &mut shaper, now);
        assert_eq!(
            sticker_opacity(&runtime),
            0.0,
            "at {millis} ms: its turn is the third grapheme, at 6.0 s"
        );
        isolated.push(!runtime.scene().opacity_groups(view.stable_id()).is_empty());
    }
    assert_eq!(isolated.first(), Some(&true), "the fade isolates it");
    assert_eq!(isolated.last(), Some(&false), "and its end lets it go");
}

#[test]
fn an_animated_sticker_fades_over_a_material_transition() {
    // An animated picture is a host texture: it cannot carry the material
    // mask the glyphs and still pictures play, so it fades over its progress.
    let value = RichText::builder()
        .plain("ab")
        .object(RichObject::texture(3, "sticker", 20.0, 20.0))
        .build();
    let (mut runtime, view) = document(value);
    let mut shaper = NanaTextEngineShaper::new(engine());
    settle(&mut runtime, &mut shaper);
    let mask = |start: Duration| PresentationMask {
        material: MaterialRef::new(MaterialProgram::new(
            "fn material(i:MaterialInput)->vec4<f32>{return i.color;}",
        )),
        space: PresentationMaskSpace::Local,
        start,
        duration: Duration::from_millis(400),
    };
    let mut presentation = GlyphPresentation::new(
        Vec::new(),
        Some(RevealSchedule::uniform(Duration::from_secs(5), 3, 0.5)),
    );
    presentation.transitions.entrance = Some(mask(Duration::ZERO));
    let mut queue = MutationQueue::new();
    queue.set_glyph_presentation(view.stable_id(), Some(presentation.clone()));
    runtime.context_mut().commit_mutations(queue).unwrap();
    let sticker_opacity = |runtime: &RuntimeDocument| {
        runtime
            .scene()
            .primitives()
            .find(|primitive| {
                primitive.node == view.stable_id()
                    && matches!(primitive.kind, ScenePrimitiveKind::HostTexture { .. })
            })
            .map(|primitive| primitive.opacity)
            .expect("the sticker paints")
    };
    at(&mut runtime, &mut shaper, Duration::from_millis(5900));
    assert_eq!(
        sticker_opacity(&runtime),
        0.0,
        "its turn is the third grapheme, at 1.0s"
    );
    at(&mut runtime, &mut shaper, Duration::from_millis(6200));
    let entering = sticker_opacity(&runtime);
    assert!(
        (entering - 0.5).abs() < 0.05,
        "halfway through the entrance: {entering}"
    );
    at(&mut runtime, &mut shaper, Duration::from_millis(6500));
    assert_eq!(sticker_opacity(&runtime), 1.0);

    presentation.transitions.exit = Some(mask(Duration::from_secs(10)));
    let mut queue = MutationQueue::new();
    queue.set_glyph_presentation(view.stable_id(), Some(presentation));
    runtime.context_mut().commit_mutations(queue).unwrap();
    at(&mut runtime, &mut shaper, Duration::from_millis(10_200));
    let leaving = sticker_opacity(&runtime);
    assert!(
        (leaving - 0.5).abs() < 0.05,
        "halfway through the exit: {leaving}"
    );
    at(&mut runtime, &mut shaper, Duration::from_millis(10_500));
    assert_eq!(sticker_opacity(&runtime), 0.0);
}

/// Where a waving sticker is pushed at its crest, against where it rests,
/// in text set in `writing_mode`.
fn sticker_crest_shift(writing_mode: WritingModeSpec) -> [f32; 2] {
    let value = RichText::builder()
        .plain("ab")
        .object(RichObject::image(3, "file:///s/a.png", 20.0, 20.0))
        .build();
    let len = value.text().len();
    let value = value.with_span(0..len, RichSpanStyle::new().effect(0));
    let (mut runtime, view) = document_in(value, writing_mode);
    let mut shaper = NanaTextEngineShaper::new(engine());
    settle(&mut runtime, &mut shaper);
    let presented = |runtime: &RuntimeDocument| {
        runtime
            .scene()
            .primitives()
            .find_map(|primitive| match &primitive.kind {
                ScenePrimitiveKind::Text { presentation, .. }
                    if primitive.node == view.stable_id() =>
                {
                    presentation.clone()
                }
                _ => None,
            })
    };
    let translation = |runtime: &RuntimeDocument| {
        let sticker = runtime
            .scene()
            .primitives()
            .find(|primitive| {
                primitive.node == view.stable_id()
                    && matches!(primitive.kind, ScenePrimitiveKind::Quad { .. })
            })
            .expect("the sticker paints");
        [sticker.transform.0[4], sticker.transform.0[5]]
    };
    // No stagger, one beat a second: rest on the whole second, crest a
    // quarter past.
    let wave = GlyphEffect::wave(4.0).stagger(0.0).frequency(1.0);
    RichTextView::set_presentation(runtime.context_mut(), view, vec![wave], None).unwrap();
    at(&mut runtime, &mut shaper, Duration::from_secs(100));
    assert_eq!(
        presented(&runtime).expect("presented").writing_mode,
        writing_mode,
        "the presentation takes the node's writing mode"
    );
    let rest = translation(&runtime);
    at(&mut runtime, &mut shaper, Duration::from_millis(100_250));
    let crest = translation(&runtime);
    [crest[0] - rest[0], crest[1] - rest[1]]
}

#[test]
fn a_sticker_waves_across_its_line_in_every_writing_mode() {
    let close = |shift: [f32; 2], expected: [f32; 2]| {
        (shift[0] - expected[0]).abs() < 1e-2 && (shift[1] - expected[1]).abs() < 1e-2
    };
    let horizontal = sticker_crest_shift(WritingModeSpec::HorizontalTb);
    assert!(
        close(horizontal, [0.0, -4.0]),
        "up the page: {horizontal:?}"
    );
    for mode in [WritingModeSpec::VerticalRl, WritingModeSpec::VerticalLr] {
        let shift = sticker_crest_shift(mode);
        assert!(
            close(shift, [4.0, 0.0]),
            "{mode:?}: across the column, toward line-over (the right): {shift:?}"
        );
    }
}

#[test]
fn a_transition_spans_what_a_clip_above_the_text_leaves_of_it() {
    // The masks span what shows of the text and its pictures. Only the box
    // that clips them changes: the text is not extracted again.
    let steps = [(200.0, 0.0), (10.0, 0.0), (10.0, 8.0), (200.0, 0.0)];
    let shown = |steps: &[(f32, f32)]| {
        let value = RichText::builder()
            .plain("你好呀")
            .object(RichObject::image(3, "sticker.png", 20.0, 20.0))
            .build();
        let (mut runtime, view) = document(value);
        let mut shaper = NanaTextEngineShaper::new(engine());
        let clip = StableNodeId::new(2).unwrap();
        let mut presentation = GlyphPresentation::new(Vec::new(), None);
        presentation.transitions.exit = Some(PresentationMask {
            material: MaterialRef::new(MaterialProgram::new(
                "fn material(i:MaterialInput)->vec4<f32>{return i.color;}",
            )),
            space: PresentationMaskSpace::Target,
            start: Duration::from_secs(1),
            duration: Duration::from_secs(100),
        });
        let mut queue = MutationQueue::new();
        queue.set_glyph_presentation(view.stable_id(), Some(presentation));
        runtime.context_mut().commit_mutations(queue).unwrap();
        for &(height, y) in steps {
            let mut queue = MutationQueue::new();
            let layout = LayoutStyle {
                width: Some(LengthSpec::Px(400.0)),
                height: Some(LengthSpec::Px(height)),
                overflow_y: nana_ui_core::OverflowSpec::Scroll,
                ..LayoutStyle::default()
            };
            let style = NodeStyle {
                layout: Arc::new(layout),
                ..NodeStyle::default()
            };
            queue.set_style(clip, style);
            queue.set_scroll_offset(clip, nana_ui_runtime::ScrollOffset { x: 0.0, y });
            runtime.context_mut().commit_mutations(queue).unwrap();
            at(&mut runtime, &mut shaper, Duration::from_secs(2));
        }
        let mut viewport = None;
        let mut targets = Vec::new();
        for primitive in runtime.scene().primitives() {
            match &primitive.kind {
                ScenePrimitiveKind::Text {
                    presentation: Some(presentation),
                    ..
                } => viewport = presentation.transitions.viewport,
                ScenePrimitiveKind::Quad { surface, .. } => {
                    targets.extend(surface.presentation_masks.iter().map(|mask| mask.target));
                }
                _ => {}
            }
        }
        (viewport.expect("the text presents"), targets)
    };
    for end in 1..=steps.len() {
        let kept = shown(&steps[..end]);
        assert_eq!(kept.1.len(), 1, "the picture plays the mask");
        assert_eq!(kept, shown(&steps[end - 1..end]), "after {end} steps");
    }
    let (clipped, _) = shown(&steps[..3]);
    assert_eq!((clipped.y, clipped.height), (8.0, 10.0));
}
