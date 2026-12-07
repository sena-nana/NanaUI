//! What a scene needs to take a page in, beyond the page it then holds.
//!
//! A cold delta hands the scene every record of the page at once. The scene
//! keeps each record with its classification beside it, and whatever a pass
//! gathers on the way in only to drop is memory the frame needs on top of
//! the scene: a second list of the records, or of anything a record's size,
//! is a kilobyte a node the allocator keeps once it is freed.

use crate::{LIVE, PEAK, serial_lock};
use std::sync::atomic::Ordering;

use nana_ui_runtime::{Button, DocumentId, LayoutViewport, MeasureTextShaper, Stack, Text};
use nana_ui_scene::{RuntimeDocument, UiScene};

#[test]
fn a_cold_delta_needs_little_beyond_the_scene_it_leaves() {
    let _serial = serial_lock();
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let cx = runtime.context_mut();
    let column = cx.create_component(document, Stack::column(2.0)).unwrap();
    for index in 0..1_000 {
        let row = cx
            .create_detached_component(document, Stack::row(4.0))
            .unwrap();
        cx.append_child(column, row).unwrap();
        let label = cx
            .create_detached_component(document, Text::new(format!("row {index}")))
            .unwrap();
        cx.append_child(row, label).unwrap();
        let button = cx
            .create_detached_component(document, Button::new("Open"))
            .unwrap();
        cx.append_child(row, button).unwrap();
    }
    runtime
        .flush(LayoutViewport::new(400.0, 600.0), &mut MeasureTextShaper)
        .unwrap();
    let records = runtime.context().world().extract_document(document);
    let nodes = records.len() as isize;
    assert!(nodes > 3_000, "the page is {nodes} records");

    // The records are the caller's until the scene takes them, so they are
    // in `before`, and in `kept` once the scene holds them.
    let mut scene = UiScene::new();
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    scene.apply_delta(records, []);
    let kept = LIVE.load(Ordering::Relaxed);
    let most = PEAK.load(Ordering::Relaxed);

    // What the delta held at its fullest beyond what it left: 313 bytes a
    // record, the tables a cold build fills to derive the projection from.
    // A second list of the records on the way in is 984 more.
    //
    // The figure is a difference, so it rises when the scene keeps less as
    // well as when the delta holds more: read the peak in the message before
    // concluding that the delta grew.
    let working = (most - kept.max(before)) / nodes;
    assert!(
        working <= 400,
        "a cold delta of {nodes} records held {working} bytes a record more than the scene \
         it left ({} kept a record beyond the records themselves, {} at its fullest)",
        (kept - before) / nodes,
        (most - before) / nodes
    );
    drop(scene);
}
