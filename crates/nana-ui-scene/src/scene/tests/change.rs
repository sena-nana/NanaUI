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
use nana_ui_runtime::{
    PaintRecording, ScrollMetrics, StickyBoxes, scene_contract::ExtractedLayout,
};

use super::super::change::{self, ChangeSet as C, reads};
use super::super::derived_counts;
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
    /// The tables that went in, of an epoch the scene has left.
    Voided,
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
    let _ = derived_counts::take();
    let _ = change::take_said();
    let delta = scene.apply_delta(extracted, removals.into_iter().map(id));
    let counts = derived_counts::take().delta;
    let said = change::take_said();
    assert_eq!(counts.runs, 1);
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
            (counts.projection.voided_by_epoch, Left::Voided),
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
    }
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
    .or(C::HANDED)
    .or(C::HANDS_DOWN)
    .or(C::HANDS_DOWN_TRANSFORM)
    .or(C::CLIP);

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
        C::PLACEMENT | C::OWN_PROJECTION | C::CLIP | C::HIERARCHY | C::STICKY_BINDING | C::CONTENT,
        None,
        fates(Dropped, Dropped, Dropped, Dropped),
    );
    assert!(did.delta.clips.contains(&id(4)));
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
        PROJECTED_AGAIN | C::PLACEMENT,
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
                border_radius: Some(radius),
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(3, holder(4.0), painted(node(4, Some(3), &[])));
    let did = edit(&mut scene, [holder(9.0)], []);
    // Nothing of the box's own place or projection changed: the tables are
    // dropped for what it hands down alone.
    did.is(
        3,
        C::HANDED | C::HANDS_DOWN | C::CLIP | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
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
        C::HANDED
            | C::HANDS_DOWN
            | C::CLIP
            | C::STACKING
            | C::GROUP_CANDIDACY
            | C::GROUP_STYLE
            | C::CONTENT,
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
        C::HANDED | C::CLIP | C::CLIP_PRESENCE | C::STICKY_BINDING | C::CONTENT,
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
        C::HANDED | C::CLIP | C::GROUP_STYLE | C::CONTENT,
        Some(C::REBUILT),
        fates(Dropped, Kept, Patched, Dropped),
    );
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
            C::HANDED | C::CLIP | C::CLIP_PRESENCE | C::CONTENT,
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
            C::HANDED | C::CLIP | C::STICKY_BINDING | C::CONTENT,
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
            C::HANDED | C::CLIP | C::STACKING | C::CONTENT,
            Some(C::REBUILT),
            fates(Dropped, Dropped, Dropped, Dropped),
        );
        assert!(did.delta.order_changed);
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
            sticky_boxes: StickyBoxes {
                padding_box: whole,
                content_box: whole,
                scroll_extent: whole,
            },
        });
        record
    };
    let mut scene = page(3, scroller(true, 200.0), painted(node(4, Some(3), &[])));
    let regrouped = C::HANDED
        | C::HANDS_DOWN
        | C::CLIP
        | C::STACKING
        | C::GROUP_CANDIDACY
        | C::GROUP_STYLE
        | C::PROJECTED
        | C::CONTENT;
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
}
