use crate::{
    TIMELINE_ROW, TIMELINE_RULER, TimelineClip, TimelineClipSelectionChanged, TimelineClipTrimmed,
    TimelineClipsDeleteRequested, TimelineClipsMoved, TimelineEditor, TimelineHandleMoved,
    TimelineKey, TimelineKeyRef, TimelineKeysMoved, TimelineMode, TimelinePlayheadChanged,
    TimelineSelectionChanged, TimelineTrack, TimelineTrackToggled, TimelineViewChanged,
};
use nana_ui_runtime::view::widget;
use nana_ui_runtime::{AppContext, DocumentId, Entity};
use std::sync::Mutex;

#[test]
#[cfg(feature = "timeline")]
fn timeline_editor_scrubs_selects_drags_keys_and_handles_and_zooms() {
    use nana_ui_input::{
        InputModifiers, InputPayload, PointerInput, PointerPhase, WheelInput, WheelUnit,
    };

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    context
        .mount_view(root.stable_id(), move || {
            widget(
                TimelineEditor::new([
                    TimelineTrack::new("head", "Head", []).expanded(true),
                    TimelineTrack::new(
                        "x",
                        "Angle X",
                        [TimelineKey::new(0.0, 0.0), TimelineKey::new(1.0, 30.0)],
                    )
                    .depth(1),
                    TimelineTrack::new("blink", "Blink", [TimelineKey::new(0.5, 1.0)]),
                ])
                .fps(30.0)
                .header_width(100.0),
            )
            .on(|e: &TimelinePlayheadChanged| {
                HEARD
                    .lock()
                    .unwrap()
                    .push(format!("playhead {:.4} {}", e.time, e.committed))
            })
            .on(|e: &TimelineSelectionChanged| {
                HEARD.lock().unwrap().push(format!("select {:?}", e.keys))
            })
            .on(|e: &TimelineKeysMoved| {
                HEARD
                    .lock()
                    .unwrap()
                    .push(format!("move {:.4} {:.2} {}", e.dt, e.dv, e.committed))
            })
            .on(|e: &TimelineHandleMoved| {
                HEARD.lock().unwrap().push(format!(
                    "handle {} {:.3} {}",
                    e.out, e.handle[0], e.committed
                ))
            })
            .on(|e: &TimelineTrackToggled| {
                HEARD
                    .lock()
                    .unwrap()
                    .push(format!("toggle {} {}", e.track, e.expanded))
            })
            .on(|e: &TimelineViewChanged| {
                HEARD
                    .lock()
                    .unwrap()
                    .push(format!("view {:.1}", e.view.pixels_per_second))
            })
        })
        .unwrap();
    let editor = Entity::<TimelineEditor>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(500.0, 200.0))
        .unwrap();
    context.rebuild_hit_test(document);
    let take = || std::mem::take(&mut *HEARD.lock().unwrap());
    let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
    let mouse = |phase, (x, y): (f32, f32)| InputPayload::Pointer(PointerInput::mouse(phase, x, y));
    let mut drag = |context: &mut AppContext, from: (f32, f32), to: (f32, f32)| {
        input
            .route(context, mouse(PointerPhase::Down, from))
            .unwrap();
        input.route(context, mouse(PointerPhase::Move, to)).unwrap();
        input.route(context, mouse(PointerPhase::Up, to)).unwrap();
    };
    let x_of = |context: &AppContext, t: f64| context.read(editor, |e| e.time_to_x(t)).unwrap();

    // the ruler scrubs the playhead onto frames
    let at = x_of(&context, 0.5) + 1.0;
    let to = x_of(&context, 1.0) + 1.0;
    drag(&mut context, (at, 10.0), (to, 10.0));
    assert_eq!(
        take(),
        [
            "playhead 0.5000 false",
            "playhead 1.0000 false",
            "playhead 1.0000 true"
        ]
    );

    // a key: selected, dragged by whole frames, committed on release
    let row1 = TIMELINE_RULER + TIMELINE_ROW * 1.5;
    let key = (x_of(&context, 1.0), row1);
    drag(&mut context, key, (key.0 + 13.0, row1));
    let one = TimelineKeyRef { track: 1, key: 1 };
    // 13 px at 120 px/s is 0.108 s: 3 frames
    assert_eq!(
        take(),
        [
            format!("select {:?}", [one]),
            "move 0.1000 0.00 false".to_owned(),
            "move 0.1000 0.00 true".to_owned(),
        ]
    );

    // a box from 0.4 s to past 1 s takes the two keys there
    let (from, to) = (x_of(&context, 0.4), x_of(&context, 1.05));
    drag(&mut context, (from, TIMELINE_RULER + 2.0), (to, 199.0));
    assert_eq!(
        take(),
        [format!(
            "select {:?}",
            [one, TimelineKeyRef { track: 2, key: 0 }]
        )]
    );

    // the branch's disclosure folds it
    drag(
        &mut context,
        (8.0, TIMELINE_RULER + TIMELINE_ROW / 2.0),
        (8.0, TIMELINE_RULER + TIMELINE_ROW / 2.0),
    );
    assert_eq!(take(), ["toggle 0 false"]);
    assert_eq!(
        context.read(editor, |e| e.visible_tracks()).unwrap(),
        [0, 2]
    );

    // the curve view: a selected key's out handle drags, aligned
    context
        .update_component(editor, |e, _| {
            e.tracks[0].expanded = Some(true);
            e.mode = TimelineMode::Curves;
            e.view.value_min = -10.0;
            e.view.value_max = 40.0;
            e.selection = vec![one];
        })
        .unwrap();
    let (h, y) = context
        .read(editor, |e| {
            let k = e.tracks[1].keys[1];
            (
                e.time_to_x(k.time + k.out_handle[0]),
                e.value_to_y(k.value + k.out_handle[1], 200.0),
            )
        })
        .unwrap();
    drag(&mut context, (h, y), (h + 12.0, y));
    let heard = take();
    assert_eq!(heard.len(), 2, "{heard:?}");
    assert!(heard[0].starts_with("handle true 0.433 false"), "{heard:?}");
    assert!(heard[1].ends_with("true"), "{heard:?}");

    // the wheel zooms about the time under the pointer
    let before = context.read(editor, |e| e.x_to_time(300.0)).unwrap();
    input
        .route(
            &mut context,
            InputPayload::Wheel(WheelInput {
                pointer_id: nana_ui_input::PointerId(0),
                x: 300.0,
                y: 100.0,
                delta_x: 0.0,
                delta_y: -100.0,
                unit: WheelUnit::Pixels,
                modifiers: InputModifiers::default(),
            }),
        )
        .unwrap();
    let heard = take();
    assert_eq!(heard.len(), 1, "{heard:?}");
    let after = context.read(editor, |e| e.x_to_time(300.0)).unwrap();
    assert!((after - before).abs() < 1e-9);
    assert!(context.read(editor, |e| e.view.pixels_per_second).unwrap() > 120.0);
}

#[test]
#[cfg(feature = "timeline")]
fn timeline_editor_selects_moves_trims_and_deletes_clips() {
    use nana_ui_input::{
        InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey, PointerInput,
        PointerPhase,
    };

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    context
        .mount_view(root.stable_id(), move || {
            widget(
                TimelineEditor::new([
                    TimelineTrack::new("a", "A", []).clips([
                        TimelineClip::new("a1", 0.5, 1.0, "One"),
                        TimelineClip::new("a2", 2.0, 1.0, "Two"),
                    ]),
                    TimelineTrack::new("b", "B", []),
                ])
                .fps(30.0)
                .snap(false)
                .header_width(100.0),
            )
            .on(|e: &TimelineClipSelectionChanged| {
                HEARD.lock().unwrap().push(format!("select {:?}", e.clips))
            })
            .on(|e: &TimelineClipsMoved| {
                HEARD.lock().unwrap().push(format!(
                    "move {:?} {:.3} {:?} {}",
                    e.clips, e.dt, e.track, e.committed
                ))
            })
            .on(|e: &TimelineClipTrimmed| {
                HEARD.lock().unwrap().push(format!(
                    "trim {} {:.3} {:.3} {}",
                    e.clip, e.start, e.length, e.committed
                ))
            })
            .on(|e: &TimelineClipsDeleteRequested| {
                HEARD.lock().unwrap().push(format!("delete {:?}", e.clips))
            })
        })
        .unwrap();
    let editor = Entity::<TimelineEditor>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(600.0, 200.0))
        .unwrap();
    context.rebuild_hit_test(document);
    let take = || std::mem::take(&mut *HEARD.lock().unwrap());
    let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
    let pointer = |phase, (x, y): (f32, f32), shift: bool| {
        let mut p = PointerInput::mouse(phase, x, y);
        p.modifiers = InputModifiers {
            shift,
            ..InputModifiers::empty()
        };
        InputPayload::Pointer(p)
    };
    let mut drag = |context: &mut AppContext, from: (f32, f32), to: (f32, f32), shift: bool| {
        for (phase, at) in [
            (PointerPhase::Down, from),
            (PointerPhase::Move, to),
            (PointerPhase::Up, to),
        ] {
            input.route(context, pointer(phase, at, shift)).unwrap();
        }
    };
    // 120 px a second from x 100: a1 spans 160..280, a2 340..460
    let (row_a, row_b) = (
        TIMELINE_RULER + TIMELINE_ROW / 2.0,
        TIMELINE_RULER + TIMELINE_ROW * 1.5,
    );

    // a press on a2's body selects it; dragging 60 px left stops at a1's end
    drag(&mut context, (400.0, row_a), (300.0, row_a), false);
    assert_eq!(
        take(),
        [
            "select [\"a2\"]",
            "move [\"a2\"] -0.500 None false",
            "move [\"a2\"] -0.500 None true",
        ]
    );
    // the app has not applied it: the clip shows where it was
    assert_eq!(
        context
            .read(editor, |e| e.clip_rect(0, 1).unwrap().x)
            .unwrap(),
        340.0
    );

    // Shift adds a1; the pair drags together, a1 stopping at 0
    drag(&mut context, (220.0, row_a), (100.0, row_a), true);
    let heard = take();
    assert_eq!(heard[0], "select [\"a2\", \"a1\"]");
    assert_eq!(
        heard.last().unwrap(),
        "move [\"a2\", \"a1\"] -0.500 None true"
    );

    // a press on the empty key area clears the clips
    drag(&mut context, (560.0, row_a), (560.0, row_a), false);
    assert_eq!(take(), ["select []"]);

    // a2's end edge trims, snapping nowhere, the clip alone
    drag(&mut context, (458.0, row_a), (494.0, row_a), false);
    assert_eq!(
        take(),
        [
            "select [\"a2\"]",
            "trim a2 2.000 1.300 false",
            "trim a2 2.000 1.300 true",
        ]
    );

    // a single clip drags to the next row
    drag(&mut context, (400.0, row_a), (400.0, row_b), false);
    assert_eq!(
        take(),
        [
            "move [\"a2\"] 0.000 Some(1) false",
            "move [\"a2\"] 0.000 Some(1) true"
        ]
    );

    // hovering an edge shows its trim handle
    input
        .route(
            &mut context,
            pointer(PointerPhase::Move, (458.0, row_a), false),
        )
        .unwrap();
    assert_eq!(
        context.read(editor, |e| e.hover_edge).unwrap(),
        Some((0, 1, crate::TimelineClipEdge::End))
    );
    input
        .route(
            &mut context,
            pointer(PointerPhase::Move, (400.0, row_a), false),
        )
        .unwrap();
    assert_eq!(context.read(editor, |e| e.hover_edge).unwrap(), None);

    // Delete on the focused timeline asks to delete the selection
    let key = |name: &'static str| {
        InputPayload::Key(KeyInput {
            physical: PhysicalKey(name.into()),
            logical: LogicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers: InputModifiers::empty(),
        })
    };
    input.route(&mut context, key("Delete")).unwrap();
    input.route(&mut context, key("Backspace")).unwrap();
    assert_eq!(take(), ["delete [\"a2\"]", "delete [\"a2\"]"]);
}

#[test]
#[cfg(feature = "timeline")]
fn timeline_editor_clips_that_are_not_editable_only_select() {
    use nana_ui_input::{
        InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey, PointerInput,
        PointerPhase,
    };

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    context
        .mount_view(root.stable_id(), move || {
            widget(
                TimelineEditor::new([TimelineTrack::new("a", "A", [])
                    .clips([TimelineClip::new("a1", 0.5, 1.0, "One")])])
                .snap(false)
                .header_width(100.0)
                .clips_editable(false),
            )
            .on(|e: &TimelineClipSelectionChanged| {
                HEARD.lock().unwrap().push(format!("select {:?}", e.clips))
            })
            .on(|_: &TimelineClipsMoved| HEARD.lock().unwrap().push("move".into()))
            .on(|_: &TimelineClipTrimmed| HEARD.lock().unwrap().push("trim".into()))
            .on(|_: &TimelineClipsDeleteRequested| HEARD.lock().unwrap().push("delete".into()))
        })
        .unwrap();
    let editor = Entity::<TimelineEditor>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(600.0, 200.0))
        .unwrap();
    context.rebuild_hit_test(document);
    let take = || std::mem::take(&mut *HEARD.lock().unwrap());
    let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
    let row = TIMELINE_RULER + TIMELINE_ROW / 2.0;
    let pointer = |phase, x: f32| InputPayload::Pointer(PointerInput::mouse(phase, x, row));
    // a1 spans 160..280: its body and its end edge select it, nothing more
    for (from, to) in [(220.0, 120.0), (278.0, 320.0)] {
        for (phase, at) in [
            (PointerPhase::Down, from),
            (PointerPhase::Move, to),
            (PointerPhase::Up, to),
        ] {
            input.route(&mut context, pointer(phase, at)).unwrap();
        }
    }
    assert_eq!(take(), ["select [\"a1\"]"]);
    input
        .route(&mut context, pointer(PointerPhase::Move, 278.0))
        .unwrap();
    assert_eq!(context.read(editor, |e| e.hover_edge).unwrap(), None);
    input
        .route(
            &mut context,
            InputPayload::Key(KeyInput {
                physical: PhysicalKey("Delete".into()),
                logical: LogicalKey("Delete".into()),
                state: KeyState::Pressed,
                repeat: false,
                modifiers: InputModifiers::empty(),
            }),
        )
        .unwrap();
    assert!(take().is_empty());
}
