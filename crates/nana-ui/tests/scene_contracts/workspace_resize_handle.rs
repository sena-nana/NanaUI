//! A workspace's resize handles as the scene takes them from a `UiWorld`.

use nana_ui_runtime::view::widget;
use std::sync::Arc;

use nana_ui::RuntimeDocument;
use nana_ui_core::{OverflowSpec, SemanticColorRole};
use nana_ui_runtime::{
    ComputedStyle, DocumentId, LayoutViewport, MutationQueue, NodeKind, StableNodeId, Text,
    TextContent, TextMetrics, TextShapeConstraints, TextShaper,
};
use nana_ui_shell::view::DesktopShellElExt as _;
use nana_ui_shell::{DesktopShell, SidebarFrame, Workspace};

struct NoText;

impl TextShaper for NoText {
    fn shape(
        &mut self,
        _id: StableNodeId,
        _text: &TextContent,
        _style: &ComputedStyle,
        _constraints: TextShapeConstraints,
    ) -> TextMetrics {
        TextMetrics::default()
    }
}

#[test]
fn a_resize_handle_paints_across_the_edge_of_a_region_that_clips() {
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    runtime
        .context_mut()
        .mount_view_root(document, || {
            widget(DesktopShell::new())
                .navigation(widget(SidebarFrame::new()))
                .primary(widget(Text::new("stage")))
                .inspector(widget(Text::new("inspector")))
        })
        .unwrap();
    let flush = |runtime: &mut RuntimeDocument| {
        runtime
            .flush(LayoutViewport::new(1280.0, 720.0), &mut NoText)
            .unwrap();
    };
    flush(&mut runtime);

    let is_handle = |kind: &NodeKind| matches!(kind, NodeKind::Element { tag } if tag == "workspace-resize-handle");
    let handles: Vec<StableNodeId> = runtime
        .context()
        .world()
        .document_order(document)
        .into_iter()
        .filter(|&id| {
            runtime
                .context()
                .world()
                .node(id)
                .is_some_and(|node| is_handle(&node.kind))
        })
        .collect();
    assert_eq!(handles.len(), 2, "one handle a resizable side region");

    // Each region cuts its overflow, and each handle paints a bar: the bar
    // straddles the region's inner edge, half of it outside the region.
    let mut queue = MutationQueue::new();
    let mut regions = Vec::new();
    for &handle in &handles {
        let world = runtime.context().world();
        let node = world.node(handle).unwrap();
        let region_id = node.parent.expect("a handle hangs from its region");
        regions.push(region_id);
        let mut bar = world.node_style(handle).unwrap().clone();
        bar.set_background(Some(SemanticColorRole::BorderStrong));
        queue.set_style(handle, bar);
        let mut cut = world.node_style(region_id).unwrap().clone();
        let layout = Arc::make_mut(&mut cut.layout);
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        queue.set_style(region_id, cut);
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);

    let scene = runtime.scene();
    let world = runtime.context().world();
    for (&handle, &region_id) in handles.iter().zip(&regions) {
        let node_layout = scene.node_layout_bounds(handle).unwrap();
        let region_style = world.node_style(region_id).unwrap();
        let region_layout = scene.node_layout_bounds(region_id).unwrap();
        assert!(
            region_style.layout.overflow_x == OverflowSpec::Hidden,
            "the region cuts its overflow"
        );
        assert!(
            node_layout.x < region_layout.x
                || node_layout.x + node_layout.width > region_layout.x + region_layout.width,
            "{handle:?} stands across its region's edge: {node_layout:?} in {region_layout:?}",
        );
        let bar = scene
            .primitives()
            .find(|primitive| primitive.node == handle)
            .unwrap_or_else(|| panic!("{handle:?} paints its bar"));
        assert_eq!(bar.bounds.width, node_layout.width);
        // Whatever cuts the bar is above the region and holds all of it: the
        // region's own cut would take the half that stands outside it.
        for clip in bar.clips.iter() {
            assert!(
                clip.bounds.x <= node_layout.x
                    && clip.bounds.x + clip.bounds.width >= node_layout.x + node_layout.width,
                "{handle:?}: its region's overflow must not cut the bar at {node_layout:?}, got {:?}",
                clip.bounds
            );
        }
    }
}

#[test]
fn resize_handle_paints_thin_centered_indicator_only_when_highlighted() {
    use std::time::Duration;

    use nana_ui_core::{RESIZE_HANDLE_SIZE, space};

    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    runtime
        .context_mut()
        .mount_view_root(document, || {
            widget(DesktopShell::new())
                .navigation(widget(SidebarFrame::new()))
                .primary(widget(Text::new("stage")))
        })
        .unwrap();
    let flush = |runtime: &mut RuntimeDocument| {
        runtime
            .flush(LayoutViewport::new(1280.0, 720.0), &mut NoText)
            .unwrap();
    };
    flush(&mut runtime);

    let is_handle = |kind: &NodeKind| matches!(kind, NodeKind::Element { tag } if tag == "workspace-resize-handle");
    let handle = runtime
        .context()
        .world()
        .document_order(document)
        .into_iter()
        .find(|&id| {
            runtime
                .context()
                .world()
                .node(id)
                .is_some_and(|node| is_handle(&node.kind))
        })
        .expect("resources resize handle");

    // Idle: 8px hit target emits no background or indicator primitives.
    let idle_bounds = runtime.scene().node_layout_bounds(handle).unwrap();
    assert!((idle_bounds.width - RESIZE_HANDLE_SIZE).abs() < 0.5);
    assert_eq!(
        runtime
            .scene()
            .primitives()
            .filter(|primitive| primitive.node == handle)
            .count(),
        0,
        "idle resize handle must stay transparent"
    );

    // Dragging: 8px hit target paints a centered 2px indicator, unclipped by the region.
    let region_id = runtime
        .context()
        .world()
        .node(handle)
        .unwrap()
        .parent
        .expect("handle hangs from region");
    let pointer_x = idle_bounds.x + idle_bounds.width * 0.5;
    let pointer_y = idle_bounds.y + 16.0;
    assert!(
        Workspace::begin_resize(
            runtime.context_mut(),
            document,
            1,
            handle,
            pointer_x,
            pointer_y,
            Duration::ZERO,
        )
        .unwrap()
    );
    flush(&mut runtime);

    let scene = runtime.scene();
    let active_bounds = scene.node_layout_bounds(handle).unwrap();
    let region_bounds = scene.node_layout_bounds(region_id).unwrap();
    assert!((active_bounds.width - RESIZE_HANDLE_SIZE).abs() < 0.5);

    let indicators: Vec<_> = scene
        .primitives()
        .filter(|primitive| primitive.node == handle)
        .collect();
    assert_eq!(
        indicators.len(),
        1,
        "active resize handle must paint one centered indicator"
    );
    let indicator = indicators[0];
    let page_bounds = scene.primitive_layout_bounds(indicator);
    assert!(
        (page_bounds.width - space::XXS).abs() < 0.5,
        "expected 2px indicator, got {page_bounds:?}"
    );
    let region_edge = region_bounds.x + region_bounds.width;
    let indicator_center = page_bounds.x + page_bounds.width * 0.5;
    assert!(
        (indicator_center - region_edge).abs() < 0.5,
        "indicator center {indicator_center} must align with region edge {region_edge}"
    );
    for clip in indicator.clips.iter() {
        assert!(
            clip.bounds.x <= page_bounds.x
                && clip.bounds.x + clip.bounds.width >= page_bounds.x + page_bounds.width,
            "region overflow must not clip indicator at {page_bounds:?}"
        );
    }

    // Released: indicator disappears again.
    assert!(Workspace::end_resize(runtime.context_mut(), document, 1, Duration::ZERO).unwrap());
    flush(&mut runtime);
    assert_eq!(
        runtime
            .scene()
            .primitives()
            .filter(|primitive| primitive.node == handle)
            .count(),
        0,
        "released resize handle must return to transparent"
    );
}
