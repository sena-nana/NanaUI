//! What each delta did to the four artifacts a scene derives from its
//! records, tallied for tests: the projection tables, the frame plan, the
//! culling index and the extended-colour answer.
//!
//! Compiled for the crate's own tests only. A delta is tallied where it
//! leaves [`UiScene::apply_delta_with_moves`], before the audits read the
//! scene; the five ways a culling index is written tally themselves.

use std::cell::Cell;
use std::sync::Arc;

use super::derived::{SceneDerived, SceneDerivedKey};
use super::{FramePlan, UiScene};

/// What deltas did to an artifact that is either there or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fate {
    /// The delta began without it.
    pub(crate) absent: u64,
    /// It left the delta the one that entered it.
    pub(crate) kept: u64,
    /// The delta began with it and ended without it, or with another.
    pub(crate) dropped: u64,
}

/// What deltas did to the projection tables, which are also void whenever
/// their key is not the scene's epochs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectionFate {
    /// The delta began with no tables.
    pub(crate) absent: u64,
    /// The delta began with tables an earlier epoch bump had already voided.
    pub(crate) void_at_entry: u64,
    /// Current tables entered and the same ones, still current, left.
    pub(crate) kept: u64,
    /// Current tables entered and the delta set them aside.
    pub(crate) dropped: u64,
    /// Current tables entered and the same ones left, held but no longer
    /// current: nothing set them aside, an epoch moved under them.
    pub(crate) voided_by_epoch: u64,
    /// Tables were built inside the delta, whatever it began with.
    pub(crate) built_inside: u64,
}

/// What deltas did to the culling index, which a delta can also patch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CullingFate {
    pub(crate) absent: u64,
    /// It left the delta untouched.
    pub(crate) kept: u64,
    /// It left the delta written by at least one of [`CullingWrites`].
    pub(crate) patched: u64,
    pub(crate) dropped: u64,
}

/// Calls of each way a culling index is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CullingWrites {
    /// `VisibilityIndex::new`.
    pub(crate) built: u64,
    /// `refresh_bounds`: every bound derived again from the plan it holds.
    pub(crate) refresh_bounds: u64,
    /// `translate_subtree`.
    pub(crate) translate_subtree: u64,
    /// `refresh_subtree`.
    pub(crate) refresh_subtree: u64,
    /// `update` of at least one node.
    pub(crate) update: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DerivedCounts {
    pub(crate) deltas: u64,
    pub(crate) projection: ProjectionFate,
    pub(crate) frame_plan: Fate,
    pub(crate) culling: CullingFate,
    pub(crate) extended_color: Fate,
    pub(crate) culling_writes: CullingWrites,
}

thread_local! {
    static COUNTS: Cell<DerivedCounts> = const { Cell::new(DerivedCounts {
        deltas: 0,
        projection: ProjectionFate { absent: 0, void_at_entry: 0, kept: 0, dropped: 0, voided_by_epoch: 0, built_inside: 0 },
        frame_plan: Fate { absent: 0, kept: 0, dropped: 0 },
        culling: CullingFate { absent: 0, kept: 0, patched: 0, dropped: 0 },
        extended_color: Fate { absent: 0, kept: 0, dropped: 0 },
        culling_writes: CullingWrites { built: 0, refresh_bounds: 0, translate_subtree: 0, refresh_subtree: 0, update: 0 },
    }) };
}

fn tally(change: impl FnOnce(&mut DerivedCounts)) {
    COUNTS.with(|counts| {
        let mut held = counts.get();
        change(&mut held);
        counts.set(held);
    });
}

/// What this thread's deltas tallied since the last call.
pub(crate) fn take() -> DerivedCounts {
    COUNTS.with(Cell::take)
}

/// One write of a culling index.
pub(super) fn culling_write(write: impl FnOnce(&mut CullingWrites)) {
    tally(|counts| write(&mut counts.culling_writes));
}

/// What a delta began with.
pub(super) struct Entered {
    projection: Option<(Arc<super::derived::SceneProjectionTables>, bool)>,
    frame_plan: Option<Arc<FramePlan>>,
    culling: bool,
    extended_color: bool,
    writes: CullingWrites,
}

impl Entered {
    pub(super) fn of(carried: &SceneDerived, key: SceneDerivedKey) -> Self {
        Self {
            projection: carried
                .projection
                .as_ref()
                .map(|tables| (Arc::clone(tables), tables.key == key)),
            frame_plan: carried.frame_plan.clone(),
            culling: carried.visibility.is_some(),
            extended_color: carried.extended_color.is_some(),
            writes: COUNTS.with(Cell::get).culling_writes,
        }
    }

    /// Tallies the delta against what `scene` holds as it leaves it.
    pub(super) fn left(self, scene: &UiScene) {
        let key = scene.epochs.derived_key();
        let guard = scene.derived.lock().expect("scene derived");
        let left = guard.as_deref();
        let projection = left.and_then(|derived| derived.projection.as_ref());
        let frame_plan = left.and_then(|derived| derived.frame_plan.as_ref());
        let culling = left.is_some_and(|derived| derived.visibility.is_some());
        let extended_color = left.is_some_and(|derived| derived.extended_color.is_some());
        tally(|counts| {
            counts.deltas += 1;
            let same = |entered: &Arc<_>| projection.is_some_and(|left| Arc::ptr_eq(left, entered));
            match &self.projection {
                None => counts.projection.absent += 1,
                Some((_, false)) => counts.projection.void_at_entry += 1,
                Some((entered, true)) if !same(entered) => counts.projection.dropped += 1,
                Some((entered, true)) if entered.key == key => counts.projection.kept += 1,
                Some(_) => counts.projection.voided_by_epoch += 1,
            }
            if projection.is_some_and(|left| {
                self.projection
                    .as_ref()
                    .is_none_or(|(entered, _)| !Arc::ptr_eq(left, entered))
            }) {
                counts.projection.built_inside += 1;
            }
            match &self.frame_plan {
                None => counts.frame_plan.absent += 1,
                Some(entered) if frame_plan.is_some_and(|left| Arc::ptr_eq(left, entered)) => {
                    counts.frame_plan.kept += 1;
                }
                Some(_) => counts.frame_plan.dropped += 1,
            }
            match (self.culling, culling) {
                (false, _) => counts.culling.absent += 1,
                (true, false) => counts.culling.dropped += 1,
                (true, true) if counts.culling_writes == self.writes => counts.culling.kept += 1,
                (true, true) => counts.culling.patched += 1,
            }
            match (self.extended_color, extended_color) {
                (false, _) => counts.extended_color.absent += 1,
                (true, true) => counts.extended_color.kept += 1,
                (true, false) => counts.extended_color.dropped += 1,
            }
        });
    }
}

/// The baseline of stage 1-0: what one edit a frame does to the derived
/// artifacts on the pages `perf/micro/stack-depth` times with `edits`, at a
/// part of the rows it is usually given.
#[cfg(test)]
mod tests {
    use nana_ui_core::{LengthSpec, OverflowSpec, PaintTransform};
    use nana_ui_runtime::{
        Button, ComputedStyle, DocumentId, LayoutViewport, MutationQueue, ScrollOffset, Select,
        SelectOption, StableNodeId, Stack, Text, TextContent, TextMetrics, TextShapeConstraints,
        TextShaper,
    };

    use super::*;
    use crate::{RuntimeDocument, SceneRect};

    /// The benchmark's `edits 2000 <edit>` has 2000 rows of 10; the edited
    /// box of a bare page is in the middle row, below the window, here too.
    const ROWS: usize = 120;
    const CELLS: usize = 10;
    const EDITS: usize = 8;

    struct FixedShaper;

    impl TextShaper for FixedShaper {
        fn shape(
            &mut self,
            _id: StableNodeId,
            text: &TextContent,
            _style: &ComputedStyle,
            _constraints: TextShapeConstraints,
        ) -> TextMetrics {
            TextMetrics {
                width: text.value.len() as f32 * 8.0,
                height: 18.0,
                ascent: None,
            }
        }
    }

    struct Page {
        /// The box `width` and `height` edit.
        target: StableNodeId,
        /// The column the rows stand in, which `transform` and `scale` turn.
        rows: StableNodeId,
        scroller: Option<StableNodeId>,
    }

    /// `nana_page` of the benchmark: rows of cells under one column. Bare, a
    /// cell is a padded column holding a 24 by 16 row, and the edited one is
    /// in the middle. `scrolled` (its `SCROLLED=1`) stands the rows in a
    /// column inside a scroller a window tall. `controls` (its `CONTROLS=1
    /// MIXED=1 OPEN_SELECT=1`) has a cell hold a label and a button, every
    /// odd cell's button a select, the one in the fourth row's second cell
    /// open, and the edited box a label of the second row.
    fn page(
        runtime: &mut RuntimeDocument,
        document: DocumentId,
        controls: bool,
        scrolled: bool,
    ) -> Page {
        let cx = runtime.context_mut();
        let mut column = Stack::column(0.0).width(LengthSpec::Px(1280.0));
        if scrolled {
            column = column.with_layout(|layout| {
                layout.height = Some(LengthSpec::Px(800.0));
                layout.overflow_y = OverflowSpec::Auto;
            });
        }
        let mut root = cx.create_component(document, column).unwrap();
        let mut scroller = None;
        if scrolled {
            let list = cx
                .create_detached_component(
                    document,
                    Stack::column(0.0).width(LengthSpec::Px(1280.0)),
                )
                .unwrap();
            cx.append_child(root, list).unwrap();
            scroller = Some(root.stable_id());
            root = list;
        }
        let target_row = if controls { 1 } else { ROWS / 2 };
        let mut target = None;
        for r in 0..ROWS {
            let row = cx
                .create_detached_component(document, Stack::row(4.0))
                .unwrap();
            cx.append_child(root, row).unwrap();
            for c in 0..CELLS {
                let is_target = (r, c) == (target_row, CELLS / 2);
                if !controls {
                    let cell = cx
                        .create_detached_component(
                            document,
                            Stack::column(0.0).with_layout(|layout| {
                                layout.padding = Some(LengthSpec::Px(0.25));
                            }),
                        )
                        .unwrap();
                    cx.append_child(row, cell).unwrap();
                    let leaf = cx
                        .create_detached_component(
                            document,
                            Stack::row(0.0)
                                .width(LengthSpec::Px(24.0))
                                .min_height(LengthSpec::Px(16.0)),
                        )
                        .unwrap();
                    cx.append_child(cell, leaf).unwrap();
                    if is_target {
                        target = Some(leaf.stable_id());
                    }
                    continue;
                }
                let cell = cx
                    .create_detached_component(document, Stack::column(2.0))
                    .unwrap();
                cx.append_child(row, cell).unwrap();
                let label = cx
                    .create_detached_component(document, Text::new("Label"))
                    .unwrap();
                cx.append_child(cell, label).unwrap();
                if is_target {
                    target = Some(label.stable_id());
                }
                if c % 2 == 1 {
                    let mut select = Select::new(Some("a"));
                    select.options = vec![
                        SelectOption::new("a", "Alpha"),
                        SelectOption::new("b", "Beta"),
                    ];
                    if (r, c) == (3, 1) {
                        select.opened = true;
                        select.highlighted = Some(0);
                    }
                    let select = cx.create_detached_component(document, select).unwrap();
                    cx.append_child(cell, select).unwrap();
                } else {
                    let button = cx
                        .create_detached_component(document, Button::new("Go"))
                        .unwrap();
                    cx.append_child(cell, button).unwrap();
                }
            }
        }
        Page {
            target: target.unwrap(),
            rows: root.stable_id(),
            scroller,
        }
    }

    /// `nana_edits` of the benchmark: the first frame, the scroll of a
    /// scrolled page (a hundredth of the benchmark's 12345.5, which leaves the
    /// edited box below the window as it does there), then [`EDITS`] frames
    /// each writing the edited box's width (32 or 24) or least height (24 or
    /// 16), or turning or scaling the rows' column as the benchmark does.
    /// `culled` reads the scene after every frame as a painter does: the
    /// benchmark's `VISIBLE=1`, and the extended-colour answer a painter also
    /// asks for. Without it nothing derives anything. The tally is of the
    /// edits' deltas alone.
    fn edits(controls: bool, scrolled: bool, edit: &str, culled: bool) -> DerivedCounts {
        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let page = page(&mut runtime, document, controls, scrolled);
        let viewport = LayoutViewport::new(1280.0, 800.0);
        let read = |runtime: &RuntimeDocument| {
            if culled {
                let scene = runtime.scene();
                let window = SceneRect {
                    x: 0.0,
                    y: 0.0,
                    width: 1280.0,
                    height: 800.0,
                };
                scene.visible_operations(window).unwrap();
                let _ = scene.has_extended_color();
            }
        };
        runtime.flush(viewport, &mut FixedShaper).unwrap();
        if let Some(scroller) = page.scroller {
            let mut queue = MutationQueue::new();
            queue.set_scroll_offset(scroller, ScrollOffset { x: 0.0, y: 123.455 });
            runtime.context_mut().commit_mutations(queue).unwrap();
            runtime.flush(viewport, &mut FixedShaper).unwrap();
        }
        read(&runtime);
        take();
        for run in 0..EDITS {
            let on = run % 2 == 0;
            let cx = runtime.context_mut();
            let edited = match edit {
                "transform" | "scale" => page.rows,
                _ => page.target,
            };
            let mut style = cx.world().node_style(edited).unwrap().clone();
            let layout = Arc::make_mut(&mut style.layout);
            let step = if on { 0.01_f32 } else { 0.0 };
            match edit {
                "width" => layout.width = Some(LengthSpec::Px(if on { 32.0 } else { 24.0 })),
                "height" => layout.min_height = Some(LengthSpec::Px(if on { 24.0 } else { 16.0 })),
                "transform" => {
                    let (sin, cos) = (0.01 + step).sin_cos();
                    layout.transforms.transform = Some(PaintTransform {
                        a: cos,
                        b: sin,
                        c: -sin,
                        d: cos,
                        e: 0.0,
                        f: 0.0,
                    });
                }
                "scale" => {
                    layout.transforms.transform = Some(PaintTransform {
                        a: 1.01 + step,
                        b: 0.0,
                        c: 0.0,
                        d: 1.01 + step,
                        e: 0.0,
                        f: 0.0,
                    });
                }
                other => panic!("unknown edit {other}"),
            }
            let mut queue = MutationQueue::new();
            queue.set_style(edited, style);
            cx.commit_mutations(queue).unwrap();
            runtime.flush(viewport, &mut FixedShaper).unwrap();
            read(&runtime);
        }
        take()
    }

    /// A tally as rows, in the order the fields are declared: deltas, then
    /// the projection tables (absent, void at entry, kept, dropped, voided by
    /// epoch, built inside), the frame plan (absent, kept, dropped), the
    /// culling index (absent, kept, patched, dropped), the extended-colour
    /// answer (absent, kept, dropped) and the culling index's writes (built,
    /// refresh_bounds, translate_subtree, refresh_subtree, update).
    type Rows = (u64, [u64; 6], [u64; 3], [u64; 4], [u64; 3], [u64; 5]);

    fn rows(counts: DerivedCounts) -> Rows {
        let DerivedCounts {
            deltas,
            projection: p,
            frame_plan: f,
            culling: v,
            extended_color: e,
            culling_writes: w,
        } = counts;
        (
            deltas,
            [
                p.absent,
                p.void_at_entry,
                p.kept,
                p.dropped,
                p.voided_by_epoch,
                p.built_inside,
            ],
            [f.absent, f.kept, f.dropped],
            [v.absent, v.kept, v.patched, v.dropped],
            [e.absent, e.kept, e.dropped],
            [
                w.built,
                w.refresh_bounds,
                w.translate_subtree,
                w.refresh_subtree,
                w.update,
            ],
        )
    }

    /// A page nothing reads derives nothing, so every delta begins without
    /// any of the four.
    const UNREAD: Rows = (
        8,
        [8, 0, 0, 0, 0, 0],
        [8, 0, 0],
        [8, 0, 0, 0],
        [8, 0, 0],
        [0, 0, 0, 0, 0],
    );

    /// What every read page below shares: the frame plan outlives each edit,
    /// the culling index is patched by each and never dropped or built again,
    /// and each sets the extended-colour answer aside.
    fn read(projection: [u64; 6], writes: [u64; 5]) -> Rows {
        (8, projection, [0, 8, 0], [0, 0, 8, 0], [0, 0, 8], writes)
    }

    /// The first edit sets aside the tables the first read built, and no
    /// later read of these pages builds them again.
    const DROPPED_ONCE: [u64; 6] = [7, 0, 0, 1, 0, 0];

    #[test]
    fn a_box_given_another_height_or_width_updates_the_culling_index_twice() {
        for edit in ["height", "width"] {
            assert_eq!(rows(edits(false, false, edit, false)), UNREAD, "{edit}");
            assert_eq!(
                rows(edits(false, false, edit, true)),
                read(DROPPED_ONCE, [0, 0, 0, 0, 16]),
                "{edit}"
            );
        }
    }

    #[test]
    fn a_column_turned_or_scaled_refreshes_its_subtree_in_the_culling_index() {
        for edit in ["transform", "scale"] {
            assert_eq!(rows(edits(false, false, edit, false)), UNREAD, "{edit}");
            assert_eq!(
                rows(edits(false, false, edit, true)),
                read(DROPPED_ONCE, [0, 0, 0, 8, 8]),
                "{edit}"
            );
        }
    }

    #[test]
    fn a_box_edited_under_a_scrolled_column_counts_as_one_under_a_still_one() {
        assert_eq!(rows(edits(false, true, "height", false)), UNREAD);
        assert_eq!(
            rows(edits(false, true, "height", true)),
            read(DROPPED_ONCE, [0, 0, 0, 0, 16])
        );
    }

    /// With an open select the delta itself builds tables to place the hung
    /// surface, so every edit both sets tables aside and leaves new ones;
    /// what the edit pushes down comes as moves, and each moved root is
    /// translated on its own: 127 a frame at this size, a count that grows
    /// with the rows below the edited one.
    #[test]
    fn a_label_edited_above_an_open_select_translates_the_rows_below_it() {
        assert_eq!(rows(edits(true, false, "height", false)), UNREAD);
        assert_eq!(
            rows(edits(true, false, "height", true)),
            read([0, 0, 0, 8, 0, 8], [0, 0, 1016, 0, 16])
        );
    }
}
