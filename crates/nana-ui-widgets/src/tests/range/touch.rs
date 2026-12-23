use crate::RangeField;
use nana_ui_input::{InputPayload, PointerId, PointerInput, PointerPhase, PointerType};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, HeadlessInput, LayoutBox, MutationQueue, RangeChanged,
    ScrollAxes, ScrollOffset, ScrollView, StableNodeId, Text,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn doc() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn offset(cx: &AppContext, id: StableNodeId) -> ScrollOffset {
    cx.world().scroll_offset(id).unwrap()
}

fn layout(cx: &mut AppContext, boxes: &[(StableNodeId, [f32; 4])]) {
    let mut q = MutationQueue::new();
    for (id, [x, y, width, height]) in boxes {
        q.write_layout(
            *id,
            LayoutBox {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
            },
        );
    }
    cx.commit_mutations(q).unwrap();
    cx.take_system_work();
    cx.rebuild_hit_test(doc());
}

struct Touch {
    input: HeadlessInput,
}

impl Touch {
    fn new(cx: &mut AppContext) -> Self {
        Self {
            input: HeadlessInput::bind(cx, doc()),
        }
    }

    fn send(&mut self, cx: &mut AppContext, ms: u64, phase: PointerPhase, x: f32, y: f32) {
        self.input.set_now(Duration::from_millis(ms));
        self.input
            .route(
                cx,
                InputPayload::Pointer(PointerInput {
                    pointer_id: PointerId(7),
                    pointer_type: PointerType::Touch,
                    ..PointerInput::mouse(phase, x, y)
                }),
            )
            .unwrap();
    }

    /// A finger that lands at `from`, then moves by `step` every 10 ms for
    /// `steps` samples and lifts where it stopped, 10 ms after the last.
    fn swipe(
        &mut self,
        cx: &mut AppContext,
        start: u64,
        from: (f32, f32),
        step: (f32, f32),
        steps: u32,
    ) -> u64 {
        self.send(cx, start, PointerPhase::Down, from.0, from.1);
        let mut at = (from.0, from.1);
        let mut ms = start;
        for _ in 0..steps {
            ms += 10;
            at = (at.0 + step.0, at.1 + step.1);
            self.send(cx, ms, PointerPhase::Move, at.0, at.1);
        }
        ms += 10;
        at = (at.0 + step.0, at.1 + step.1);
        self.send(cx, ms, PointerPhase::Move, at.0, at.1);
        self.send(cx, ms, PointerPhase::Up, at.0, at.1);
        ms
    }
}

fn range_list() -> (
    AppContext,
    StableNodeId,
    Entity<RangeField>,
    Arc<Mutex<u32>>,
) {
    let mut cx = crate::tests::context();
    let scroll = cx
        .create_component(
            doc(),
            ScrollView::new(ScrollAxes::Vertical)
                .scrollbars(nana_ui_core::ScrollbarVisibility::Hidden),
        )
        .unwrap();
    let filler = cx.create_component(doc(), Text::new("tail")).unwrap();
    let range = cx
        .create_component(doc(), RangeField::new(0.5, 0.0, 1.0, 0.0))
        .unwrap();
    cx.append_child(scroll, filler).unwrap();
    cx.append_child(scroll, range).unwrap();
    let changes = Arc::new(Mutex::new(0));
    let count = changes.clone();
    cx.on(range, move |_range, _event: &RangeChanged, _cx| {
        *count.lock().unwrap() += 1;
    })
    .unwrap();
    layout(
        &mut cx,
        &[
            (scroll.stable_id(), [0.0, 0.0, 300.0, 100.0]),
            (filler.stable_id(), [0.0, 0.0, 300.0, 1000.0]),
            (range.stable_id(), [0.0, 10.0, 300.0, 32.0]),
        ],
    );
    (cx, scroll.stable_id(), range, changes)
}

#[test]
fn a_sideways_drag_moves_the_range_and_not_the_list() {
    let (mut cx, scroll, range, changes) = range_list();
    let track = RangeField::geometry(cx.world(), range.stable_id())
        .expect("range geometry expected")
        .track;
    let start = track.x + track.width * 0.5;
    let mut touch = Touch::new(&mut cx);
    touch.send(&mut cx, 0, PointerPhase::Down, start, 26.0);
    touch.send(&mut cx, 10, PointerPhase::Move, start + 20.0, 28.0);
    touch.send(&mut cx, 20, PointerPhase::Move, start + 60.0, 22.0);
    assert_eq!(
        cx.world().pointer_capture(doc(), 1),
        Some(range.stable_id())
    );
    touch.send(&mut cx, 30, PointerPhase::Up, start + 60.0, 22.0);
    assert_eq!(offset(&cx, scroll), ScrollOffset::default());
    assert!(cx.read(range, |range| range.value).unwrap() > 0.6);
    assert_eq!(*changes.lock().unwrap(), 1);
}

#[test]
fn an_upward_drag_on_the_range_scrolls_the_list_and_restores_the_range() {
    let (mut cx, scroll, range, changes) = range_list();
    let track = RangeField::geometry(cx.world(), range.stable_id())
        .expect("range geometry expected")
        .track;
    // Pressing off-centre jumps the value, as a press on a track does.
    let start = track.x + track.width * 0.8;
    let mut touch = Touch::new(&mut cx);
    touch.send(&mut cx, 0, PointerPhase::Down, start, 26.0);
    assert!(cx.read(range, |range| range.value).unwrap() > 0.7);
    touch.send(&mut cx, 10, PointerPhase::Move, start + 2.0, 14.0);
    touch.send(&mut cx, 20, PointerPhase::Move, start + 5.0, -6.0);
    assert_eq!(cx.world().pointer_capture(doc(), 1), Some(scroll));
    assert_eq!(cx.read(range, |range| range.value).unwrap(), 0.5);
    assert_eq!(offset(&cx, scroll).y, 20.0);
    touch.send(&mut cx, 300, PointerPhase::Up, start + 5.0, -6.0);
    assert_eq!(*changes.lock().unwrap(), 0);
    assert_eq!(cx.read(range, |range| range.value).unwrap(), 0.5);
}
