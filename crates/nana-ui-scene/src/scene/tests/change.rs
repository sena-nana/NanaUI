//! Edits that change one thing a fact group of [`super::super::change`]
//! reads and nothing else it reads, where no other test does. A debug build
//! holds every decision of the delta against the change set and the tables
//! it keeps against a fresh build, so each of these is checked by applying
//! it: a fact group that left the input out would disagree with the delta.

use nana_ui_core::{LayoutStyle, OverflowSpec, PositionSpec, ScrollEdgeFade, TransformStyle};

use super::*;

fn styled(mut record: ExtractedNode, style: LayoutStyle) -> ExtractedNode {
    record.source_style.layout = Arc::new(style);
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
    // The tables are held, so the delta that follows keeps or drops them.
    let _ = scene.derived_projection();
    scene
}

#[test]
fn a_fixed_box_given_another_parent_hangs_from_the_same_clip_chain() {
    let fixed = |parent| {
        styled(
            node(4, Some(parent), &[]),
            LayoutStyle {
                position: PositionSpec::Fixed,
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(2, node(3, Some(1), &[]), fixed(2));
    scene.apply_delta(
        [node(2, Some(1), &[]), node(3, Some(1), &[4]), fixed(3)],
        [],
    );
    assert_eq!(scene.nodes[&id(4)].parent, Some(id(3)));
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
        let mut computed = (*record.style).clone();
        Arc::make_mut(&mut computed.inherited).font_size = font_size;
        record.style = Arc::new(computed);
        record
    };
    let mut scene = page(3, sticky(16.0), node(4, Some(3), &[]));
    let delta = scene.apply_delta([sticky(20.0)], []);
    assert_eq!(delta.updated_nodes, 1);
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
    let mut scene = page(3, holder(400.0, 0.0), node(4, Some(3), &[]));
    scene.apply_delta([holder(800.0, 0.0)], []);
    let _ = scene.derived_projection();
    scene.apply_delta([holder(800.0, 12.0)], []);
    assert_eq!(scene.nodes[&id(3)].layout.x, 12.0);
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
    let mut scene = page(3, scroller(None), node(4, Some(3), &[]));
    scene.apply_delta([scroller(Some(ScrollEdgeFade::new(8.0, 8.0)))], []);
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
    let mut scene = page(2, node(3, Some(1), &[]), leaf(OverflowSpec::Visible));
    let delta = scene.apply_delta([leaf(OverflowSpec::Hidden)], []);
    assert_eq!(delta.updated_nodes, 1);
}

#[test]
fn a_translucent_box_that_holds_nothing_and_is_given_another_radius_is_in_the_tables_again() {
    let leaf = |radius: f32| {
        styled(
            node(4, Some(2), &[]),
            LayoutStyle {
                opacity: Some(0.5),
                border_radius: Some(radius),
                ..LayoutStyle::default()
            },
        )
    };
    let mut scene = page(2, node(3, Some(1), &[]), leaf(4.0));
    let delta = scene.apply_delta([leaf(9.0)], []);
    assert_eq!(delta.updated_nodes, 1);
}
