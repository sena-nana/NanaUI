//! A subtree that takes another parent carries nodes no frame lays out or
//! indexes again: hidden ones, and ones that hang from somewhere else than
//! the branch being rebuilt. What the Runtime holds for them has to follow
//! the tree as well, and the document has to end up what one built that way
//! at once is. So does the parent when a child only takes another place in it.
use std::collections::BTreeMap;
use std::sync::Arc;

use nana_ui::RuntimeDocument;
use nana_ui_core::{DisplaySpec, LayoutStyle, LengthSpec, OverflowSpec, PositionSpec};
use nana_ui_runtime::{
    DocumentId, LayoutViewport, MutationQueue, NodeKind, NodeStyle, ScrollOffset, StableNodeId,
};

#[derive(Clone)]
enum Edit {
    Style(u64, Arc<LayoutStyle>),
    Insert(u64, u64),
    Detach(u64),
    Scroll(u64, f32),
}
use Edit::{Detach, Insert, Scroll, Style};

fn style(node: u64, layout: LayoutStyle) -> Edit {
    Style(node, Arc::new(layout))
}

fn id(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn sized(width: f32, height: f32) -> LayoutStyle {
    LayoutStyle {
        width: Some(LengthSpec::Px(width)),
        height: Some(LengthSpec::Px(height)),
        ..LayoutStyle::default()
    }
}

fn placed(position: PositionSpec, top: f32, layout: LayoutStyle) -> LayoutStyle {
    LayoutStyle {
        position,
        offset_top: Some(LengthSpec::Px(top)),
        ..layout
    }
}

fn shown_as(display: DisplaySpec, layout: LayoutStyle) -> LayoutStyle {
    LayoutStyle {
        display: Some(display),
        ..layout
    }
}

fn clipping(layout: LayoutStyle) -> LayoutStyle {
    LayoutStyle {
        overflow_x: OverflowSpec::Hidden,
        overflow_y: OverflowSpec::Hidden,
        ..layout
    }
}

fn frame(runtime: &mut RuntimeDocument, edits: &[Edit]) {
    let mut queue = MutationQueue::new();
    for edit in edits {
        match edit {
            Style(node, layout) => queue.set_style(
                id(*node),
                NodeStyle {
                    layout: layout.clone(),
                    ..NodeStyle::default()
                },
            ),
            Insert(node, parent) => queue.insert(id(*parent), id(*node), None),
            Detach(node) => queue.detach(id(*node)),
            Scroll(node, y) => queue.set_scroll_offset(id(*node), ScrollOffset { x: 0.0, y: *y }),
        }
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    runtime
        .flush_with(|context, work| {
            if !work.layout_frontier_seeds.is_empty() {
                context.layout_document(document(), LayoutViewport::new(400.0, 300.0))?;
            }
            Ok(())
        })
        .unwrap();
}

/// A document of `nodes` detached elements, 2 and up, after `edits`.
fn started(nodes: u64, edits: &[Edit]) -> RuntimeDocument {
    let mut runtime = RuntimeDocument::new(document());
    let mut queue = MutationQueue::new();
    queue.create(id(1), document(), NodeKind::Document);
    for node in 2..=nodes {
        queue.create(
            id(node),
            document(),
            NodeKind::Element { tag: "div".into() },
        );
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    frame(&mut runtime, edits);
    runtime
}

/// Where every node of the document stands and what a pointer meets.
fn observed(runtime: &RuntimeDocument) -> (Vec<String>, Vec<Option<StableNodeId>>) {
    let world = runtime.context().world();
    let boxes = world
        .document_order(document())
        .into_iter()
        .filter(|node| world.layout_result(*node).is_some())
        .map(|node| format!("{node:?} {:?}", world.layout_box(node)))
        .collect();
    let hits = (0..15)
        .flat_map(|row| (0..20).map(move |column| (column, row)))
        .map(|(column, row)| {
            world.hit_test(
                document(),
                column as f32 * 20.0 + 1.0,
                row as f32 * 20.0 + 1.0,
            )
        })
        .collect::<Vec<_>>();
    assert!(
        hits.iter().any(|hit| *hit != Some(id(1)) && hit.is_some()),
        "a pointer meets some box"
    );
    (boxes, hits)
}

/// Runs `frames` one by one, then compares with the same tree, styles and
/// scroll offsets built in one frame.
fn ends_as_built_at_once(nodes: u64, frames: &[Vec<Edit>]) {
    let (runtime, fresh) = built_both_ways(nodes, frames);
    assert_eq!(observed(&runtime), observed(&fresh));
}

/// The document after `frames` one by one, and the same one built in one.
fn built_both_ways(nodes: u64, frames: &[Vec<Edit>]) -> (RuntimeDocument, RuntimeDocument) {
    let mut runtime = started(nodes, &frames[0]);
    for edits in &frames[1..] {
        frame(&mut runtime, edits);
    }
    let (mut styles, mut scrolls) = (BTreeMap::new(), BTreeMap::new());
    // In the order they last went in, which is the order of siblings.
    let mut parents: Vec<(u64, Edit)> = Vec::new();
    for edit in frames.iter().flatten() {
        match edit {
            Style(node, _) => {
                styles.insert(*node, edit.clone());
            }
            Insert(node, _) => {
                parents.retain(|(held, _)| held != node);
                parents.push((*node, edit.clone()));
            }
            Detach(node) => {
                parents.retain(|(held, _)| held != node);
            }
            Scroll(node, _) => {
                scrolls.insert(*node, edit.clone());
            }
        }
    }
    let at_once: Vec<Edit> = styles
        .into_values()
        .chain(parents.into_iter().map(|(_, edit)| edit))
        .collect();
    let mut fresh = started(nodes, &at_once);
    let scrolls: Vec<Edit> = scrolls.into_values().collect();
    if !scrolls.is_empty() {
        frame(&mut fresh, &scrolls);
    }
    (runtime, fresh)
}

/// A hidden box keeps the frame it was last measured from: an absolute box
/// above it. Moved so that the frame ends up under the hidden box, the walk
/// up the frames went round for ever.
#[test]
fn a_hidden_box_is_not_measured_from_a_box_now_under_it() {
    let line = |layout| {
        shown_as(
            DisplaySpec::Inline,
            placed(PositionSpec::Absolute, 7.0, layout),
        )
    };
    let start = vec![
        Insert(2, 1),
        style(
            4,
            clipping(LayoutStyle {
                position: PositionSpec::Relative,
                ..sized(60.0, 70.0)
            }),
        ),
        Insert(4, 2),
        style(8, clipping(shown_as(DisplaySpec::None, sized(40.0, 25.0)))),
        Insert(8, 3),
    ];
    let framed = vec![
        style(3, line(sized(100.0, 25.0))),
        Insert(3, 4),
        Insert(5, 8),
    ];
    let swapped = vec![Insert(8, 1), Insert(3, 5)];
    let first = vec![style(5, line(sized(100.0, 70.0)))];
    ends_as_built_at_once(
        8,
        &[
            start.clone(),
            first.clone(),
            framed.clone(),
            swapped.clone(),
        ],
    );
    // The same with the subtree out of the document in between.
    ends_as_built_at_once(8, &[start, first, framed, vec![Detach(8)], swapped]);
}

/// The index held a hidden child under the entry its parent had before the
/// parent moved: changing the child later looked for it there.
#[test]
fn a_hidden_child_leaves_the_index_with_its_moved_parent() {
    let hidden = || LayoutStyle {
        display: Some(DisplaySpec::None),
        ..LayoutStyle::default()
    };
    ends_as_built_at_once(
        9,
        &[
            vec![
                Insert(4, 1),
                Insert(5, 1),
                Insert(6, 4),
                Insert(7, 1),
                Insert(9, 1),
            ],
            vec![
                Insert(4, 5),
                style(6, hidden()),
                style(
                    9,
                    placed(PositionSpec::Absolute, 0.0, LayoutStyle::default()),
                ),
            ],
            vec![style(7, sized(40.0, 10.0)), Scroll(6, 21.0)],
        ],
    );
    ends_as_built_at_once(
        9,
        &[
            vec![
                style(6, sized(40.0, 25.0)),
                Insert(6, 1),
                Insert(7, 1),
                Insert(8, 1),
                Insert(9, 8),
            ],
            vec![Insert(8, 7), style(9, hidden()), Scroll(9, 10.0)],
            vec![Scroll(9, 13.0)],
        ],
    );
}

/// The same for a child that hangs from its clip parent, out of the branch
/// the moved parent is built in.
#[test]
fn an_escaped_child_leaves_the_branch_of_its_moved_parent() {
    ends_as_built_at_once(
        7,
        &[
            vec![
                style(3, shown_as(DisplaySpec::Inline, LayoutStyle::default())),
                style(6, sized(40.0, 25.0)),
                Insert(3, 1),
                Insert(4, 3),
                Insert(5, 4),
                Insert(7, 3),
                Insert(6, 1),
            ],
            vec![
                Insert(4, 7),
                style(
                    5,
                    placed(PositionSpec::Absolute, 0.0, LayoutStyle::default()),
                ),
                style(7, clipping(LayoutStyle::default())),
            ],
        ],
    );
}

/// Moved under a parent the index does not hold, a box went on taking the
/// pointer where it had stood.
#[test]
fn a_box_moved_under_a_hidden_one_takes_no_pointer() {
    let above = || placed(PositionSpec::Absolute, 0.0, sized(60.0, 40.0));
    // Hidden before the move, or by the frame that moves the box.
    let hidden = || style(3, shown_as(DisplaySpec::None, LayoutStyle::default()));
    for hidden_first in [false, true] {
        let mut start = vec![
            style(2, sized(20.0, 20.0)),
            style(4, above()),
            Insert(2, 1),
            Insert(3, 1),
            Insert(4, 1),
            Insert(5, 4),
        ];
        let mut moved = vec![Insert(4, 3)];
        if hidden_first {
            start.push(hidden());
        } else {
            moved.push(hidden());
        }
        ends_as_built_at_once(5, &[start, moved]);
    }
}

/// A box put over its siblings while another one scrolls: the parent, whose
/// entry orders its children, is published with the scroll and has to be
/// indexed again all the same.
#[test]
fn a_box_brought_to_the_front_beside_a_scroll_takes_the_pointer() {
    ends_as_built_at_once(
        9,
        &[
            vec![
                style(9, sized(100.0, 25.0)),
                Insert(3, 1),
                Insert(7, 1),
                Insert(9, 1),
            ],
            vec![
                style(7, placed(PositionSpec::Absolute, 0.0, sized(40.0, 40.0))),
                Scroll(3, 15.0),
                Insert(7, 1),
            ],
        ],
    );
}

/// A box that starts to clip in the frame that changes what is in it cuts
/// the pointer there too.
#[test]
fn a_box_that_starts_to_clip_with_its_child_changed_cuts_the_pointer() {
    let (runtime, fresh) = built_both_ways(
        5,
        &[
            vec![
                style(5, placed(PositionSpec::Absolute, 0.0, sized(40.0, 40.0))),
                style(2, sized(20.0, 90.0)),
                Insert(4, 1),
                Insert(5, 4),
                Insert(2, 1),
            ],
            vec![
                style(5, sized(40.0, 70.0)),
                style(
                    4,
                    clipping(shown_as(DisplaySpec::Inline, sized(40.0, 40.0))),
                ),
            ],
        ],
    );
    // Not the boxes: a block turned inline keeps the width it had, which a
    // document built at once does not give it.
    assert_eq!(observed(&runtime).1, observed(&fresh).1);
}
