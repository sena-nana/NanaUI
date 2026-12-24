//! Percentages in `transform` are of the node's own box, `vw` and `vh` of the
//! window: painted, hit and exposed where the same transform in pixels would
//! be, for no more work, and following the box and the window when they change
//! size, a run in flight included.

use std::sync::Arc;
use std::time::Duration;

use nana_ui::scene::{LAYER_PROMOTE_HOLD, UiScene};
use nana_ui_core::motion::{
    AnimatableProperty, Easing, MotionCurve, MotionTo, MotionValue, SpringParams,
};
use nana_ui_core::{PaintTransform, SizedTransform, TransformBox};
use nana_ui_runtime::{
    AnimationFillMode, AnimationId, AnimationSpec, DocumentId, LayoutBox, LayoutStyle, LengthSpec,
    MutationQueue, NodeKind, NodeStyle, StableNodeId, UiWorld,
};

fn id(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn sized(layout: &mut LayoutStyle, transform: SizedTransform) {
    layout.transforms.transform = Some(transform.px);
    layout.transforms.relative_translation =
        (!transform.relative.is_zero()).then_some(transform.relative);
}

/// A 400 by 300 page holding a painted box at (200, 150) and a child in it.
struct Page {
    world: UiWorld,
    scene: UiScene,
    extracted: usize,
}

impl Page {
    fn new(size: [f32; 2], configure: impl FnOnce(&mut LayoutStyle)) -> Self {
        let mut world = UiWorld::new();
        let mut q = MutationQueue::new();
        q.create(id(1), document(), NodeKind::Document);
        for n in 2..=3 {
            q.create(id(n), document(), NodeKind::Element { tag: "div".into() });
        }
        q.insert(id(1), id(2), None);
        q.insert(id(2), id(3), None);
        let mut layout = LayoutStyle::default().background([1.0, 0.0, 0.0, 1.0]);
        configure(&mut layout);
        q.set_style(
            id(2),
            NodeStyle {
                layout: Arc::new(layout),
                ..Default::default()
            },
        );
        q.set_style(
            id(3),
            NodeStyle {
                layout: Arc::new(LayoutStyle::default().background([0.0, 1.0, 0.0, 1.0])),
                ..Default::default()
            },
        );
        q.write_layout(id(1), boxed(0.0, 0.0, 400.0, 300.0));
        boxes(&mut q, size);
        world.commit(q).unwrap();
        world
            .resolve_styles(&world.document_order(document()))
            .unwrap();
        let mut page = Self {
            world,
            scene: UiScene::default(),
            extracted: 0,
        };
        page.frame();
        page
    }

    fn resize(&mut self, size: [f32; 2]) {
        let mut q = MutationQueue::new();
        boxes(&mut q, size);
        self.world.commit(q).unwrap();
        self.frame();
    }

    fn frame(&mut self) {
        self.world.rebuild_hit_test(document());
        let work = self.world.take_system_work();
        self.extracted = work.render_extraction.len();
        self.scene
            .apply_delta(self.world.extract_nodes(&work.render_extraction), []);
    }

    fn start(&mut self, spec: AnimationSpec) {
        let mut q = MutationQueue::new();
        q.start_animation(spec);
        self.world.commit(q).unwrap();
        self.frame();
    }

    /// Where the box shows, for the pointer.
    fn hit_origin(&self) -> [f32; 2] {
        let bounds = self.world.presentation_input_bounds(id(2)).unwrap();
        [bounds.x, bounds.y]
    }

    /// The box's transform as the Scene presents it at `now`.
    fn presented(&mut self, now: u64) -> [f32; 2] {
        let now = Duration::from_millis(now);
        self.world.advance_animations(now);
        self.scene.apply_presentation(
            self.world.presentation_store(),
            now,
            Some(self.world.motion_descriptors()),
        );
        let bounds = self.scene.draw_node_bounds(id(2)).unwrap();
        [bounds.x, bounds.y]
    }
}

fn boxed(x: f32, y: f32, width: f32, height: f32) -> LayoutBox {
    LayoutBox {
        x,
        y,
        width,
        height,
    }
}

fn boxes(q: &mut MutationQueue, [width, height]: [f32; 2]) {
    q.write_layout(id(2), boxed(200.0, 150.0, width, height));
    q.write_layout(id(3), boxed(200.0, 150.0, width / 2.0, height / 2.0));
}

fn assert_same(percent: &Page, px: &Page) {
    for node in [2, 3] {
        assert_eq!(
            percent.scene.draw_node_bounds(id(node)),
            px.scene.draw_node_bounds(id(node))
        );
        assert_eq!(
            percent.world.presentation_input_bounds(id(node)),
            px.world.presentation_input_bounds(id(node))
        );
        assert_eq!(
            percent
                .world
                .project_accessibility_nodes_in_viewport(&[id(node)])[0]
                .bounds,
            px.world
                .project_accessibility_nodes_in_viewport(&[id(node)])[0]
                .bounds
        );
    }
    for x in (0..400).step_by(10) {
        for y in (0..300).step_by(10) {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            assert_eq!(
                percent.world.hit_test(document(), x, y),
                px.world.hit_test(document(), x, y),
                "at {x},{y}"
            );
        }
    }
    let primitives = |page: &Page| page.scene.primitives().cloned().collect::<Vec<_>>();
    assert_eq!(primitives(percent), primitives(px));
    assert_eq!(percent.extracted, px.extracted, "no extra node is visited");
}

/// The box and what it holds are where the pixel transform puts them, at
/// every size, and a resize extracts no more nodes than it does without
/// percentages.
#[test]
fn percentages_paint_hit_and_expose_like_the_same_pixels() {
    let half_back = SizedTransform::translate_percent(-50.0, -50.0);
    let turned = SizedTransform::from(PaintTransform {
        a: 0.0,
        b: 1.0,
        c: -1.0,
        d: 0.0,
        e: 4.0,
        f: 0.0,
    })
    .then(half_back);
    for transform in [half_back, turned] {
        let mut page = Page::new([80.0, 40.0], |layout| sized(layout, transform));
        for [width, height] in [[80.0, 40.0], [120.0, 40.0], [120.0, 90.0], [30.0, 20.0]] {
            page.resize([width, height]);
            let px = SizedTransform::from(transform.resolve(width, height, None));
            let mut twin = Page::new([80.0, 40.0], |layout| sized(layout, px));
            twin.resize([width, height]);
            if [width, height] == [80.0, 40.0] {
                // The first resize is none for either.
                assert_eq!(page.extracted, 0);
            }
            assert_same(&page, &twin);
        }
    }
    let page = Page::new([80.0, 40.0], |layout| sized(layout, half_back));
    assert_eq!(page.hit_origin(), [160.0, 130.0]);
}

#[test]
fn percentages_are_of_the_transform_box() {
    let page = Page::new([80.0, 40.0], |layout| {
        layout.padding = Some(LengthSpec::Px(10.0));
        layout.transforms.transform_box = TransformBox::ContentBox;
        sized(layout, SizedTransform::translate_percent(-50.0, -50.0));
    });
    assert_eq!(page.hit_origin(), [170.0, 140.0]);
    let bounds = page.scene.draw_node_bounds(id(2)).unwrap();
    assert_eq!([bounds.x, bounds.y], [170.0, 140.0]);
}

/// `PatchTransform` is the whole transform.
#[test]
fn a_pixel_patch_replaces_percentages() {
    let mut page = Page::new([80.0, 40.0], |layout| {
        sized(layout, SizedTransform::translate_percent(-50.0, -50.0));
    });
    let mut q = MutationQueue::new();
    q.patch_transform(id(2), Some(PaintTransform::IDENTITY));
    page.world.commit(q).unwrap();
    page.frame();
    assert_eq!(page.hit_origin(), [200.0, 150.0]);
    assert_eq!(page.presented(0), [200.0, 150.0]);
}

fn slide(from: MotionValue, to: MotionValue, at: u64) -> AnimationSpec {
    let mut spec = AnimationSpec::new(
        AnimationId::new(9).unwrap(),
        id(2),
        Duration::from_millis(at),
        Duration::from_millis(1000),
        Duration::from_millis(16),
        Easing::Linear,
    )
    .with_property(AnimatableProperty::Transform)
    .with_range(from, MotionTo::Value(to));
    spec.playback.fill_mode = AnimationFillMode::Forwards;
    spec
}

fn near([x, y]: [f32; 2], [ex, ey]: [f32; 2]) {
    assert!(
        (x - ex).abs() < 1e-2 && (y - ey).abs() < 1e-2,
        "{x},{y} is not {ex},{ey}"
    );
}

/// A run started before its box has a size takes the size layout gives it,
/// follows a resize on the way without restarting, and holds its end on the
/// box it has then.
#[test]
fn a_run_follows_its_box() {
    let from = SizedTransform::translate_percent(0.0, -100.0).into();
    let to = SizedTransform::translate_percent(-50.0, 0.0).into();
    let mut page = Page::new([0.0, 0.0], |_| {});
    page.start(slide(from, to, 0));
    page.resize([80.0, 40.0]);
    page.presented(0);
    // Promoted, so the Scene presents it rather than the extracted style.
    assert!(LAYER_PROMOTE_HOLD < Duration::from_millis(500));
    near(page.presented(500), [180.0, 130.0]);
    near(page.hit_origin(), [180.0, 130.0]);
    page.resize([160.0, 80.0]);
    near(page.presented(500), [160.0, 110.0]);
    near(page.hit_origin(), [160.0, 110.0]);
    near(page.presented(1000), [120.0, 150.0]);
    page.resize([80.0, 40.0]);
    near(page.presented(1200), [160.0, 150.0]);
    near(page.hit_origin(), [160.0, 150.0]);
}

/// Reversing or interrupting on the way keeps the percentages: a later
/// resize moves the point it turned at too.
#[test]
fn an_interrupted_run_keeps_its_percentages() {
    let zero: MotionValue = SizedTransform::default().into();
    let across: MotionValue = SizedTransform::translate_percent(100.0, 0.0).into();
    let mut page = Page::new([80.0, 40.0], |_| {});
    page.start(slide(zero, across, 0));
    near(page.presented(500), [240.0, 150.0]);
    let mut back = slide(zero, zero, 500);
    back.interrupt = nana_ui_runtime::MotionInterrupt::Retarget;
    page.start(back);
    near(page.presented(500), [240.0, 150.0]);
    page.resize([160.0, 40.0]);
    near(page.presented(500), [280.0, 150.0]);
    near(page.presented(1000), [240.0, 150.0]);
    near(page.presented(1500), [200.0, 150.0]);
}

/// A spring is linear in where it starts, ends and how fast it goes, so one
/// interrupted on the way starts from a share of the box as well.
#[test]
fn an_interrupted_spring_keeps_its_percentages() {
    let spring = MotionCurve::Spring(SpringParams::new(120.0, 12.0, 1.0));
    let across = |width: f32| {
        let zero: MotionValue = SizedTransform::default().into();
        let mut page = Page::new([width, 40.0], |_| {});
        let there = SizedTransform::translate_percent(100.0, 0.0).into();
        page.start(slide(zero, there, 0).with_curve(spring));
        page.presented(200);
        let mut back = slide(zero, zero, 200).with_curve(spring);
        back.interrupt = nana_ui_runtime::MotionInterrupt::Retarget;
        page.start(back);
        page
    };
    let mut resized = across(80.0);
    resized.resize([160.0, 40.0]);
    // As if it had been this wide all along.
    let mut wide = across(160.0);
    for now in [200, 260, 400, 700] {
        let expected = wide.presented(now);
        near(resized.presented(now), expected);
        near(resized.hit_origin(), expected);
        if now == 260 {
            assert!(expected[0] > 230.0, "still on its way back: {expected:?}");
        }
    }
}

/// `vw`, `vh` and `min()` follow the window, in the style and in a run, and
/// no node lays out for it.
#[test]
fn viewport_and_compared_lengths_follow_the_window() {
    use nana_ui_core::{
        CalcExpr, ComparedTranslation, RelativeTranslation, box_layout::intern_calc,
    };
    use nana_ui_runtime::{AppContext, LayoutViewport, Stack, ViewportAxis};

    let moved = |relative| SizedTransform {
        px: PaintTransform::IDENTITY,
        relative,
    };
    // translate(10vw, min(50%, 5vh))
    let away = moved(RelativeTranslation {
        vw: [0.1, 0.0],
        compared: ComparedTranslation {
            fh: Some(intern_calc(Box::new(CalcExpr::Min(
                Box::new(CalcExpr::Percent(50.0)),
                Box::new(CalcExpr::Viewport {
                    axis: ViewportAxis::Height,
                    value: 5.0,
                }),
            )))),
            ..ComparedTranslation::NONE
        },
        ..RelativeTranslation::ZERO
    });
    let mut cx = AppContext::new();
    let doc = document();
    let block = |transform: SizedTransform| {
        Stack::column(0.0).with_layout(move |layout| {
            layout.width = Some(LengthSpec::Px(100.0));
            layout.height = Some(LengthSpec::Px(40.0));
            sized(layout, transform);
        })
    };
    let page = cx.create_component(doc, Stack::column(0.0)).unwrap();
    let still = cx.create_component(doc, block(away)).unwrap();
    let running = cx
        .create_component(doc, block(PaintTransform::IDENTITY.into()))
        .unwrap();
    cx.append_child(page, still).unwrap();
    cx.append_child(page, running).unwrap();
    let mut run = slide(
        MotionValue::Transform(PaintTransform::IDENTITY),
        away.into(),
        0,
    );
    run.target = running.stable_id();
    let mut q = MutationQueue::new();
    q.start_animation(run);
    cx.commit_mutations(q).unwrap();
    cx.advance_animations(Duration::from_millis(500));

    let mut scene = UiScene::default();
    let mut frame = |cx: &mut AppContext, width: f32, height: f32| {
        let work = cx.take_system_work();
        cx.resolve_styles(&work.style).unwrap();
        cx.layout_document(doc, LayoutViewport::new(width, height))
            .unwrap();
        cx.rebuild_hit_test(doc);
        let work = cx.take_system_work();
        scene.apply_delta(cx.world().extract_nodes(&work.render_extraction), []);
        scene.apply_presentation(
            cx.world().presentation_store(),
            Duration::from_millis(500),
            Some(cx.world().motion_descriptors()),
        );
        [still, running].map(|node| {
            let bounds = cx
                .world()
                .presentation_input_bounds(node.stable_id())
                .unwrap();
            let drawn = scene.draw_node_bounds(node.stable_id()).unwrap();
            near([drawn.x, drawn.y], [bounds.x, bounds.y]);
            [bounds.x, bounds.y]
        })
    };
    let at = |[still, running]: [[f32; 2]; 2], a, b| {
        near(still, a);
        near(running, b);
    };
    // Halfway: half the window's share and half of 50% or 5vh.
    let mut laid_out = Vec::new();
    for (width, height, a, b) in [
        (800.0, 600.0, [80.0, 20.0], [40.0, 50.0]),
        (400.0, 600.0, [40.0, 20.0], [20.0, 50.0]),
        (400.0, 200.0, [40.0, 10.0], [20.0, 45.0]),
    ] {
        at(frame(&mut cx, width, height), a, b);
        laid_out.push(cx.world().last_work_counters().layout_nodes);
    }

    // The same page without them lays out as many nodes.
    let mut plain = AppContext::new();
    let page = plain.create_component(doc, Stack::column(0.0)).unwrap();
    for _ in 0..2 {
        let child = plain
            .create_component(doc, block(PaintTransform::IDENTITY.into()))
            .unwrap();
        plain.append_child(page, child).unwrap();
    }
    for (nodes, (width, height)) in
        laid_out
            .into_iter()
            .zip([(800.0, 600.0), (400.0, 600.0), (400.0, 200.0)])
    {
        let work = plain.take_system_work();
        plain.resolve_styles(&work.style).unwrap();
        plain
            .layout_document(doc, LayoutViewport::new(width, height))
            .unwrap();
        plain.rebuild_hit_test(doc);
        plain.take_system_work();
        assert_eq!(nodes, plain.world().last_work_counters().layout_nodes);
    }
}
