//! Swapping a slot of the assembled desktop shell converges within the frame
//! budget and leaves nothing dirty behind.

use nana_ui::RuntimeDocument;
use nana_ui::runtime::view::*;
use nana_ui::runtime::*;

#[test]
fn switching_inspector_slot_settles_within_frame_budget() {
    struct TestShaper;
    impl TextShaper for TestShaper {
        fn shape(
            &mut self,
            _id: StableNodeId,
            text: &TextContent,
            _style: &ComputedStyle,
            constraints: TextShapeConstraints,
        ) -> TextMetrics {
            let intrinsic = text.value.len() as f32 * 8.0;
            let width = constraints.max_width.unwrap_or(intrinsic).min(intrinsic);
            TextMetrics {
                width,
                height: if constraints.wrap && width < intrinsic {
                    36.0
                } else {
                    18.0
                },
                ascent: None,
            }
        }
    }

    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    // Shell regions are slots the shell places when it assembles;
    // `second` waits parked for the set_slots swap two flushes
    // from now.
    let (_, (primary, shell)) = runtime
        .context_mut()
        .mount_view_root(document, || {
            let primary = entity_ref::<Text>();
            let shell = entity_ref::<DesktopShell>();
            let view = widget(DesktopShell::new())
                .entity_ref(shell)
                .navigation(widget(SidebarFrame::new()))
                .primary(widget(Text::new("stage")).entity_ref(primary))
                .inspector(widget(Text::new("inspector-a")));
            with_refs(view, (primary, shell))
        })
        .unwrap();
    let second = runtime
        .context_mut()
        .mount_view_detached(document, || widget(Text::new("inspector-b")))
        .unwrap()
        .root::<Text>()
        .unwrap();
    runtime
        .flush(LayoutViewport::new(1280.0, 720.0), &mut TestShaper)
        .unwrap();
    DesktopShell::set_slots(
        runtime.context_mut(),
        shell,
        Some(primary.stable_id()),
        Some(second.stable_id()),
    )
    .unwrap();
    let switched = runtime
        .flush(LayoutViewport::new(1280.0, 720.0), &mut TestShaper)
        .unwrap();
    assert!(switched.passes <= 8);
    assert!(!switched.is_idle());
    let idle = runtime
        .flush(LayoutViewport::new(1280.0, 720.0), &mut TestShaper)
        .unwrap();
    assert!(
        idle.is_idle(),
        "inspector switch left dirty work ({} passes)",
        idle.passes
    );
}
