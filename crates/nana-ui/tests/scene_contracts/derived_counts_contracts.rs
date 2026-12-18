//! RuntimeDocument + derived cache fate tests moved from `nana-ui-scene::derived_counts`.

use std::sync::Arc;
use std::time::Duration;

use nana_ui::RuntimeDocument;
use nana_ui::scene::SceneRect;
use nana_ui_core::{LengthSpec, OverflowSpec, PaintTransform};
use nana_ui_scene::__derived_counts::{
    CullingWrites, DerivedCounts, LazyProjection, PassCounts, take,
};

use nana_ui_runtime::{
    AnimatableProperty, AnimationId, AnimationSpec, Button, ComputedStyle, DocumentId, Easing,
    LayoutViewport, MotionTo, MotionValue, MutationQueue, ScrollOffset, Select, SelectOption,
    StableNodeId, Stack, Text, TextContent, TextMetrics, TextShapeConstraints, TextShaper,
};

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
    /// The first row: in the window, and above every edited box, so no
    /// edit moves it.
    faded: StableNodeId,
}

/// How the scene is read after every frame.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Read {
    /// Not at all: the benchmark as it is usually run.
    No,
    /// Culled to the window and asked for extended colour: the
    /// benchmark's `VISIBLE=1`, and the answer a painter also asks for.
    Culled,
    /// That, and where the first row draws, which reads the projection
    /// tables as every draw of a painter does.
    Drawn,
}

#[derive(Clone, Copy)]
struct Run {
    controls: bool,
    scrolled: bool,
    /// `width`, `height`, `transform`, `scale`; `scroll`, which scrolls a
    /// scrolled page ten further a frame; or `none`.
    edit: &'static str,
    read: Read,
    /// An opacity animation of the first row, started with the first
    /// tallied frame and this many milliseconds long; a frame is 16.
    fade: Option<u64>,
    /// The edit and the read are of every frame, or of every second one,
    /// the frames between only advancing the animation: a host that
    /// flushes without painting.
    every: usize,
    /// How many frames are tallied.
    frames: usize,
}

impl Run {
    const fn new(edit: &'static str, read: Read) -> Self {
        Self {
            controls: false,
            scrolled: false,
            edit,
            read,
            fade: None,
            every: 1,
            frames: EDITS,
        }
    }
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
            .create_detached_component(document, Stack::column(0.0).width(LengthSpec::Px(1280.0)))
            .unwrap();
        cx.append_child(root, list).unwrap();
        scroller = Some(root.stable_id());
        root = list;
    }
    let target_row = if controls { 1 } else { ROWS / 2 };
    let mut target = None;
    let mut faded = None;
    for r in 0..ROWS {
        let row = cx
            .create_detached_component(document, Stack::row(4.0))
            .unwrap();
        cx.append_child(root, row).unwrap();
        if r == 0 {
            faded = Some(row.stable_id());
        }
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
                    select.menu.opened = true;
                    select.menu.highlighted = Some(0);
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
        faded: faded.unwrap(),
    }
}

/// `nana_edits` of the benchmark: the first frame, the scroll of a
/// scrolled page (a hundredth of the benchmark's 12345.5, which leaves
/// the edited box below the window as it does there), then [`EDITS`]
/// frames each writing the edited box's width (32 or 24) or least height
/// (24 or 16), or turning or scaling the rows' column as the benchmark
/// does. The tally is of those frames alone.
///
/// Beyond the benchmark: frames that scroll, frames during which a row
/// fades, and frames that are flushed but not read.
fn edits(run: Run) -> DerivedCounts {
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let page = page(&mut runtime, document, run.controls, run.scrolled);
    let viewport = LayoutViewport::new(1280.0, 800.0);
    let read = |runtime: &RuntimeDocument| {
        if run.read == Read::No {
            return;
        }
        let scene = runtime.scene();
        let window = SceneRect {
            x: 0.0,
            y: 0.0,
            width: 1280.0,
            height: 800.0,
        };
        scene.visible_operations(window).unwrap();
        let _ = scene.has_extended_color();
        if run.read == Read::Drawn {
            scene.draw_node_bounds(page.faded).unwrap();
        }
    };
    runtime.flush(viewport, &mut FixedShaper).unwrap();
    let mut scroll = 123.455;
    if let Some(scroller) = page.scroller {
        let mut queue = MutationQueue::new();
        queue.set_scroll_offset(scroller, ScrollOffset { x: 0.0, y: scroll });
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime.flush(viewport, &mut FixedShaper).unwrap();
    }
    read(&runtime);
    take();
    for frame in 0..run.frames {
        let on = (frame / run.every).is_multiple_of(2);
        let cx = runtime.context_mut();
        let mut queue = MutationQueue::new();
        if let (0, Some(millis)) = (frame, run.fade) {
            queue.start_animation(
                AnimationSpec::new(
                    AnimationId::new(1).unwrap(),
                    page.faded,
                    Duration::ZERO,
                    Duration::from_millis(millis),
                    Duration::from_millis(16),
                    Easing::Linear,
                )
                .with_property(AnimatableProperty::Opacity)
                .with_range(
                    MotionValue::Scalar(1.0),
                    MotionTo::Value(MotionValue::Scalar(0.5)),
                ),
            );
        }
        let edited = match run.edit {
            "transform" | "scale" => page.rows,
            _ => page.target,
        };
        let mut style = cx.world().node_style(edited).unwrap().clone();
        let layout = Arc::make_mut(&mut style.layout);
        let step = if on { 0.01_f32 } else { 0.0 };
        match run.edit {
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
            "scroll" => {
                scroll += 10.0;
                queue.set_scroll_offset(page.scroller.unwrap(), ScrollOffset { x: 0.0, y: scroll });
            }
            "none" => {}
            other => panic!("unknown edit {other}"),
        }
        let idle = frame % run.every != 0;
        if !matches!(run.edit, "scroll" | "none") && !idle {
            queue.set_style(edited, style);
        }
        cx.commit_mutations(queue).unwrap();
        if run.fade.is_some() {
            cx.advance_animations(Duration::from_millis(16 * frame as u64));
        }
        runtime.flush(viewport, &mut FixedShaper).unwrap();
        if !idle {
            read(&runtime);
        }
    }
    take()
}

/// A pass's tally as rows, in the order the fields are declared: runs,
/// then the projection tables (absent, kept, dropped, kept past an
/// epoch, built inside), the frame plan (absent, kept,
/// dropped), the culling index (absent, kept, patched, rebuilt, dropped),
/// the extended-colour answer (absent, kept, dropped) and the culling
/// index's writes inside the pass (built, refresh_bounds,
/// translate_subtree, refresh_subtree, update).
type Rows = (u64, [u64; 5], [u64; 3], [u64; 5], [u64; 3], [u64; 5]);

fn writes(w: CullingWrites) -> [u64; 5] {
    [
        w.built,
        w.refresh_bounds,
        w.translate_subtree,
        w.refresh_subtree,
        w.update,
    ]
}

fn rows(counts: PassCounts) -> Rows {
    let PassCounts {
        runs,
        projection: p,
        frame_plan: f,
        culling: v,
        extended_color: e,
        culling_writes: w,
    } = counts;
    (
        runs,
        [p.absent, p.kept, p.dropped, p.kept_past_row, p.built_inside],
        [f.absent, f.kept, f.dropped],
        [v.absent, v.kept, v.patched, v.rebuilt, v.dropped],
        [e.absent, e.kept, e.dropped],
        writes(w),
    )
}

/// A tally: the deltas, the presentations, the culling index's writes
/// outside both, and the projection tables reads built from nothing.
type Tally = (Rows, Rows, [u64; 5], [u64; 1]);

fn tally_of(counts: DerivedCounts) -> Tally {
    (
        rows(counts.delta),
        rows(counts.presentation),
        writes(counts.lazy_writes),
        [counts.lazy_projection.from_nothing],
    )
}

fn check(table: &[(&str, Run, Tally)]) {
    let mut wrong = String::new();
    for &(name, run, expected) in table {
        let found = tally_of(edits(run));
        if found != expected {
            wrong.push_str(&format!("FOUND {name} => {found:?}\n"));
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The pages `perf/micro/stack-depth` times with `edits`: `height`,
    /// `width`, `transform`, `scale`, `SCROLLED=1 height`, and `CONTROLS=1
    /// MIXED=1 OPEN_SELECT=1 height`.
    #[test]
    #[rustfmt::skip]
    fn the_benchmarks_edit_pages() {
        check(&[
            ("height No", Run::new("height", Read::No), (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("width No", Run::new("width", Read::No), (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("transform No", Run::new("transform", Read::No), (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("scale No", Run::new("scale", Read::No), (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("scrolled No", Run { scrolled: true, ..Run::new("height", Read::No) }, (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("open_select No", Run { controls: true, ..Run::new("height", Read::No) }, (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("height Culled", Run::new("height", Read::Culled), (
                (8, [7, 0, 1, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("width Culled", Run::new("width", Read::Culled), (
                (8, [7, 0, 1, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("transform Culled", Run::new("transform", Read::Culled), (
                (8, [7, 0, 1, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 8, 8]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("scale Culled", Run::new("scale", Read::Culled), (
                (8, [7, 0, 1, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 8, 8]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("scrolled Culled", Run { scrolled: true, ..Run::new("height", Read::Culled) }, (
                (8, [7, 0, 1, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("open_select Culled", Run { controls: true, ..Run::new("height", Read::Culled) }, (
                (8, [0, 0, 8, 0, 8], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 1016, 0, 16]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("height Drawn", Run::new("height", Read::Drawn), (
                (8, [0, 0, 8, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("width Drawn", Run::new("width", Read::Drawn), (
                (8, [0, 0, 8, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("transform Drawn", Run::new("transform", Read::Drawn), (
                (8, [0, 0, 8, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 8, 8]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("scale Drawn", Run::new("scale", Read::Drawn), (
                (8, [0, 0, 8, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 8, 8]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("scrolled Drawn", Run { scrolled: true, ..Run::new("height", Read::Drawn) }, (
                (8, [0, 0, 8, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("open_select Drawn", Run { controls: true, ..Run::new("height", Read::Drawn) }, (
                (8, [0, 0, 8, 0, 8], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 1016, 0, 16]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
        ]);
    }

/// Frames that only scroll the scrolled page.
    #[test]
    #[rustfmt::skip]
    fn a_scrolled_column_scrolled_further() {
        check(&[
            ("scroll No", Run { scrolled: true, ..Run::new("scroll", Read::No) }, (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("scroll Culled", Run { scrolled: true, ..Run::new("scroll", Read::Culled) }, (
                (8, [7, 0, 1, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 8, 0, 8]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("scroll Drawn", Run { scrolled: true, ..Run::new("scroll", Read::Drawn) }, (
                (8, [0, 0, 8, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 8, 0, 8]),
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
        ]);
    }

/// Frames during which the first row fades, which is what gives a
    /// presentation the artifacts to take: a long fade under the benchmark's
    /// height edit, alone, and above an open select; and a three-frame fade
    /// that forms its group and dissolves it within the tallied frames, read
    /// every frame or every second one.
    #[test]
    #[rustfmt::skip]
    fn a_row_fading_while_the_page_is_edited() {
        check(&[
            ("edit in fade No", Run { fade: Some(10_000), ..Run::new("height", Read::No) }, (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (8, [0, 0, 8, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("fade alone No", Run { fade: Some(10_000), ..Run::new("none", Read::No) }, (
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("edit through fade No", Run { fade: Some(48), frames: 16, ..Run::new("height", Read::No) }, (
                (16, [9, 0, 7, 0, 0], [16, 0, 0], [16, 0, 0, 0, 0], [16, 0, 0], [0, 0, 0, 0, 0]),
                (12, [0, 7, 5, 0, 0], [12, 0, 0], [12, 0, 0, 0, 0], [12, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [12],
            )),
            ("edit through fade, read every second No", Run { fade: Some(48), frames: 16, every: 2, ..Run::new("height", Read::No) }, (
                (8, [5, 0, 3, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (12, [0, 7, 5, 0, 0], [12, 0, 0], [12, 0, 0, 0, 0], [12, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("edit above open select in fade No", Run { controls: true, fade: Some(10_000), ..Run::new("height", Read::No) }, (
                (8, [8, 0, 0, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                (8, [0, 0, 8, 0, 0], [8, 0, 0], [8, 0, 0, 0, 0], [8, 0, 0], [0, 0, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("edit in fade Culled", Run { fade: Some(10_000), ..Run::new("height", Read::Culled) }, (
                (8, [6, 0, 2, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (8, [0, 0, 8, 0, 1], [0, 7, 1], [0, 0, 7, 1, 0], [8, 0, 0], [1, 7, 0, 0, 0]),
                [0, 0, 0, 0, 0], [8],
            )),
            ("fade alone Culled", Run { fade: Some(10_000), ..Run::new("none", Read::Culled) }, (
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                (8, [6, 0, 2, 0, 1], [0, 7, 1], [0, 6, 1, 1, 0], [0, 8, 0], [1, 1, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("edit through fade Culled", Run { fade: Some(48), frames: 16, ..Run::new("height", Read::Culled) }, (
                (16, [6, 0, 10, 0, 0], [0, 16, 0], [0, 0, 16, 0, 0], [0, 0, 16], [0, 0, 0, 0, 32]),
                (12, [0, 7, 5, 0, 2], [0, 10, 2], [0, 0, 10, 2, 0], [12, 0, 0], [2, 10, 0, 0, 0]),
                [0, 0, 0, 0, 0], [12],
            )),
            ("edit through fade, read every second Culled", Run { fade: Some(48), frames: 16, every: 2, ..Run::new("height", Read::Culled) }, (
                (8, [3, 0, 5, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (12, [0, 7, 5, 0, 2], [0, 10, 2], [0, 3, 7, 2, 0], [6, 6, 0], [2, 7, 0, 0, 0]),
                [0, 0, 0, 0, 0], [7],
            )),
            ("edit above open select in fade Culled", Run { controls: true, fade: Some(10_000), ..Run::new("height", Read::Culled) }, (
                (8, [0, 0, 8, 0, 8], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 1016, 0, 16]),
                (8, [0, 0, 8, 0, 8], [0, 7, 1], [0, 0, 7, 1, 0], [8, 0, 0], [1, 7, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
            ("edit in fade Drawn", Run { fade: Some(10_000), ..Run::new("height", Read::Drawn) }, (
                (8, [0, 0, 8, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (8, [0, 0, 8, 0, 1], [0, 7, 1], [0, 0, 7, 1, 0], [8, 0, 0], [1, 7, 0, 0, 0]),
                [0, 0, 0, 0, 0], [15],
            )),
            ("fade alone Drawn", Run { fade: Some(10_000), ..Run::new("none", Read::Drawn) }, (
                (0, [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0], [0, 0, 0, 0, 0]),
                (8, [0, 0, 8, 0, 1], [0, 7, 1], [0, 6, 1, 1, 0], [0, 8, 0], [1, 1, 0, 0, 0]),
                [0, 0, 0, 0, 0], [7],
            )),
            ("edit through fade Drawn", Run { fade: Some(48), frames: 16, ..Run::new("height", Read::Drawn) }, (
                (16, [0, 0, 16, 0, 0], [0, 16, 0], [0, 0, 16, 0, 0], [0, 0, 16], [0, 0, 0, 0, 32]),
                (12, [0, 7, 5, 0, 2], [0, 10, 2], [0, 0, 10, 2, 0], [12, 0, 0], [2, 10, 0, 0, 0]),
                [0, 0, 0, 0, 0], [19],
            )),
            ("edit through fade, read every second Drawn", Run { fade: Some(48), frames: 16, every: 2, ..Run::new("height", Read::Drawn) }, (
                (8, [2, 0, 6, 0, 0], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 0, 0, 16]),
                (12, [0, 7, 5, 0, 2], [0, 10, 2], [0, 3, 7, 2, 0], [6, 6, 0], [2, 7, 0, 0, 0]),
                [0, 0, 0, 0, 0], [9],
            )),
            ("edit above open select in fade Drawn", Run { controls: true, fade: Some(10_000), ..Run::new("height", Read::Drawn) }, (
                (8, [0, 0, 8, 0, 8], [0, 8, 0], [0, 0, 8, 0, 0], [0, 0, 8], [0, 0, 1016, 0, 16]),
                (8, [0, 0, 8, 0, 8], [0, 7, 1], [0, 0, 7, 1, 0], [8, 0, 0], [1, 7, 0, 0, 0]),
                [0, 0, 0, 0, 0], [0],
            )),
        ]);
    }

/// A reveal of glyphs that reaches its end says the presentation
/// restarted (so a painter draws the finished frame) from a presentation
/// that never takes the artifacts. That is no reason in the row of the
/// projection tables, so the tables the scene holds stay the ones a
/// read finds, whether or not the host reads on that frame, and the
/// next delta is handed them whole.
#[test]
fn a_reveal_that_ends_leaves_the_projection_tables_whole() {
    use nana_text::NativeTextEngine;
    use nana_text::font::{FaceDescriptor, FallbackPolicy, FontSystem, GenericFamily, font_blob};
    use nana_ui_core::{GlyphIntro, RevealSchedule, RichText};
    use nana_ui_runtime::NanaTextEngineShaper;
    use nana_ui_widgets::RichTextView;

    for read_the_end in [true, false] {
        let mut policy = FallbackPolicy::empty();
        policy.set_generic(GenericFamily::SansSerif, ["Noto Sans SC"]);
        let mut fonts = FontSystem::with_policy(policy);
        fonts
            .register_bytes(
                font_blob(nana_ui_core::fonts::UI_FONT_REGULAR),
                &FaceDescriptor::default(),
            )
            .unwrap();
        let engine = Arc::new(std::sync::Mutex::new(NativeTextEngine::new(fonts)));
        let mut shaper = NanaTextEngineShaper::new(engine);
        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let cx = runtime.context_mut();
        let root = cx
            .create_component(document, Stack::column(0.0).width(LengthSpec::Px(400.0)))
            .unwrap();
        let view = cx
            .create_detached_component(
                document,
                RichTextView::new(RichText::new("你好呀")).font_size(20.0),
            )
            .unwrap();
        cx.append_child(root, view).unwrap();
        let viewport = LayoutViewport::new(400.0, 300.0);
        let read = |runtime: &RuntimeDocument| {
            let scene = runtime.scene();
            let window = SceneRect {
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 300.0,
            };
            scene.visible_operations(window).unwrap();
            let _ = scene.has_extended_color();
            scene.draw_node_bounds(view.stable_id()).unwrap();
        };
        for _ in 0..4 {
            runtime.flush(viewport, &mut shaper).unwrap();
        }
        let reveal =
            RevealSchedule::uniform(Duration::from_secs(2), 3, 0.1).intro(GlyphIntro::fade(0.1));
        RichTextView::set_presentation(runtime.context_mut(), view, Vec::new(), Some(reveal))
            .unwrap();
        runtime.sync_presentation_clock(Duration::from_secs(2));
        runtime.flush(viewport, &mut shaper).unwrap();
        read(&runtime);
        take();

        // The frame the reveal ends on: no delta, no tallied presentation.
        runtime.sync_presentation_clock(Duration::from_millis(2350));
        runtime.flush(viewport, &mut shaper).unwrap();
        if read_the_end {
            read(&runtime);
        }
        let ended = take();
        assert_eq!((ended.delta.runs, ended.presentation.runs), (0, 0));
        assert_eq!(ended.lazy_projection, LazyProjection { from_nothing: 0 });

        let mut style = runtime
            .context()
            .world()
            .node_style(root.stable_id())
            .unwrap()
            .clone();
        Arc::make_mut(&mut style.layout).width = Some(LengthSpec::Px(390.0));
        let mut queue = MutationQueue::new();
        queue.set_style(root.stable_id(), style);
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime.flush(viewport, &mut shaper).unwrap();
        let edited = take().delta.projection;
        assert_eq!(edited.dropped, 1);
        assert_eq!(edited.kept_past_row, 0);
    }
}
