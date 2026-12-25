//! Edits that change one thing a fact group of [`super::super::change`]
//! reads and nothing else it reads, where no other test does.
//!
//! Each says what it expects in full: the set of bits the delta gives the
//! record it edits, and what the delta did to each of the four artifacts the
//! scene held going in. So a fact group that leaves an input out gives
//! another set, and a delta that keeps an artifact it should drop, or drops
//! one it should keep, leaves another fate, whether or not anything else
//! holds the two against each other.

use nana_ui_core::{
    ClipPath, LayoutStyle, OverflowSpec, PositionSpec, ScrollEdgeFade, TransformStyle,
};
use nana_ui_scene_ir::{
    ExtractedLayout, ExtractedMove, PaintRecording, ScrollMetrics, StickyBoxes, VisualParent,
    WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetPaintOutput,
};

use super::super::change::{self, ChangeSet as C, reads};
use super::super::derived_counts;
use super::super::stamps::check::{Drawn, drawn};
use super::*;
use Left::{Dropped, Kept, Patched};

fn styled(mut record: ExtractedNode, style: LayoutStyle) -> ExtractedNode {
    record.source_style.layout = Arc::new(style);
    record
}

/// `record` with a background: it owns a primitive.
fn painted(mut record: ExtractedNode) -> ExtractedNode {
    style_mut(&mut record).background = Some([0.8, 0.2, 0.3, 1.0]);
    record
}

/// A page (1) holding two boxes (2, 3); `under` holds a box (4) too.
fn page(under: u64, second: ExtractedNode, held: ExtractedNode) -> UiScene {
    let mut scene = UiScene::new();
    let (two, three): (&[u64], &[u64]) = if under == 2 { (&[4], &[]) } else { (&[], &[4]) };
    let first = node(2, Some(1), two);
    let second = ExtractedNode {
        children: Arc::new(three.iter().copied().map(id).collect()),
        ..second
    };
    scene.apply_delta([node(1, None, &[2, 3]), first, second, held], []);
    scene
}

/// What a delta left of an artifact the scene held, current, going in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// The one that went in, untouched.
    Kept,
    /// The culling index that went in, written in place.
    Patched,
    /// The delta set it aside.
    Dropped,
}

/// [`Left`] of the projection tables, the frame plan, the culling index and
/// the extended-colour answer.
#[derive(Debug, PartialEq, Eq)]
struct Fates {
    tables: Left,
    plan: Left,
    culling: Left,
    colour: Left,
}

/// One delta, applied to a scene holding all four artifacts.
struct Did {
    delta: SceneDelta,
    records: Vec<(StableNodeId, C)>,
    /// Everything the delta saw, stage bits and all.
    seen: C,
    left: Fates,
    /// What the delta says may draw differently: none if the whole page.
    /// The nodes whose primitives a painter has to look at again.
    restamped: std::collections::BTreeSet<u64>,
    damage: Option<SceneRect>,
}

impl Did {
    /// The set of the record of `node`.
    fn of(&self, node: u64) -> C {
        let mut sets = self
            .records
            .iter()
            .filter(|(record, _)| *record == id(node));
        let (_, set) = sets.next().expect("the delta extracted the record");
        assert!(sets.next().is_none());
        *set
    }
}

fn edit(
    scene: &mut UiScene,
    extracted: impl IntoIterator<Item = ExtractedNode>,
    removals: impl IntoIterator<Item = u64>,
) -> Did {
    edit_moving(scene, extracted, [], removals)
}

/// [`edit`], with the records the runtime sends only where they moved.
fn edit_moving(
    scene: &mut UiScene,
    extracted: impl IntoIterator<Item = ExtractedNode>,
    moved: impl IntoIterator<Item = ExtractedMove>,
    removals: impl IntoIterator<Item = u64>,
) -> Did {
    let window = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    let _ = scene.derived_projection();
    scene.visible_operations(window).expect("a culling index");
    scene.frame_plan().expect("a frame plan");
    let _ = scene.has_extended_color();
    let before = drawn(scene);
    let _ = derived_counts::take();
    let _ = change::take_said();
    let (stream, revision) = (scene.scene_stream_id(), scene.damage_revision());
    let delta = scene.apply_delta_with_moves(extracted, moved, removals.into_iter().map(id));
    let damage = scene.damage_since(stream, revision);
    let counts = derived_counts::take().delta;
    let said = change::take_said();
    // Whatever the delta was: what is stamped as before draws as before.
    let restamped = restamped(&before, &drawn(scene));
    assert_eq!(counts.runs, 1);
    assert_eq!(
        counts.projection.kept_past_row, 0,
        "the tables were kept through a reason their row reads"
    );
    let one = |fates: &[(u64, Left)]| {
        let mut left = fates.iter().filter(|(count, _)| *count != 0);
        let (_, fate) = left.next().expect("the artifact was held going in");
        assert!(left.next().is_none());
        *fate
    };
    let left = Fates {
        tables: one(&[
            (counts.projection.kept, Left::Kept),
            (counts.projection.dropped, Left::Dropped),
        ]),
        plan: one(&[
            (counts.frame_plan.kept, Left::Kept),
            (counts.frame_plan.dropped, Left::Dropped),
        ]),
        culling: one(&[
            (counts.culling.kept, Left::Kept),
            (counts.culling.patched, Left::Patched),
            (counts.culling.dropped, Left::Dropped),
        ]),
        colour: one(&[
            (counts.extended_color.kept, Left::Kept),
            (counts.extended_color.dropped, Left::Dropped),
        ]),
    };
    // Each artifact's row of the table says the same of what the delta saw.
    for (artifact, row, gone) in [
        (
            "the projection tables",
            reads::PROJECTION_TABLES,
            left.tables != Left::Kept,
        ),
        (
            "the frame plan",
            reads::FRAME_PLAN,
            left.plan == Left::Dropped,
        ),
        (
            "the culling index",
            reads::CULLING_INDEX,
            left.culling == Left::Dropped,
        ),
        (
            "the extended-colour answer",
            reads::EXTENDED_COLOR,
            left.colour == Left::Dropped,
        ),
    ] {
        assert_eq!(
            said.seen.intersects(row),
            gone,
            "{artifact} reads {row:?} and the delta saw {:?}",
            said.seen
        );
    }
    Did {
        delta,
        records: said.records,
        seen: said.seen,
        left,
        damage,
        restamped,
    }
}

/// The nodes painting something in `after` that has no stamp from `before`.
#[track_caller]
fn restamped(before: &[Drawn], after: &[Drawn]) -> std::collections::BTreeSet<u64> {
    let mut nodes = std::collections::BTreeSet::new();
    for draw in after {
        match before
            .iter()
            .find(|was| was.stamp.is_some() && was.stamp == draw.stamp)
        {
            Some(was) => assert_eq!(was, draw, "stamped as before, and drawn otherwise"),
            None => {
                nodes.insert(draw.primitive.node.get());
            }
        }
    }
    nodes
}

#[test]
fn a_delta_stamps_again_only_what_draws_otherwise() {
    let card = |colour: f32, x: f32| {
        let mut style = LayoutStyle::default();
        style.paint_colors.background =
            Some(nana_ui_core::PaintColor::srgb([colour, 0.1, 0.1, 1.0]));
        let mut record = styled(node(3, Some(1), &[4]), style);
        record.layout.x = x;
        record.local_layout.x = x;
        record
    };
    let mut scene = page(3, card(0.1, 0.0), painted(node(4, Some(3), &[])));
    scene.apply_delta(
        [node(1, None, &[2, 3, 6]), painted(node(6, Some(1), &[]))],
        [],
    );
    let (inside, beside) = (4, 6);
    // Painted otherwise: itself, though what it holds hangs from it.
    let did = edit(&mut scene, [card(0.9, 0.0)], []);
    assert_eq!(did.restamped, [3].into());
    // Moved: what stands in it, and not what stands beside it, though the
    // tables of the page were built anew.
    let did = edit(&mut scene, [card(0.9, 7.0)], []);
    assert_eq!(did.left.tables, Dropped);
    assert!(did.restamped.contains(&3) && !did.restamped.contains(&beside));
    // Nothing changed, and one gone: nobody else looks new.
    let did = edit(&mut scene, [card(0.9, 7.0)], []);
    assert!(did.restamped.is_subset(&[3].into()));
    let did = edit(&mut scene, [node(1, None, &[2, 6])], [3, inside]);
    assert!(did.restamped.is_empty(), "{:?}", did.restamped);
}

const fn fates(tables: Left, plan: Left, culling: Left, colour: Left) -> Fates {
    Fates {
        tables,
        plan,
        culling,
        colour,
    }
}

impl Did {
    /// The record of `node` was given `set`; the delta saw that and
    /// `beside`, when it extracted no other record; and it left the
    /// artifacts as `left`.
    #[track_caller]
    fn is(&self, node: u64, set: C, beside: Option<C>, left: Fates) {
        assert_eq!(self.of(node), set);
        if let Some(beside) = beside {
            assert_eq!(self.seen, set | beside);
        }
        assert_eq!(self.left, left);
    }
}

/// What a box that holds something is given when what it holds is projected
/// again through it.
const PROJECTED_AGAIN: C = C::OWN_PROJECTION
    .or(C::HANDS_DOWN)
    .or(C::HANDS_DOWN_TRANSFORM);

#[test]
fn a_fixed_box_given_another_parent_hangs_from_the_same_clip_chain() {
    let fixed = |parent| {
        painted(styled(
            node(4, Some(parent), &[]),
            LayoutStyle {
                position: PositionSpec::Fixed,
                ..LayoutStyle::default()
            },
        ))
    };
    let mut scene = page(2, node(3, Some(1), &[]), fixed(2));
    let did = edit(
        &mut scene,
        [node(2, Some(1), &[]), node(3, Some(1), &[4]), fixed(3)],
        [],
    );
    did.is(
        4,
        C::PLACEMENT | C::OWN_PROJECTION | C::HIERARCHY | C::STICKY_BINDING | C::CONTENT,
        None,
        fates(Dropped, Dropped, Dropped, Dropped),
    );
}

#[test]
fn a_sticky_box_that_holds_something_is_placed_again_for_its_font_size() {
    let sticky = |font_size: f32| {
        let mut record = styled(
            node(3, Some(1), &[4]),
            LayoutStyle {
                position: PositionSpec::Sticky,
                ..LayoutStyle::default()
            },
        );
        Arc::make_mut(&mut style_mut(&mut record).inherited).font_size = font_size;
        record
    };
    let mut scene = page(3, sticky(16.0), painted(node(4, Some(3), &[])));
    let did = edit(&mut scene, [sticky(20.0)], []);
    did.is(
        3,
        C::OWN_PROJECTION | C::HANDS_DOWN | C::HANDS_DOWN_TRANSFORM | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
}

#[test]
fn what_sticks_under_a_scroller_is_placed_again_for_the_scroller_s_font_size() {
    let scroller = |font_size: f32| {
        let mut record = styled(
            node(3, Some(1), &[4]),
            LayoutStyle {
                overflow_y: OverflowSpec::Scroll,
                ..LayoutStyle::default()
            },
        );
        Arc::make_mut(&mut style_mut(&mut record).inherited).font_size = font_size;
        record
    };
    let sticky = painted(styled(
        node(4, Some(3), &[]),
        LayoutStyle {
            position: PositionSpec::Sticky,
            ..LayoutStyle::default()
        },
    ));
    let mut scene = page(3, scroller(16.0), sticky);
    let did = edit(&mut scene, [scroller(20.0)], []);
    // The scroller is not sticky and nothing of its own box changed: it is
    // projected again only because what is bound under it resolves its
    // edges against the scroller's font size.
    did.is(
        3,
        C::OWN_PROJECTION | C::HANDS_DOWN | C::HANDS_DOWN_TRANSFORM | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
}

#[test]
fn what_a_box_holds_is_projected_again_for_its_perspective_and_for_where_it_stands_under_one() {
    let holder = |perspective: f32, x: f32| {
        let mut record = styled(
            node(3, Some(1), &[4]),
            LayoutStyle {
                transforms: TransformStyle {
                    css_perspective: Some(perspective),
                    ..Default::default()
                }
                .into(),
                ..LayoutStyle::default()
            },
        );
        record.layout.x = x;
        record.local_layout.x = x;
        record
    };
    let mut scene = page(3, holder(400.0, 0.0), painted(node(4, Some(3), &[])));
    let did = edit(&mut scene, [holder(800.0, 0.0)], []);
    did.is(
        3,
        PROJECTED_AGAIN | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
    let did = edit(&mut scene, [holder(800.0, 12.0)], []);
    did.is(
        3,
        PROJECTED_AGAIN | C::HANDED | C::PLACEMENT,
        Some(C::EMPTY),
        fates(Dropped, Kept, Patched, Kept),
    );
}

#[test]
fn what_a_box_holds_is_handed_another_radius() {
    let holder = |radius: f32| {
        styled(
            node(3, Some(1), &[4]),
            LayoutStyle {
                overflow_x: OverflowSpec::Hidden,
                overflow_y: OverflowSpec::Hidden,
                border_radius: Some(radius),
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(3, holder(4.0), painted(node(4, Some(3), &[])));
    let did = edit(&mut scene, [holder(9.0)], []);
    // Nothing of the box's own place or projection changed: of the row of
    // the tables, the record gives `HANDS_DOWN` alone, and the tables go
    // for it: nothing else voids them. A row that left `HANDS_DOWN` out
    // keeps them, and the audit of kept tables finds the clip the child
    // was handed before.
    did.is(
        3,
        C::HANDED | C::HANDS_DOWN | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
}

/// A button hovered, a row selected: the box paints otherwise, and hands
/// what it holds nothing else. The tables of the page stay.
#[test]
fn what_a_box_holds_is_handed_nothing_of_how_the_box_is_painted() {
    let looks: [fn(&mut LayoutStyle); 5] = [
        |_| {},
        |style| {
            style.paint_colors.background =
                Some(nana_ui_core::PaintColor::srgb([0.2, 0.4, 0.6, 1.0]));
        },
        |style| {
            style.paint_colors.border = Some(nana_ui_core::PaintColor::srgb([0.9, 0.4, 0.6, 1.0]));
        },
        |style| style.border_radius = Some(6.0),
        |style| style.border_width = Some(2.0),
    ];
    for clips in [false, true] {
        let holder = |look: fn(&mut LayoutStyle)| {
            // Painted from the start, so that no look adds a primitive.
            let mut style = LayoutStyle::default();
            style.paint_colors.background =
                Some(nana_ui_core::PaintColor::srgb([0.1, 0.1, 0.1, 1.0]));
            style.paint_colors.border = Some(nana_ui_core::PaintColor::srgb([0.1, 0.1, 0.1, 1.0]));
            look(&mut style);
            if clips {
                style.overflow_x = OverflowSpec::Hidden;
                style.overflow_y = OverflowSpec::Hidden;
                style.border_radius = Some(4.0);
            }
            styled(node(3, Some(1), &[4]), style)
        };
        let mut scene = page(3, holder(looks[0]), painted(node(4, Some(3), &[])));
        for look in looks.into_iter().skip(1).chain([looks[0]]) {
            let did = edit(&mut scene, [holder(look)], []);
            assert!(!did.of(3).intersects(C::HANDED | C::HANDS_DOWN));
            assert_eq!(did.left.tables, Kept);
            assert_eq!(did.left.culling, Patched);
        }
    }
}

/// Each thing a clip is made of is handed down with it.
#[test]
fn what_a_box_holds_is_handed_every_part_of_its_clip() {
    let clips: [fn(&mut LayoutStyle); 7] = [
        |_| {},
        |style| style.overflow_x = OverflowSpec::Hidden,
        |style| {
            style.overflow_x = OverflowSpec::Hidden;
            style.overflow_y = OverflowSpec::Hidden;
        },
        |style| {
            style.overflow_x = OverflowSpec::Hidden;
            style.overflow_y = OverflowSpec::Hidden;
            style.border_radius = Some(5.0);
        },
        |style| {
            style.overflow_x = OverflowSpec::Hidden;
            style.overflow_y = OverflowSpec::Hidden;
            style.border_radius = Some(5.0);
            style.paint.border_radii = Some([nana_ui_core::LengthSpec::Px(9.0); 4]);
        },
        |style| {
            style.paint.clip_path = Some(ClipPath::Polygon(
                [[0.0, 0.0], [30.0, 0.0], [0.0, 30.0]]
                    .map(|[x, y]| nana_ui_core::ClipPoint {
                        x: nana_ui_core::LengthSpec::Px(x),
                        y: nana_ui_core::LengthSpec::Px(y),
                    })
                    .to_vec(),
            ));
        },
        |style| {
            style.paint.clip_path = Some(ClipPath::Polygon(
                [[0.0, 0.0], [40.0, 0.0], [0.0, 40.0]]
                    .map(|[x, y]| nana_ui_core::ClipPoint {
                        x: nana_ui_core::LengthSpec::Px(x),
                        y: nana_ui_core::LengthSpec::Px(y),
                    })
                    .to_vec(),
            ));
        },
    ];
    let holder = |clip: fn(&mut LayoutStyle)| {
        let mut style = LayoutStyle::default();
        clip(&mut style);
        styled(node(3, Some(1), &[4]), style)
    };
    let mut scene = page(3, holder(clips[0]), painted(node(4, Some(3), &[])));
    for (at, clip) in clips.into_iter().enumerate().skip(1) {
        let did = edit(&mut scene, [holder(clip)], []);
        assert!(did.of(3).intersects(C::HANDS_DOWN), "clip {at}");
        assert_eq!(did.left.tables, Dropped, "clip {at}");
    }
}

#[test]
fn a_scroller_given_an_edge_fade_opens_a_group() {
    let scroller = |fade: Option<ScrollEdgeFade>| {
        let mut style = LayoutStyle {
            overflow_y: OverflowSpec::Scroll,
            ..LayoutStyle::default()
        };
        style.paint.scroll_edge_fade = fade;
        styled(node(3, Some(1), &[4]), style)
    };
    let mut scene = page(3, scroller(None), painted(node(4, Some(3), &[])));
    let did = edit(
        &mut scene,
        [scroller(Some(ScrollEdgeFade::new(8.0, 8.0)))],
        [],
    );
    did.is(
        3,
        C::STACKING | C::GROUP_CANDIDACY | C::GROUP_STYLE | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Dropped, Dropped, Dropped),
    );
    assert!(has_scroll_edge_fade(&scene.nodes[&id(3)]));
}

#[test]
fn a_box_that_holds_nothing_and_starts_to_clip_is_in_the_tables_again() {
    let leaf = |overflow_y| {
        styled(
            node(4, Some(2), &[]),
            LayoutStyle {
                overflow_y,
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(
        2,
        painted(node(3, Some(1), &[])),
        leaf(OverflowSpec::Visible),
    );
    let did = edit(&mut scene, [leaf(OverflowSpec::Hidden)], []);
    did.is(
        4,
        C::HANDED | C::CLIP_PRESENCE | C::STICKY_BINDING | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
}

#[test]
fn a_translucent_box_that_holds_nothing_and_is_given_another_radius_is_in_the_tables_again() {
    let leaf = |radius: f32| {
        painted(styled(
            node(4, Some(2), &[]),
            LayoutStyle {
                opacity: Some(0.5),
                border_radius: Some(radius),
                ..LayoutStyle::default()
            },
        ))
    };
    let mut scene = page(2, node(3, Some(1), &[]), leaf(4.0));
    let did = edit(&mut scene, [leaf(9.0)], []);
    did.is(
        4,
        C::GROUP_STYLE | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
    // Sorted as it was, it redraws within its own bounds.
    assert!(did.damage.is_some());
}

#[test]
fn a_filtered_box_that_holds_nothing_and_is_given_text_opens_a_group() {
    // A filter that only recolours composites what the box draws or holds,
    // and a box that does neither opens no group for it.
    let leaf = |text: bool| {
        let mut style = LayoutStyle::default();
        style.paint.filter = Some(nana_ui_core::ColorFilter {
            brightness: 0.5,
            saturate: 1.0,
            contrast: 1.0,
            ..Default::default()
        });
        let mut record = styled(node(4, Some(2), &[]), style);
        record.text = text.then(|| TextContent { value: "a".into() });
        record
    };
    let mut scene = page(2, node(3, Some(1), &[]), leaf(false));
    assert!(scene.opacity_groups(id(4)).is_empty());
    for text in [true, false] {
        let did = edit(&mut scene, [leaf(text)], []);
        // What a draw reads, and what a table kept through this would get
        // wrong: read first, so that is what a kept table fails on.
        assert_eq!(scene.opacity_groups(id(4)).len(), usize::from(text));
        did.is(
            4,
            C::PROJECTED | C::CONTENT,
            Some(C::PRIMITIVE_STRUCTURE | C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
    }
}

#[test]
fn a_painted_box_that_holds_nothing_and_is_given_a_clip_path_is_in_the_tables_again() {
    let leaf = |clip: bool| {
        let mut style = LayoutStyle::default();
        style.paint.clip_path = clip.then(|| ClipPath::Polygon(Vec::new()));
        painted(styled(node(4, Some(2), &[]), style))
    };
    let mut scene = page(2, node(3, Some(1), &[]), leaf(false));
    for clip in [true, false] {
        let did = edit(&mut scene, [leaf(clip)], []);
        did.is(
            4,
            C::HANDED | C::CLIP_PRESENCE | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Kept, Patched, Dropped),
        );
    }
}

#[test]
fn a_clipping_box_that_holds_nothing_and_starts_to_scroll_binds_what_sticks_again() {
    let leaf = |overflow_y| {
        painted(styled(
            node(4, Some(2), &[]),
            LayoutStyle {
                overflow_y,
                ..LayoutStyle::default()
            },
        ))
    };
    let mut scene = page(2, node(3, Some(1), &[]), leaf(OverflowSpec::Hidden));
    for overflow in [OverflowSpec::Scroll, OverflowSpec::Hidden] {
        let did = edit(&mut scene, [leaf(overflow)], []);
        did.is(
            4,
            C::HANDED | C::STICKY_BINDING | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Kept, Patched, Dropped),
        );
    }
}

#[test]
fn a_box_that_holds_nothing_and_is_isolated_is_sorted_again() {
    let leaf = |isolation| {
        painted(styled(
            node(4, Some(2), &[]),
            LayoutStyle {
                isolation,
                ..LayoutStyle::default()
            },
        ))
    };
    let mut scene = page(2, painted(node(3, Some(1), &[])), leaf(false));
    for isolated in [true, false] {
        let did = edit(&mut scene, [leaf(isolated)], []);
        did.is(
            4,
            C::STACKING | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
        assert!(did.delta.order_changed);
        // What a box sorted again redraws is not read off its own bounds
        // before and after: the delta damages the page.
        assert_eq!(did.damage, None);
    }
}

#[test]
fn a_box_that_holds_nothing_and_is_given_a_painter_is_sorted_again() {
    let leaf = |painter: bool| {
        let mut record = painted(node(4, Some(2), &[]));
        record.custom_paint = painter.then(|| Arc::new(PaintRecording::default()));
        record
    };
    let mut scene = page(2, painted(node(3, Some(1), &[])), leaf(false));
    for painter in [true, false] {
        let did = edit(&mut scene, [leaf(painter)], []);
        did.is(
            4,
            C::STACKING | C::PAINTER_PRESENCE | C::CONTENT,
            Some(C::PRIMITIVE_STRUCTURE | C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
    }
}

fn scroller(style: LayoutStyle, y: f32) -> ExtractedNode {
    let mut record = styled(
        node(3, Some(1), &[4]),
        LayoutStyle {
            overflow_y: OverflowSpec::Scroll,
            ..style
        },
    );
    record.scroll_offset.y = y;
    record
}

#[test]
fn a_scroll_moves_the_culling_bounds_of_what_it_holds() {
    let scroller = |y| scroller(LayoutStyle::default(), y);
    let mut scene = page(3, scroller(0.0), painted(node(4, Some(3), &[])));
    for y in [30.0, 55.0] {
        let did = edit(&mut scene, [scroller(y)], []);
        did.is(
            3,
            C::PLACEMENT | C::SCROLL | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Kept, Patched, Dropped),
        );
    }
}

#[test]
fn a_scroll_under_a_perspective_drops_the_culling_index() {
    let scroller = |y| {
        scroller(
            LayoutStyle {
                transforms: TransformStyle {
                    css_perspective: Some(400.0),
                    ..Default::default()
                }
                .into(),
                ..LayoutStyle::default()
            },
            y,
        )
    };
    let mut scene = page(3, scroller(0.0), painted(node(4, Some(3), &[])));
    for y in [30.0, 55.0] {
        let did = edit(&mut scene, [scroller(y)], []);
        did.is(
            3,
            C::PLACEMENT | C::SCROLL | C::CONTENT,
            Some(C::SCROLL_PROJECTIVE | C::REBUILT),
            fates(Dropped, Kept, Dropped, Dropped),
        );
        // The damage is the page, and is so twice over: another offset says
        // so before a record is written, and the index the bounds would be
        // read from is set aside where the scroll is found to be projective.
        // Either alone holds this; with neither the delta reports a box.
        assert_eq!(did.damage, None);
    }
}

#[test]
fn a_fade_taken_off_as_the_content_grows_is_out_of_the_tables() {
    let scroller = |fade: bool, content_height: f32| {
        let mut style = LayoutStyle::default();
        style.paint.scroll_edge_fade = fade.then(|| ScrollEdgeFade::new(8.0, 8.0));
        let mut record = scroller(style, 0.0);
        let whole = record.layout;
        record.extracted_layout = Some(ExtractedLayout {
            generation: 1,
            clip_parent: None,
            scroll_metrics: Some(ScrollMetrics {
                viewport_width: 100.0,
                viewport_height: 80.0,
                content_width: 100.0,
                content_height,
                origin_x: 0.0,
                origin_y: 0.0,
            }),
            atomic_inline: false,
            sticky_viewport: None,
            sticky_boxes: StickyBoxes {
                padding_box: whole,
                content_box: whole,
                scroll_extent: whole,
            },
        });
        record
    };
    let mut scene = page(3, scroller(true, 200.0), painted(node(4, Some(3), &[])));
    let regrouped = C::STACKING | C::GROUP_CANDIDACY | C::GROUP_STYLE | C::PROJECTED | C::CONTENT;
    const ALL: Fates = fates(Dropped, Dropped, Dropped, Dropped);
    // The fade goes and comes back as the content grows; then the content
    // grows under a fade that stays.
    for (fade, content, set, left) in [
        (false, 300.0, regrouped, ALL),
        (true, 400.0, regrouped, ALL),
        (
            true,
            500.0,
            C::PROJECTED | C::CONTENT,
            fates(Dropped, Kept, Patched, Dropped),
        ),
    ] {
        let did = edit(&mut scene, [scroller(fade, content)], []);
        did.is(3, set, Some(C::REBUILT), left);
    }
    // With no fade, how far the content runs is in no table.
    let _ = edit(&mut scene, [scroller(false, 500.0)], []);
    let did = edit(&mut scene, [scroller(false, 600.0)], []);
    did.is(
        3,
        C::CONTENT,
        Some(C::REBUILT),
        fates(Kept, Kept, Patched, Dropped),
    );
}

#[test]
fn a_root_that_holds_and_paints_nothing_is_removed_out_of_every_artifact() {
    let mut scene = page(2, node(3, Some(1), &[]), painted(node(4, Some(2), &[])));
    scene.apply_delta([node(9, None, &[])], []);
    let did = edit(&mut scene, [], [9]);
    assert!(did.records.is_empty());
    assert_eq!(did.seen, C::REMOVED);
    assert_eq!(did.left, fates(Dropped, Dropped, Dropped, Dropped));
    // It hung nowhere, and still the order of the nodes held it.
    assert!(did.delta.order_rebuilt);
    assert!(did.delta.order_changed);
    assert!(!scene.node_order.contains_key(&id(9)));
}

/// A page (1) holding two boxes (2, 3), the first holding `held` (4), which
/// holds a painted box (5).
fn deep_page(held: ExtractedNode) -> UiScene {
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            node(1, None, &[2, 3]),
            node(2, Some(1), &[4]),
            node(3, Some(1), &[]),
            held,
            painted(node(5, Some(4), &[])),
        ],
        [],
    );
    scene
}

#[test]
fn a_box_whose_children_change_places_stands_and_hangs_elsewhere() {
    let mut scene = page(2, node(3, Some(1), &[]), painted(node(4, Some(2), &[])));
    let did = edit(&mut scene, [node(1, None, &[3, 2])], []);
    did.is(
        1,
        C::PLACEMENT | C::HIERARCHY | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Dropped, Dropped, Dropped),
    );
    assert!(did.delta.order_rebuilt);
}

#[test]
fn a_box_that_holds_something_and_is_positioned_hangs_and_hands_down_elsewhere() {
    let holder = |position| {
        styled(
            node(3, Some(1), &[4]),
            LayoutStyle {
                position,
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(
        3,
        holder(PositionSpec::Static),
        painted(node(4, Some(3), &[])),
    );
    for position in [PositionSpec::Relative, PositionSpec::Static] {
        let did = edit(&mut scene, [holder(position)], []);
        did.is(
            3,
            PROJECTED_AGAIN | C::HIERARCHY | C::STICKY_BINDING | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
        assert!(did.delta.order_changed);
    }
}

fn result(clip_parent: Option<u64>, generation: u64, whole: LayoutBox) -> ExtractedLayout {
    ExtractedLayout {
        generation,
        clip_parent: clip_parent.map(id),
        scroll_metrics: None,
        atomic_inline: false,
        sticky_viewport: None,
        sticky_boxes: StickyBoxes {
            padding_box: whole,
            content_box: whole,
            scroll_extent: whole,
        },
    }
}

#[test]
fn a_box_whose_clip_chain_hangs_from_another_box_hangs_elsewhere() {
    let leaf = |clip_parent| {
        let mut record = painted(node(4, Some(2), &[]));
        record.extracted_layout = Some(result(Some(clip_parent), 1, record.layout));
        record
    };
    let mut scene = page(2, node(3, Some(1), &[]), leaf(2));
    for clip_parent in [1, 2] {
        let did = edit(&mut scene, [leaf(clip_parent)], []);
        did.is(
            4,
            C::OWN_PROJECTION | C::HIERARCHY | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
        assert!(did.delta.order_changed);
    }
}

#[test]
fn a_box_given_a_visual_parent_is_sorted_and_built_again_under_it() {
    let leaf = |visual_parent| {
        let mut record = painted(node(4, Some(2), &[]));
        record.visual_parent = visual_parent;
        record
    };
    let mut scene = page(2, node(3, Some(1), &[]), leaf(None));
    for visual_parent in [Some(VisualParent::TopLayer), None] {
        let did = edit(&mut scene, [leaf(visual_parent)], []);
        did.is(
            4,
            C::OWN_PROJECTION | C::HANDED | C::STACKING | C::BAKED_OPACITY | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
        assert!(did.delta.order_changed);
    }
}

#[test]
fn a_box_that_starts_to_float_a_surface_hands_its_children_other_branches() {
    let leaf = |floats: bool| {
        let mut record = node(4, Some(2), &[]);
        record.widget_paint = Some(Arc::new(WidgetPaintOutput {
            floating_overlay: floats.then_some(WidgetFloatingOverlay {
                kind: WidgetFloatingOverlayKind::TriggeredSurface,
                overlay_mount: nana_ui_core::OverlayMount::TopLayer,
                trigger_content: None,
            }),
            ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
        }));
        record
    };
    let mut scene = page(2, painted(node(3, Some(1), &[])), leaf(false));
    for floats in [true, false] {
        let did = edit(&mut scene, [leaf(floats)], []);
        did.is(
            4,
            C::OWN_PROJECTION | C::HANDED | C::RECLASSIFIED | C::CONTENT,
            None,
            fates(Dropped, Kept, Patched, Dropped),
        );
    }
}

#[test]
fn a_box_that_holds_something_and_is_given_another_parent_hands_another_transform_down() {
    let holder = |parent| node(4, Some(parent), &[5]);
    let mut scene = deep_page(holder(2));
    let did = edit(
        &mut scene,
        [node(2, Some(1), &[]), node(3, Some(1), &[4]), holder(3)],
        [],
    );
    did.is(
        4,
        C::PLACEMENT
            | C::OWN_PROJECTION
            | C::HANDS_DOWN
            | C::HANDS_DOWN_TRANSFORM
            | C::HIERARCHY
            | C::STICKY_BINDING
            | C::CONTENT,
        None,
        fates(Dropped, Dropped, Dropped, Dropped),
    );
}

#[test]
fn a_box_given_another_z_index_is_sorted_again_and_is_in_the_tables_again() {
    let leaf = |z_index| {
        let mut record = painted(node(4, Some(2), &[]));
        record.z_index = z_index;
        record
    };
    let mut scene = page(2, painted(node(3, Some(1), &[])), leaf(0));
    for z_index in [3, 0] {
        let did = edit(&mut scene, [leaf(z_index)], []);
        did.is(
            4,
            C::STACKING | C::PROJECTED | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
    }
}

#[test]
fn a_box_whose_record_goes_on_the_page_is_projected_and_cut_again() {
    let leaf = |geometry_on_page| {
        let mut record = node(4, Some(2), &[]);
        record.widget_paint = Some(Arc::new(WidgetPaintOutput {
            role: nana_ui_scene_ir::VisualRole::READS_PAGE.when(geometry_on_page),
            ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
        }));
        record
    };
    let mut scene = page(2, painted(node(3, Some(1), &[])), leaf(false));
    for on_page in [true, false] {
        let did = edit(&mut scene, [leaf(on_page)], []);
        did.is(
            4,
            C::OWN_PROJECTION | C::PROJECTED | C::CONTENT,
            None,
            fates(Dropped, Kept, Patched, Dropped),
        );
    }
}

/// What a box that holds nothing is given when it stands elsewhere.
const STANDS_ELSEWHERE: C = C::PLACEMENT.or(C::OWN_PROJECTION).or(C::HANDED);

#[test]
fn a_box_that_only_moved_is_built_again_only_for_another_result_or_size() {
    let leaf = |x: f32, width: f32, generation: Option<u64>| {
        let mut record = painted(node(4, Some(2), &[]));
        record.layout.x = x;
        record.local_layout.x = x;
        record.layout.width = width;
        // The boxes the result publishes are the same wherever it stands.
        record.extracted_layout = generation.map(|generation| {
            result(
                Some(2),
                generation,
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 80.0,
                },
            )
        });
        record
    };
    let mut scene = page(2, node(3, Some(1), &[]), leaf(0.0, 100.0, Some(1)));
    // Moved under the same result: what it paints is in its own
    // coordinates, and stays.
    let did = edit(&mut scene, [leaf(12.0, 100.0, Some(1))], []);
    did.is(
        4,
        STANDS_ELSEWHERE,
        Some(C::EMPTY),
        fates(Dropped, Kept, Patched, Kept),
    );
    assert_eq!(did.delta.rebuilt_primitives, 0);
    // Moved by another result.
    let did = edit(&mut scene, [leaf(24.0, 100.0, Some(2))], []);
    did.is(
        4,
        STANDS_ELSEWHERE | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
    assert_eq!(did.delta.rebuilt_primitives, 1);
    // Another size where it stands.
    let did = edit(&mut scene, [leaf(24.0, 140.0, Some(2))], []);
    did.is(
        4,
        STANDS_ELSEWHERE | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
    assert_eq!(did.delta.rebuilt_primitives, 1);
}

#[test]
fn a_box_that_paints_nothing_is_built_again_unless_it_only_moved() {
    let leaf = |x: f32, generation: u64, paints: bool| {
        let mut record = node(4, Some(2), &[]);
        record.layout.x = x;
        record.local_layout.x = x;
        record.extracted_layout = Some(result(
            Some(2),
            generation,
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 80.0,
            },
        ));
        if paints { painted(record) } else { record }
    };
    let mut scene = page(2, painted(node(3, Some(1), &[])), leaf(0.0, 1, false));
    // Moved by another result: a painted box would be built again, and
    // this one has nothing to build.
    let did = edit(&mut scene, [leaf(12.0, 2, false)], []);
    did.is(
        4,
        STANDS_ELSEWHERE,
        Some(C::EMPTY),
        fates(Dropped, Kept, Patched, Kept),
    );
    // Given something to paint where it stands, it is built.
    let did = edit(&mut scene, [leaf(12.0, 2, true)], []);
    did.is(4, C::CONTENT, None, fates(Kept, Dropped, Dropped, Dropped));
    assert_eq!(did.delta.rebuilt_primitives, 1);
    assert_eq!(scene.node_primitive_count(id(4)), 1);
}

#[test]
fn a_box_a_motion_composes_as_a_group_draws_its_edge_again_for_another_radius() {
    use nana_ui_core::motion::{
        AnimatableProperty, AnimationPlayback, Easing, MotionCurve, MotionTargetId, MotionTiming,
        MotionTrack, MotionTrackId, MotionValue, PresentationStore,
    };
    use std::time::Duration;

    let holder = |radius: f32| {
        styled(
            node(3, Some(1), &[4]),
            LayoutStyle {
                border_radius: Some(radius),
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(3, holder(4.0), painted(node(4, Some(3), &[])));
    // Nothing of its style makes it a group: the fade does.
    assert!(!may_be_dest_group(&scene.nodes[&id(3)]));
    let mut store = PresentationStore::new();
    store.insert(
        MotionTrack::transition(
            MotionTrackId::new(1).unwrap(),
            MotionTargetId::new(3).unwrap(),
            AnimatableProperty::Opacity,
            MotionValue::Scalar(0.2),
            MotionValue::Scalar(1.0),
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        ),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, Duration::from_millis(50), None);
    assert!(scene.nodes.opacity_motion.contains(&id(3)));
    let did = edit(&mut scene, [holder(9.0)], []);
    did.is(
        3,
        C::GROUP_STYLE | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
}

#[test]
fn a_record_the_scene_did_not_hold_is_reported_added_with_what_it_brings() {
    let mut scene = page(2, node(3, Some(1), &[]), painted(node(4, Some(2), &[])));
    // Under the second box: a leaf (6), a box (7) that holds a leaf (8), a
    // leaf that clips (9) and one that is translucent (10).
    let fresh = C::ADDED | C::PLACEMENT | C::HIERARCHY | C::STICKY_BINDING | C::CONTENT;
    let did = edit(
        &mut scene,
        [
            node(3, Some(1), &[6, 7, 9, 10]),
            painted(node(6, Some(3), &[])),
            node(7, Some(3), &[8]),
            painted(node(8, Some(7), &[])),
            painted(styled(
                node(9, Some(3), &[]),
                LayoutStyle {
                    overflow_y: OverflowSpec::Hidden,
                    ..LayoutStyle::default()
                },
            )),
            painted(styled(
                node(10, Some(3), &[]),
                LayoutStyle {
                    opacity: Some(0.5),
                    ..LayoutStyle::default()
                },
            )),
        ],
        [],
    );
    assert_eq!(did.of(6), fresh);
    assert_eq!(did.of(8), fresh);
    assert_eq!(did.of(7), fresh | C::HANDS_DOWN | C::HANDS_DOWN_TRANSFORM);
    assert_eq!(did.of(9), fresh | C::CLIP_PRESENCE);
    assert_eq!(did.of(10), fresh | C::GROUP_CANDIDACY);
    // The box they were put under was held, and is not one of them.
    assert!(!did.of(3).intersects(C::ADDED));
    assert_eq!(did.delta.added, [6, 7, 8, 9, 10].map(id));
    assert_eq!(did.left, fates(Dropped, Dropped, Dropped, Dropped));

    // Sent again as it is, one of them is extracted and not added.
    let did = edit(&mut scene, [painted(node(6, Some(3), &[]))], []);
    assert_eq!(did.of(6), C::CONTENT);
    assert!(did.delta.added.is_empty());
}

/// A record that stands or scrolls somewhere else is drawn somewhere else,
/// however it came, and no other is.
#[test]
fn a_record_whose_box_or_scroll_offset_is_another_is_drawn_elsewhere() {
    let scroller = |y| scroller(LayoutStyle::default(), y);
    let leaf = |x: f32, role: f32| {
        let mut leaf = painted(node(4, Some(3), &[]));
        leaf.layout.x = x;
        leaf.local_layout = leaf.layout;
        style_mut(&mut leaf).background = Some([role, 0.2, 0.3, 1.0]);
        leaf
    };
    let mut scene = page(3, scroller(0.0), leaf(0.0, 0.8));
    let stands = |scene: &UiScene| {
        let at = scene.draw_node_bounds(id(4)).unwrap();
        (at.x, at.y)
    };
    let stood = stands(&scene);

    // Scrolled, its box where it was: what it holds is drawn further up.
    let did = edit(&mut scene, [scroller(30.0)], []);
    assert_eq!(did.of(3), C::PLACEMENT | C::SCROLL | C::CONTENT);
    assert_eq!(stands(&scene), (stood.0, stood.1 - 30.0));

    // Extracted again with another box.
    let did = edit(&mut scene, [leaf(12.0, 0.8)], []);
    assert!(did.of(4).intersects(C::PLACEMENT));
    assert!(!did.of(4).intersects(C::SCROLL.or(C::ADDED).or(C::MOVED)));
    assert_eq!(stands(&scene), (stood.0 + 12.0, stood.1 - 30.0));

    // Extracted again where it stands, painting something else; and with
    // it the scroller, as it is.
    let did = edit(&mut scene, [scroller(30.0), leaf(12.0, 0.4)], []);
    assert_eq!(did.of(4), C::CONTENT);
    assert_eq!(did.delta.updated_nodes, 2);
    assert_eq!(stands(&scene), (stood.0 + 12.0, stood.1 - 30.0));
}

/// Where the runtime says the record of `node` moved to: `x` along, at
/// `width`, under `result`.
fn moved_to(
    node: &ExtractedNode,
    x: f32,
    width: f32,
    result: Option<ExtractedLayout>,
) -> ExtractedMove {
    let mut layout = node.layout;
    layout.x = x;
    layout.width = width;
    ExtractedMove {
        id: node.id,
        layout,
        local_layout: layout,
        layout_frame: node.layout_frame,
        extracted_layout: result,
    }
}

const WHOLE: LayoutBox = LayoutBox {
    x: 0.0,
    y: 0.0,
    width: 100.0,
    height: 80.0,
};

#[test]
fn a_box_sent_where_it_moved_keeps_what_it_painted_under_the_same_result_at_the_same_size() {
    let mut leaf = painted(node(4, Some(2), &[]));
    leaf.local_layout = leaf.layout;
    leaf.extracted_layout = Some(result(Some(2), 1, WHOLE));
    let mut scene = page(2, node(3, Some(1), &[]), leaf.clone());
    let same = leaf.extracted_layout;

    // Sent where it stands: nothing moved, and the delta changed nothing.
    let did = edit_moving(&mut scene, [], [moved_to(&leaf, 0.0, 100.0, same)], []);
    assert_eq!(did.seen, C::EMPTY);
    assert_eq!(did.left, fates(Kept, Kept, Kept, Kept));
    assert_eq!(
        did.delta,
        SceneDelta {
            stats: did.delta.stats,
            ..SceneDelta::default()
        }
    );
    assert_eq!(did.delta.updated_nodes, 0);

    // Moved: what it paints is in its own coordinates, and stays, drawn
    // where the box now stands.
    let stood = scene.draw_node_bounds(id(4)).unwrap();
    let did = edit_moving(&mut scene, [], [moved_to(&leaf, 12.0, 100.0, same)], []);
    let stands = scene.draw_node_bounds(id(4)).unwrap();
    assert_eq!(
        (stands.x, stands.y, stands.width),
        (stood.x + 12.0, stood.y, stood.width)
    );
    assert_eq!(did.of(4), C::MOVED);
    assert_eq!(did.seen, did.of(4));
    assert_eq!(did.left, fates(Dropped, Kept, Patched, Kept));
    assert_eq!(
        (did.delta.updated_nodes, did.delta.rebuilt_primitives),
        (1, 0)
    );
    assert!(!did.delta.order_changed);
    assert!(did.damage.is_some());

    // Moved under another result, then to another size: built again.
    for (x, width, generation) in [(24.0, 100.0, 2), (24.0, 140.0, 2)] {
        let to = Some(result(Some(2), generation, WHOLE));
        let did = edit_moving(&mut scene, [], [moved_to(&leaf, x, width, to)], []);
        assert_eq!(did.of(4), C::MOVED.or(C::CONTENT));
        assert_eq!(did.left, fates(Dropped, Kept, Patched, Dropped));
        assert_eq!(
            (did.delta.updated_nodes, did.delta.rebuilt_primitives),
            (1, 1)
        );
        assert!(did.damage.is_some());
    }
    assert_eq!(scene.nodes[&id(4)].layout.width, 140.0);
}

/// A scroller (2) holding a box (4) that holds a painted sticky box (5):
/// the sticky box is bound through the box to the scroller.
fn sticky_under(holder: ExtractedNode) -> UiScene {
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            node(1, None, &[2, 3]),
            styled(
                node(2, Some(1), &[4]),
                LayoutStyle {
                    overflow_y: OverflowSpec::Scroll,
                    ..LayoutStyle::default()
                },
            ),
            painted(node(3, Some(1), &[])),
            holder,
            painted(styled(
                node(5, Some(4), &[]),
                LayoutStyle {
                    position: PositionSpec::Sticky,
                    ..LayoutStyle::default()
                },
            )),
        ],
        [],
    );
    assert!(scene.sticky_nodes.has_dependents(id(4)));
    scene
}

#[test]
fn a_box_sent_where_it_moved_with_what_sticks_in_it_damages_the_page() {
    let mut holder = node(4, Some(2), &[5]);
    holder.local_layout = holder.layout;
    holder.extracted_layout = Some(result(Some(2), 1, WHOLE));
    let mut scene = sticky_under(holder.clone());
    // Under the same result, then under one whose boxes are other boxes:
    // either way what sticks in it does not follow it by its shift.
    let taller = LayoutBox {
        height: 120.0,
        ..WHOLE
    };
    let moved = C::MOVED;
    for (x, to, set, stages) in [
        (12.0, result(Some(2), 1, WHOLE), moved, C::EMPTY),
        (
            24.0,
            result(Some(2), 2, taller),
            moved.or(C::STICKY_GEOMETRY).or(C::CONTENT),
            C::REBUILT,
        ),
    ] {
        let did = edit_moving(&mut scene, [], [moved_to(&holder, x, 100.0, Some(to))], []);
        assert_eq!(did.of(4), set);
        assert_eq!(did.seen, set.or(stages));
        assert_eq!(did.left.tables, Dropped);
        assert_eq!((did.left.plan, did.left.culling), (Kept, Patched));
        assert_eq!(did.delta.updated_nodes, 1);
        assert_eq!(did.damage, None);
        assert!(!did.delta.order_changed);
    }
}

/// A box sent as moved whose box and result are the ones held, and only
/// the frame it is measured from another: it stands somewhere else, and
/// keeps what it painted.
#[test]
fn a_box_sent_where_it_moved_measured_from_another_frame_stands_elsewhere() {
    use nana_ui_scene_ir::LayoutFrame;
    let mut leaf = painted(node(4, Some(2), &[]));
    leaf.local_layout = leaf.layout;
    leaf.extracted_layout = Some(result(Some(2), 1, WHOLE));
    let mut scene = page(2, node(3, Some(1), &[]), leaf.clone());
    // Measured from the page, it does not follow its parent.
    assert!(scene.unfollowing.contains(&id(4)));
    for (frame, follows) in [
        (LayoutFrame::Parent, true),
        (LayoutFrame::Block(id(1)), false),
    ] {
        let to = ExtractedMove {
            layout_frame: frame,
            ..moved_to(&leaf, 0.0, 100.0, leaf.extracted_layout)
        };
        let did = edit_moving(&mut scene, [], [to.clone()], []);
        assert_eq!(did.of(4), C::MOVED);
        assert_eq!(did.seen, did.of(4));
        assert_eq!(did.left, fates(Dropped, Kept, Patched, Kept));
        assert_eq!(
            (did.delta.updated_nodes, did.delta.rebuilt_primitives),
            (1, 0)
        );
        assert_eq!(scene.nodes[&id(4)].layout_frame, frame);
        assert_eq!(!scene.unfollowing.contains(&id(4)), follows);

        // Sent again under the frame it now has, nothing moved.
        let did = edit_moving(&mut scene, [], [to], []);
        assert_eq!(did.seen, C::EMPTY);
        assert_eq!(did.delta.updated_nodes, 0);
    }
}

/// What an answer read off the scene's projection stays valid for
/// ([`SceneChanges::PROJECTION`]) is another after every delta that
/// writes or removes a record -- one that moves a box, scrolls one, changes
/// what one hands down, or takes away a box that held another -- and the
/// one it was after a delta that writes nothing.
#[test]
fn the_revision_of_the_projection_is_another_after_every_delta_that_writes() {
    let scrolled = |y| scroller(LayoutStyle::default(), y);
    let mut leaf = painted(node(4, Some(3), &[]));
    leaf.local_layout = leaf.layout;
    leaf.extracted_layout = Some(result(Some(3), 1, WHOLE));
    let mut scene = page(3, scrolled(0.0), leaf.clone());
    let mut revision = scene.change_stamp(SceneChanges::PROJECTION);
    let another = |scene: &UiScene, revision: &mut SceneChangeStamp, what: &str| {
        let now = scene.change_stamp(SceneChanges::PROJECTION);
        assert_ne!(now, *revision, "{what}");
        *revision = now;
    };

    let to = moved_to(&leaf, 12.0, 100.0, leaf.extracted_layout);
    let did = edit_moving(&mut scene, [], [to.clone()], []);
    assert_eq!(did.of(4), C::MOVED);
    another(&scene, &mut revision, "a box moved");

    // Sent again where it stands: nothing is written.
    let did = edit_moving(&mut scene, [], [to], []);
    assert_eq!(did.seen, C::EMPTY);
    assert_eq!(scene.change_stamp(SceneChanges::PROJECTION), revision);
    let did = edit(&mut scene, [], []);
    assert_eq!(did.seen, C::EMPTY);
    assert_eq!(scene.change_stamp(SceneChanges::PROJECTION), revision);

    let did = edit(&mut scene, [scrolled(30.0)], []);
    assert!(did.of(3).intersects(C::SCROLL));
    another(&scene, &mut revision, "a box scrolled");

    let rounded = scroller(
        LayoutStyle {
            border_radius: Some(9.0),
            ..LayoutStyle::default()
        },
        30.0,
    );
    let did = edit(&mut scene, [rounded], []);
    assert!(did.of(3).intersects(C::HANDS_DOWN));
    another(&scene, &mut revision, "a box hands down another clip");

    // The box that held the leaf goes, and the leaf with it.
    let did = edit(&mut scene, [node(1, None, &[2])], [3, 4]);
    assert!(did.seen.intersects(C::REMOVED));
    another(&scene, &mut revision, "a box that held another was removed");
}

/// A box that clips and holds nothing, painted where it was not: it owns
/// another number of primitives, and nothing of what the projection tables
/// read is another. The tables are the ones held -- the audit of kept
/// tables builds them again and agrees -- while the frame plan goes for
/// the primitive there now is.
#[test]
fn a_clipping_box_painted_where_it_was_not_keeps_the_projection_tables() {
    let clipping = |record: ExtractedNode| {
        styled(
            record,
            LayoutStyle {
                overflow_y: OverflowSpec::Hidden,
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(3, node(3, Some(1), &[4]), clipping(node(4, Some(3), &[])));
    let before = scene.node_primitive_count(id(4));
    let did = edit(&mut scene, [painted(clipping(node(4, Some(3), &[])))], []);
    assert_ne!(scene.node_primitive_count(id(4)), before);
    assert_eq!(did.of(4), C::CONTENT);
    assert_eq!(did.seen, C::CONTENT | C::REBUILT | C::PRIMITIVE_STRUCTURE);
    assert_eq!(did.left.tables, Kept);
    assert_eq!(did.left.plan, Dropped);
}

/// A box extracted again where it stands, measured from another frame:
/// its box is the one held and only the frame its local box is in is
/// another. It is placed again all the same.
#[test]
fn a_box_extracted_where_it_stands_measured_from_another_frame_is_placed_again() {
    use nana_ui_scene_ir::LayoutFrame;
    let leaf = |frame| {
        let mut leaf = painted(node(4, Some(3), &[]));
        leaf.local_layout = leaf.layout;
        leaf.layout_frame = frame;
        leaf
    };
    let mut scene = page(3, node(3, Some(1), &[4]), leaf(LayoutFrame::Parent));
    let did = edit(&mut scene, [leaf(LayoutFrame::Block(id(1)))], []);
    did.is(
        4,
        C::PLACEMENT | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
}

/// A box that held another and holds nothing now, handed another radius in
/// the same delta: it hands down for what it held.
#[test]
fn a_box_that_held_something_hands_down_as_the_last_of_it_goes() {
    let holder = |radius: f32, children: &[u64]| {
        styled(
            node(3, Some(1), children),
            LayoutStyle {
                overflow_x: OverflowSpec::Hidden,
                overflow_y: OverflowSpec::Hidden,
                border_radius: Some(radius),
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(3, holder(4.0, &[4]), painted(node(4, Some(3), &[])));
    let did = edit(&mut scene, [holder(9.0, &[])], [4]);
    assert_eq!(
        did.of(3),
        C::PLACEMENT | C::HANDED | C::HANDS_DOWN | C::HIERARCHY | C::CONTENT
    );
}

/// What a delta gathered is what a reader outside the scene is told, with
/// the bit that says the scene was drawn anew beside it. A reader that
/// skipped a delta is told the union of what it skipped; one that looked in
/// between is told only what came after; neither takes anything from the
/// other.
#[test]
fn a_reader_is_told_what_each_delta_gathered_since_it_last_looked() {
    let scrolled = |y| scroller(LayoutStyle::default(), y);
    let mut leaf = painted(node(4, Some(3), &[]));
    leaf.local_layout = leaf.layout;
    leaf.extracted_layout = Some(result(Some(3), 1, WHOLE));
    let mut scene = page(3, scrolled(0.0), leaf.clone());
    let skipping = scene.change_mark();
    let mut following = scene.change_mark();
    assert!(scene.change_mark().changes_since(&following).is_empty());

    let to = moved_to(&leaf, 12.0, 100.0, leaf.extracted_layout);
    let moved = edit_moving(&mut scene, [], [to.clone()], []).seen;
    assert_eq!(moved, C::MOVED);
    let told = scene.change_mark().changes_since(&following);
    assert_eq!(told.set(), moved.or(C::DRAWN));
    assert!(told.intersects(SceneChanges::DRAWN));
    assert!(told.intersects(SceneChanges::PROJECTION));
    assert!(!told.intersects(SceneChanges::PRESENTATION_RESTARTED));
    following = scene.change_mark();

    // Sent again where it stands: nothing is written, and nothing is told.
    assert_eq!(edit_moving(&mut scene, [], [to], []).seen, C::EMPTY);
    assert_eq!(
        scene.change_mark().changes_since(&following),
        SceneChanges::NONE
    );

    let scroll = edit(&mut scene, [scrolled(30.0)], []).seen;
    assert!(scroll.intersects(C::SCROLL) && !scroll.intersects(C::MOVED));
    assert_eq!(
        scene.change_mark().changes_since(&following).set(),
        scroll.or(C::DRAWN)
    );
    assert_eq!(
        scene.change_mark().changes_since(&skipping).set(),
        moved.or(scroll).or(C::DRAWN)
    );
    // Whichever of the two marks the reader holds.
    assert_eq!(
        skipping.changes_since(&scene.change_mark()),
        scene.change_mark().changes_since(&skipping)
    );
}

/// What changes with no record written is told by its own reason, and what
/// is presented over unchanged content is not told as drawn. A mark of
/// another scene, a clone included, measures nothing.
#[test]
fn a_reader_is_told_what_was_published_with_no_record_written() {
    let mut scene = page(3, node(3, Some(1), &[4]), painted(node(4, Some(3), &[])));
    let mark = scene.change_mark();
    let drawn = scene.change_stamp(SceneChanges::DRAWN);
    let projection = scene.change_stamp(SceneChanges::PROJECTION);
    let restarted = scene.change_stamp(SceneChanges::PRESENTATION_RESTARTED);

    scene.set_surface_generation(scene.surface_generation() + 1);
    let told = scene.change_mark().changes_since(&mark);
    assert_eq!(told.set(), C::SURFACE.or(C::PRESENTED));
    assert!(told.intersects(SceneChanges::PRESENTATION_RESTARTED));
    assert!(!told.intersects(SceneChanges::DRAWN.union(SceneChanges::PROJECTION)));
    assert_eq!(scene.change_stamp(SceneChanges::DRAWN), drawn);
    assert_eq!(scene.change_stamp(SceneChanges::PROJECTION), projection);
    assert_ne!(
        scene.change_stamp(SceneChanges::PRESENTATION_RESTARTED),
        restarted
    );

    let mark = scene.change_mark();
    let restarted = scene.change_stamp(SceneChanges::PRESENTATION_RESTARTED);
    scene.set_corner_shape(nana_ui_core::CornerShape::Superellipse(2.0));
    let told = scene.change_mark().changes_since(&mark);
    assert_eq!(told.set(), C::SCENE_STYLE.or(C::DRAWN));
    assert_ne!(scene.change_stamp(SceneChanges::DRAWN), drawn);
    assert_ne!(scene.change_stamp(SceneChanges::PROJECTION), projection);
    assert_eq!(
        scene.change_stamp(SceneChanges::PRESENTATION_RESTARTED),
        restarted
    );
    // Set to what it is: nothing is published.
    let mark = scene.change_mark();
    scene.set_corner_shape(nana_ui_core::CornerShape::Superellipse(2.0));
    assert!(scene.change_mark().changes_since(&mark).is_empty());

    let copy = scene.clone();
    assert_eq!(
        copy.change_mark().changes_since(&mark),
        SceneChanges::EVERYTHING
    );
    assert_ne!(
        copy.change_stamp(SceneChanges::DRAWN),
        scene.change_stamp(SceneChanges::DRAWN)
    );
    assert_eq!(
        UiScene::new().change_mark().changes_since(&mark),
        SceneChanges::EVERYTHING
    );
}

/// Stamps of two rows are not equal though both rows last happened at the
/// same revision, as they did where one delta built the scene; in a set
/// each keeps its own place. Asked of one row, a stamp taken from a mark and
/// one taken from the scene are the same stamp.
#[test]
fn stamps_of_two_rows_are_never_equal() {
    let mut scene = page(3, node(3, Some(1), &[4]), painted(node(4, Some(3), &[])));
    let drawn = scene.change_stamp(SceneChanges::DRAWN);
    let projection = scene.change_stamp(SceneChanges::PROJECTION);
    assert_ne!(drawn, projection);
    assert_ne!(projection, drawn);
    assert_ne!(
        scene.change_stamp(SceneChanges::NONE),
        UiScene::new().change_stamp(SceneChanges::PRESENTATION_RESTARTED),
    );
    assert_eq!(scene.change_mark().stamp(SceneChanges::DRAWN), drawn);
    assert_eq!(
        scene.change_mark().stamp(SceneChanges::PROJECTION),
        projection
    );
    let kept = std::collections::HashSet::from([drawn, projection]);
    assert_eq!(kept.len(), 2);

    // Nothing of either row happens, and each still equals only itself.
    scene.set_surface_generation(scene.surface_generation() + 1);
    assert!(kept.contains(&scene.change_stamp(SceneChanges::DRAWN)));
    assert!(kept.contains(&scene.change_stamp(SceneChanges::PROJECTION)));
    assert!(!kept.contains(&scene.change_stamp(SceneChanges::PRESENTATION_RESTARTED)));
}

/// A set is printed as the rows it has a reason of, which are the names a
/// reader outside the scene can write.
#[test]
fn a_set_of_reasons_prints_the_rows_it_touches() {
    let mut scene = page(3, node(3, Some(1), &[4]), painted(node(4, Some(3), &[])));
    let mark = scene.change_mark();
    assert_eq!(format!("{:?}", SceneChanges::NONE), "{}");
    assert_eq!(format!("{:?}", SceneChanges::EVERYTHING), "EVERYTHING");
    scene.set_surface_generation(scene.surface_generation() + 1);
    assert_eq!(
        format!("{:?}", scene.change_mark().changes_since(&mark)),
        "{PRESENTATION_RESTARTED}"
    );
    scene.set_corner_shape(nana_ui_core::CornerShape::Superellipse(2.0));
    assert_eq!(
        format!("{:?}", scene.change_mark().changes_since(&mark)),
        "{DRAWN, PRESENTATION_RESTARTED, PROJECTION}"
    );
}

/// A page (1) of two boxes (2, 3): the second holds a box (4) that holds a
/// painted leaf (5).
fn nested(second: ExtractedNode, middle: ExtractedNode) -> UiScene {
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            node(1, None, &[2, 3]),
            node(2, Some(1), &[]),
            second,
            middle,
            painted(node(5, Some(4), &[])),
        ],
        [],
    );
    scene
}

/// A box whose widget paints a glyph, over what the box holds in flow or
/// beside it.
fn glyph(mut record: ExtractedNode, over: bool) -> ExtractedNode {
    record.widget_paint = Some(Arc::new(WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::REPLACES_FLOW_CONTENT.when(over),
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    }));
    record
}

/// A vector, drawn as a texture or by what it holds.
fn vector(mut record: ExtractedNode, texture: bool) -> ExtractedNode {
    record.kind = Arc::new(NodeKind::Element { tag: "svg".into() });
    record.custom_render = texture
        .then(|| SceneGpuNode::HostTexture(HostTextureNode::new("icon").with_covers_subtree(true)));
    record
}

#[test]
fn a_glyph_that_comes_to_paint_over_what_its_box_holds_takes_their_paint() {
    let holder = |over| glyph(node(3, Some(1), &[4]), over);
    let mut scene = nested(holder(false), node(4, Some(3), &[5]));
    assert_eq!(scene.node_primitive_count(id(5)), 1);
    for over in [true, false, true] {
        let did = edit(&mut scene, [holder(over)], []);
        // The leaf was not sent: it is built again because of the box.
        assert_eq!(scene.node_primitive_count(id(5)), usize::from(!over));
        did.is(
            3,
            C::BAKED_OPACITY | C::CONTENT,
            Some(C::PRIMITIVE_STRUCTURE | C::REBUILT),
            fates(Kept, Dropped, Dropped, Dropped),
        );
    }
}

#[test]
fn a_box_under_a_glyph_taken_out_of_flow_gives_what_it_holds_its_paint() {
    let middle = |position| {
        styled(
            node(4, Some(3), &[5]),
            LayoutStyle {
                position,
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = nested(
        glyph(node(3, Some(1), &[4]), true),
        middle(PositionSpec::Static),
    );
    assert_eq!(scene.node_primitive_count(id(5)), 0);
    for (position, paints) in [
        (PositionSpec::Absolute, 1),
        (PositionSpec::Static, 0),
        (PositionSpec::Fixed, 1),
        (PositionSpec::Relative, 0),
    ] {
        let did = edit(&mut scene, [middle(position)], []);
        assert_eq!(scene.node_primitive_count(id(5)), paints, "{position:?}");
        did.is(
            4,
            PROJECTED_AGAIN | C::HIERARCHY | C::STICKY_BINDING | C::BAKED_OPACITY | C::CONTENT,
            Some(C::PRIMITIVE_STRUCTURE | C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
    }
    // With no glyph above, the same box in and out of flow bakes nothing
    // else into what it holds.
    let mut scene = nested(node(3, Some(1), &[4]), middle(PositionSpec::Static));
    for position in [PositionSpec::Absolute, PositionSpec::Static] {
        let did = edit(&mut scene, [middle(position)], []);
        assert_eq!(scene.node_primitive_count(id(5)), 1);
        did.is(
            4,
            PROJECTED_AGAIN | C::HIERARCHY | C::STICKY_BINDING | C::CONTENT,
            None,
            fates(Dropped, Dropped, Dropped, Dropped),
        );
    }
}

#[test]
fn a_box_given_a_parent_under_a_glyph_loses_the_paint_of_what_it_holds() {
    given_a_parent_under(glyph(node(2, Some(1), &[]), true));
    given_a_parent_under(vector(node(2, Some(1), &[]), true));
}

/// The box (4) goes from the second box of the page to the first, `first`,
/// and back.
fn given_a_parent_under(mut first: ExtractedNode) {
    let mut scene = nested(node(3, Some(1), &[4]), node(4, Some(3), &[5]));
    scene.apply_delta([first.clone()], []);
    assert_eq!(scene.node_primitive_count(id(5)), 1);
    for (parent, paints) in [(2, 0), (3, 1), (2, 0)] {
        let (two, three): (&[u64], &[u64]) = if parent == 2 {
            (&[4], &[])
        } else {
            (&[], &[4])
        };
        first.children = Arc::new(two.iter().copied().map(id).collect());
        let did = edit(
            &mut scene,
            [
                first.clone(),
                node(3, Some(1), three),
                node(4, Some(parent), &[5]),
            ],
            [],
        );
        assert_eq!(scene.node_primitive_count(id(5)), paints, "under {parent}");
        assert_eq!(
            did.of(4),
            C::PLACEMENT
                | C::OWN_PROJECTION
                | C::HANDS_DOWN
                | C::HANDS_DOWN_TRANSFORM
                | C::HIERARCHY
                | C::STICKY_BINDING
                | C::BAKED_OPACITY
                | C::CONTENT
        );
    }
}

#[test]
fn a_box_that_leaves_a_glyph_the_same_delta_takes_away_gets_its_paint_back() {
    // What stood above the box is asked of the scene, and by the time the
    // box is written the scene holds the glyph as it is now, or not at all.
    let over = |over| glyph(node(3, Some(1), &[4]), over);
    let leaves = || [node(2, Some(1), &[4]), node(4, Some(2), &[5])];
    // The glyph stops painting over what it holds, written first.
    let mut scene = nested(over(true), node(4, Some(3), &[5]));
    assert_eq!(scene.node_primitive_count(id(5)), 0);
    let [first, moved] = leaves();
    let _ = edit(
        &mut scene,
        [glyph(node(3, Some(1), &[]), false), first, moved],
        [],
    );
    assert_eq!(scene.node_primitive_count(id(5)), 1);
    // The glyph is removed.
    let mut scene = nested(over(true), node(4, Some(3), &[5]));
    let [first, moved] = leaves();
    let _ = edit(&mut scene, [node(1, None, &[2]), first, moved], [3]);
    assert_eq!(scene.node_primitive_count(id(5)), 1);
    // And the parent the box is given is one the scene does not hold yet:
    // it is written after the box.
    let mut scene = nested(over(true), node(4, Some(3), &[5]));
    let _ = edit(
        &mut scene,
        [
            node(1, None, &[2]),
            node(2, Some(1), &[6]),
            node(4, Some(6), &[5]),
            node(6, Some(2), &[4]),
        ],
        [3],
    );
    assert_eq!(scene.node_primitive_count(id(5)), 1);
}

#[test]
fn a_vector_drawn_as_a_texture_takes_the_paint_of_what_it_holds() {
    let vector = |texture: bool| vector(node(3, Some(1), &[4]), texture);
    let mut scene = nested(vector(false), node(4, Some(3), &[5]));
    assert_eq!(scene.node_primitive_count(id(5)), 1);
    for texture in [true, false, true] {
        let did = edit(&mut scene, [vector(texture)], []);
        assert_eq!(scene.node_primitive_count(id(5)), usize::from(!texture));
        did.is(
            3,
            C::BAKED_OPACITY | C::PROJECTED | C::CONTENT,
            Some(C::PRIMITIVE_STRUCTURE | C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
    }
}

/// A scroller (3) holding a painted leaf (4), while `target` presents a
/// transform that is not its style's: scrolled, the leaf is culled where a
/// scene built now culls it.
fn scrolls_under_a_presented_transform(target: u64) {
    use nana_ui_core::motion::{
        AnimatableProperty, AnimationPlayback, Easing, MotionCurve, MotionTargetId, MotionTiming,
        MotionTrack, MotionTrackId, MotionValue, PresentationStore,
    };
    use std::time::Duration;

    let scroller = |y| scroller(LayoutStyle::default(), y);
    let leaf = || painted(node(4, Some(3), &[]));
    let mut scene = page(3, scroller(0.0), leaf());
    let scale = |by: f32| {
        MotionValue::Transform(nana_ui_core::PaintTransform {
            a: by,
            b: 0.0,
            c: 0.0,
            d: by,
            e: 0.0,
            f: 0.0,
        })
    };
    let mut store = PresentationStore::new();
    store.insert(
        MotionTrack::transition(
            MotionTrackId::new(1).unwrap(),
            MotionTargetId::new(target).unwrap(),
            AnimatableProperty::Transform,
            scale(1.0),
            scale(0.5),
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        ),
        scale(1.0),
    );
    let now = Duration::from_millis(200);
    scene.apply_presentation(&store, now, None);
    for y in [40.0, 10.0] {
        let did = edit(&mut scene, [scroller(y)], []);
        did.is(
            3,
            C::PLACEMENT | C::SCROLL | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Kept, Patched, Dropped),
        );
        let mut built_now = UiScene::new();
        built_now.apply_delta(
            [
                node(1, None, &[2, 3]),
                node(2, Some(1), &[]),
                scroller(y),
                leaf(),
            ],
            [],
        );
        built_now.apply_presentation(&store, now, None);
        // A strip a row high, down the page: the leaf's edge crosses it at
        // one offset or another, by the scale it is drawn at.
        for top in 0..40 {
            let strip = SceneRect {
                x: 0.0,
                y: f32::from(u8::try_from(top).unwrap()) * 2.0,
                width: 100.0,
                height: 2.0,
            };
            assert_eq!(
                scene.visible_operations(strip).unwrap(),
                built_now.visible_operations(strip).unwrap(),
                "scrolled to {y}, the strip at {}",
                strip.y
            );
        }
    }
}

#[test]
fn a_scroller_presenting_a_transform_moves_its_culling_bounds_by_what_is_drawn() {
    scrolls_under_a_presented_transform(3);
}

#[test]
fn a_scroller_under_a_presented_transform_moves_its_culling_bounds_by_what_is_drawn() {
    scrolls_under_a_presented_transform(1);
}

/// A scroller (3) that fades its edges holds a painted leaf (4), and is
/// culled through while the fade is all its group does. An opacity or a
/// filter it presents ends that with the groups the scene already had:
/// from the first sample that is not where it starts, what it holds is
/// drawn wherever the window is, as in a scene built now.
#[test]
fn a_fading_scroller_that_comes_to_present_an_opacity_is_culled_through_no_more() {
    use nana_ui_core::motion::{AnimatableProperty, MotionValue};
    a_fading_scroller_comes_to_present(
        AnimatableProperty::Opacity,
        MotionValue::Scalar(1.0),
        MotionValue::Scalar(0.0),
    );
}

#[test]
fn a_fading_scroller_that_comes_to_present_a_filter_is_culled_through_no_more() {
    use nana_ui_core::motion::{AnimatableProperty, MotionValue};
    let dimmed = |brightness| {
        MotionValue::Filter(
            nana_ui_core::ColorFilter {
                brightness,
                ..Default::default()
            }
            .into(),
        )
    };
    a_fading_scroller_comes_to_present(AnimatableProperty::Filter, dimmed(1.0), dimmed(0.0));
}

fn a_fading_scroller_comes_to_present(
    property: nana_ui_core::motion::AnimatableProperty,
    from: nana_ui_core::motion::MotionValue,
    to: nana_ui_core::motion::MotionValue,
) {
    use nana_ui_core::motion::{
        AnimationPlayback, Easing, MotionCurve, MotionTargetId, MotionTiming, MotionTrack,
        MotionTrackId, PresentationStore,
    };
    use std::time::Duration;

    let records = || {
        let mut style = LayoutStyle::default();
        style.paint.scroll_edge_fade = Some(ScrollEdgeFade::new(8.0, 8.0));
        [
            node(1, None, &[2, 3]),
            node(2, Some(1), &[]),
            scroller(style, 0.0),
            painted(node(4, Some(3), &[])),
        ]
    };
    let mut store = PresentationStore::new();
    store.insert(
        MotionTrack::transition(
            MotionTrackId::new(1).unwrap(),
            MotionTargetId::new(3).unwrap(),
            property,
            from,
            to,
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        ),
        from,
    );
    // Below everything on the page.
    let away = SceneRect {
        x: 0.0,
        y: 400.0,
        width: 100.0,
        height: 10.0,
    };
    let built_at = |now| {
        let mut scene = UiScene::new();
        scene.apply_delta(records(), []);
        scene.apply_presentation(&store, now, None);
        scene.visible_operations(away).unwrap()
    };
    let mut scene = UiScene::new();
    scene.apply_delta(records(), []);
    // The first sample is the value it starts from: the group forms, and
    // the fade is still all it does.
    scene.apply_presentation(&store, Duration::ZERO, None);
    let culled = scene.visible_operations(away).unwrap();
    assert_eq!(culled, built_at(Duration::ZERO));
    // Before any layer is promoted for it, the next sample is not one.
    let now = Duration::from_millis(4);
    scene.apply_presentation(&store, now, None);
    assert!(scene.compositor_layer(id(3)).is_none());
    let drawn = scene.visible_operations(away).unwrap();
    assert_eq!(drawn, built_at(now));
    assert!(
        drawn.len() > culled.len(),
        "what the group holds is still culled: {drawn:?}"
    );
}

/// The same scroller, translucent by its style and presented by a layer
/// for a transform. Its style loses the opacity, and the layer presents the
/// old one until the next presentation: read in between, the scene still
/// draws what the group holds everywhere. With that presentation the fade
/// is all the group does, and what it holds is culled as in a scene built
/// now.
#[test]
fn a_fading_scroller_a_layer_presents_is_culled_through_once_it_is_opaque() {
    use nana_ui_core::motion::{
        AnimatableProperty, AnimationPlayback, Easing, MotionCurve, MotionTargetId, MotionTiming,
        MotionTrack, MotionTrackId, MotionValue, PresentationStore,
    };
    use std::time::Duration;

    let faded = |opacity, y| {
        let mut style = LayoutStyle {
            opacity,
            ..LayoutStyle::default()
        };
        style.paint.scroll_edge_fade = Some(ScrollEdgeFade::new(8.0, 8.0));
        scroller(style, y)
    };
    let records = |opacity, y| {
        [
            node(1, None, &[2, 3]),
            node(2, Some(1), &[]),
            faded(opacity, y),
            painted(node(4, Some(3), &[])),
        ]
    };
    let shift = |by: f32| {
        MotionValue::Transform(nana_ui_core::PaintTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: by,
            f: 0.0,
        })
    };
    // Over, and holding where it ended: no presentation from here moves
    // the layer, which would refresh the bounds anyway.
    let mut held = MotionTrack::transition(
        MotionTrackId::new(1).unwrap(),
        MotionTargetId::new(3).unwrap(),
        AnimatableProperty::Transform,
        shift(0.0),
        shift(4.0),
        MotionTiming::new(
            Duration::ZERO,
            Duration::from_millis(100),
            Duration::from_millis(16),
        ),
        MotionCurve::Easing(Easing::Linear),
        AnimationPlayback::default(),
    );
    held.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
    let mut store = PresentationStore::new();
    store.insert(held, shift(0.0));
    // Below everything on the page.
    let away = SceneRect {
        x: 0.0,
        y: 400.0,
        width: 100.0,
        height: 10.0,
    };
    let mut scene = UiScene::new();
    scene.apply_delta(records(Some(0.5), 0.0), []);
    scene.apply_presentation(&store, Duration::from_millis(200), None);
    assert!(scene.compositor_layer(id(3)).is_some());
    scene.apply_delta([faded(None, 0.0)], []);
    let drawn = scene.visible_operations(away).unwrap();
    // A scroll keeps the index it finds, and leaves the presentation
    // nothing of the delta's to refresh the bounds for.
    scene.apply_delta([faded(None, 5.0)], []);
    let now = Duration::from_millis(300);
    scene.apply_presentation(&store, now, None);
    let culled = scene.visible_operations(away).unwrap();
    let mut built_now = UiScene::new();
    built_now.apply_delta(records(None, 5.0), []);
    built_now.apply_presentation(&store, now, None);
    assert_eq!(culled, built_now.visible_operations(away).unwrap());
    assert!(
        culled.len() < drawn.len(),
        "what the group holds is still drawn everywhere: {culled:?}"
    );
}

/// The scroller that fades its edges is composed for the fade alone, and
/// what it holds is culled. A style opacity of nothing ends that with no
/// motion and no layer, and taking the opacity away brings it back: either
/// way what a window draws is what a scene built now draws there.
#[test]
fn a_fading_scroller_given_an_opacity_of_nothing_is_culled_through_no_more() {
    let faded = |opacity| {
        let mut style = LayoutStyle {
            opacity,
            ..LayoutStyle::default()
        };
        style.paint.scroll_edge_fade = Some(ScrollEdgeFade::new(8.0, 8.0));
        scroller(style, 0.0)
    };
    let records = |opacity| {
        [
            node(1, None, &[2, 3]),
            node(2, Some(1), &[]),
            faded(opacity),
            painted(node(4, Some(3), &[])),
        ]
    };
    // Below everything on the page.
    let away = SceneRect {
        x: 0.0,
        y: 400.0,
        width: 100.0,
        height: 10.0,
    };
    let built = |opacity| {
        let mut scene = UiScene::new();
        scene.apply_delta(records(opacity), []);
        scene.visible_operations(away).unwrap()
    };
    let (culled, whole) = (built(None), built(Some(0.0)));
    assert!(
        whole.len() > culled.len(),
        "a group of no opacity is culled through: {whole:?}"
    );
    for opaque in [None, Some(1.0)] {
        let mut scene = UiScene::new();
        scene.apply_delta(records(opaque), []);
        assert_eq!(scene.visible_operations(away).unwrap(), culled);
        scene.apply_delta([faded(Some(0.0))], []);
        assert_eq!(scene.visible_operations(away).unwrap(), whole);
        scene.apply_delta([faded(opaque)], []);
        assert_eq!(scene.visible_operations(away).unwrap(), culled);
    }
}

/// As [`a_fading_scroller_a_layer_presents_is_culled_through_once_it_is_opaque`],
/// with the transform still waiting out the hold before a layer is promoted
/// for it: what is pending presents the opacity of the last presentation
/// just as a layer does.
#[test]
fn a_fading_scroller_pending_a_layer_is_culled_through_once_it_is_opaque() {
    use nana_ui_core::motion::{
        AnimatableProperty, AnimationPlayback, Easing, MotionCurve, MotionTargetId, MotionTiming,
        MotionTrack, MotionTrackId, MotionValue, PresentationStore,
    };
    use std::time::Duration;

    let faded = |opacity, y| {
        let mut style = LayoutStyle {
            opacity,
            ..LayoutStyle::default()
        };
        style.paint.scroll_edge_fade = Some(ScrollEdgeFade::new(8.0, 8.0));
        scroller(style, y)
    };
    let records = |opacity, y| {
        [
            node(1, None, &[2, 3]),
            node(2, Some(1), &[]),
            faded(opacity, y),
            painted(node(4, Some(3), &[])),
        ]
    };
    // Where it starts is where it ends: no presentation moves the box,
    // which would refresh the bounds anyway.
    let shift = MotionValue::Transform(nana_ui_core::PaintTransform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 4.0,
        f: 0.0,
    });
    let mut store = PresentationStore::new();
    store.insert(
        MotionTrack::transition(
            MotionTrackId::new(1).unwrap(),
            MotionTargetId::new(3).unwrap(),
            AnimatableProperty::Transform,
            shift,
            shift,
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        ),
        shift,
    );
    // Below everything on the page.
    let away = SceneRect {
        x: 0.0,
        y: 400.0,
        width: 100.0,
        height: 10.0,
    };
    let mut scene = UiScene::new();
    scene.apply_delta(records(Some(0.5), 0.0), []);
    scene.apply_presentation(&store, Duration::ZERO, None);
    scene.apply_delta([faded(None, 0.0)], []);
    let drawn = scene.visible_operations(away).unwrap();
    scene.apply_delta([faded(None, 5.0)], []);
    // Inside the hold.
    let now = Duration::from_millis(8);
    scene.apply_presentation(&store, now, None);
    assert!(scene.compositor_layer(id(3)).is_none());
    let culled = scene.visible_operations(away).unwrap();
    let mut built_now = UiScene::new();
    built_now.apply_delta(records(None, 5.0), []);
    built_now.apply_presentation(&store, now, None);
    assert_eq!(culled, built_now.visible_operations(away).unwrap());
    assert!(
        culled.len() < drawn.len(),
        "what the group holds is still drawn everywhere: {culled:?}"
    );
}

/// A debug build holds a record that came without content and owned no
/// paint to owning none after a rebuild, unless the delta builds it again
/// anyway. What a box holds under a parent that shows nothing owns no
/// paint; a caller that then hangs the box from a parent that shows it,
/// and sends what it holds as the record it was, breaks what `apply_delta`
/// asks of its callers (what hangs from another parent is extracted again
/// with what it inherits). Nothing names that record to build again, and
/// the check says so, of that record and in the words the check keeps
/// (`delta::KEPT_UNPAINTED_PAINTS`).
#[cfg(debug_assertions)]
#[test]
fn a_record_kept_unpainted_that_a_rebuild_would_paint_is_caught() {
    let records = |parent: u64, y: f32| {
        let (hidden, shown): (&[u64], &[u64]) = if parent == 2 {
            (&[4], &[])
        } else {
            (&[], &[4])
        };
        // Moved, and otherwise the record it was: one that comes without
        // content.
        let mut held = painted(node(5, Some(4), &[]));
        held.layout.y += y;
        held.local_layout.y += y;
        [
            node(1, None, &[2, 3]),
            styled(
                node(2, Some(1), hidden),
                LayoutStyle {
                    opacity: Some(0.0),
                    ..LayoutStyle::default()
                },
            ),
            node(3, Some(1), shown),
            node(4, Some(parent), &[5]),
            held,
        ]
    };
    let mut scene = UiScene::new();
    scene.apply_delta(records(2, 0.0), []);
    assert_eq!(scene.node_primitive_count(id(5)), 0);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scene.apply_delta(records(3, 5.0).into_iter().skip(1), []);
    }))
    .expect_err("the delta kept a record unpainted that a rebuild paints");
    let said = caught
        .downcast_ref::<String>()
        .expect("the check says which record");
    let expected = format!("{:?} {}", id(5), super::super::delta::KEPT_UNPAINTED_PAINTS);
    assert!(said.contains(&expected), "{said}");
}

/// A surface that floats draws the fixed boxes it holds through the
/// transform presented for it, where that is not its style's, and through
/// nothing where it is. So the style's transform alone moves them, while
/// something is presented: a track, a layer waiting out its hold, a layer a
/// host asked for. No ancestor's transform reaches a fixed box otherwise,
/// and the culling index does not file one under the boxes above it: the
/// bounds an index kept would be read again under the surface, and not
/// those. The index is dropped, and the damage is the page.
#[test]
fn a_surface_given_another_transform_under_one_presented_for_it_drops_the_culling_index() {
    use nana_ui_core::motion::{
        AnimatableProperty, AnimationPlayback, Easing, MotionCurve, MotionTargetId, MotionTiming,
        MotionTrack, MotionTrackId, MotionValue, PresentationStore,
    };
    use std::time::Duration;

    let shift = |x: f32| nana_ui_core::PaintTransform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: x,
        f: 0.0,
    };
    // The box that holds the other: floating a surface or not, its style's
    // transform there or not, a layer asked for it or not, the box it
    // holds its trigger content or not.
    let holder = |floats: bool, shifted: bool, requested: bool, trigger: bool| {
        let mut record = styled(
            node(2, Some(1), &[4]),
            LayoutStyle {
                transforms: TransformStyle {
                    transform: shifted.then(|| shift(5.0)),
                    ..Default::default()
                }
                .into(),
                ..LayoutStyle::default()
            },
        );
        record.widget_paint = Some(Arc::new(WidgetPaintOutput {
            floating_overlay: floats.then_some(WidgetFloatingOverlay {
                kind: WidgetFloatingOverlayKind::TriggeredSurface,
                overlay_mount: nana_ui_core::OverlayMount::TopLayer,
                trigger_content: trigger.then(|| id(4)),
            }),
            ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
        }));
        record.compositor.request_layer = requested;
        record
    };
    let surface = |shifted: bool, requested: bool| holder(true, shifted, requested, false);
    let page = |holder: ExtractedNode, fixed: bool| {
        let position = if fixed {
            PositionSpec::Fixed
        } else {
            PositionSpec::default()
        };
        [
            node(1, None, &[2]),
            holder,
            painted(styled(
                node(4, Some(2), &[]),
                LayoutStyle {
                    position,
                    ..LayoutStyle::default()
                },
            )),
        ]
    };
    let records = |shifted: bool, requested: bool| page(surface(shifted, requested), true);
    // A track that holds the surface where its style has it.
    let held = || {
        let mut store = PresentationStore::new();
        let value = MotionValue::Transform(shift(5.0));
        store.insert(
            MotionTrack::transition(
                MotionTrackId::new(1).unwrap(),
                MotionTargetId::new(2).unwrap(),
                AnimatableProperty::Transform,
                value,
                value,
                MotionTiming::new(
                    Duration::ZERO,
                    Duration::from_millis(4000),
                    Duration::from_millis(16),
                ),
                MotionCurve::Easing(Easing::Linear),
                AnimationPlayback::default(),
            ),
            value,
        );
        store
    };
    // Past the right edge of the fixed box where nothing moves it, and
    // inside it where it is drawn five to the right.
    let strip = SceneRect {
        x: 103.0,
        y: 0.0,
        width: 1.0,
        height: 80.0,
    };
    let draws_the_fixed_box = |scene: &UiScene| {
        scene.visible_operations(strip).unwrap().iter().any(
            |operation| matches!(operation, RenderOperation::Draw(drawn) if drawn.node == id(4)),
        )
    };
    // A layer a track promoted, what is pending one inside the hold, and a
    // layer asked for with no track.
    for (what, store, now, requested) in [
        ("a layer", held(), Duration::from_millis(100), false),
        (
            "what is pending a layer",
            held(),
            Duration::from_millis(8),
            false,
        ),
        (
            "a requested layer",
            PresentationStore::new(),
            Duration::from_millis(100),
            true,
        ),
    ] {
        let mut scene = UiScene::new();
        scene.apply_delta(records(true, requested), []);
        scene.apply_presentation(&store, Duration::ZERO, None);
        scene.apply_presentation(&store, now, None);
        assert_eq!(
            scene.compositor_layer(id(2)).is_some(),
            now >= Duration::from_millis(16),
            "{what}"
        );
        assert!(!draws_the_fixed_box(&scene), "{what}");
        let stood = scene.draw_node_bounds(id(4)).unwrap();
        let did = edit(&mut scene, [surface(false, requested)], []);
        // The fixed box is drawn elsewhere, and the damage holds where it
        // was and where it is.
        let stands = scene.draw_node_bounds(id(4)).unwrap();
        assert_eq!(
            (stands.x - stood.x, stands.width),
            (5.0, stood.width),
            "{what}"
        );
        for (which, drawn) in [("was", stood), ("is", stands)] {
            assert!(
                did.damage.is_none_or(|damage| {
                    damage.x <= drawn.x
                        && damage.y <= drawn.y
                        && damage.x + damage.width >= drawn.x + drawn.width
                        && damage.y + damage.height >= drawn.y + drawn.height
                }),
                "{what}: the damage {:?} leaves out where the fixed box {which}, {drawn:?}",
                did.damage
            );
        }
        did.is(
            2,
            PROJECTED_AGAIN | C::PAINTER_PRESENCE | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Kept, Dropped, Dropped),
        );
        assert_eq!(did.damage, None, "{what}");
        // What is presented is still what the last presentation left, and
        // is not the style's now: the fixed box is drawn through it.
        assert!(draws_the_fixed_box(&scene), "{what}");
        let mut built_now = UiScene::new();
        built_now.apply_delta(records(false, requested), []);
        built_now.apply_presentation(&store, Duration::ZERO, None);
        built_now.apply_presentation(&store, now, None);
        // What a track presents goes on moving the box; what a requested
        // layer holds is the style's again once it is presented.
        scene.apply_presentation(&store, now, None);
        assert_eq!(
            draws_the_fixed_box(&scene),
            draws_the_fixed_box(&built_now),
            "{what}"
        );
        assert_eq!(draws_the_fixed_box(&scene), !requested, "{what}");
    }
    // Otherwise the index is kept, written where the bounds of what is
    // under the holder moved: with nothing presented for the surface; with
    // a transform presented for a box that floats no surface, which hangs
    // nothing; and under a surface that hangs no fixed box, because what
    // it holds is not fixed or is its trigger content.
    for (what, floats, store, fixed, trigger) in [
        (
            "nothing presented",
            true,
            PresentationStore::new(),
            true,
            false,
        ),
        ("no surface", false, held(), true, false),
        ("no fixed box", true, held(), false, false),
        ("trigger content", true, held(), true, true),
    ] {
        let mut scene = UiScene::new();
        scene.apply_delta(page(holder(floats, true, false, trigger), fixed), []);
        scene.apply_presentation(&store, Duration::ZERO, None);
        scene.apply_presentation(&store, Duration::from_millis(100), None);
        let did = edit(&mut scene, [holder(floats, false, false, trigger)], []);
        did.is(
            2,
            PROJECTED_AGAIN | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Kept, Patched, Dropped),
        );
        assert!(!draws_the_fixed_box(&scene), "{what}");
    }
    // And a surface painted another colour under the transform presented
    // for it moves nothing.
    let store = held();
    let mut scene = UiScene::new();
    scene.apply_delta(page(painted(surface(true, false)), true), []);
    scene.apply_presentation(&store, Duration::ZERO, None);
    scene.apply_presentation(&store, Duration::from_millis(100), None);
    let mut recoloured = painted(surface(true, false));
    style_mut(&mut recoloured).background = Some([0.1, 0.2, 0.3, 1.0]);
    let did = edit(&mut scene, [recoloured], []);
    assert!(
        !did.of(2).intersects(C::PAINTER_PRESENCE),
        "{:?}",
        did.of(2)
    );
    assert_eq!(did.left.culling, Patched);
}
