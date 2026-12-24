//! Rows filled again against rows filled at once, over random edits.
//!
//! The records are any a scene may be given: boxes measured from another
//! block, surfaces hung from elsewhere, some from nodes that went, sticky
//! and fixed boxes, menus. After each delta a debug build fills what was
//! named stale and compares it with tables made from nothing
//! ([`UiScene::audit_retained_projection`]); what is left to this test is to
//! ask for the tables now and then, so that they are filled in place, and to
//! say that they were.
use nana_ui_core::{LayoutStyle, OverflowSpec, OverlayMount, PositionSpec, TransformStyle};
use nana_ui_scene_ir::{
    ExtractedMove, VisualParent, WidgetFloatingOverlay, WidgetFloatingOverlayKind,
    WidgetModalFrame, WidgetPaintOutput,
};
use std::collections::{BTreeMap, BTreeSet};

use super::*;

/// The card a dialog's box cuts what it holds to.
const CARD: LayoutBox = LayoutBox {
    x: 4.0,
    y: 4.0,
    width: 30.0,
    height: 30.0,
};

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    fn one_in(&mut self, sides: u64) -> bool {
        self.roll(sides) == 0
    }

    fn pick(&mut self, from: &[u64]) -> Option<u64> {
        (!from.is_empty()).then(|| from[self.roll(from.len() as u64) as usize])
    }
}

/// The records by node, every one under or measured from an older one, so
/// that no chain of them comes back on itself.
struct Page {
    records: BTreeMap<u64, ExtractedNode>,
    /// Whether a surface may hang from a box that does not hold it, which
    /// the runtime never sends. Boxes are then opaque: the opacity baked
    /// into what hangs from elsewhere is built again only with the record.
    hangs_across: bool,
    next: u64,
}

impl Page {
    fn origin(&self, of: u64) -> [f32; 2] {
        let record = &self.records[&of];
        let above = match record.layout_frame {
            LayoutFrame::Page => None,
            LayoutFrame::Parent => record.parent.map(StableNodeId::get),
            LayoutFrame::Block(block) => Some(block.get()),
        }
        .map_or([0.0, 0.0], |above| self.origin(above));
        [
            above[0] + record.local_layout.x,
            above[1] + record.local_layout.y,
        ]
    }

    /// The record of `of` as the runtime sends it: where it stands now.
    fn record(&self, of: u64) -> ExtractedNode {
        let mut record = self.records[&of].clone();
        let [x, y] = self.origin(of);
        record.layout = LayoutBox {
            x,
            y,
            ..record.local_layout
        };
        record
    }

    fn older(&self, than: u64) -> Vec<u64> {
        self.records.range(..than).map(|(&id, _)| id).collect()
    }

    fn hold(&mut self, parent: u64, child: u64, held: bool) {
        let children = Arc::make_mut(&mut self.records.get_mut(&parent).unwrap().children);
        children.retain(|&held| held != id(child));
        if held {
            children.push(id(child));
        }
    }

    /// Whether `of` is held by `above`, however deep.
    fn under(&self, of: u64, above: StableNodeId) -> bool {
        let mut at = self.records[&of].parent;
        while let Some(parent) = at {
            if parent == above {
                return true;
            }
            at = self.records[&parent.get()].parent;
        }
        false
    }

    /// Hangs what a move took out of the box it hung from on the page.
    fn settle(&mut self, written: &mut BTreeSet<u64>) {
        if self.hangs_across {
            return;
        }
        let ids: Vec<u64> = self.records.keys().copied().collect();
        for of in ids {
            let record = &self.records[&of];
            let [own, surface] = [record.visual_parent, record.overlay_visual_parent].map(|vp| {
                let target = vp.and_then(slots::visual_parent_to_node);
                target.is_none_or(|target| self.under(of, target.node_id()))
            });
            let record = self.records.get_mut(&of).unwrap();
            if !own {
                record.visual_parent = None;
            }
            if !surface {
                record.overlay_visual_parent = None;
            }
            if !own || !surface {
                written.insert(of);
            }
        }
    }

    fn add(&mut self, dice: &mut Dice, written: &mut BTreeSet<u64>) {
        let new = self.next;
        self.next += 1;
        let parent = dice.pick(&self.older(new));
        let mut record = node(new, parent, &[]);
        record.local_layout = LayoutBox {
            x: dice.roll(40) as f32,
            y: dice.roll(40) as f32,
            width: 60.0,
            height: 50.0,
        };
        record.layout_frame = parent.map_or(LayoutFrame::Page, |_| LayoutFrame::Parent);
        style_mut(&mut record).background = Some([0.8, 0.2, 0.3, 1.0]);
        self.records.insert(new, record);
        written.insert(new);
        if let Some(parent) = parent {
            self.hold(parent, new, true);
            written.insert(parent);
        }
        self.restyle(new, dice);
    }

    /// Takes `of` and all it holds, and gives what was measured from any of
    /// them the page to stand on. What hangs from them is left hanging.
    fn remove(&mut self, of: u64, written: &mut BTreeSet<u64>) -> Vec<StableNodeId> {
        if let Some(parent) = self.records[&of].parent {
            self.hold(parent.get(), of, false);
            written.insert(parent.get());
        }
        let mut gone = vec![of];
        let mut at = 0;
        while at < gone.len() {
            let record = self.records.remove(&gone[at]).unwrap();
            gone.extend(record.children.iter().map(|child| child.get()));
            at += 1;
        }
        for (&of, record) in &mut self.records {
            if let LayoutFrame::Block(block) = record.layout_frame
                && gone.contains(&block.get())
            {
                record.layout_frame = LayoutFrame::Page;
                written.insert(of);
            }
        }
        gone.into_iter().map(id).collect()
    }

    fn restyle(&mut self, of: u64, dice: &mut Dice) {
        let older = self.older(of);
        let kind = dice.roll(11);
        let target = dice.pick(&older).map(id);
        let across = self.hangs_across;
        let hung = target.map(|target| match dice.roll(4) {
            0 => VisualParent::Overlay(target),
            1 => VisualParent::Modal(target),
            2 => VisualParent::TopLayer,
            _ => VisualParent::Node(target),
        });
        let on = dice.one_in(2);
        let deep = dice.one_in(3);
        let record = self.records.get_mut(&of).unwrap();
        let mut style = |edit: &mut dyn FnMut(&mut LayoutStyle)| {
            edit(Arc::make_mut(&mut record.source_style.layout));
        };
        match kind {
            0 => style(&mut |style| {
                style.overflow_y = if on {
                    OverflowSpec::Scroll
                } else {
                    OverflowSpec::Visible
                };
            }),
            1 => style(&mut |style| style.opacity = (on && !across).then_some(0.5)),
            2 => style(&mut |style| {
                style.transforms = if on {
                    TransformStyle {
                        css_perspective: deep.then_some(300.0),
                        transform: Some(nana_ui_core::PaintTransform::scaling(0.5, 2.0)),
                        ..Default::default()
                    }
                } else {
                    TransformStyle::default()
                }
                .into();
            }),
            3 => {
                let position = [
                    PositionSpec::Sticky,
                    PositionSpec::Fixed,
                    PositionSpec::Relative,
                    PositionSpec::Absolute,
                ][dice.roll(4) as usize];
                style(&mut |style| {
                    style.position = position;
                    style.offset_top = Some(nana_ui_core::LengthSpec::Px(4.0));
                });
            }
            4 => {
                record.layout_frame = match (target, record.parent) {
                    (Some(block), _) if on => LayoutFrame::Block(block),
                    (_, Some(_)) => LayoutFrame::Parent,
                    _ => LayoutFrame::Page,
                }
            }
            5 => record.visual_parent = hung.filter(|_| on),
            6 => record.overlay_visual_parent = hung.filter(|_| on),
            7 if deep => {
                record.widget_paint = on.then(|| {
                    Arc::new(WidgetPaintOutput {
                        modal_frame: Some(WidgetModalFrame {
                            surface: CARD,
                            body: CARD,
                            body_root: None,
                        }),
                        ..WidgetPaintOutput::with_node_text()
                    })
                });
            }
            7 => {
                record.widget_paint = on.then(|| {
                    Arc::new(WidgetPaintOutput {
                        floating_overlay: Some(WidgetFloatingOverlay {
                            kind: WidgetFloatingOverlayKind::TriggeredSurface,
                            // The runtime sends the parent it resolved along
                            // with another mount: the mount alone never changes.
                            overlay_mount: OverlayMount::TopLayer,
                            trigger_content: None,
                        }),
                        ..WidgetPaintOutput::with_node_text()
                    })
                });
            }
            8 => {
                record.scroll_offset = nana_ui_scene_ir::ScrollOffset {
                    x: 0.0,
                    y: dice.roll(3) as f32 * 7.0,
                }
            }
            9 => record.local_layout.height = 30.0 + dice.roll(3) as f32 * 10.0,
            _ => {
                style_mut(record).background = Some([0.1, 0.2, dice.roll(5) as f32 / 5.0, 1.0]);
            }
        }
    }
}

#[test]
fn rows_filled_again_are_the_rows_filled_at_once() {
    let (mut refilled, mut told_of) = (0, 0);
    for seed in 1..=60_u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut page = Page {
            records: BTreeMap::new(),
            hangs_across: seed % 2 == 0,
            next: 1,
        };
        let mut scene = UiScene::new();
        // A reader of what changed, and what it knew before it asked.
        let (mut cursor, mut changed) = (None, Vec::new());
        let mut known: HashMap<PrimitiveHandle, DrawStamp> = HashMap::new();
        for _ in 0..60 {
            let mut written = BTreeSet::new();
            let mut gone = Vec::new();
            let mut moved = Vec::new();
            for _ in 0..=dice.roll(3) {
                let ids: Vec<u64> = page.records.keys().copied().collect();
                let of = dice.pick(&ids);
                match (dice.roll(8), of) {
                    (0 | 1, _) | (_, None) => page.add(&mut dice, &mut written),
                    (2, Some(of)) if ids.len() > 6 => gone.extend(page.remove(of, &mut written)),
                    // Another parent, older than it.
                    (3, Some(of)) => {
                        let to = dice.pick(&page.older(of));
                        let from = page.records[&of].parent.map(StableNodeId::get);
                        if let (Some(to), Some(from)) = (to, from) {
                            page.hold(from, of, false);
                            page.hold(to, of, true);
                            page.records.get_mut(&of).unwrap().parent = Some(id(to));
                            written.extend([of, to, from]);
                        }
                    }
                    (4 | 5, Some(of)) => {
                        let step = 1.0 + dice.roll(9) as f32;
                        page.records.get_mut(&of).unwrap().local_layout.y += step;
                        moved.push(of);
                    }
                    (_, Some(of)) => {
                        page.restyle(of, &mut dice);
                        written.insert(of);
                    }
                }
            }
            written.retain(|of| page.records.contains_key(of));
            page.settle(&mut written);
            moved.sort_unstable();
            moved.dedup();
            moved.retain(|of| page.records.contains_key(of) && !written.contains(of));
            let moved: Vec<ExtractedMove> = moved
                .into_iter()
                .map(|of| {
                    let record = page.record(of);
                    ExtractedMove {
                        id: record.id,
                        layout: record.layout,
                        local_layout: record.local_layout,
                        layout_frame: record.layout_frame,
                        extracted_layout: record.extracted_layout,
                    }
                })
                .collect();
            let written: Vec<ExtractedNode> = written.iter().map(|&of| page.record(of)).collect();
            scene.apply_delta_with_moves(written, moved, gone);
            // Left alone, the stale rows of several deltas come together.
            if dice.one_in(2) {
                let held = scene.retired_projection().is_some();
                let tables = scene.derived_projection();
                refilled += usize::from(held);
                assert_eq!(tables.node_index.len(), page.records.len());
                scene.audit_retained_projection();
                let told = scene.draws_changed(&mut cursor, &mut changed);
                let mut stamps = scene.draw_stamps();
                let now: HashMap<_, _> = scene
                    .placed_primitives()
                    .filter_map(|(handle, _)| Some((handle, stamps.get(handle)?)))
                    .collect();
                if told {
                    told_of += 1;
                    for (handle, stamp) in &now {
                        assert!(
                            known.get(handle) == Some(stamp) || changed.contains(handle),
                            "{handle:?} draws otherwise, and the scene does not say so"
                        );
                    }
                }
                known = now;
            }
        }
    }
    assert!(told_of > 300, "a reader was told {told_of} times");
    assert!(
        refilled > 300,
        "the tables were filled again {refilled} times"
    );
}
