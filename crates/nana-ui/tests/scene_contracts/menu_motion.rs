//! A triggered menu's entrance and exit as the scene hands them to a painter.
//!
//! The menu's node is its trigger, and its motion layers are the hanging
//! surface's: the surface and the items it places fade together and scale
//! about the surface's pivot, while the trigger and its trigger content keep
//! their logical opacity and transform.

use std::time::Duration;

use nana_ui::RuntimeDocument;
use nana_ui_runtime::view::{button, entity_ref, row, text, widget, with_refs};
use nana_ui_runtime::{
    DocumentId, LayoutViewport, MeasureTextShaper, Popover, StableNodeId, Stack,
};
use nana_ui_scene::{AffineTransform, PrimitiveId, SceneRect};

use crate::group_fade::presented_opacity;

const SURFACE_SLOT: u64 = 0xFFFF_FFE0 << 32;

fn advance(runtime: &mut RuntimeDocument, millis: u64) {
    runtime
        .context_mut()
        .advance_animations(Duration::from_millis(millis));
    runtime
        .flush(LayoutViewport::new(640.0, 480.0), &mut MeasureTextShaper)
        .unwrap();
}

fn close(a: SceneRect, b: SceneRect) -> bool {
    (a.x - b.x).abs() < 1e-3
        && (a.y - b.y).abs() < 1e-3
        && (a.width - b.width).abs() < 1e-3
        && (a.height - b.height).abs() < 1e-3
}

#[test]
fn a_popovers_trigger_stays_put_while_its_surface_fades_and_scales() {
    let id = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(id);
    let root = runtime
        .context_mut()
        .create_component(id, Stack::column(0.0))
        .unwrap();
    let (_, (popover, mark, item)) = runtime
        .context_mut()
        .mount_view(root.stable_id(), || {
            let popover = entity_ref::<Popover>();
            let mark = entity_ref::<nana_ui_runtime::Text>();
            let item = entity_ref::<nana_ui_runtime::Button>();
            let view = widget(Popover::new().trigger("收藏"))
                .entity_ref(popover)
                .trigger(row().children(text("1800").entity_ref(mark)))
                .children(button("加入收藏夹").entity_ref(item));
            with_refs(view, (popover, mark, item))
        })
        .unwrap();
    advance(&mut runtime, 1000);
    let menu = popover.stable_id();
    let rest = |runtime: &RuntimeDocument, node: StableNodeId| {
        runtime.scene().draw_node_bounds(node).unwrap()
    };
    let trigger_at_rest = rest(&runtime, menu);
    let mark_at_rest = rest(&runtime, mark.stable_id());

    let check = |runtime: &RuntimeDocument, label: &str, opening: bool| {
        let scene = runtime.scene();
        let mut moving = None;
        let mut fading = None;
        for primitive in scene.primitives() {
            let draw = scene.draw_primitive(primitive.id).unwrap();
            let groups = scene.primitive_opacity_groups(draw.primitive);
            let encode = scene.compositor_primitive_encode(
                draw.primitive,
                draw.transform,
                draw.paint_opacity,
            );
            let trigger = primitive.node == mark.stable_id()
                || (primitive.node == menu && primitive.id.slot != SURFACE_SLOT);
            if trigger {
                assert!(
                    groups.is_empty(),
                    "{label}: {:?} fades with the surface",
                    primitive.id
                );
                assert_eq!(draw.paint_opacity, 1.0, "{label}: {:?}", primitive.id);
                assert_eq!(encode.opacity, 1.0, "{label}: {:?}", primitive.id);
                assert_eq!(encode.motion_ids, (0, 0), "{label}: {:?}", primitive.id);
                assert_eq!(
                    draw.transform,
                    AffineTransform::IDENTITY,
                    "{label}: {:?} moves with the surface",
                    primitive.id
                );
            } else {
                // The surface and every item share one fade and one move.
                assert_eq!(groups.len(), 1, "{label}: {:?}", primitive.id);
                assert_eq!(groups[0].node, menu);
                let shown = presented_opacity(runtime, &groups[0]);
                let opacity = *fading.get_or_insert(shown);
                assert_eq!(shown, opacity, "{label}: {:?}", primitive.id);
                let transform = *moving.get_or_insert(draw.transform);
                assert_eq!(draw.transform, transform, "{label}: {:?}", primitive.id);
                assert_eq!(encode.motion_ids.0, 0, "{label}: {:?}", primitive.id);
            }
        }
        let opacity = fading.expect("the surface paints");
        assert!(
            opacity > 0.0 && opacity < 1.0,
            "{label}: mid-fade, not {opacity}"
        );
        let transform = moving.unwrap();
        assert!(
            transform.0[0] > 0.9 && transform.0[0] < 1.0,
            "{label}: mid-scale, not {:?}",
            transform.0
        );
        assert!(close(rest(runtime, menu), trigger_at_rest), "{label}");
        assert!(
            close(rest(runtime, mark.stable_id()), mark_at_rest),
            "{label}"
        );
        let world = runtime.context().world();
        for node in [menu, mark.stable_id(), item.stable_id()] {
            let input = world.presentation_input_bounds(node).unwrap();
            let shown = scene.draw_node_bounds(node).unwrap();
            assert!(
                close(
                    shown,
                    SceneRect {
                        x: input.x,
                        y: input.y,
                        width: input.width,
                        height: input.height,
                    }
                ),
                "{label}: paint {shown:?} and input {input:?} disagree on {node:?}"
            );
        }
        let surface = scene
            .draw_primitive(PrimitiveId {
                node: menu,
                slot: SURFACE_SLOT,
            })
            .unwrap();
        if !opening {
            return;
        }
        // Inside the surface's padding, clear of the items.
        let [px, py] = [
            surface.primitive.bounds.x + 2.0,
            surface.primitive.bounds.y + 2.0,
        ];
        let [a, b, c, d, e, f] = transform.0;
        let (x, y) = (a * px + c * py + e, b * px + d * py + f);
        assert_eq!(
            world.hit_test(id, x, y),
            Some(menu),
            "{label}: the scaled surface takes the pointer where it paints"
        );
    };

    runtime
        .context_mut()
        .update_component(popover, |popover, _| popover.open = true)
        .unwrap();
    // Before the compositor layer is promoted, and after.
    advance(&mut runtime, 1008);
    check(&runtime, "opening, pending promotion", true);
    advance(&mut runtime, 1030);
    check(&runtime, "opening, promoted", true);
    advance(&mut runtime, 2000);
    runtime
        .context_mut()
        .update_component(popover, |popover, _| popover.open = false)
        .unwrap();
    advance(&mut runtime, 2030);
    check(&runtime, "closing", false);
}

/// A translucent popover is a group on its own: its trigger and trigger
/// content composite at the popover's opacity. That group is the trigger's,
/// so the fade its surface opens with is not on it, and neither is any layer
/// of the popover's: the fade is on the surface's group alone.
#[test]
fn a_translucent_popovers_trigger_keeps_its_opacity_while_its_surface_fades() {
    let id = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(id);
    let root = runtime
        .context_mut()
        .create_component(id, Stack::column(0.0))
        .unwrap();
    let (_, (popover, mark, item)) = runtime
        .context_mut()
        .mount_view(root.stable_id(), || {
            let popover = entity_ref::<Popover>();
            let mark = entity_ref::<nana_ui_runtime::Text>();
            let item = entity_ref::<nana_ui_runtime::Button>();
            let translucent = nana_ui_runtime::NodeStyle {
                layout: std::sync::Arc::new(nana_ui_core::LayoutStyle {
                    opacity: Some(0.5),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let view = widget(Popover::new().trigger("收藏").trigger_style(translucent))
                .entity_ref(popover)
                .trigger(row().children(text("1800").entity_ref(mark)))
                .children(row().children(button("加入收藏夹").entity_ref(item)));
            with_refs(view, (popover, mark, item))
        })
        .unwrap();
    advance(&mut runtime, 1000);
    let menu = popover.stable_id();
    runtime
        .context_mut()
        .update_component(popover, |popover, _| popover.open = true)
        .unwrap();

    for (label, millis) in [("pending promotion", 1008), ("promoted", 1030)] {
        advance(&mut runtime, millis);
        let scene = runtime.scene();
        let mut fading = 0;
        for primitive in scene.primitives() {
            let groups = scene.primitive_opacity_groups(primitive);
            let trigger = primitive.node == mark.stable_id()
                || (primitive.node == menu && primitive.id.slot != SURFACE_SLOT);
            let own = groups
                .iter()
                .find(|group| group.node == menu && group.opacity_motion_id == 0);
            if trigger {
                assert_eq!(groups.len(), 1, "{label}: {:?}", primitive.id);
                let own = own.unwrap_or_else(|| panic!("{label}: {:?} fades", primitive.id));
                assert_eq!(own.opacity, 0.5, "{label}: {:?}", primitive.id);
                assert_eq!(own.filter_motion_id, 0, "{label}: {:?}", primitive.id);
            } else {
                let surface = groups.last().expect("the surface's group");
                assert_eq!(surface.node, menu, "{label}: {:?}", primitive.id);
                let shown = presented_opacity(&runtime, surface);
                assert!(
                    shown > 0.0 && shown < 0.5,
                    "{label}: {:?} mid-fade, not {shown}",
                    primitive.id
                );
                fading += 1;
            }
        }
        assert!(fading > 0, "{label}: the surface paints");
        // What an item holds hangs with the surface as the item does.
        let surface = scene
            .draw_primitive(PrimitiveId {
                node: menu,
                slot: SURFACE_SLOT,
            })
            .unwrap()
            .transform;
        assert!(
            surface.0[0] > 0.9 && surface.0[0] < 1.0,
            "{label}: mid-scale, not {:?}",
            surface.0
        );
        for primitive in scene.primitives().filter(|p| p.node == item.stable_id()) {
            assert_eq!(
                scene.draw_primitive(primitive.id).unwrap().transform,
                surface,
                "{label}: {:?} moves with the surface",
                primitive.id
            );
        }
        // The layers above each, multiplied out: none of the popover's is
        // above its trigger content, and the surface's is above its items.
        assert_eq!(
            scene.composed_layer_opacity(mark.stable_id()),
            1.0,
            "{label}"
        );
        let above_item = scene.composed_layer_opacity(item.stable_id());
        assert!(
            above_item > 0.0 && above_item < 1.0,
            "{label}: the item is under the surface's fade, not {above_item}"
        );
    }
}

/// The items a popover places are fixed boxes drawn through the transform
/// presented for its surface, where that is not the popover's own: so once
/// the entrance has ended on the popover's transform, with its layer still
/// there, writing the popover another transform moves them. The scene
/// keeps nothing of where they were: a debug build holds what it kept
/// against a scene built again, in the delta that writes the style.
///
/// That check of the culling index is all that holds this test. A frame
/// of the runtime applies the delta and presents in one step, and the
/// presentation writes the index again, so where the item is drawn is read
/// after it and is right either way: built without debug assertions, or
/// with the check off, this passes on a scene that keeps the index. What
/// is drawn and damaged between the delta and the presentation is held in
/// the scene's own tests, by
/// `a_surface_given_another_transform_under_one_presented_for_it_drops_the_culling_index`.
#[test]
fn a_popover_given_another_transform_as_its_entrance_ends_moves_the_items_it_places() {
    let shifted = |by: Option<f32>| {
        let transforms = nana_ui_core::TransformStyle {
            transform: by.map(|e| nana_ui_core::PaintTransform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e,
                f: 0.0,
            }),
            ..Default::default()
        };
        nana_ui_runtime::NodeStyle {
            layout: std::sync::Arc::new(nana_ui_core::LayoutStyle {
                transforms: transforms.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    };
    // Opened at 1000 and drawn every 8 ms to 1248, the popover written
    // `then` at `at`. Where its item is drawn, and whether the popover
    // still has a layer.
    let run = |first: Option<f32>, at: u64, then: Option<f32>| {
        let id = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(id);
        let root = runtime
            .context_mut()
            .create_component(id, Stack::column(0.0))
            .unwrap();
        let (_, (popover, item)) = runtime
            .context_mut()
            .mount_view(root.stable_id(), || {
                let popover = entity_ref::<Popover>();
                let item = entity_ref::<nana_ui_runtime::Button>();
                let view = widget(Popover::new().trigger("收藏").trigger_style(shifted(first)))
                    .entity_ref(popover)
                    .children(button("加入收藏夹").entity_ref(item));
                with_refs(view, (popover, item))
            })
            .unwrap();
        advance(&mut runtime, 1000);
        runtime
            .context_mut()
            .update_component(popover, |popover, _| popover.open = true)
            .unwrap();
        let window = SceneRect {
            x: 0.0,
            y: 0.0,
            width: 640.0,
            height: 480.0,
        };
        let mut layered_at_the_write = false;
        for now in (1000..=1248).step_by(8) {
            if now == at {
                layered_at_the_write = runtime
                    .scene()
                    .compositor_layer(popover.stable_id())
                    .is_some();
                runtime
                    .context_mut()
                    .update_component(popover, |popover, _| {
                        popover.trigger_style = Some(shifted(then))
                    })
                    .unwrap();
            }
            advance(&mut runtime, now);
            // A painter culls every frame: the index is held going in.
            runtime.scene().visible_operations(window).unwrap();
        }
        let drawn = runtime.scene().draw_node_bounds(item.stable_id()).unwrap();
        (drawn, layered_at_the_write)
    };
    for then in [None, Some(9.0)] {
        // The entrance is over by 1200 and its layer is not yet demoted.
        let (written, layered) = run(Some(5.0), 1224, then);
        assert!(layered, "the popover's layer is gone before the write");
        let (from_the_start, _) = run(then, 1224, then);
        assert!(
            close(written, from_the_start),
            "written {then:?}: the item is drawn at {written:?}, and at {from_the_start:?} \
             under a popover that had the transform all along"
        );
    }
}
