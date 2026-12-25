//! What a scene needs to take a page in, beyond the page it then holds.
//!
//! A cold delta hands the scene every record of the page at once. The scene
//! keeps each record with its classification beside it, and whatever a pass
//! gathers on the way in only to drop is memory the frame needs on top of
//! the scene: a second list of the records, or of anything a record's size,
//! is a kilobyte a node the allocator keeps once it is freed.

use crate::{LIVE, PEAK, serial_lock};
use std::sync::atomic::Ordering;

use nana_ui::RuntimeDocument;
use nana_ui_runtime::{Button, DocumentId, LayoutViewport, MeasureTextShaper, Stack, Text};
use nana_ui_scene::UiScene;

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

    // `records` is owned by the caller in `before` and dropped by `apply_delta`
    // once `scene` has extracted what it needs into `SceneNodeMeta` and
    // retained primitives. Dropping `scene` afterward reveals the `base` live
    // heap, separating the retained `scene` size (`kept - base`), the dropped
    // input `records` size (`before - base`), and the temporary working tables
    // held alongside both during `apply_delta` (`most - before - scene_bytes`).
    let mut scene = UiScene::new();
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    scene.apply_delta(records, []);
    let kept = LIVE.load(Ordering::Relaxed);
    let most = PEAK.load(Ordering::Relaxed);
    drop(scene);
    let base = LIVE.load(Ordering::Relaxed);

    let scene_bytes = kept - base;
    let working = (most - before - scene_bytes) / nodes;
    assert!(
        working <= 400,
        "a cold delta of {nodes} records held {working} bytes a record of working memory \
         beyond inputs ({} B/node) and retained scene ({} B/node), {} at its fullest",
        (before - base) / nodes,
        scene_bytes / nodes,
        (most - before) / nodes,
    );
}
